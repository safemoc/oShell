use std::collections::{HashMap, HashSet, VecDeque};

use rusqlite::{TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::{Inventory, Status, Store, attach_host_tag};
use crate::system::ssh::{Auth, Endpoint, HostOptions};

const MAX_ARCHIVE_BYTES: usize = 8 * 1024 * 1024;
const MAX_HOSTS: usize = 4096;
const MAX_GROUPS: usize = 1024;
const MAX_TAGS: usize = 128;
const MAX_NOTES: usize = 64 * 1024;

type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u8,
    groups: Vec<ArchiveGroup>,
    hosts: Vec<ArchiveHost>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveGroup {
    name: String,
    parent: Option<String>,
    color: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveHost {
    id: String,
    name: String,
    address: String,
    port: u16,
    user: String,
    group: Option<String>,
    #[serde(default)]
    notes: String,
    tags: Vec<String>,
    jumps: Vec<String>,
    favorite: bool,
    #[serde(default)]
    options: HostOptions,
}

fn valid_text(value: &str, limit: usize, multiline: bool) -> bool {
    !value.trim().is_empty()
        && value.len() <= limit
        && !value
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
}

fn stable_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Archive {
    fn validate(&self) -> Result<()> {
        if self.version != 1 || self.hosts.len() > MAX_HOSTS || self.groups.len() > MAX_GROUPS {
            return Err("主机导出文件的版本或数量不受支持。".into());
        }
        let mut group_names = HashSet::new();
        for group in &self.groups {
            if !valid_text(&group.name, 256, false)
                || group.color > 9
                || !group_names.insert(group.name.to_lowercase())
            {
                return Err("主机导出文件包含无效或重复的分组。".into());
            }
        }
        let groups = self
            .groups
            .iter()
            .map(|group| (group.name.as_str(), group))
            .collect::<HashMap<_, _>>();
        for group in &self.groups {
            let mut visited = HashSet::new();
            let mut current = Some(group.name.as_str());
            while let Some(name) = current {
                if !visited.insert(name) || visited.len() > 64 {
                    return Err("主机导出文件包含循环的分组关系。".into());
                }
                current = groups
                    .get(name)
                    .ok_or("主机导出文件引用了不存在的分组。")?
                    .parent
                    .as_deref();
            }
        }
        let mut ids = HashSet::new();
        for host in &self.hosts {
            let endpoint = Endpoint {
                address: host.address.clone(),
                port: host.port,
                user: host.user.clone(),
                auth: Auth::Default,
                key_path: String::new(),
            };
            if !stable_id(&host.id)
                || !ids.insert(host.id.as_str())
                || !valid_text(&host.name, 512, false)
                || host.address.len() > 512
                || host.user.len() > 256
                || !crate::system::ssh::validate_jump_destination(&endpoint)
                || host
                    .group
                    .as_ref()
                    .is_some_and(|name| !groups.contains_key(name.as_str()))
                || host.notes.len() > MAX_NOTES
                || host
                    .notes
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || host.tags.len() > MAX_TAGS
                || host.tags.iter().any(|tag| !valid_text(tag, 128, false))
                || !host.options.valid_route(host.jumps.len())
                || host.jumps.iter().collect::<HashSet<_>>().len() != host.jumps.len()
                || host.jumps.iter().any(|jump| jump == &host.id)
            {
                return Err("主机导出文件包含无效的主机记录。".into());
            }
        }
        if self
            .hosts
            .iter()
            .flat_map(|host| host.jumps.iter())
            .any(|jump| !ids.contains(jump.as_str()))
        {
            return Err("主机导出文件缺少引用的跳板主机。".into());
        }
        Ok(())
    }

    fn capture(inventory: &Inventory, host_ids: &HashSet<i64>) -> Result<Self> {
        let by_id = inventory
            .hosts
            .iter()
            .map(|host| (host.id, host))
            .collect::<HashMap<_, _>>();
        let mut included = HashSet::new();
        let mut pending: VecDeque<i64> = host_ids.iter().copied().collect();
        while let Some(id) = pending.pop_front() {
            if included.contains(&id) {
                continue;
            }
            let host = by_id.get(&id).ok_or("选中的主机已不可用，请重新选择。")?;
            included.insert(id);
            pending.extend(host.jump_ids.iter().copied());
        }
        let groups_by_id = inventory
            .groups
            .iter()
            .filter_map(|group| group.id.map(|id| (id, group)))
            .collect::<HashMap<_, _>>();
        let mut group_ids = HashSet::new();
        for host in inventory
            .hosts
            .iter()
            .filter(|host| included.contains(&host.id))
        {
            let mut current = host.group.id;
            while let Some(id) = current {
                if !group_ids.insert(id) {
                    break;
                }
                let group = groups_by_id
                    .get(&id)
                    .ok_or("主机所属分组已不可用，无法导出。")?;
                current = group.parent_id;
            }
        }
        let groups = inventory
            .groups
            .iter()
            .filter(|group| group.id.is_some_and(|id| group_ids.contains(&id)))
            .map(|group| ArchiveGroup {
                name: group.name.clone(),
                parent: group.parent_id.and_then(|id| {
                    group_ids
                        .contains(&id)
                        .then(|| groups_by_id.get(&id).map(|group| group.name.clone()))
                        .flatten()
                }),
                color: group.color,
            })
            .collect();
        let hosts = inventory
            .hosts
            .iter()
            .filter(|host| included.contains(&host.id))
            .map(|host| -> Result<ArchiveHost> {
                Ok(ArchiveHost {
                    id: host.stable_id.clone(),
                    name: host.name.clone(),
                    address: host.endpoint.address.clone(),
                    port: host.endpoint.port,
                    user: host.endpoint.user.clone(),
                    group: host.group.id.and_then(|id| {
                        groups_by_id
                            .get(&id)
                            .filter(|_| group_ids.contains(&id))
                            .map(|group| group.name.clone())
                    }),
                    notes: host.notes.clone(),
                    tags: host.tags.clone(),
                    jumps: host
                        .jump_ids
                        .iter()
                        .map(|id| {
                            by_id
                                .get(id)
                                .map(|host| host.stable_id.clone())
                                .ok_or_else(|| "引用的跳板主机已不可用，无法导出。".to_owned())
                        })
                        .collect::<Result<_>>()?,
                    favorite: host.favorite,
                    options: host.options.portable(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let archive = Self {
            version: 1,
            groups,
            hosts,
        };
        archive.validate()?;
        Ok(archive)
    }

    fn import_into(&self, store: &mut Store) -> Result<(usize, usize)> {
        self.validate()?;
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "无法开始导入主机。".to_owned())?;
        let mut group_ids = HashMap::<String, i64>::new();
        while group_ids.len() < self.groups.len() {
            let mut progressed = false;
            for group in &self.groups {
                if group_ids.contains_key(&group.name) {
                    continue;
                }
                let parent_id = match group.parent.as_deref() {
                    None => None,
                    Some(parent) => match group_ids.get(parent) {
                        Some(id) => Some(*id),
                        None => continue,
                    },
                };
                tx.execute(
                    "INSERT INTO host_groups(name,parent_id,color) VALUES(?1,?2,?3)
                     ON CONFLICT(name) DO NOTHING",
                    params![group.name, parent_id, group.color],
                )
                .map_err(|_| "无法导入主机分组。".to_owned())?;
                let id: i64 = tx
                    .query_row(
                        "SELECT id FROM host_groups WHERE name=?1",
                        [&group.name],
                        |row| row.get(0),
                    )
                    .map_err(|_| "无法读取导入的主机分组。".to_owned())?;
                group_ids.insert(group.name.clone(), id);
                progressed = true;
            }
            if !progressed {
                return Err("主机分组关系无效，无法完成导入。".into());
            }
        }

        let mut local = HashMap::<String, i64>::new();
        {
            let mut query = tx
                .prepare("SELECT stable_id,id FROM hosts")
                .map_err(|_| "无法读取本机主机。".to_owned())?;
            let rows = query
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })
                .map_err(|_| "无法读取本机主机。".to_owned())?;
            for row in rows {
                let (stable, id) = row.map_err(|_| "无法读取本机主机。".to_owned())?;
                local.insert(stable, id);
            }
        }
        let mut added = Vec::new();
        let mut skipped = 0usize;
        for host in &self.hosts {
            if let Some(&id) = local.get(&host.id) {
                skipped += 1;
                let _ = id;
                continue;
            }
            let group_id = host
                .group
                .as_ref()
                .and_then(|name| group_ids.get(name).copied());
            let options = serde_json::to_string(&host.options.portable())
                .map_err(|_| "无法读取归档的主机选项。")?;
            let id: i64 = tx
                .query_row(
                    "INSERT INTO hosts(stable_id,name,address,port,username,group_id,notes,auth,key_path,status,favorite,options)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'',?9,?10,?11) RETURNING id",
                    params![
                        host.id,
                        host.name,
                        host.address,
                        host.port,
                        host.user,
                        group_id,
                        host.notes,
                        Auth::Default as i64,
                        Status::Unknown as i64,
                        host.favorite,
                        options
                    ],
                    |row| row.get(0),
                )
                .map_err(|_| "无法导入主机记录。".to_owned())?;
            for tag in &host.tags {
                attach_host_tag(&tx, id, tag).map_err(|_| "无法导入主机标签。".to_owned())?;
            }
            local.insert(host.id.clone(), id);
            added.push((id, host));
        }
        for (id, host) in &added {
            for (position, jump) in host.jumps.iter().enumerate() {
                let jump_id = *local.get(jump).ok_or("导入主机缺少跳板主机。")?;
                tx.execute(
                    "INSERT INTO host_jumps(host_id,position,jump_id) VALUES(?1,?2,?3)",
                    params![id, position, jump_id],
                )
                .map_err(|_| "无法导入跳板链路。".to_owned())?;
            }
        }
        tx.commit().map_err(|_| "无法完成主机导入。".to_owned())?;
        Ok((added.len(), skipped))
    }
}

pub(crate) fn export_json(
    inventory: &Inventory,
    host_ids: impl IntoIterator<Item = i64>,
) -> Result<String> {
    let ids = host_ids.into_iter().collect::<HashSet<_>>();
    if ids.is_empty() {
        return Err("当前没有可导出的主机。".into());
    }
    let archive = Archive::capture(inventory, &ids)?;
    serde_json::to_string_pretty(&archive).map_err(|_| "无法生成主机导出文件。".into())
}

pub(crate) fn import_json(store: &mut Store, data: &[u8]) -> Result<(usize, usize)> {
    if data.len() > MAX_ARCHIVE_BYTES {
        return Err("主机导入文件超过 8 MB 限制。".into());
    }
    let archive: Archive =
        serde_json::from_slice(data).map_err(|_| "主机导入文件格式无效。".to_owned())?;
    archive.import_into(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::storage::hosts::{Group, HostUpdate};

    fn seed() -> Store {
        let mut store = Store::in_memory().unwrap();
        let endpoint = |address: &str| Endpoint {
            address: address.into(),
            port: 22,
            user: "ops".into(),
            auth: Auth::Password,
            key_path: String::new(),
        };
        store
            .save(
                HostUpdate {
                    id: None,
                    name: "Jump",
                    group_id: None,
                    notes: "",
                    jump_ids: &[],
                    tags: &[],
                    clear_password: false,
                    library_credential_id: None,
                    new_library_credential: None,
                    options: Default::default(),
                },
                &endpoint("jump.invalid"),
                None,
                None,
            )
            .unwrap();
        let jump = store.read().unwrap().hosts[0].id;
        store
            .save(
                HostUpdate {
                    id: None,
                    name: "Target",
                    group_id: None,
                    notes: "",
                    jump_ids: &[jump],
                    tags: &["prod".into()],
                    clear_password: false,
                    library_credential_id: None,
                    new_library_credential: None,
                    options: Default::default(),
                },
                &endpoint("target.invalid"),
                None,
                None,
            )
            .unwrap();
        store
    }

    #[test]
    fn export_includes_filtered_host_dependencies_and_no_credentials() {
        let store = seed();
        let inventory = store.read().unwrap();
        let target = inventory.hosts.iter().find(|h| h.name == "Target").unwrap();
        let json = export_json(&inventory, [target.id]).unwrap();
        let archive: Archive = serde_json::from_str(&json).unwrap();
        assert_eq!(archive.hosts.len(), 2);
        assert!(
            archive
                .hosts
                .iter()
                .all(|h| h.tags.is_empty() || h.tags == ["prod"])
        );
        assert!(!json.contains("password"));
        assert!(!json.contains("key_path"));
        assert!(json.contains(&target.stable_id));
        assert!(archive.hosts.iter().any(|h| h.name == "Jump"));
    }

    #[test]
    fn import_adds_by_stable_id_without_overwriting_and_is_repeatable() {
        let source = seed();
        let inventory = source.read().unwrap();
        let target = inventory.hosts.iter().find(|h| h.name == "Target").unwrap();
        let json = export_json(&inventory, [target.id]).unwrap();
        let mut destination = Store::in_memory().unwrap();
        assert_eq!(
            import_json(&mut destination, json.as_bytes()).unwrap(),
            (2, 0)
        );
        let imported = destination.read().unwrap();
        let added = imported.hosts.iter().find(|h| h.name == "Target").unwrap();
        assert_eq!(added.jump_ids.len(), 1);
        assert_eq!(added.notes, "");
        assert_eq!(added.endpoint.auth, Auth::Default);
        assert!(added.tags.contains(&"prod".to_string()));
        let before = imported.hosts.len();
        assert_eq!(
            import_json(&mut destination, json.as_bytes()).unwrap(),
            (0, 2)
        );
        assert_eq!(destination.read().unwrap().hosts.len(), before);
        assert!(import_json(&mut destination, b"{\"version\":1}").is_err());
    }

    #[test]
    fn invalid_refs_are_rejected_before_any_rows_are_added() {
        let store = Store::in_memory().unwrap();
        let json = format!(
            r#"{{"version":1,"groups":[],"hosts":[{{"id":"{}","name":"A","address":"a.invalid","port":22,"user":"u","group":null,"tags":[],"jumps":["{}"],"favorite":false}}]}}"#,
            "a".repeat(32),
            "b".repeat(32)
        );
        let mut store = store;
        assert!(import_json(&mut store, json.as_bytes()).is_err());
        assert!(store.read().unwrap().hosts.is_empty());
        // The group field remains optional in the archive format.
        let _ = Group::ungrouped();
    }
}
