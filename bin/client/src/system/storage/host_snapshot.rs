use super::{CredentialRecord, Inventory, Store, attach_host_tag};
use crate::system::credentials::{
    self, Secret, Source,
    identity::{self, PendingIdentity, PrivateKey},
};
use uuid::Uuid;

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Backup {
    version: u8,
    groups: Vec<Group>,
    hosts: Vec<Host>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    identities: Vec<CloudIdentity>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<Uuid>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CloudIdentity {
    id: Uuid,
    name: String,
    username: String,
    key: PrivateKey,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "wire_secret")]
    passphrase: Option<Secret>,
}

mod wire_secret {
    use super::*;
    pub(super) fn serialize<S: serde::Serializer>(
        value: &Option<Secret>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match value {
            Some(secret) => serializer.serialize_some(secret.expose()),
            None => serializer.serialize_none(),
        }
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Option<Secret>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|value| {
                let secret = Secret::new(value);
                if !secret.valid() || secret.expose().is_empty() {
                    return Err(serde::de::Error::custom("invalid key passphrase"));
                }
                Ok(secret)
            })
            .transpose()
    }
}

struct PendingPassphrase(String);
impl Drop for PendingPassphrase {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            let _ = credentials::remove(&self.0);
        }
    }
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn field(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

impl Backup {
    pub(crate) fn empty_metadata() -> Self {
        Self {
            version: 1,
            groups: Vec::new(),
            hosts: Vec::new(),
            identities: Vec::new(),
        }
    }

    pub(crate) fn capture() -> Result<Self> {
        Self::capture_from_store(&Store::open()?)
    }

    /// Host-library configuration without any managed private keys or passphrases.
    pub(crate) fn capture_metadata() -> Result<Self> {
        let store = Store::open()?;
        let inventory = store.read()?;
        Self::from_inventory(inventory)
    }

    /// Canonical serialized metadata, used for automatic-sync baselines and comparisons.
    pub(crate) fn metadata_json(&self) -> Result<Vec<u8>> {
        let mut copy = self.clone();
        copy.identities.clear();
        for host in &mut copy.hosts {
            host.identity = None;
        }
        let mut value = serde_json::to_value(&copy)?;
        canonicalize_metadata(&mut value)?;
        Ok(serde_json::to_vec(&value)?)
    }

    /// Apply only the host-library configuration from a metadata-only snapshot.
    pub(crate) fn restore_metadata(&self) -> Result<(usize, usize)> {
        if !self.identities.is_empty() || self.hosts.iter().any(|host| host.identity.is_some()) {
            return Err("metadata snapshot contains credentials".into());
        }
        self.restore_into(&mut Store::open()?)
    }

    /// Merge host-library metadata using additions only. Any edit or deletion of
    /// an entry already present in the baseline stops the sync instead of
    /// propagating one side's change over the other.
    pub(crate) fn merge_metadata(
        base: Option<&Self>,
        local: &Self,
        remote: &Self,
    ) -> std::result::Result<Self, String> {
        for snapshot in [Some(local), Some(remote), base].into_iter().flatten() {
            if snapshot.credential_count() != 0
                || snapshot.hosts.iter().any(|host| host.identity.is_some())
            {
                return Err("自动同步只能合并不含凭证的主机配置。".into());
            }
        }
        let (local_groups, local_hosts) = metadata_maps(local)?;
        let (remote_groups, remote_hosts) = metadata_maps(remote)?;
        let base = match base {
            Some(base) => Some(metadata_maps(base)?),
            None => None,
        };
        let groups = merge_entries(
            "分组",
            base.as_ref().map(|(groups, _)| groups),
            &local_groups,
            &remote_groups,
        )?;
        let hosts = merge_entries(
            "主机",
            base.as_ref().map(|(_, hosts)| hosts),
            &local_hosts,
            &remote_hosts,
        )?;
        let value = serde_json::json!({
            "version": 1,
            "groups": groups.values().cloned().collect::<Vec<_>>(),
            "hosts": hosts.values().cloned().collect::<Vec<_>>(),
        });
        let merged: Self = serde_json::from_value(value).map_err(|_| "无法生成自动同步快照。")?;
        merged.validate().map_err(|_| "自动同步快照校验失败。".to_owned())?;
        Ok(merged)
    }

    fn capture_from_store(store: &Store) -> Result<Self> {
        let inventory = store.read()?;
        let mut identities = Vec::new();
        let mut by_credential = HashMap::new();
        let mut bytes = 0usize;
        for credential in &inventory.credentials {
            let Some(path) = credential
                .key_path
                .as_deref()
                .filter(|p| identity::managed(p))
            else {
                continue;
            };
            let local_id = identity::id(path).ok_or("invalid managed identity reference")?;
            let mapped: Option<String> = store
                .0
                .query_row(
                    "SELECT cloud_id FROM managed_identity_sync WHERE credential_id=?1",
                    [credential.id],
                    |r| r.get(0),
                )
                .optional()?;
            let id = mapped
                .as_deref()
                .map(Uuid::parse_str)
                .transpose()?
                .unwrap_or(local_id);
            let key = identity::load(path)?;
            let passphrase = credential
                .secret_id
                .clone()
                .map(|reference| Source::Saved(reference).resolve())
                .transpose()?
                .flatten();
            bytes += key.expose().len()
                + passphrase
                    .as_ref()
                    .map_or(0, |secret| secret.expose().len());
            if bytes > 3 * 1024 * 1024 || identities.len() >= 256 {
                return Err("managed credential backup exceeds limits".into());
            }
            identities.push(CloudIdentity {
                id,
                name: credential.name.clone(),
                username: credential.username.clone(),
                key,
                passphrase,
            });
            by_credential.insert(credential.id, id);
        }
        let bindings = inventory
            .hosts
            .iter()
            .filter_map(|host| {
                Some((
                    host.stable_id.clone(),
                    *by_credential.get(&host.library_credential_id?)?,
                ))
            })
            .collect::<HashMap<_, _>>();
        let mut backup = Self::from_inventory(inventory)?;
        backup.identities = identities;
        for host in &mut backup.hosts {
            host.identity = bindings.get(&host.id).copied();
        }
        backup.validate()?;
        Ok(backup)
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
            identities: Vec::new(),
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
                    identity: None,
                })
                .collect(),
        };
        backup.validate()?;
        Ok(backup)
    }

    pub(crate) fn count(&self) -> usize {
        self.hosts.len()
    }

    pub(crate) fn credential_count(&self) -> usize {
        self.identities.len()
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
        if self.identities.len() > 256 {
            return Err("too many managed credentials".into());
        }
        let mut identities = HashSet::new();
        let mut bytes = 0usize;
        for identity in &self.identities {
            bytes += identity.key.expose().len()
                + identity.passphrase.as_ref().map_or(0, |s| s.expose().len());
            if bytes > 3 * 1024 * 1024
                || identity.id.is_nil()
                || !identities.insert(identity.id)
                || !field(&identity.name, 160)
                || identity.username.len() > 256
                || identity.username.chars().any(char::is_control)
            {
                return Err("invalid managed credential backup".into());
            }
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
            if host.identity.is_some_and(|id| !identities.contains(&id))
                || host.id.len() != 32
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
        let mut staged = Vec::<(PendingIdentity, Option<PendingPassphrase>)>::new();
        let mut restored = HashMap::new();
        for item in &self.identities {
            let existing: Option<(i64, String, Option<String>)> = tx.query_row(
                "SELECT c.id,c.key_path,c.passphrase_id FROM credentials c LEFT JOIN managed_identity_sync s ON c.id=s.credential_id
                 WHERE s.cloud_id=?1 OR c.key_path=?2 ORDER BY (s.cloud_id=?1) DESC LIMIT 1",
                params![item.id.to_string(), identity::marker(item.id)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).optional()?;
            if let Some((id, path, reference)) = existing {
                let key = identity::load(&path)?;
                let passphrase = reference
                    .clone()
                    .map(|id| Source::Saved(id).resolve())
                    .transpose()?
                    .flatten();
                if key.expose() != item.key.expose()
                    || passphrase.as_ref().map(Secret::expose)
                        != item.passphrase.as_ref().map(Secret::expose)
                {
                    return Err("local managed credential conflicts with snapshot".into());
                }
                restored.insert(item.id, (id, path, reference));
                continue;
            }
            let key = identity::save(&item.key)?;
            let path = key.marker();
            let passphrase = item
                .passphrase
                .as_ref()
                .map(|passphrase| -> Result<_> {
                    let guard = PendingPassphrase(Uuid::new_v4().to_string());
                    credentials::save(&guard.0, passphrase)?;
                    Ok(guard)
                })
                .transpose()?;
            let id = CredentialRecord {
                name: &item.name,
                username: &item.username,
                key_path: Some(&path),
                secret_id: passphrase.as_ref().map(|p| p.0.as_str()),
            }
            .insert(&tx)?;
            tx.execute(
                "INSERT INTO managed_identity_sync(cloud_id,credential_id) VALUES(?1,?2)",
                params![item.id.to_string(), id],
            )?;
            restored.insert(
                item.id,
                (id, path, passphrase.as_ref().map(|p| p.0.clone())),
            );
            staged.push((key, passphrase));
        }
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
            let identity = host.identity.and_then(|id| restored.get(&id));
            let id: i64 = tx.query_row(
                "INSERT INTO hosts(stable_id,name,address,port,username,group_id,notes,auth,key_path,favorite,library_credential_id,credential_id) VALUES(?1,?2,?3,?4,?5,?6,'',?7,?8,?9,?10,?11) RETURNING id",
                params![host.id,host.name,host.address,host.port,host.user,group,
                    if identity.is_some() { 3 } else { 0 }, identity.map_or("", |(_, path, _)| path.as_str()), host.favorite,
                    identity.map(|(id, _, _)| id), identity.and_then(|(_, _, reference)| reference.as_deref())], |r| r.get(0),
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
        for (key, mut passphrase) in staged {
            key.retain();
            if let Some(passphrase) = &mut passphrase {
                passphrase.0.clear();
            }
        }
        Ok((added.len(), self.hosts.len() - added.len()))
    }
}

type MetadataMap = serde_json::Map<String, serde_json::Value>;

fn metadata_maps(backup: &Backup) -> std::result::Result<(MetadataMap, MetadataMap), String> {
    let bytes = backup
        .metadata_json()
        .map_err(|_| "无法编码自动同步快照。".to_owned())?;
    let mut value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "自动同步快照格式无效。")?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "自动同步快照格式无效。".to_owned())?;
    let to_map = |items: Option<serde_json::Value>,
                  field: &str|
     -> std::result::Result<MetadataMap, String> {
        let items = items
            .and_then(|value| value.as_array().cloned())
            .ok_or_else(|| "自动同步快照格式无效。".to_owned())?;
        let mut map = MetadataMap::new();
        for item in items {
            let key = item
                .get(field)
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| "自动同步快照格式无效。".to_owned())?
                .to_owned();
            if map.insert(key, item).is_some() {
                return Err("自动同步快照包含重复条目。".into());
            }
        }
        Ok(map)
    };
    let groups = to_map(object.remove("groups"), "name")?;
    let hosts = to_map(object.remove("hosts"), "id")?;
    Ok((groups, hosts))
}

fn merge_entries(
    label: &str,
    base: Option<&MetadataMap>,
    local: &MetadataMap,
    remote: &MetadataMap,
) -> std::result::Result<MetadataMap, String> {
    let keys = local
        .keys()
        .chain(remote.keys())
        .chain(base.into_iter().flat_map(|map| map.keys()))
        .collect::<std::collections::BTreeSet<_>>();
    let mut merged = MetadataMap::new();
    for key in keys {
        let original = base.and_then(|map| map.get(key));
        let left = local.get(key);
        let right = remote.get(key);
        let value = match (original, left, right) {
            (Some(base), Some(left), Some(right)) => {
                if left == base && right == base {
                    left
                } else {
                    return Err(format!(
                        "自动同步只新增{label}；检测到已有{label}被修改，请先手动同步。"
                    ));
                }
            }
            (Some(_), Some(_), None) | (Some(_), None, Some(_)) => {
                return Err(format!(
                    "自动同步不传播{label}删除；检测到已有{label}被删除，请先手动同步。"
                ));
            }
            (Some(_), None, None) => continue,
            (None, Some(left), Some(right)) => {
                if left != right {
                    return Err(format!(
                        "自动同步发现{label}冲突，请先手动同步。"
                    ));
                }
                left
            }
            (None, Some(left), None) => left,
            (None, None, Some(right)) => right,
            (None, None, None) => continue,
        };
        merged.insert(key.clone(), value.clone());
    }
    Ok(merged)
}

fn canonicalize_metadata(value: &mut serde_json::Value) -> Result<()> {
    let object = value
        .as_object_mut()
        .ok_or("metadata snapshot is not an object")?;
    let groups = object
        .get_mut("groups")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("metadata snapshot has no groups")?;
    groups.sort_by(|left, right| {
        left.get("name")
            .and_then(serde_json::Value::as_str)
            .cmp(&right.get("name").and_then(serde_json::Value::as_str))
    });
    let hosts = object
        .get_mut("hosts")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("metadata snapshot has no hosts")?;
    for host in hosts.iter_mut() {
        if let Some(tags) = host
            .get_mut("tags")
            .and_then(serde_json::Value::as_array_mut)
        {
            tags.sort_by(|left, right| {
                left.as_str()
                    .cmp(&right.as_str())
            });
        }
    }
    hosts.sort_by(|left, right| {
        left.get("id")
            .and_then(serde_json::Value::as_str)
            .cmp(&right.get("id").and_then(serde_json::Value::as_str))
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run with isolated home and keyring only"]
    fn managed_identity_roundtrip_preserves_binding_and_passphrase() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;
        assert_eq!(std::env::var("OSHELL_TEST_ISOLATED").as_deref(), Ok("yes"));

        let folder = tempfile::tempdir().unwrap();
        let private_key = folder.path().join("ephemeral");
        let passphrase = Secret::new("fixture-synthetic".into());
        assert!(
            Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", passphrase.expose(), "-f"])
                .arg(&private_key)
                .status()
                .unwrap()
                .success()
        );
        let key = PrivateKey::from_file(&private_key).unwrap();
        let owned = identity::save(&key).unwrap();
        let marker = owned.marker();
        std::fs::remove_file(&private_key).unwrap();
        let phrase_ref = Uuid::new_v4().to_string();
        credentials::save(&phrase_ref, &passphrase).unwrap();
        let source = Store::in_memory().unwrap();
        let id = source
            .create_credential(CredentialRecord {
                name: "fixture",
                username: "default-user",
                key_path: Some(&marker),
                secret_id: Some(&phrase_ref),
            })
            .unwrap();
        source.0.execute("INSERT INTO hosts(name,address,port,username,notes,auth,key_path,library_credential_id,credential_id) VALUES('Fixture','example.invalid',22,'custom-user','',3,?1,?2,?3)",params![marker, id, phrase_ref]).unwrap();
        let capture = Backup::capture_from_store(&source).unwrap();
        let serialized = zeroize::Zeroizing::new(serde_json::to_vec(&capture).unwrap());
        assert!(
            !std::str::from_utf8(&serialized)
                .unwrap()
                .contains(private_key.to_str().unwrap())
        );
        assert!(!std::str::from_utf8(&serialized).unwrap().contains(&marker));
        let sync_phrase = Secret::new("isolated-fixture-sync-phrase".into());
        let wire = crate::business::sync::test_encrypt_snapshot(&sync_phrase, serialized).unwrap();
        for sensitive in ["BEGIN OPENSSH PRIVATE KEY", passphrase.expose(), &marker] {
            assert!(
                !wire
                    .windows(sensitive.len())
                    .any(|chunk| chunk == sensitive.as_bytes())
            );
        }
        let plain = crate::business::sync::test_decrypt_snapshot(&sync_phrase, &wire).unwrap();
        let decoded = Backup::parse(&plain).unwrap();
        let mut target = Store::in_memory().unwrap();
        assert_eq!(decoded.restore_into(&mut target).unwrap(), (1, 0));
        assert_eq!(decoded.restore_into(&mut target).unwrap(), (0, 1));
        let inventory = target.read().unwrap();
        assert_eq!(inventory.hosts[0].endpoint.user, "custom-user");
        assert_eq!(inventory.credentials[0].username, "default-user");
        assert_eq!(
            inventory.hosts[0].library_credential_id,
            Some(inventory.credentials[0].id)
        );
        assert_ne!(inventory.hosts[0].endpoint.key_path, marker);
        assert_eq!(
            Backup::capture_from_store(&target).unwrap().identities[0].id,
            capture.identities[0].id
        );
        let reference = inventory.hosts[0].credential_id.clone().unwrap();
        let resolved = Source::Saved(reference).resolve().unwrap().unwrap();
        assert_eq!(resolved.expose(), passphrase.expose());
        let temp = identity::materialize(&inventory.hosts[0].endpoint.key_path, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::metadata(&temp).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let output = Command::new("ssh-keygen")
            .args(["-y", "-P", resolved.expose(), "-f"])
            .arg(temp.as_os_str())
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            output.stdout,
            std::fs::read(folder.path().join("ephemeral.pub")).unwrap()
        );
        if std::env::var_os("OSHELL_LOOPBACK_FIXTURE").is_some() {
            check_loopback_ssh(
                folder.path(),
                &temp,
                &inventory.hosts[0].endpoint.user,
                &resolved,
            );
        }
        let path = temp.to_path_buf();
        drop(temp);
        assert!(!path.exists());
    }

    #[cfg(target_os = "linux")]
    fn check_loopback_ssh(
        dir: &std::path::Path,
        key: &std::path::Path,
        user: &str,
        passphrase: &Secret,
    ) {
        use std::{
            io::BufRead,
            os::unix::fs::PermissionsExt,
            process::{Command, Stdio},
        };
        struct Server(std::process::Child);
        impl Drop for Server {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let fixture = std::env::var_os("OSHELL_LOOPBACK_FIXTURE").unwrap();
        let mut server = Server(
            Command::new("python3")
                .arg(fixture)
                .arg(dir.join("ephemeral.pub"))
                .arg(user)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut output = std::io::BufReader::new(server.0.stdout.take().unwrap());
        let mut greeting = String::new();
        output.read_line(&mut greeting).unwrap();
        let (port, server_key) = greeting.trim().split_once(' ').unwrap();
        let known = dir.join("known-hosts");
        std::fs::write(&known, format!("[127.0.0.1]:{port} {server_key}\n")).unwrap();
        let askpass = dir.join("askpass");
        std::fs::write(
            &askpass,
            "#!/bin/sh\nprintf '%s\n' \"$OSHELL_TEST_KEY_PHRASE\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&askpass, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = Command::new("ssh")
            .args([
                "-F",
                "/dev/null",
                "-T",
                "-o",
                "ConnectTimeout=4",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
                "IdentitiesOnly=yes",
                "-o",
                "PreferredAuthentications=publickey",
                "-o",
                "GlobalKnownHostsFile=/dev/null",
                "-o",
            ])
            .arg(format!("UserKnownHostsFile={}", known.display()))
            .args(["-i"])
            .arg(key)
            .args(["-p", port, "-l", user, "127.0.0.1", "fixture-check"])
            .env("SSH_ASKPASS", &askpass)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("OSHELL_TEST_KEY_PHRASE", passphrase.expose())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "loopback SSH failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"managed-ssh-ok\n");
    }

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

    fn host_id(label: &str) -> String {
        format!("{label:0>32}")
    }

    fn metadata_backup(hosts: &[(&str, &str)], groups: &[&str]) -> Backup {
        let hosts = hosts
            .iter()
            .map(|(id, name)| {
                serde_json::json!({
                    "id": host_id(id),
                    "name": name,
                    "address": format!("{id}.invalid"),
                    "port": 22,
                    "user": "dev",
                    "group": null,
                    "tags": [],
                    "jumps": [],
                    "favorite": false
                })
            })
            .collect::<Vec<_>>();
        let groups = groups
            .iter()
            .map(|name| serde_json::json!({"name": name, "parent": null, "color": 0}))
            .collect::<Vec<_>>();
        let data = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "groups": groups,
            "hosts": hosts
        }))
        .unwrap();
        Backup::parse(&data).unwrap()
    }

    #[test]
    fn automatic_merge_unions_additions_from_both_sides() {
        let base = metadata_backup(&[("a", "A")], &["shared"]);
        let local = metadata_backup(&[("a", "A"), ("b", "B")], &["shared", "local"]);
        let remote = metadata_backup(&[("a", "A"), ("c", "C")], &["shared", "remote"]);
        let merged = Backup::merge_metadata(Some(&base), &local, &remote).unwrap();
        assert_eq!(merged.hosts.len(), 3);
        assert_eq!(merged.groups.len(), 3);
        assert!(merged.hosts.iter().any(|host| host.id == host_id("b")));
        assert!(merged.hosts.iter().any(|host| host.id == host_id("c")));
    }

    #[test]
    fn automatic_merge_rejects_edits_and_deletions() {
        let base = metadata_backup(&[("a", "A")], &["shared"]);
        let edited = metadata_backup(&[("a", "Changed")], &["shared"]);
        let unchanged = metadata_backup(&[("a", "A")], &["shared"]);
        assert!(
            Backup::merge_metadata(Some(&base), &edited, &unchanged)
                .unwrap_err()
                .contains("修改")
        );
        let deleted = metadata_backup(&[], &["shared"]);
        assert!(
            Backup::merge_metadata(Some(&base), &deleted, &unchanged)
                .unwrap_err()
                .contains("删除")
        );
        let both_deleted = metadata_backup(&[], &[]);
        let merged = Backup::merge_metadata(Some(&base), &both_deleted, &both_deleted).unwrap();
        assert!(merged.hosts.is_empty());
    }

    #[test]
    fn automatic_merge_reports_conflicting_additions() {
        let left = metadata_backup(&[("d", "Left")], &[]);
        let right = metadata_backup(&[("d", "Right")], &[]);
        assert!(
            Backup::merge_metadata(None, &left, &right)
                .unwrap_err()
                .contains("冲突")
        );
        assert_eq!(
            Backup::merge_metadata(None, &left, &left).unwrap().hosts.len(),
            1
        );
    }
}
