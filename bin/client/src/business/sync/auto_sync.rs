//! Automatic metadata-only sync. Deletions, edits, and credentials never leave
//! the device through this path; conflicts stop the round for manual review.
use super::protocol::{self, Session};
use super::snapshot_crypto;
use crate::{
    config,
    system::{credentials, storage::hosts::snapshot::Backup},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, Default)]
struct Enabled {
    #[serde(default)]
    enabled: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    endpoint: String,
    revision: u64,
    snapshot: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Report {
    pub(crate) restored: usize,
    pub(crate) uploaded: bool,
    pub(crate) revision: u64,
}

fn config_file() -> Result<PathBuf, String> {
    config::config_path()
        .and_then(|path| path.parent().map(|dir| dir.join("sync-auto.toml")))
        .ok_or("找不到 oShell 配置目录。".into())
}

fn state_file() -> Result<PathBuf, String> {
    config::config_path()
        .and_then(|path| path.parent().map(|dir| dir.join("sync-auto-state.json")))
        .ok_or("找不到 oShell 配置目录。".into())
}

pub(crate) fn enabled() -> bool {
    config_file()
        .ok()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| toml::from_str::<Enabled>(&text).ok())
        .is_some_and(|config| config.enabled)
}

pub(crate) fn enable(
    endpoint: &str,
    phrase: crate::system::credentials::Secret,
) -> Result<(), String> {
    let endpoint = protocol::endpoint(endpoint)?.to_string();
    if phrase.expose().chars().count() < 6 {
        return Err("口令短语至少需要 6 个字符。建议使用 16 个以上。".into());
    }
    if !phrase.valid() {
        return Err("口令短语格式无效。".into());
    }
    let mut state = load_state().ok().flatten().unwrap_or_default();
    if state.endpoint != endpoint {
        state = State {
            endpoint: endpoint.clone(),
            ..State::default()
        };
    }
    credentials::save_sync_phrase(&phrase)
        .map_err(|_| "无法将自动同步短语保存到系统钥匙串。".to_owned())?;
    if let Err(error) = save_state(&state).and_then(|_| {
        write_atomic(
            &config_file()?,
            toml::to_string(&Enabled { enabled: true })
                .map_err(|_| "无法保存自动同步设置。".to_owned())?
                .as_bytes(),
        )
    }) {
        let _ = credentials::remove_sync_phrase();
        return Err(error);
    }
    Ok(())
}

pub(crate) fn disable() -> Result<(), String> {
    write_atomic(
        &config_file()?,
        toml::to_string(&Enabled { enabled: false })
            .map_err(|_| "无法保存自动同步设置。".to_owned())?
            .as_bytes(),
    )?;
    let _ = credentials::remove_sync_phrase();
    if let Ok(path) = state_file() {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

fn load_state() -> Result<Option<State>, String> {
    let path = state_file()?;
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| "自动同步状态文件损坏，请关闭后重新开启自动同步。".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("无法读取自动同步状态。".into()),
    }
}

fn save_state(state: &State) -> Result<(), String> {
    let text = serde_json::to_vec(state).map_err(|_| "无法编码自动同步状态。".to_owned())?;
    write_atomic(&state_file()?, &text)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let directory = path
        .parent()
        .ok_or_else(|| "找不到 oShell 配置目录。".to_owned())?;
    fs::create_dir_all(directory).map_err(|_| "无法创建 oShell 配置目录。".to_owned())?;
    let mut file = tempfile::NamedTempFile::new_in(directory)
        .map_err(|_| "无法写入自动同步配置。".to_owned())?;
    file.write_all(bytes)
        .map_err(|_| "无法写入自动同步配置。".to_owned())?;
    file.as_file()
        .sync_all()
        .map_err(|_| "无法写入自动同步配置。".to_owned())?;
    file.persist(path)
        .map(|_| ())
        .map_err(|_| "无法写入自动同步配置。".to_owned())
}

pub(crate) async fn run() -> Result<Report, String> {
    if !enabled() {
        return Ok(Report::default());
    }
    let mut state = load_state()?.ok_or("自动同步尚未配置，请关闭后重新开启自动同步。")?;
    let endpoint = protocol::endpoint(&state.endpoint)?;
    let phrase = credentials::sync_phrase()
        .map_err(|_| "无法读取系统钥匙串中的自动同步短语。".to_owned())?
        .ok_or("自动同步短语不存在，请关闭后重新开启自动同步。")?;
    if phrase.expose().chars().count() < 6 || !phrase.valid() {
        return Err("自动同步短语格式无效，请关闭后重新开启自动同步。".into());
    }
    let local =
        Backup::capture_metadata().map_err(|error| format!("无法读取本地主机配置：{error}"))?;
    let session = Session::connect_auto(endpoint, phrase.clone()).await?;
    let (revision, remote_bytes) = session.download().await?;
    let remote = match remote_bytes {
        Some(bytes) => {
            let plain = snapshot_crypto::decrypt(&phrase, &bytes)
                .map_err(|_| "无法解密远端自动同步快照，请确认同步短语与服务器一致。".to_owned())?;
            let backup =
                Backup::parse(&plain).map_err(|_| "远端自动同步快照格式无效。".to_owned())?;
            if backup.credential_count() != 0 {
                return Err("远端自动同步快照包含凭证，已停止同步。".into());
            }
            backup
        }
        None => Backup::empty_metadata(),
    };
    let base = match state.snapshot.take() {
        Some(value) => Some(
            serde_json::to_vec(&value)
                .ok()
                .and_then(|bytes| Backup::parse(&bytes).ok())
                .ok_or("本地自动同步基线损坏，请关闭后重新开启自动同步。")?,
        ),
        None => None,
    };
    let merged = Backup::merge_metadata(base.as_ref(), &local, &remote)?;
    if !enabled() {
        return Err("自动同步已关闭，未应用结果。".into());
    }
    let merged_bytes = Zeroizing::new(
        merged
            .metadata_json()
            .map_err(|_| "无法编码自动同步快照。".to_owned())?,
    );
    let local_bytes = Zeroizing::new(
        local
            .metadata_json()
            .map_err(|_| "无法编码本地主机配置。".to_owned())?,
    );
    let remote_bytes = Zeroizing::new(
        remote
            .metadata_json()
            .map_err(|_| "无法编码远端主机配置。".to_owned())?,
    );
    let restore = *merged_bytes != *local_bytes;
    let upload = *merged_bytes != *remote_bytes;
    let restored = if restore {
        merged
            .restore_metadata()
            .map_err(|error| format!("保存自动同步结果失败：{error}"))?
            .0
    } else {
        0
    };
    if !enabled() {
        return Err("自动同步已关闭，未上传结果。".into());
    }
    let (revision, uploaded) = if upload {
        let ciphertext = snapshot_crypto::encrypt(&phrase, merged_bytes.clone())?;
        (session.upload(revision, ciphertext).await?, true)
    } else {
        (revision, false)
    };
    let snapshot: serde_json::Value =
        serde_json::from_slice(&merged_bytes).map_err(|_| "无法编码自动同步基线。".to_owned())?;
    state.revision = revision;
    state.snapshot = Some(snapshot);
    save_state(&state)?;
    Ok(Report {
        restored,
        uploaded,
        revision,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrip_keeps_baseline_but_not_credentials() {
        let state = State {
            endpoint: "https://sync.example.com/".into(),
            revision: 4,
            snapshot: Some(serde_json::json!({"version": 1, "groups": [], "hosts": []})),
        };
        let text = serde_json::to_string(&state).unwrap();
        let decoded: State = serde_json::from_str(&text).unwrap();
        assert_eq!(decoded.endpoint, state.endpoint);
        assert_eq!(decoded.revision, 4);
        assert_eq!(decoded.snapshot, state.snapshot);
        assert!(!text.contains("identity"));
    }

    #[test]
    fn enabled_file_defaults_to_false() {
        assert!(!toml::from_str::<Enabled>("").unwrap().enabled);
        assert!(toml::from_str::<Enabled>("enabled = true").unwrap().enabled);
    }
}
