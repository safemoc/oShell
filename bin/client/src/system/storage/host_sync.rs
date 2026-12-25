//! Portable host-library and credential-library data for the v2 sync snapshot.
//!
//! The server never sees these types directly: the whole snapshot is encrypted
//! on the client. References between hosts and credentials use stable sync IDs,
//! not SQLite row IDs, keyring IDs, or local filesystem paths.
use super::{Store, attach_host_tag};
use crate::system::credentials::{
    self, Secret, Source,
    identity::{self, PendingIdentity, PrivateKey},
};
use crate::system::ssh::HostOptions;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HostsSection {
    groups: Vec<Group>,
    hosts: Vec<Host>,
}

impl HostsSection {
    pub(crate) fn host_count(&self) -> usize {
        self.hosts.len()
    }

    pub(crate) fn group_count(&self) -> usize {
        self.groups.len()
    }

    pub(crate) fn change_records(&self) -> Result<Vec<(String, String)>, String> {
        let mut records = Vec::with_capacity(self.groups.len() + self.hosts.len());
        for group in &self.groups {
            records.push((
                format!("group:{}", group.name),
                serde_json::to_string(group).map_err(|_| "无法生成同步预览。".to_owned())?,
            ));
        }
        for host in &self.hosts {
            records.push((
                format!("host:{}", host.id),
                serde_json::to_string(host).map_err(|_| "无法生成同步预览。".to_owned())?,
            ));
        }
        Ok(records)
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
    auth: u8,
    group: Option<String>,
    tags: Vec<String>,
    jumps: Vec<String>,
    notes: String,
    favorite: bool,
    credential: Option<String>,
    #[serde(default)]
    options: HostOptions,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CredentialsSection {
    credentials: Vec<Credential>,
}

impl CredentialsSection {
    pub(crate) fn count(&self) -> usize {
        self.credentials.len()
    }

    pub(crate) fn change_records(&self) -> Result<Vec<(String, String)>, String> {
        self.credentials
            .iter()
            .map(|item| {
                Ok((
                    format!("credential:{}", item.id),
                    serde_json::to_string(item).map_err(|_| "无法生成同步预览。".to_owned())?,
                ))
            })
            .collect()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Credential {
    id: String,
    name: String,
    username: String,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "wire_secret")]
    password: Option<Secret>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "wire_secret")]
    passphrase: Option<Secret>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    private_key: Option<PrivateKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    external_path: Option<String>,
    #[serde(default)]
    library: bool,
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
                    return Err(serde::de::Error::custom("invalid credential secret"));
                }
                Ok(secret)
            })
            .transpose()
    }
}

fn field(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

fn resolve(id: &str) -> Result<Secret, String> {
    Source::Saved(id.into())
        .resolve()
        .map_err(|_| "无法读取系统钥匙串中的凭证。".to_owned())?
        .ok_or_else(|| "系统钥匙串中缺少凭证，已停止采集。".to_owned())
}

fn credential_data(
    name: &str,
    username: &str,
    secret_id: Option<&str>,
    key_path: Option<&str>,
    library: bool,
    id: String,
) -> Result<Credential, String> {
    let key_path = key_path.filter(|path| !path.is_empty());
    let password = if key_path.is_none() {
        secret_id.map(resolve).transpose()?
    } else {
        None
    };
    let passphrase = if key_path.is_some() {
        secret_id.map(resolve).transpose()?
    } else {
        None
    };
    let (private_key, external_path) = match key_path {
        Some(path) if identity::managed(path) => (
            Some(identity::load(path).map_err(|_| "无法读取托管私钥，已停止采集。".to_owned())?),
            None,
        ),
        Some(path) => (None, Some(path.to_owned())),
        None => (None, None),
    };
    Ok(Credential {
        id,
        name: name.to_owned(),
        username: username.to_owned(),
        password,
        passphrase,
        private_key,
        external_path,
        library,
    })
}

pub(crate) fn capture() -> Result<(HostsSection, CredentialsSection), String> {
    let store = Store::open().map_err(|_| "无法读取本机主机库。".to_owned())?;
    let inventory = store
        .read()
        .map_err(|_| "无法读取本机主机库。".to_owned())?;

    let mut credentials = Vec::new();
    let mut library = HashMap::new();
    for item in &inventory.credentials {
        let sync_id: String = store
            .0
            .query_row(
                "SELECT sync_id FROM credentials WHERE id=?1",
                [item.id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| "无法读取凭证同步标识。".to_owned())?
            .flatten()
            .filter(|id: &String| !id.is_empty())
            .ok_or_else(|| "本机凭证缺少同步标识。".to_owned())?;
        credentials.push(credential_data(
            &item.name,
            &item.username,
            item.secret_id.as_deref(),
            item.key_path.as_deref(),
            true,
            sync_id.clone(),
        )?);
        library.insert(item.id, sync_id);
    }

    let groups_by_id = inventory
        .groups
        .iter()
        .filter_map(|group| group.id.map(|id| (id, group.name.as_str())))
        .collect::<HashMap<_, _>>();
    let hosts_by_id = inventory
        .hosts
        .iter()
        .map(|host| (host.id, host.stable_id.as_str()))
        .collect::<HashMap<_, _>>();

    let mut hosts = Vec::new();
    for host in &inventory.hosts {
        let credential = if let Some(id) = host.library_credential_id {
            Some(
                library
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| "主机引用了未知凭证。".to_owned())?,
            )
        } else {
            let key_path = host.endpoint.key_path.as_str();
            let has_direct = host.credential_id.is_some() || !key_path.is_empty();
            if has_direct {
                let sync_id = format!("host:{}", host.stable_id);
                credentials.push(credential_data(
                    &host.name,
                    &host.endpoint.user,
                    host.credential_id.as_deref(),
                    (!key_path.is_empty()).then_some(key_path),
                    false,
                    sync_id.clone(),
                )?);
                Some(sync_id)
            } else {
                None
            }
        };
        let mut tags = host.tags.clone();
        tags.sort();
        tags.dedup();
        hosts.push(Host {
            id: host.stable_id.clone(),
            name: host.name.clone(),
            address: host.endpoint.address.clone(),
            port: host.endpoint.port,
            user: host.endpoint.user.clone(),
            auth: host.endpoint.auth as i64 as u8,
            group: host
                .group
                .id
                .and_then(|id| groups_by_id.get(&id))
                .map(|name| (*name).to_owned()),
            tags,
            jumps: host
                .jump_ids
                .iter()
                .filter_map(|id| hosts_by_id.get(id))
                .map(|id| (*id).to_owned())
                .collect(),
            notes: host.notes.clone(),
            favorite: host.favorite,
            credential,
            options: host.options.portable(),
        });
    }

    let mut groups = inventory
        .groups
        .iter()
        .filter(|group| group.id.is_some())
        .map(|group| Group {
            name: group.name.clone(),
            parent: group
                .parent_id
                .and_then(|id| groups_by_id.get(&id))
                .map(|name| (*name).to_owned()),
            color: group.color,
        })
        .collect::<Vec<_>>();
    groups.sort_by(|left, right| left.name.cmp(&right.name));
    hosts.sort_by(|left, right| left.id.cmp(&right.id));
    credentials.sort_by(|left, right| left.id.cmp(&right.id));
    let hosts = HostsSection { groups, hosts };
    let credentials = CredentialsSection { credentials };
    validate(&hosts, &credentials)?;
    Ok((hosts, credentials))
}

pub(crate) fn validate(
    hosts: &HostsSection,
    credentials: &CredentialsSection,
) -> Result<(), String> {
    if hosts.hosts.len() > 4096 || hosts.groups.len() > 1024 {
        return Err("主机快照超过数量限制。".into());
    }
    let mut credential_ids = HashSet::new();
    let mut credential_types = HashMap::with_capacity(credentials.credentials.len());
    let mut bytes = 0usize;
    for credential in &credentials.credentials {
        bytes += credential.password.as_ref().map_or(0, |s| s.expose().len())
            + credential
                .passphrase
                .as_ref()
                .map_or(0, |s| s.expose().len())
            + credential
                .private_key
                .as_ref()
                .map_or(0, |key| key.expose().len())
            + credential.external_path.as_ref().map_or(0, String::len);
        if bytes > 16 * 1024 * 1024
            || credential.id.is_empty()
            || credential.id.len() > 128
            || credential.id.chars().any(char::is_control)
            || !credential_ids.insert(credential.id.as_str())
            || !field(&credential.name, 160)
            || credential.username.len() > 256
            || credential.username.chars().any(char::is_control)
            || credential.private_key.is_some() && credential.external_path.is_some()
        {
            return Err("无效的凭证快照。".into());
        }
        if credential.password.is_some()
            && (credential.passphrase.is_some()
                || credential.private_key.is_some()
                || credential.external_path.is_some())
        {
            return Err("密码凭证不能同时携带私钥。".into());
        }
        if credential.passphrase.is_some()
            && credential.private_key.is_none()
            && credential.external_path.is_none()
        {
            return Err("凭证口令缺少私钥。".into());
        }
        if credential
            .external_path
            .as_ref()
            .is_some_and(|path| path.is_empty() || path.len() > 4096 || path.contains('\0'))
        {
            return Err("无效的外部私钥路径。".into());
        }
        if credential.library {
            if credential.password.is_none()
                && credential.private_key.is_none()
                && credential.external_path.is_none()
            {
                return Err("凭证库条目缺少密码或私钥。".into());
            }
        } else if !credential.id.starts_with("host:") {
            return Err("主机凭证标识无效。".into());
        }
        credential_types.insert(credential.id.as_str(), credential);
    }

    let groups = hosts
        .groups
        .iter()
        .map(|group| (group.name.to_lowercase(), group))
        .collect::<HashMap<_, _>>();
    if groups.len() != hosts.groups.len() {
        return Err("分组名称重复。".into());
    }
    for group in &hosts.groups {
        if !field(&group.name, 256) || group.color > 9 {
            return Err("无效的分组。".into());
        }
        let mut visited = HashSet::new();
        let mut current = Some(group.name.as_str());
        while let Some(name) = current {
            if !visited.insert(name.to_lowercase()) || visited.len() > 64 {
                return Err("分组层级无效。".into());
            }
            current = groups
                .get(&name.to_lowercase())
                .ok_or_else(|| "分组引用了未知父分组。".to_owned())?
                .parent
                .as_deref();
        }
    }
    let host_ids = hosts
        .hosts
        .iter()
        .map(|host| host.id.as_str())
        .collect::<HashSet<_>>();
    if host_ids.len() != hosts.hosts.len() {
        return Err("主机 ID 重复。".into());
    }
    for host in &hosts.hosts {
        let auth = crate::system::ssh::Auth::from_db(host.auth as i64);
        let referenced = host
            .credential
            .as_deref()
            .and_then(|id| credential_types.get(id).copied());
        let endpoint = crate::system::ssh::Endpoint {
            address: host.address.clone(),
            port: host.port,
            user: host.user.clone(),
            auth,
            key_path: String::new(),
        };
        if host.id.len() != 32
            || !host
                .id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || !field(&host.name, 512)
            || host.port == 0
            || host.address.len() > 512
            || host.user.len() > 256
            || host.auth > 3
            || host.notes.len() > 256 * 1024
            || !crate::system::ssh::validate_jump_destination(&endpoint)
            || host
                .group
                .as_ref()
                .is_some_and(|group| !groups.contains_key(&group.to_lowercase()))
            || host.tags.len() > 128
            || host.tags.iter().any(|tag| !field(tag, 128))
            || !host.options.valid_route(host.jumps.len())
            || host
                .jumps
                .iter()
                .any(|jump| jump == &host.id || !host_ids.contains(jump.as_str()))
            || host.jumps.iter().collect::<HashSet<_>>().len() != host.jumps.len()
            || host
                .credential
                .as_ref()
                .is_some_and(|id| !credential_ids.contains(id.as_str()))
            || matches!(
                auth,
                crate::system::ssh::Auth::Password | crate::system::ssh::Auth::IdentityFile
            ) && referenced.is_none()
            || auth == crate::system::ssh::Auth::Password
                && referenced.is_some_and(|credential| credential.password.is_none())
            || auth == crate::system::ssh::Auth::IdentityFile
                && referenced.is_some_and(|credential| {
                    credential.private_key.is_none() && credential.external_path.is_none()
                })
        {
            return Err("无效的主机快照。".into());
        }
    }
    for credential in &credentials.credentials {
        if credential.library {
            continue;
        }
        let host_id = credential.id.strip_prefix("host:").unwrap_or_default();
        if !hosts
            .hosts
            .iter()
            .any(|host| host.id == host_id && host.credential.as_deref() == Some(&credential.id))
        {
            return Err("存在未被对应主机引用的主机凭证。".into());
        }
    }
    // Reject jumps that form a cycle; every jump is also a host reference.
    fn acyclic(
        id: &str,
        hosts: &HashMap<&str, &Host>,
        visiting: &mut HashSet<String>,
        done: &mut HashSet<String>,
    ) -> bool {
        if done.contains(id) {
            return true;
        }
        if !visiting.insert(id.to_owned()) {
            return false;
        }
        let Some(host) = hosts.get(id) else {
            return false;
        };
        if !host
            .jumps
            .iter()
            .all(|jump| acyclic(jump, hosts, visiting, done))
        {
            return false;
        }
        visiting.remove(id);
        done.insert(id.to_owned());
        true
    }
    let map = hosts
        .hosts
        .iter()
        .map(|host| (host.id.as_str(), host))
        .collect::<HashMap<_, _>>();
    let mut done = HashSet::new();
    if !hosts
        .hosts
        .iter()
        .all(|host| acyclic(&host.id, &map, &mut HashSet::new(), &mut done))
    {
        return Err("跳板关系存在环。".into());
    }
    Ok(())
}

const CLEANUP_FILE: &str = "sync-cleanup.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct PendingCleanup {
    secrets: Vec<String>,
    identities: Vec<String>,
}

impl PendingCleanup {
    fn path() -> Result<PathBuf, String> {
        super::super::data_dir()
            .map(|dir| dir.join(CLEANUP_FILE))
            .map_err(|_| "无法定位凭证清理清单。".to_owned())
    }

    fn load() -> Self {
        let Ok(path) = Self::path() else {
            return Self::default();
        };
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn enqueue(&mut self, secrets: Vec<String>, identities: Vec<String>) {
        for id in secrets {
            if !self.secrets.contains(&id) {
                self.secrets.push(id);
            }
        }
        for marker in identities {
            if !self.identities.contains(&marker) {
                self.identities.push(marker);
            }
        }
    }

    fn retry(&mut self) {
        let mut failed_secrets = Vec::new();
        for id in self.secrets.drain(..) {
            if credentials::remove(&id).is_err() {
                failed_secrets.push(id);
            }
        }
        let mut failed_identities = Vec::new();
        for marker in self.identities.drain(..) {
            if identity::remove(&marker).is_err() {
                failed_identities.push(marker);
            }
        }
        self.secrets = failed_secrets;
        self.identities = failed_identities;
    }

    fn save(&self) -> Result<(), String> {
        let path = Self::path()?;
        if self.secrets.is_empty() && self.identities.is_empty() {
            return match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err("无法清理凭证清理清单。".to_owned()),
            };
        }
        let directory = path
            .parent()
            .ok_or_else(|| "无法定位凭证清理清单。".to_owned())?;
        fs::create_dir_all(directory).map_err(|_| "无法创建凭证清理目录。".to_owned())?;
        let mut file = tempfile::NamedTempFile::new_in(directory)
            .map_err(|_| "无法写入凭证清理清单。".to_owned())?;
        use std::io::Write as _;
        serde_json::to_writer(&mut file, self).map_err(|_| "无法写入凭证清理清单。".to_owned())?;
        file.write_all(b"\n")
            .map_err(|_| "无法写入凭证清理清单。".to_owned())?;
        file.as_file()
            .sync_all()
            .map_err(|_| "无法写入凭证清理清单。".to_owned())?;
        file.persist(path)
            .map(|_| ())
            .map_err(|_| "无法写入凭证清理清单。".to_owned())
    }
}

struct Staged {
    secrets: Vec<String>,
    identities: Vec<PendingIdentity>,
    committed: bool,
}

impl Staged {
    fn new() -> Self {
        Self {
            secrets: Vec::new(),
            identities: Vec::new(),
            committed: false,
        }
    }
    fn save_secret(&mut self, secret: &Secret) -> Result<String, String> {
        let id = Uuid::new_v4().to_string();
        credentials::save(&id, secret).map_err(|_| "无法将凭证保存到系统钥匙串。".to_owned())?;
        self.secrets.push(id.clone());
        Ok(id)
    }
    fn save_key(&mut self, key: &PrivateKey) -> Result<String, String> {
        let pending = identity::save(key).map_err(|_| "无法保存托管私钥。".to_owned())?;
        let marker = pending.marker();
        self.identities.push(pending);
        Ok(marker)
    }
    fn adopt_secret(
        &mut self,
        existing: Option<&str>,
        secret: &Secret,
        keep: &mut HashSet<String>,
    ) -> Result<String, String> {
        if let Some(id) = existing {
            match credentials::saved(id) {
                Ok(Some(saved)) if saved.expose() == secret.expose() => {
                    keep.insert(id.to_owned());
                    return Ok(id.to_owned());
                }
                Ok(_) => {}
                Err(_) => return Err("无法读取系统钥匙串中的凭证。".to_owned()),
            }
        }
        self.save_secret(secret)
    }
    fn adopt_key(
        &mut self,
        existing: Option<&str>,
        key: &PrivateKey,
        keep: &mut HashSet<String>,
    ) -> Result<String, String> {
        if let Some(marker) = existing.filter(|marker| identity::managed(marker)) {
            if let Ok(saved) = identity::load(marker) {
                if saved.expose() == key.expose() {
                    keep.insert(marker.to_owned());
                    return Ok(marker.to_owned());
                }
            }
        }
        self.save_key(key)
    }
    fn commit(&mut self) {
        self.committed = true;
        self.secrets.clear();
        for identity in self.identities.drain(..) {
            identity.retain();
        }
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.committed {
            for id in &self.secrets {
                let _ = credentials::remove(id);
            }
        }
    }
}

struct LibraryLocal {
    id: i64,
    secret_id: Option<String>,
    key_path: String,
}

struct DirectLocal {
    secret_id: Option<String>,
    key_path: String,
}

pub(crate) fn apply(hosts: &HostsSection, credentials: &CredentialsSection) -> Result<(), String> {
    validate(hosts, credentials)?;
    let mut store = Store::open().map_err(|_| "无法打开本机主机库。".to_owned())?;
    let tx = store
        .0
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "无法开始主机同步。".to_owned())?;
    let mut staged = Staged::new();
    let mut cleanup_secrets = Vec::<String>::new();
    let mut cleanup_identities = Vec::<String>::new();
    let mut keep_secrets = HashSet::<String>::new();
    let mut keep_identities = HashSet::<String>::new();
    let mut pending_cleanup = PendingCleanup::load();
    pending_cleanup.retry();
    let _ = pending_cleanup.save();
    let old_direct = {
        let mut statement = tx
            .prepare("SELECT stable_id,credential_id,key_path FROM hosts")
            .map_err(|_| "无法读取主机凭证。".to_owned())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| "无法读取主机凭证。".to_owned())?;
        rows.map(|row| row.map(|(stable, secret, key)| (stable, (secret, key))))
            .collect::<rusqlite::Result<HashMap<_, _>>>()
            .map_err(|_| "无法读取主机凭证。".to_owned())?
    };
    let mut library = HashMap::<String, LibraryLocal>::new();
    let mut direct = HashMap::<String, DirectLocal>::new();

    for item in &credentials.credentials {
        if item.library {
            let existing: Option<(i64, Option<String>, Option<String>, Option<String>)> = tx
                .query_row(
                    "SELECT id,password_id,passphrase_id,key_path FROM credentials WHERE sync_id=?1",
                    [&item.id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()
                .map_err(|_| "无法读取本机凭证。".to_owned())?;
            let password_id = item
                .password
                .as_ref()
                .map(|secret| {
                    staged.adopt_secret(
                        existing.as_ref().and_then(|row| row.1.as_deref()),
                        secret,
                        &mut keep_secrets,
                    )
                })
                .transpose()?;
            let passphrase_id = item
                .passphrase
                .as_ref()
                .map(|secret| {
                    staged.adopt_secret(
                        existing.as_ref().and_then(|row| row.2.as_deref()),
                        secret,
                        &mut keep_secrets,
                    )
                })
                .transpose()?;
            let key_path = if let Some(key) = &item.private_key {
                Some(staged.adopt_key(
                    existing.as_ref().and_then(|row| row.3.as_deref()),
                    key,
                    &mut keep_identities,
                )?)
            } else {
                item.external_path.clone()
            };
            let managed = key_path.as_deref().is_some_and(identity::managed);
            let (id, old_password, old_passphrase, old_path) = if let Some(existing) = existing {
                cleanup_secrets.extend(existing.1.clone());
                cleanup_secrets.extend(existing.2.clone());
                tx.execute(
                    "UPDATE credentials SET name=?1,username=?2,password_id=?3,key_path=?4,passphrase_id=?5 WHERE id=?6",
                    params![item.name, item.username, password_id, key_path, passphrase_id, existing.0],
                )
                .map_err(|_| "无法保存凭证库条目。".to_owned())?;
                (existing.0, existing.1, existing.2, existing.3)
            } else {
                let id = tx
                    .query_row(
                        "INSERT INTO credentials(name,username,password_id,key_path,passphrase_id,sync_id)
                         VALUES(?1,?2,?3,?4,?5,?6) RETURNING id",
                        params![item.name, item.username, password_id, key_path, passphrase_id, item.id],
                        |row| row.get(0),
                    )
                    .map_err(|_| "无法保存凭证库条目。".to_owned())?;
                (id, None, None, None)
            };
            let _ = (managed, id);
            if let Some(old) = old_path.filter(|old| old != &key_path.clone().unwrap_or_default()) {
                if identity::managed(&old) {
                    cleanup_identities.push(old);
                }
            }
            let _ = (old_password, old_passphrase);
            library.insert(
                item.id.clone(),
                LibraryLocal {
                    id,
                    secret_id: passphrase_id.or(password_id),
                    key_path: key_path.unwrap_or_default(),
                },
            );
        } else {
            let stable_id = item.id.strip_prefix("host:").unwrap_or("");
            let existing = old_direct.get(stable_id);
            let existing_secret = existing.and_then(|(secret, _)| secret.as_deref());
            let existing_key = existing.map(|(_, key)| key.as_str());
            let password_id = item
                .password
                .as_ref()
                .map(|secret| staged.adopt_secret(existing_secret, secret, &mut keep_secrets))
                .transpose()?;
            let passphrase_id = item
                .passphrase
                .as_ref()
                .map(|secret| staged.adopt_secret(existing_secret, secret, &mut keep_secrets))
                .transpose()?;
            let key_path = if let Some(key) = &item.private_key {
                Some(staged.adopt_key(existing_key, key, &mut keep_identities)?)
            } else {
                item.external_path.clone()
            };
            direct.insert(
                item.id.clone(),
                DirectLocal {
                    secret_id: passphrase_id.or(password_id),
                    key_path: key_path.unwrap_or_default(),
                },
            );
        }
    }

    let mut group_ids = HashMap::<String, i64>::new();
    let mut remaining = hosts.groups.iter().collect::<Vec<_>>();
    while !remaining.is_empty() {
        let before = remaining.len();
        let mut next = Vec::new();
        for group in remaining {
            let parent = match group.parent.as_deref() {
                None => None,
                Some(name) => match group_ids.get(&name.to_lowercase()) {
                    Some(id) => Some(*id),
                    None => {
                        next.push(group);
                        continue;
                    }
                },
            };
            let existing: Option<i64> = tx
                .query_row(
                    "SELECT id FROM host_groups WHERE name=?1",
                    [&group.name],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| "无法读取分组。".to_owned())?;
            let id = if let Some(id) = existing {
                tx.execute(
                    "UPDATE host_groups SET parent_id=?1,color=?2 WHERE id=?3",
                    params![parent, group.color, id],
                )
                .map_err(|_| "无法保存分组。".to_owned())?;
                id
            } else {
                tx.query_row(
                    "INSERT INTO host_groups(name,parent_id,color) VALUES(?1,?2,?3) RETURNING id",
                    params![group.name, parent, group.color],
                    |row| row.get(0),
                )
                .map_err(|_| "无法保存分组。".to_owned())?
            };
            group_ids.insert(group.name.to_lowercase(), id);
        }
        if next.len() == before {
            return Err("分组层级无效。".into());
        }
        remaining = next;
    }

    let wanted_hosts = hosts
        .hosts
        .iter()
        .map(|host| host.id.as_str())
        .collect::<HashSet<_>>();
    let old_hosts = {
        let mut statement = tx
            .prepare(
                "SELECT stable_id,id,address,port,username,auth,key_path,library_credential_id,credential_id,options FROM hosts",
            )
            .map_err(|_| "无法读取主机。".to_owned())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, u16>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    serde_json::from_str::<HostOptions>(&row.get::<_, String>(9)?)
                        .unwrap_or_default(),
                ))
            })
            .map_err(|_| "无法读取主机。".to_owned())?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| "无法读取主机。".to_owned())?
    };
    for (stable_id, id, ..) in &old_hosts {
        if !wanted_hosts.contains(stable_id.as_str()) {
            tx.execute(
                "DELETE FROM host_jumps WHERE host_id=?1 OR jump_id=?1",
                [id],
            )
            .map_err(|_| "无法清理旧主机。".to_owned())?;
            tx.execute("DELETE FROM hosts WHERE id=?1", [id])
                .map_err(|_| "无法清理旧主机。".to_owned())?;
        }
    }

    let mut host_ids = HashMap::<String, i64>::new();
    for host in &hosts.hosts {
        let auth = crate::system::ssh::Auth::from_db(host.auth as i64);
        let (library_id, credential_id, key_path) = match host.credential.as_deref() {
            Some(id) if library.contains_key(id) => {
                let item = &library[id];
                (Some(item.id), item.secret_id.clone(), item.key_path.clone())
            }
            Some(id) => {
                let item = &direct[id];
                (None, item.secret_id.clone(), item.key_path.clone())
            }
            None => (None, None, String::new()),
        };
        let _ = auth;
        let group_id = host
            .group
            .as_ref()
            .and_then(|name| group_ids.get(&name.to_lowercase()).copied());
        let old = old_hosts
            .iter()
            .find(|(stable_id, ..)| stable_id == &host.id);
        let mut restored_options = host.options.portable();
        if let Some((.., options)) = old {
            restored_options.restore_route_credentials(options);
        }
        let options =
            serde_json::to_string(&restored_options).map_err(|_| "无法读取快照的主机选项。")?;
        let (id, same) = if let Some((
            _,
            id,
            address,
            port,
            user,
            auth,
            old_path,
            old_library,
            _,
            old_options,
        )) = old
        {
            let same = address == &host.address
                && *port == host.port
                && user == &host.user
                && *auth == host.auth as i64
                && old_path == &key_path
                && *old_library == library_id
                && old_options.inline_hops == restored_options.inline_hops
                && old_options.proxy == restored_options.proxy;
            tx.execute(
                "UPDATE hosts SET name=?1,address=?2,port=?3,username=?4,group_id=?5,notes=?6,auth=?7,
                    key_path=?8,credential_id=?9,library_credential_id=?10,favorite=?11,options=?14,
                    status=CASE WHEN ?12 THEN status ELSE 0 END,
                    last_used_order=CASE WHEN ?12 THEN last_used_order ELSE NULL END,
                    attempt=CASE WHEN ?12 THEN attempt ELSE attempt+1 END
                 WHERE id=?13",
                params![
                    host.name,
                    host.address,
                    host.port,
                    host.user,
                    group_id,
                    host.notes,
                    host.auth,
                    key_path,
                    credential_id,
                    library_id,
                    host.favorite,
                    same,
                    id,
                    options
                ],
            )
            .map_err(|_| "无法更新主机。".to_owned())?;
            (*id, same)
        } else {
            let id = tx
                .query_row(
                    "INSERT INTO hosts(stable_id,name,address,port,username,group_id,notes,auth,key_path,favorite,library_credential_id,credential_id,options)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13) RETURNING id",
                    params![
                        host.id,
                        host.name,
                        host.address,
                        host.port,
                        host.user,
                        group_id,
                        host.notes,
                        host.auth,
                        key_path,
                        host.favorite,
                        library_id,
                        credential_id,
                        options
                    ],
                    |row| row.get(0),
                )
                .map_err(|_| "无法保存主机。".to_owned())?;
            (id, true)
        };
        let _ = same;
        tx.execute("DELETE FROM host_tags WHERE host_id=?1", [id])
            .map_err(|_| "无法更新主机标签。".to_owned())?;
        for tag in &host.tags {
            attach_host_tag(&tx, id, tag).map_err(|_| "无法更新主机标签。".to_owned())?;
        }
        host_ids.insert(host.id.clone(), id);
    }

    tx.execute("DELETE FROM host_jumps", [])
        .map_err(|_| "无法更新跳板关系。".to_owned())?;
    for host in &hosts.hosts {
        let host_id = host_ids[&host.id];
        for (position, jump) in host.jumps.iter().enumerate() {
            tx.execute(
                "INSERT INTO host_jumps(host_id,position,jump_id) VALUES(?1,?2,?3)",
                params![host_id, position as i64, host_ids[jump]],
            )
            .map_err(|_| "无法更新跳板关系。".to_owned())?;
        }
    }

    let desired_groups = group_ids.values().copied().collect::<HashSet<_>>();
    let all_groups = tx
        .prepare("SELECT id FROM host_groups")
        .map_err(|_| "无法清理分组。".to_owned())?
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(|_| "无法清理分组。".to_owned())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "无法清理分组。".to_owned())?;
    for id in all_groups {
        if !desired_groups.contains(&id) {
            tx.execute(
                "UPDATE host_groups SET parent_id=NULL WHERE parent_id=?1",
                [id],
            )
            .map_err(|_| "无法清理分组。".to_owned())?;
            tx.execute("DELETE FROM host_groups WHERE id=?1", [id])
                .map_err(|_| "无法清理分组。".to_owned())?;
        }
    }
    tx.execute(
        "DELETE FROM tags WHERE id NOT IN (SELECT tag_id FROM host_tags)",
        [],
    )
    .map_err(|_| "无法清理标签。".to_owned())?;

    // Shared credentials that are no longer present in the snapshot must be
    // removed as well; a full replace must propagate credential deletion.
    let desired_credentials = credentials
        .credentials
        .iter()
        .filter(|item| item.library)
        .map(|item| item.id.as_str())
        .collect::<HashSet<_>>();
    let stale_credentials = {
        let mut statement = tx
            .prepare("SELECT id,sync_id,password_id,passphrase_id,key_path FROM credentials")
            .map_err(|_| "无法读取旧凭证。".to_owned())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })
            .map_err(|_| "无法读取旧凭证。".to_owned())?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| "无法读取旧凭证。".to_owned())?
    };
    for (id, sync_id, password_id, passphrase_id, key_path) in stale_credentials {
        if sync_id
            .as_deref()
            .is_some_and(|sync_id| desired_credentials.contains(sync_id))
        {
            continue;
        }
        cleanup_secrets.extend(password_id);
        cleanup_secrets.extend(passphrase_id);
        if let Some(path) = key_path {
            if identity::managed(&path) {
                cleanup_identities.push(path);
            }
        }
        tx.execute("DELETE FROM credentials WHERE id=?1", [id])
            .map_err(|_| "无法清理旧凭证。".to_owned())?;
    }
    // Every applied snapshot credential is written to fresh keyring entries
    // and fresh managed-key files, so all old host/direct secrets are stale.
    for (_, _, _, _, _, _, old_path, _, direct_secret, _) in &old_hosts {
        cleanup_secrets.extend(direct_secret.clone());
        if !old_path.is_empty() && identity::managed(old_path) {
            cleanup_identities.push(old_path.clone());
        }
    }

    tx.commit().map_err(|_| "无法提交主机同步。".to_owned())?;
    staged.commit();
    pending_cleanup.enqueue(
        cleanup_secrets
            .into_iter()
            .filter(|id| !keep_secrets.contains(id))
            .collect(),
        cleanup_identities
            .into_iter()
            .filter(|marker| !keep_identities.contains(marker))
            .collect(),
    );
    pending_cleanup.retry();
    let _ = pending_cleanup.save();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(auth: u8, credential: Option<&str>) -> HostsSection {
        let credential = credential
            .map(|id| format!("\"{id}\""))
            .unwrap_or("null".into());
        serde_json::from_str(&format!(
            r#"{{"groups":[],"hosts":[{{
                "id":"0123456789abcdef0123456789abcdef",
                "name":"example","address":"192.0.2.1","port":22,"user":"root",
                "auth":{auth},"group":null,"tags":[],"jumps":[],
                "notes":"note","favorite":false,"credential":{credential}
            }}]}}"#
        ))
        .unwrap()
    }

    fn credentials(json: &str) -> CredentialsSection {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn host_auth_must_match_credential_type() {
        let password = credentials(
            r#"{"credentials":[{"id":"lib-password","name":"login","username":"root",
                "password":"secret","library":true}]}"#,
        );
        assert!(validate(&hosts(1, Some("lib-password")), &password).is_ok());
        assert!(validate(&hosts(3, Some("lib-password")), &password).is_err());

        let key = credentials(
            r#"{"credentials":[{"id":"lib-key","name":"key","username":"root",
                "external_path":"/home/user/.ssh/id_ed25519","library":true}]}"#,
        );
        assert!(validate(&hosts(3, Some("lib-key")), &key).is_ok());
        assert!(validate(&hosts(1, Some("lib-key")), &key).is_err());
    }

    #[test]
    fn passphrase_without_key_and_invalid_paths_are_rejected() {
        let passphrase = credentials(
            r#"{"credentials":[{"id":"lib-pass","name":"pass","username":"root",
                "passphrase":"secret","library":true}]}"#,
        );
        assert!(validate(&hosts(2, None), &passphrase).is_err());

        let path = credentials(
            r#"{"credentials":[{"id":"lib-path","name":"path","username":"root",
                "external_path":"","library":true}]}"#,
        );
        assert!(validate(&hosts(2, None), &path).is_err());
    }
}
