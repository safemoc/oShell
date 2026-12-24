//! Automatic three-way sync over the encrypted v2 snapshot. The baseline stores
//! only keyed digests, the server instance and the revision; it never stores a
//! plaintext copy of credentials or notes.
use super::protocol::{self, Session};
use super::snapshot::{self, Digests, Snapshot, Summary};
use super::snapshot_crypto;
use crate::{config, system::credentials};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Default)]
struct Enabled {
    #[serde(default)]
    enabled: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct State {
    endpoint: String,
    instance_id: Option<String>,
    revision: u64,
    baseline_salt: Option<String>,
    digests: Option<Digests>,
    paused: bool,
    pause_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Report {
    pub(crate) applied: bool,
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
    snapshot::validate_phrase(&phrase)?;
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

fn save_baseline(
    state: &mut State,
    instance: &str,
    salt: &[u8],
    revision: u64,
    digests: Digests,
) -> Result<(), String> {
    state.instance_id = Some(instance.to_owned());
    state.revision = revision;
    state.baseline_salt = Some(B64.encode(salt));
    state.digests = Some(digests);
    save_state(state)
}

fn still_current(state: &State, phrase: &credentials::Secret) -> bool {
    if !enabled() {
        return false;
    }
    let Ok(Some(current)) = load_state() else {
        return false;
    };
    current.endpoint == state.endpoint
        && current.instance_id == state.instance_id
        && current.revision == state.revision
        && current.baseline_salt == state.baseline_salt
        && current.digests == state.digests
        && !current.paused
        && credentials::cached_sync_phrase()
            .ok()
            .flatten()
            .is_some_and(|current| current.expose() == phrase.expose())
}

fn save_baseline_if_current(
    state: &mut State,
    phrase: &credentials::Secret,
    instance: &str,
    salt: &[u8],
    revision: u64,
    digests: Digests,
) -> Result<(), String> {
    if !still_current(state, phrase) {
        return Err("自动同步设置已变化，未保存过期基线。".into());
    }
    save_baseline(state, instance, salt, revision, digests)
}

fn baseline_salt(state: &State) -> Result<Option<Vec<u8>>, String> {
    state
        .baseline_salt
        .as_ref()
        .map(|value| {
            B64.decode(value)
                .map_err(|_| "自动同步基线盐损坏，请关闭后重新开启自动同步。".to_owned())
        })
        .transpose()
}

fn new_salt() -> Result<Vec<u8>, String> {
    let mut salt = [0u8; 16];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(|_| "无法生成自动同步基线盐。".to_owned())?;
    Ok(salt.to_vec())
}

fn pause(state: &mut State, reason: &str) -> Result<(), String> {
    state.paused = true;
    state.pause_reason = Some(reason.to_owned());
    save_state(state)
}

pub(crate) fn record_manual_sync(
    endpoint: &str,
    instance: &str,
    revision: u64,
    snapshot: &Snapshot,
) -> Result<(), String> {
    if !enabled() {
        return Ok(());
    }
    let mut state = load_state()?.ok_or("自动同步尚未配置，请关闭后重新开启自动同步。")?;
    if state.endpoint != endpoint {
        return Ok(());
    }
    let phrase = credentials::cached_sync_phrase()
        .map_err(|_| "无法读取系统钥匙串中的自动同步短语。".to_owned())?
        .ok_or("自动同步短语不存在，请关闭后重新开启自动同步。")?;
    snapshot::validate_phrase(&phrase)?;
    let salt = match baseline_salt(&state)? {
        Some(salt) => salt,
        None => new_salt()?,
    };
    if salt.len() != 16 {
        return Err("自动同步基线盐无效，请关闭后重新开启自动同步。".into());
    }
    let key = snapshot_crypto::baseline_key(&phrase, &salt)?;
    let digests = Digests::of(snapshot, &key[..])?;
    state.paused = false;
    state.pause_reason = None;
    save_baseline(&mut state, instance, &salt, revision, digests)
}

fn apply_remote(snapshot: Snapshot) -> Result<Summary, String> {
    snapshot
        .apply()
        .map_err(|error| format!("保存自动同步结果失败：{error}"))
}

pub(crate) async fn run() -> Result<Report, String> {
    let result = run_inner().await;
    if let Err(reason) = &result {
        if should_pause(reason) {
            if let Ok(Some(mut state)) = load_state() {
                if !state.paused {
                    let _ = pause(&mut state, reason);
                }
            }
        }
    }
    result
}

fn should_pause(reason: &str) -> bool {
    if reason.contains("自动同步已暂停")
        || reason.contains("已关闭")
        || reason.contains("服务器快照已更新")
    {
        return false;
    }
    // Recoverable network, rate-limit, session-expiry and server errors are retried.
    if [
        "无法连接同步服务",
        "同步请求失败",
        "连接或验证超时",
        "无法读取服务器快照",
        "无法读取验证结果",
        "验证次数过多",
        "同步验证已失效",
        "同步服务器返回 HTTP ",
        "同步服务器无法完成验证（HTTP ",
    ]
    .iter()
    .any(|marker| reason.contains(marker))
    {
        return false;
    }
    true
}

async fn run_inner() -> Result<Report, String> {
    if !enabled() {
        return Ok(Report::default());
    }
    let mut state = load_state()?.ok_or("自动同步尚未配置，请关闭后重新开启自动同步。")?;
    if state.paused {
        return Err(state
            .pause_reason
            .unwrap_or_else(|| "自动同步已暂停，请手动选择数据方向。".into()));
    }
    let endpoint = protocol::endpoint(&state.endpoint)?;
    let phrase = credentials::cached_sync_phrase()
        .map_err(|_| "无法读取系统钥匙串中的自动同步短语。".to_owned())?
        .ok_or("自动同步短语不存在，请关闭后重新开启自动同步。")?;
    snapshot::validate_phrase(&phrase)?;
    let local = tokio::task::spawn_blocking(Snapshot::capture)
        .await
        .map_err(|_| "读取本地同步快照未完成。".to_owned())??;
    let session = Session::connect(endpoint, phrase.clone()).await?;
    let remote = session.download().await?;
    let instance = B64.encode(remote.sync_instance_id);
    if let Some(previous) = &state.instance_id {
        if previous != &instance {
            let reason = "同步服务器的存储实例已经变化。自动同步已暂停，请先在云同步设置中手动确认数据方向。";
            pause(&mut state, reason)?;
            return Err(reason.into());
        }
    }
    if remote.revision < state.revision {
        let reason = "服务器快照版本回退，自动同步已暂停。请检查服务器或手动确认。";
        pause(&mut state, reason)?;
        return Err(reason.into());
    }
    if remote.ciphertext.is_none() && state.revision > 0 {
        let reason = "服务器快照不存在，自动同步已暂停。请先在云同步设置中手动确认。";
        pause(&mut state, reason)?;
        return Err(reason.into());
    }

    let remote_snapshot = match remote.ciphertext {
        Some(bytes) => {
            let phrase = phrase.clone();
            let instance = instance.clone();
            let revision = remote.revision;
            Some(
                tokio::task::spawn_blocking(move || {
                    let plain = snapshot_crypto::decrypt(&phrase, &bytes, &instance, revision)?;
                    Snapshot::parse(&plain)
                })
                .await
                .map_err(|_| "解密远端同步快照未完成。".to_owned())??,
            )
        }
        None => None,
    };

    let salt = match baseline_salt(&state)? {
        Some(salt) => salt,
        None => new_salt()?,
    };
    if salt.len() != 16 {
        return Err("自动同步基线盐无效，请关闭后重新开启自动同步。".into());
    }
    let key = snapshot_crypto::baseline_key(&phrase, &salt)?;
    let local_digest = Digests::of(&local, &key[..])?;
    let remote_digest = remote_snapshot
        .as_ref()
        .map(|snapshot| Digests::of(snapshot, &key[..]))
        .transpose()?;
    let baseline = state.digests.clone();
    let mut report = Report {
        applied: false,
        uploaded: false,
        revision: state.revision,
    };

    if let Some(base) = baseline.as_ref() {
        let remote_changed = remote_digest.as_ref().is_some_and(|digest| digest != base);
        let local_changed = &local_digest != base;
        if remote_digest.is_some() && remote.revision == state.revision && remote_changed {
            let reason = "服务器在同一版本返回了不同内容，自动同步已暂停。";
            pause(&mut state, reason)?;
            return Err(reason.into());
        }
        if !local_changed && !remote_changed {
            if remote_digest.is_some() {
                if remote.revision != state.revision {
                    save_baseline_if_current(
                        &mut state,
                        &phrase,
                        &instance,
                        &salt,
                        remote.revision,
                        remote_digest.clone().unwrap(),
                    )?;
                }
                report.revision = remote.revision;
            }
            return Ok(report);
        }
        if !local_changed && remote_changed {
            let snapshot = remote_snapshot
                .as_ref()
                .ok_or("服务器快照不存在，自动同步已暂停。")?;
            if !still_current(&state, &phrase) {
                return Err("自动同步设置已变化，未应用结果。".into());
            }
            let snapshot = snapshot.clone();
            tokio::task::spawn_blocking(move || apply_remote(snapshot))
                .await
                .map_err(|_| "应用自动同步快照未完成。".to_owned())??;
            save_baseline_if_current(
                &mut state,
                &phrase,
                &instance,
                &salt,
                remote.revision,
                remote_digest.clone().unwrap(),
            )?;
            report.applied = true;
            report.revision = remote.revision;
            return Ok(report);
        }
        if local_changed && !remote_changed {
            if !still_current(&state, &phrase) {
                return Err("自动同步设置已变化，未上传结果。".into());
            }
            let ciphertext = encrypt_snapshot(
                phrase.clone(),
                instance.clone(),
                remote.revision,
                local.clone(),
            )
            .await?;
            let revision = session.upload(remote.revision, ciphertext).await?;
            save_baseline_if_current(
                &mut state,
                &phrase,
                &instance,
                &salt,
                revision,
                local_digest,
            )?;
            report.uploaded = true;
            report.revision = revision;
            return Ok(report);
        }
        if local_digest
            == remote_digest
                .clone()
                .ok_or("服务器快照不存在，自动同步已暂停。")?
        {
            save_baseline_if_current(
                &mut state,
                &phrase,
                &instance,
                &salt,
                remote.revision,
                remote_digest.unwrap(),
            )?;
            report.revision = remote.revision;
            return Ok(report);
        }
        let reason = "本机和服务器都有变化，且内容不同。自动同步已暂停，请手动选择备份或恢复。";
        pause(&mut state, reason)?;
        return Err(reason.into());
    }

    let reason = if remote_snapshot.is_some() {
        "首次自动同步需要先手动确认数据方向，请先在云同步设置中上传本机或恢复服务器快照。"
    } else {
        "服务器还没有同步快照；首次自动同步需要先手动确认上传本机数据。"
    };
    pause(&mut state, reason)?;
    Err(reason.into())
}

async fn encrypt_snapshot(
    phrase: crate::system::credentials::Secret,
    instance: String,
    base_revision: u64,
    snapshot: Snapshot,
) -> Result<Vec<u8>, String> {
    tokio::task::spawn_blocking(move || {
        let plain = snapshot.to_json()?;
        snapshot_crypto::encrypt(&phrase, &instance, base_revision, plain)
    })
    .await
    .map_err(|_| "加密同步快照未完成。".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrip_keeps_only_digests() {
        let state = State {
            endpoint: "https://sync.example.com/".into(),
            instance_id: Some("instance".into()),
            revision: 4,
            baseline_salt: Some("c2FsdA".into()),
            digests: Some(Digests {
                hosts: "a".into(),
                credentials: "b".into(),
                system: "c".into(),
                commands: "d".into(),
                notes: "e".into(),
                sql: "f".into(),
            }),
            paused: false,
            pause_reason: None,
        };
        let text = serde_json::to_string(&state).unwrap();
        let decoded: State = serde_json::from_str(&text).unwrap();
        assert_eq!(decoded.endpoint, state.endpoint);
        assert_eq!(decoded.revision, 4);
        assert!(decoded.digests.is_some());
        assert!(!text.contains("identity"));
        assert!(!text.contains("password"));
    }

    #[test]
    fn enabled_file_defaults_to_false() {
        assert!(!toml::from_str::<Enabled>("").unwrap().enabled);
        assert!(toml::from_str::<Enabled>("enabled = true").unwrap().enabled);
    }

    #[test]
    fn only_configuration_errors_pause_automatic_sync() {
        assert!(!should_pause("无法连接同步服务，请检查地址、端口和网络。"));
        assert!(!should_pause("验证次数过多，请等待服务器限流解除。"));
        assert!(!should_pause("同步验证已失效，请重新输入短语。"));
        assert!(!should_pause("同步服务器返回 HTTP 503。"));
        assert!(should_pause("同步口令不正确或已过期，请重新输入。"));
        assert!(should_pause(
            "同步服务器协议版本不匹配，请同时更新客户端和服务器。"
        ));
        assert!(should_pause(
            "自动同步状态文件损坏，请关闭后重新开启自动同步。"
        ));
    }
}
