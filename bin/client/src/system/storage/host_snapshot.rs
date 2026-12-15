use super::{Inventory, Store, attach_host_tag};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Backup {
    version: u8,
    groups: Vec<Group>,
    hosts: Vec<Host>,
}

impl std::fmt::Debug for Backup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backup")
            .field("host_count", &self.hosts.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    parent: Option<String>,
    color: u8,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Host {
    id: String,
    name: String,
    address: String,
    port: u16,
    user: String,
    group: Option<String>,
    tags: Vec<String>,
    jumps: Vec<String>,
    favorite: bool,
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn field(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

impl Backup {
    pub(crate) fn capture() -> Result<Self> {
        Self::from_inventory(Store::open()?.read()?)
    }

    fn from_inventory(inventory: Inventory) -> Result<Self> {
        let groups = inventory
            .groups
            .iter()
            .filter_map(|group| group.id.map(|id| (id, group.name.as_str())))
            .collect::<HashMap<_, _>>();
        let hosts = inventory
            .hosts
            .iter()
            .map(|h| (h.id, h.stable_id.as_str()))
            .collect::<HashMap<_, _>>();
        let backup = Self {
            version: 1,
            groups: inventory
                .groups
                .iter()
                .filter(|g| g.id.is_some())
                .map(|g| Group {
                    name: g.name.clone(),
                    parent: g
                        .parent_id
                        .and_then(|id| groups.get(&id))
                        .map(|p| p.to_string()),
                    color: g.color,
                })
                .collect(),
            hosts: inventory
                .hosts
                .iter()
                .map(|h| Host {
                    id: h.stable_id.clone(),
                    name: h.name.clone(),
                    address: h.endpoint.address.clone(),
                    port: h.endpoint.port,
                    user: h.endpoint.user.clone(),
                    group: h
                        .group
                        .id
                        .and_then(|id| groups.get(&id))
                        .map(|g| g.to_string()),
                    tags: h.tags.clone(),
                    jumps: h
                        .jump_ids
                        .iter()
                        .filter_map(|id| hosts.get(id))
                        .map(|j| j.to_string())
                        .collect(),
                    favorite: h.favorite,
                })
                .collect(),
        };
        backup.validate()?;
        Ok(backup)
    }

    pub(crate) fn count(&self) -> usize {
        self.hosts.len()
    }

    pub(crate) fn parse(data: &[u8]) -> Result<Self> {
        let backup: Self = serde_json::from_slice(data)?;
        backup.validate()?;
        Ok(backup)
    }

    fn validate(&self) -> Result<()> {
        if self.version != 1 || self.hosts.len() > 4096 || self.groups.len() > 1024 {
            return Err("unsupported snapshot limits".into());
        }
        let groups = self
            .groups
            .iter()
            .map(|g| (g.name.as_str(), g))
            .collect::<HashMap<_, _>>();
        if groups.len() != self.groups.len()
            || self
                .groups
                .iter()
                .map(|g| g.name.to_ascii_lowercase())
                .collect::<HashSet<_>>()
                .len()
                != groups.len()
        {
            return Err("duplicate groups".into());
        }
        for group in &self.groups {
            if !field(&group.name, 256) || group.color > 9 {
                return Err("invalid group".into());
            }
            let mut visited = HashSet::new();
            let mut current = Some(group.name.as_str());
            while let Some(name) = current {
                if !visited.insert(name) || visited.len() > 64 {
                    return Err("invalid group ancestry".into());
                }
                current = groups
                    .get(name)
                    .ok_or("unknown parent group")?
                    .parent
                    .as_deref();
            }
        }
        let hosts = self
            .hosts
            .iter()
            .map(|h| h.id.as_str())
            .collect::<HashSet<_>>();
        if hosts.len() != self.hosts.len() {
            return Err("duplicate host IDs".into());
        }
        for host in &self.hosts {
            let endpoint = crate::system::ssh::Endpoint {
                address: host.address.clone(),
                port: host.port,
                user: host.user.clone(),
                auth: crate::system::ssh::Auth::Default,
                key_path: String::new(),
            };
            if host.id.len() != 32
                || !host
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                || !field(&host.name, 512)
                || host.port == 0
                || host.address.len() > 512
                || host.user.len() > 256
                || !crate::system::ssh::validate_jump_destination(&endpoint)
                || host
                    .group
                    .as_ref()
                    .is_some_and(|g| !groups.contains_key(g.as_str()))
                || host.tags.len() > 128
                || host.tags.iter().any(|t| !field(t, 128))
                || host.jumps.len() > 6
                || host
                    .jumps
                    .iter()
                    .any(|j| j == &host.id || !hosts.contains(j.as_str()))
                || host.jumps.iter().collect::<HashSet<_>>().len() != host.jumps.len()
            {
                return Err("invalid host snapshot".into());
            }
        }
        Ok(())
    }

    pub(crate) fn restore(&self) -> Result<(usize, usize)> {
        self.restore_into(&mut Store::open()?)
    }

    fn restore_into(&self, store: &mut Store) -> Result<(usize, usize)> {
        self.validate()?;
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Groups are resolved parent-first. Existing groups retain all of their metadata.
        let mut group_ids = HashMap::new();
        while group_ids.len() < self.groups.len() {
            for group in &self.groups {
                if group_ids.contains_key(group.name.as_str()) {
                    continue;
                }
                let parent = match group.parent.as_deref() {
                    None => None,
                    Some(key) => match group_ids.get(key).copied() {
                        Some(id) => Some(id),
                        None => continue,
                    },
                };
                tx.execute("INSERT INTO host_groups(name,parent_id,color) VALUES(?1,?2,?3) ON CONFLICT(name) DO NOTHING", params![group.name,parent,group.color])?;
                let id: i64 = tx.query_row(
                    "SELECT id FROM host_groups WHERE name=?1",
                    [&group.name],
                    |r| r.get(0),
                )?;
                group_ids.insert(group.name.as_str(), id);
            }
        }
        let mut resolved = HashMap::new();
        let mut added = Vec::new();
        for host in &self.hosts {
            let match_id: Option<(i64,bool)> = tx.query_row(
                "SELECT id, address=?2 AND port=?3 AND username=?4 FROM hosts WHERE stable_id=?1",
                params![host.id,host.address,host.port,host.user], |r| Ok((r.get(0)?,r.get(1)?)),
            ).optional()?;
            if let Some((id, same_endpoint)) = match_id {
                resolved.insert(host.id.as_str(), (id, same_endpoint));
                continue;
            }
            if let Some(id) = tx.query_row(
                "SELECT id FROM hosts WHERE address=?1 AND port=?2 AND username=?3 ORDER BY id LIMIT 1",
                params![host.address,host.port,host.user], |r| r.get::<_,i64>(0),
            ).optional()? {
                resolved.insert(host.id.as_str(), (id, true));
                continue;
            }
            let group = host.group.as_deref().and_then(|g| group_ids.get(g));
            let id: i64 = tx.query_row(
                "INSERT INTO hosts(stable_id,name,address,port,username,group_id,notes,auth,key_path,favorite) VALUES(?1,?2,?3,?4,?5,?6,'',0,'',?7) RETURNING id",
                params![host.id,host.name,host.address,host.port,host.user,group,host.favorite], |r| r.get(0),
            )?;
            resolved.insert(host.id.as_str(), (id, true));
            added.push((id, host));
            for tag in &host.tags {
                attach_host_tag(&tx, id, tag)?;
            }
        }
        for (id, host) in &added {
            for (position, key) in host.jumps.iter().enumerate() {
                let (jump, compatible) = resolved[key.as_str()];
                if !compatible || jump == *id {
                    return Err("jump host conflict".into());
                }
                tx.execute(
                    "INSERT INTO host_jumps(host_id,position,jump_id) VALUES(?1,?2,?3)",
                    params![id, position, jump],
                )?;
            }
        }
        tx.commit()?;
        Ok((added.len(), self.hosts.len() - added.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_into_second_database_is_repeatable_and_keeps_local_state() {
        let source = Store::in_memory().unwrap();
        source.0.execute_batch("INSERT INTO host_groups(id,name) VALUES(1,'fixture');
            INSERT INTO hosts(id,name,address,port,username,notes,auth,key_path,group_id) VALUES(8,'Example','example.invalid',22,'dev','local-only-note',3,'/private/file',1);").unwrap();
        let backup = Backup::from_inventory(source.read().unwrap()).unwrap();
        let data = serde_json::to_vec(&backup).unwrap();
        assert!(!String::from_utf8_lossy(&data).contains("local-only-note"));
        assert!(!String::from_utf8_lossy(&data).contains("/private/file"));
        let mut target = Store::in_memory().unwrap();
        target.0.execute("INSERT INTO hosts(name,address,port,username,notes,auth,key_path) VALUES('keep','local.invalid',22,'dev','keep',0,'')",[]).unwrap();
        let backup = Backup::parse(&data).unwrap();
        assert_eq!(backup.restore_into(&mut target).unwrap(), (1, 0));
        assert_eq!(backup.restore_into(&mut target).unwrap(), (0, 1));
        let current = target.read().unwrap();
        assert_eq!(current.hosts.len(), 2);
        assert!(current.hosts.iter().any(|h| h.notes == "keep"));
        assert!(
            current
                .hosts
                .iter()
                .any(|h| h.name == "Example" && h.group.name == "fixture")
        );
    }
}
