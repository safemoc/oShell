//! The single portable sync snapshot. The server stores this as an opaque,
//! encrypted value; every data change crosses one validated, transactional
//! local apply boundary.
use crate::{
    business::{command_templates, notes},
    config::{self, SystemSection},
    system::{
        credentials::{self, Secret},
        storage::{
            hosts::sync::{self as host_sync, CredentialsSection, HostsSection},
            sql_workspace::{self, Profile},
        },
    },
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce, UnboundKey},
    digest, hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub(crate) const VERSION: u8 = 2;
const MAX_PLAINTEXT: usize = 64 * 1024 * 1024;
const RECOVERY_KEY_ID: &str = "oshell-sync-recovery-key";
const RECOVERY_MAGIC: &[u8] = b"oShellR1";
const RECOVERY_DONE: &[u8] = b"oShellD1";
const RECOVERY_AAD: &[u8] = b"oshell-sync-recovery-v1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) hosts: usize,
    pub(crate) groups: usize,
    pub(crate) credentials: usize,
    pub(crate) notes: usize,
    pub(crate) commands: usize,
    pub(crate) sql: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) added: usize,
    pub(crate) updated: usize,
    pub(crate) removed: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub(crate) hosts: Change,
    pub(crate) credentials: Change,
    pub(crate) system: Change,
    pub(crate) commands: Change,
    pub(crate) notes: Change,
    pub(crate) sql: Change,
}

impl Change {
    fn between(old: &[(String, String)], new: &[(String, String)]) -> Self {
        let old: std::collections::HashMap<&str, &str> = old
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let new: std::collections::HashMap<&str, &str> = new
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let mut change = Self::default();
        for (key, value) in &new {
            match old.get(key) {
                Some(previous) if previous == value => {}
                Some(_) => change.updated += 1,
                None => change.added += 1,
            }
        }
        change.removed = old.keys().filter(|key| !new.contains_key(*key)).count();
        change
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Digests {
    pub(crate) hosts: String,
    pub(crate) credentials: String,
    pub(crate) system: String,
    pub(crate) commands: String,
    pub(crate) notes: String,
    pub(crate) sql: String,
}

impl Digests {
    pub(crate) fn of(snapshot: &Snapshot, key: &[u8]) -> Result<Self, String> {
        Ok(Self {
            hosts: section_digest(key, b"hosts", &snapshot.hosts)?,
            credentials: section_digest(key, b"credentials", &snapshot.credentials)?,
            system: section_digest(key, b"system", &snapshot.system)?,
            commands: section_digest(key, b"commands", &snapshot.commands)?,
            notes: section_digest(key, b"notes", &snapshot.notes)?,
            sql: section_digest(key, b"sql", &snapshot.sql)?,
        })
    }
}

fn section_digest<T: Serialize>(key: &[u8], label: &[u8], value: &T) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|_| "无法编码同步基线。".to_owned())?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    let mut context = hmac::Context::with_key(&key);
    context.update(b"oshell-sync-v2 section");
    context.update(&[0]);
    context.update(label);
    context.update(&[0]);
    context.update(&bytes);
    Ok(B64.encode(context.sign().as_ref()))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    schema_version: u8,
    hosts: HostsSection,
    credentials: CredentialsSection,
    system: SystemSection,
    commands: command_templates::Saved,
    notes: notes::Saved,
    sql: Vec<Profile>,
}

pub(crate) fn validate_phrase(phrase: &Secret) -> Result<(), String> {
    let value = phrase.expose();
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err("同步口令短语不能为空，不能包含控制字符，且不能超过 512 字节。".into());
    }
    Ok(())
}

impl Snapshot {
    pub(crate) fn capture() -> Result<Self, String> {
        let (hosts, credentials) = host_sync::capture()?;
        let snapshot = Self {
            schema_version: VERSION,
            hosts,
            credentials,
            system: config::sync_export()?,
            commands: command_templates::Commands::sync_export()?,
            notes: notes::Notes::sync_export()?,
            sql: sql_workspace::sync_profiles()?,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_PLAINTEXT {
            return Err("快照内容大小不合法。".into());
        }
        let snapshot: Self =
            serde_json::from_slice(bytes).map_err(|_| "快照内容格式无效。".to_owned())?;
        snapshot.validate()?;
        Ok(snapshot)
    }

    pub(crate) fn to_json(&self) -> Result<Zeroizing<Vec<u8>>, String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| "无法编码同步快照。".to_owned())?;
        if bytes.len() > MAX_PLAINTEXT {
            return Err("同步快照超过大小限制。".into());
        }
        Ok(Zeroizing::new(bytes))
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.schema_version != VERSION {
            return Err("不支持的快照版本。".into());
        }
        host_sync::validate(&self.hosts, &self.credentials)?;
        self.system.validate()?;
        self.commands.validate()?;
        self.notes.validate()?;
        sql_workspace::validate_profiles(&self.sql)?;
        Ok(())
    }

    pub(crate) fn content_digest(&self) -> Result<[u8; 32], String> {
        let bytes = self.to_json()?;
        let digest = digest::digest(&digest::SHA256, &bytes);
        let mut value = [0u8; 32];
        value.copy_from_slice(digest.as_ref());
        Ok(value)
    }

    pub(crate) fn summary(&self) -> Summary {
        Summary {
            hosts: self.hosts.host_count(),
            groups: self.hosts.group_count(),
            credentials: self.credentials.count(),
            notes: self.notes.count(),
            commands: self.commands.count(),
            sql: self.sql.len(),
        }
    }

    pub(crate) fn changes(&self, previous: Option<&Self>) -> Result<Changes, String> {
        let Some(previous) = previous else {
            return Ok(Changes {
                hosts: Change {
                    added: self.hosts.host_count() + self.hosts.group_count(),
                    ..Change::default()
                },
                credentials: Change {
                    added: self.credentials.count(),
                    ..Change::default()
                },
                system: Change {
                    added: 1,
                    ..Change::default()
                },
                commands: Change {
                    added: self.commands.change_records()?.len(),
                    ..Change::default()
                },
                notes: Change {
                    added: self.notes.change_records()?.len(),
                    ..Change::default()
                },
                sql: Change {
                    added: self.sql.len(),
                    ..Change::default()
                },
            });
        };
        let system = if serde_json::to_string(&previous.system)
            .map_err(|_| "无法生成同步预览。".to_owned())?
            == serde_json::to_string(&self.system).map_err(|_| "无法生成同步预览。".to_owned())?
        {
            Change::default()
        } else {
            Change {
                updated: 1,
                ..Change::default()
            }
        };
        let sql_records = |profiles: &[Profile]| -> Result<Vec<(String, String)>, String> {
            profiles
                .iter()
                .map(|profile| {
                    Ok((
                        format!("sql:{}", profile.id),
                        serde_json::to_string(profile)
                            .map_err(|_| "无法生成同步预览。".to_owned())?,
                    ))
                })
                .collect()
        };
        Ok(Changes {
            hosts: Change::between(
                &previous.hosts.change_records()?,
                &self.hosts.change_records()?,
            ),
            credentials: Change::between(
                &previous.credentials.change_records()?,
                &self.credentials.change_records()?,
            ),
            system,
            commands: Change::between(
                &previous.commands.change_records()?,
                &self.commands.change_records()?,
            ),
            notes: Change::between(
                &previous.notes.change_records()?,
                &self.notes.change_records()?,
            ),
            sql: Change::between(&sql_records(&previous.sql)?, &sql_records(&self.sql)?),
        })
    }

    pub(crate) fn is_empty_data(&self) -> bool {
        let summary = self.summary();
        summary.hosts == 0
            && summary.groups == 0
            && summary.credentials == 0
            && summary.notes == 0
            && summary.commands == 0
            && summary.sql == 0
    }

    pub(crate) fn apply(&self) -> Result<Summary, String> {
        self.validate()?;
        let local = Self::capture()?;
        write_recovery(&local)?;
        match self.apply_inner() {
            Ok(summary) => {
                let _ = clear_recovery();
                Ok(summary)
            }
            Err(error) => match local.apply_inner() {
                Ok(_) => {
                    let _ = clear_recovery();
                    Err(format!("应用快照失败，已恢复本机原数据：{error}"))
                }
                Err(rollback) => Err(format!(
                    "应用快照失败：{error}；恢复本机原数据也失败：{rollback}。下次启动时会重试恢复。"
                )),
            },
        }
    }

    fn apply_inner(&self) -> Result<Summary, String> {
        host_sync::apply(&self.hosts, &self.credentials)?;
        notes::Notes::sync_import(self.notes.clone())?;
        command_templates::Commands::sync_import(self.commands.clone())?;
        sql_workspace::replace_profiles(&self.sql)?;
        config::sync_import(self.system.clone())?;
        Ok(self.summary())
    }
}

fn recovery_file() -> Result<PathBuf, String> {
    config::config_path()
        .and_then(|path| path.parent().map(|dir| dir.join("sync-recovery.bin")))
        .ok_or_else(|| "找不到 oShell 配置目录。".into())
}

fn recovery_key() -> Result<Zeroizing<[u8; 32]>, String> {
    let stored =
        credentials::saved(RECOVERY_KEY_ID).map_err(|_| "无法读取同步恢复密钥。".to_owned())?;
    if let Some(secret) = stored {
        let bytes = B64
            .decode(secret.expose())
            .map_err(|_| "同步恢复密钥格式无效。".to_owned())?;
        if bytes.len() != 32 {
            return Err("同步恢复密钥长度无效。".into());
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&bytes);
        return Ok(Zeroizing::new(key));
    }
    let mut key = [0u8; 32];
    SystemRandom::new()
        .fill(&mut key)
        .map_err(|_| "无法生成同步恢复密钥。".to_owned())?;
    credentials::save(RECOVERY_KEY_ID, &Secret::new(B64.encode(key)))
        .map_err(|_| "无法保存同步恢复密钥。".to_owned())?;
    Ok(Zeroizing::new(key))
}

fn write_recovery(snapshot: &Snapshot) -> Result<(), String> {
    let plain = snapshot.to_json()?;
    let key = recovery_key()?;
    let mut nonce = [0u8; 12];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| "无法生成同步恢复 nonce。".to_owned())?;
    let nonce_bytes = nonce;
    let key = LessSafeKey::new(
        UnboundKey::new(&aead::CHACHA20_POLY1305, key.as_ref())
            .map_err(|_| "无法初始化同步恢复密钥。".to_owned())?,
    );
    let nonce = Nonce::try_assume_unique_for_key(&nonce_bytes)
        .map_err(|_| "无法初始化同步恢复 nonce。".to_owned())?;
    let mut ciphertext = plain;
    key.seal_in_place_append_tag(nonce, Aad::from(RECOVERY_AAD), &mut *ciphertext)
        .map_err(|_| "无法写入同步恢复数据。".to_owned())?;
    let mut file = Vec::with_capacity(RECOVERY_MAGIC.len() + 12 + ciphertext.len());
    file.extend_from_slice(RECOVERY_MAGIC);
    file.extend_from_slice(&nonce_bytes);
    file.extend_from_slice(&ciphertext);
    write_atomic(&recovery_file()?, &file)
}

fn read_recovery() -> Result<Option<Snapshot>, String> {
    let path = recovery_file()?;
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法读取同步恢复数据。".to_owned()),
    };
    if bytes.starts_with(RECOVERY_DONE) {
        let _ = fs::remove_file(&path);
        return Ok(None);
    }
    if !bytes.starts_with(RECOVERY_MAGIC) || bytes.len() <= RECOVERY_MAGIC.len() + 12 + 16 {
        return Err("同步恢复数据已损坏，未修改本机数据。".into());
    }
    let key = recovery_key()?;
    let body = &bytes[RECOVERY_MAGIC.len()..];
    let (nonce, encrypted) = body.split_at(12);
    let key = LessSafeKey::new(
        UnboundKey::new(&aead::CHACHA20_POLY1305, key.as_ref())
            .map_err(|_| "无法初始化同步恢复密钥。".to_owned())?,
    );
    let nonce =
        Nonce::try_assume_unique_for_key(nonce).map_err(|_| "同步恢复 nonce 无效。".to_owned())?;
    let mut plain = Zeroizing::new(encrypted.to_vec());
    let len = key
        .open_in_place(nonce, Aad::from(RECOVERY_AAD), plain.as_mut())
        .map_err(|_| "同步恢复数据无法解密。".to_owned())?
        .len();
    plain.truncate(len);
    Snapshot::parse(&plain).map(Some)
}

fn mark_recovery_done() -> Result<(), String> {
    write_atomic(&recovery_file()?, RECOVERY_DONE)
}

fn clear_recovery() -> Result<(), String> {
    mark_recovery_done()?;
    let path = recovery_file()?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("无法清理同步恢复数据。".into()),
    }
}

pub(crate) fn recover_if_needed() -> Result<(), String> {
    let Some(recovery) = read_recovery()? else {
        return Ok(());
    };
    recovery.apply_inner()?;
    let _ = clear_recovery();
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let directory = path
        .parent()
        .ok_or_else(|| "找不到 oShell 配置目录。".to_owned())?;
    fs::create_dir_all(directory).map_err(|_| "无法创建 oShell 配置目录。".to_owned())?;
    let mut file = tempfile::NamedTempFile::new_in(directory)
        .map_err(|_| "无法写入同步恢复数据。".to_owned())?;
    file.write_all(bytes)
        .map_err(|_| "无法写入同步恢复数据。".to_owned())?;
    file.as_file()
        .sync_all()
        .map_err(|_| "无法写入同步恢复数据。".to_owned())?;
    file.persist(path)
        .map(|_| ())
        .map_err(|_| "无法写入同步恢复数据。".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrase_has_no_minimum_or_trimming() {
        assert!(validate_phrase(&Secret::new("a".into())).is_ok());
        assert!(validate_phrase(&Secret::new(" a ".into())).is_ok());
        assert!(validate_phrase(&Secret::new(String::new())).is_err());
        assert!(validate_phrase(&Secret::new("a\n".into())).is_err());
        assert!(validate_phrase(&Secret::new("a".repeat(512))).is_ok());
        assert!(validate_phrase(&Secret::new("a".repeat(513))).is_err());
    }

    fn snapshot_with_notes(notes: &str, next_id: usize) -> Snapshot {
        let body = format!(
            r#"{{"schema_version":2,"hosts":{{"groups":[],"hosts":[]}},"credentials":{{"credentials":[]}},"system":{{}},"commands":{{"groups":["General"],"snippets":[],"builtin_favorites":[]}},"notes":{{"notes":{notes},"next_id":{next_id}}},"sql":[]}}"#
        );
        Snapshot::parse(body.as_bytes()).unwrap()
    }

    #[test]
    fn empty_snapshot_is_valid_but_malformed_or_future_versions_are_rejected() {
        let empty = snapshot_with_notes("[]", 0);
        assert!(empty.is_empty_data());
        let future = String::from_utf8(empty.to_json().unwrap().to_vec())
            .unwrap()
            .replace("\"schema_version\":2", "\"schema_version\":3");
        assert!(Snapshot::parse(future.as_bytes()).is_err());
        let missing = String::from_utf8(empty.to_json().unwrap().to_vec())
            .unwrap()
            .replace(",\"sql\":[]", "");
        assert!(Snapshot::parse(missing.as_bytes()).is_err());
        assert!(Snapshot::parse(b"").is_err());
    }

    #[test]
    fn preview_reports_added_updated_and_removed_records() {
        let base = snapshot_with_notes("[]", 0);
        let added = snapshot_with_notes(
            r#"[{"id":0,"title":"note","host":"","host_id":null,"tags":"","body":"one","pinned":false}]"#,
            1,
        );
        let updated = snapshot_with_notes(
            r#"[{"id":0,"title":"note","host":"","host_id":null,"tags":"","body":"two","pinned":false}]"#,
            1,
        );
        assert_eq!(base.changes(Some(&base)).unwrap(), Changes::default());
        assert_eq!(base.changes(None).unwrap().notes.added, 0);
        assert_eq!(base.changes(None).unwrap().system.added, 1);
        let change = added.changes(Some(&base)).unwrap();
        assert_eq!(
            (
                change.notes.added,
                change.notes.updated,
                change.notes.removed
            ),
            (1, 0, 0)
        );
        assert_eq!((change.hosts.added, change.hosts.updated), (0, 0));
        let change = updated.changes(Some(&added)).unwrap();
        assert_eq!(
            (
                change.notes.added,
                change.notes.updated,
                change.notes.removed
            ),
            (0, 1, 0)
        );
        let change = base.changes(Some(&added)).unwrap();
        assert_eq!(
            (
                change.notes.added,
                change.notes.updated,
                change.notes.removed
            ),
            (0, 0, 1)
        );
    }
}
