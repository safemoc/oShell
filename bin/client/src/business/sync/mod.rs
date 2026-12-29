//! Desktop-side setup and encrypted snapshot transfer for the personal sync service.
use crate::style::control::button;
mod auto_sync;
mod protocol;
mod snapshot;
pub(crate) use snapshot::recover_if_needed;
mod snapshot_crypto;
use crate::{
    config,
    style::{
        self, ACCENT, FIELD, Icon, RED, SUCCESS, caption, heading, icon, primary, secondary,
        ui_input, ui_text,
    },
    system::credentials::Secret,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iced::{
    Center, Element, Fill, Task,
    widget::{column, container, row},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone)]
pub(crate) enum Message {
    EditEndpoint(String),
    EditPhrase(Secret),
    SaveAddress,
    Verify,
    Verified(u64, Result<(), String>),
    Prepare(bool),
    Prepared(u64, Result<Arc<Pending>, String>),
    ConfirmTransfer,
    CancelTransfer,
    Transferred(u64, Result<Transfer, String>),
    ToggleAuto(bool),
    AutoTick,
    AutoSynced(u64, Result<auto_sync::Report, String>),
}

pub(crate) enum Pending {
    Upload {
        session: protocol::Session,
        endpoint: String,
        instance_id: String,
        snapshot: snapshot::Snapshot,
        base_revision: u64,
        summary: snapshot::Summary,
        changes: snapshot::Changes,
        replacing: bool,
        ciphertext: Vec<u8>,
    },
    Restore {
        session: protocol::Session,
        snapshot: snapshot::Snapshot,
        ciphertext: Vec<u8>,
        revision: u64,
        endpoint: String,
        instance_id: String,
        summary: snapshot::Summary,
        local: snapshot::Summary,
        local_digest: [u8; 32],
        changes: snapshot::Changes,
    },
}
impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncPending(..)")
    }
}
#[derive(Debug, Clone)]
pub(crate) enum Transfer {
    Uploaded {
        revision: u64,
        warning: Option<String>,
    },
    Restored {
        summary: snapshot::Summary,
        warning: Option<String>,
    },
}

#[derive(Serialize, Deserialize)]
struct Stored {
    endpoint: String,
}

pub(crate) struct Settings {
    endpoint: String,
    phrase: Secret,
    busy: bool,
    info: Option<(bool, String)>,
    generation: u64,
    pending: Option<Arc<Pending>>,
    auto_enabled: bool,
    auto_busy: bool,
    auto_info: Option<(bool, String)>,
    auto_generation: u64,
}

impl Default for Settings {
    fn default() -> Self {
        let endpoint = load_address().unwrap_or_default();
        Self {
            endpoint,
            phrase: Secret::default(),
            busy: false,
            info: None,
            generation: 0,
            pending: None,
            auto_enabled: auto_sync::enabled(),
            auto_busy: false,
            auto_info: None,
            auto_generation: 0,
        }
    }
}

impl Settings {
    pub(crate) fn discard_input(&mut self) {
        self.phrase = Secret::default();
        self.pending = None;
        self.busy = false;
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn auto_sync_enabled(&self) -> bool {
        self.auto_enabled
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Prepare(upload) if !self.busy && !self.auto_busy && self.pending.is_none() => {
                let endpoint = match protocol::endpoint(&self.endpoint) {
                    Ok(endpoint) => endpoint,
                    Err(reason) => {
                        self.info = Some((false, reason));
                        return Task::none();
                    }
                };
                if let Err(reason) = snapshot::validate_phrase(&self.phrase) {
                    self.info = Some((false, reason));
                    return Task::none();
                }
                let phrase = self.phrase.clone();
                self.busy = true;
                self.info = None;
                let id = self.generation;
                return Task::perform(prepare(endpoint, phrase, upload), move |result| {
                    Message::Prepared(id, result)
                });
            }
            Message::Prepared(id, result) if self.generation == id => {
                self.busy = false;
                match result {
                    Ok(pending) => {
                        self.pending = Some(pending);
                        self.phrase = Secret::default();
                    }
                    Err(reason) => self.info = Some((false, reason)),
                }
            }
            Message::CancelTransfer => self.pending = None,
            Message::ConfirmTransfer if !self.busy => {
                let Some(pending) = self.pending.take() else {
                    return Task::none();
                };
                let id = self.generation;
                self.busy = true;
                self.info = None;
                return Task::perform(transfer(pending), move |result| {
                    Message::Transferred(id, result)
                });
            }
            Message::Transferred(id, result) if self.generation == id => {
                self.busy = false;
                self.info = Some(match result {
                    Ok(Transfer::Uploaded { revision, warning }) => (
                        true,
                        format!(
                            "已上传全部六类可移植数据（版本 {revision}）。{}",
                            sync_warning(warning)
                        ),
                    ),
                    Ok(Transfer::Restored { summary, warning }) => (
                        true,
                        format!(
                            "已从服务器完整应用并替换本机六类数据：{}。{}",
                            summary_text(&summary),
                            sync_warning(warning)
                        ),
                    ),
                    Err(reason) => (false, reason),
                });
            }
            Message::ToggleAuto(on) if !on || !self.auto_busy => {
                if on {
                    if self.busy || self.pending.is_some() || !self.auto_busy {
                        if self.busy || self.pending.is_some() {
                            self.auto_info =
                                Some((false, "请先完成或取消当前手动同步操作。".into()));
                            return Task::none();
                        }
                    }
                    let phrase = self.phrase.clone();
                    match auto_sync::enable(&self.endpoint, phrase) {
                        Ok(()) => {
                            self.phrase = Secret::default();
                            self.auto_enabled = true;
                            self.auto_busy = true;
                            self.auto_info = None;
                            self.auto_generation = self.auto_generation.wrapping_add(1);
                            let id = self.auto_generation;
                            return Task::perform(auto_sync::run(), move |result| {
                                Message::AutoSynced(id, result)
                            });
                        }
                        Err(reason) => {
                            self.auto_info = Some((false, reason));
                        }
                    }
                } else {
                    match auto_sync::disable() {
                        Ok(()) => {
                            self.auto_enabled = false;
                            self.auto_busy = false;
                            self.auto_generation = self.auto_generation.wrapping_add(1);
                            self.auto_info = Some((true, "已关闭自动同步。".into()));
                        }
                        Err(reason) => {
                            self.auto_info = Some((false, reason));
                        }
                    }
                }
            }
            Message::AutoTick
                if self.auto_enabled && !self.auto_busy && !self.busy && self.pending.is_none() =>
            {
                self.auto_busy = true;
                self.auto_generation = self.auto_generation.wrapping_add(1);
                let id = self.auto_generation;
                return Task::perform(auto_sync::run(), move |result| {
                    Message::AutoSynced(id, result)
                });
            }
            Message::AutoSynced(id, result) if self.auto_generation == id => {
                self.auto_busy = false;
                self.auto_info = Some(match result {
                    Ok(report) => (
                        true,
                        if report.uploaded {
                            format!(
                                "自动同步完成：已上传全部六类数据（版本 {}）。",
                                report.revision
                            )
                        } else if report.applied {
                            format!("自动同步完成：已应用远端快照（版本 {}）。", report.revision)
                        } else {
                            format!("自动同步已是最新（版本 {}）。", report.revision)
                        },
                    ),
                    Err(reason) => (false, reason),
                });
            }
            Message::EditEndpoint(value)
                if !self.busy
                    && !self.auto_busy
                    && self.pending.is_none()
                    && value.len() <= 768 =>
            {
                self.endpoint = value;
                self.info = None;
            }
            Message::EditPhrase(phrase)
                if !self.busy
                    && !self.auto_busy
                    && self.pending.is_none()
                    && phrase.expose().len() <= 512 =>
            {
                self.phrase = phrase;
                self.info = None;
            }
            Message::SaveAddress if !self.busy && !self.auto_busy && self.pending.is_none() => {
                let result =
                    protocol::endpoint(&self.endpoint).and_then(|url| save_address(url.as_str()));
                self.info = Some(match result {
                    Ok(()) => (true, "已保存服务器地址。地址文件不包含口令短语。".into()),
                    Err(reason) => (false, reason),
                });
            }
            Message::Verify if !self.busy && !self.auto_busy && self.pending.is_none() => {
                let endpoint = match protocol::endpoint(&self.endpoint) {
                    Ok(endpoint) => endpoint,
                    Err(reason) => {
                        self.info = Some((false, reason));
                        return Task::none();
                    }
                };
                if let Err(reason) = snapshot::validate_phrase(&self.phrase) {
                    self.info = Some((false, reason));
                    return Task::none();
                }
                let phrase = self.phrase.clone();
                self.busy = true;
                self.info = None;
                let id = self.generation;
                return Task::perform(protocol::verify(endpoint, phrase), move |result| {
                    Message::Verified(id, result)
                });
            }
            Message::Verified(id, result) if self.generation == id => {
                self.busy = false;
                if result.is_ok() {
                    self.phrase = Secret::default();
                }
                use crate::system::logging::{self, Event};
                logging::record(if result.is_ok() {
                    Event::SyncVerified
                } else {
                    Event::SyncFailed
                });
                self.info = Some(match result {
                    Ok(()) => (true, "验证通过。没有拉取、覆盖或上传数据。".into()),
                    Err(reason) => (false, reason),
                });
            }
            _ => {}
        }
        Task::none()
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        let ready = !self.busy && !self.auto_busy && self.pending.is_none();
        let mut form = column![
            row![
                icon(Icon::Cloud, ACCENT, 21),
                heading("自建同步服务").size(style::type_size(style::Type::Title))
            ]
            .align_y(Center)
            .spacing(8),
            caption("不用账号或设备绑定。服务器地址可以保存；手动操作不会保存口令短语，开启自动同步后会保存到系统钥匙串。"),
            heading("服务器地址（HTTP / HTTPS）").size(style::type_size(style::Type::Body)),
            ui_input("http://192.168.1.10:9797", &self.endpoint)
                .padding([8, 10])
                .style(style::input)
                .on_input(Message::EditEndpoint),
            heading("同步口令短语").size(style::type_size(style::Type::Body)),
            ui_input("输入部署服务器时设置的口令短语", self.phrase.expose())
                .secure(true)
                .padding([8, 10])
                .style(style::input)
                .on_input(|text| Message::EditPhrase(Secret::new(text)))
                .on_submit(Message::Verify),
            row![
                button(ui_text("保存地址"))
                    .style(secondary)
                    .padding([6, 10])
                    .on_press_maybe(ready.then_some(Message::SaveAddress)),
                button(ui_text(if ready {
                    "验证连接"
                } else {
                    "正在处理…"
                }))
                .style(primary)
                .padding([6, 10])
                .on_press_maybe(ready.then_some(Message::Verify)),
            ]
            .spacing(8),
            heading("自动同步（全部可移植数据）").size(style::type_size(style::Type::Body)),
            caption("使用上方服务器地址和口令短语，每 5 分钟检查一次。六类可移植数据有变化时自动上传；只有远端变化时下载并完整应用；双方都有变化且内容不同会停止并提示。基线只保存带密钥的摘要，不保存明文。"),
            row![
                button(ui_text(if self.auto_enabled {
                    "关闭自动同步"
                } else {
                    "开启自动同步"
                }))
                .style(secondary)
                .padding([6, 10])
                .on_press_maybe(
                    (!self.auto_busy || self.auto_enabled)
                        .then_some(Message::ToggleAuto(!self.auto_enabled))
                ),
                if self.auto_busy {
                    caption("正在自动同步…")
                } else {
                    caption(if self.auto_enabled {
                        "自动同步已开启"
                    } else {
                        "自动同步默认关闭"
                    })
                },
            ]
            .spacing(8)
            .align_y(Center),
            if let Some((ok, info)) = &self.auto_info {
                ui_text(info)
                    .style(if *ok { SUCCESS } else { RED }.text_style())
                    .size(style::type_size(style::Type::Body))
            } else {
                ui_text("")
            },
            heading("手动加密备份").size(style::type_size(style::Type::Body)),
            row![
                button(ui_text("上传本机快照")).style(secondary).padding([6,10])
                    .on_press_maybe(ready.then_some(Message::Prepare(true))),
                button(ui_text("预览并恢复服务器快照")).style(secondary).padding([6,10])
                    .on_press_maybe(ready.then_some(Message::Prepare(false))),
            ].spacing(8),
            caption("同步六类可移植数据：主机库（含分组、标签、跳板、备注与凭证引用）、系统设置（外观、字体、终端、窗口、渲染器、界面与终端高亮）、命令库、笔记、SQL 连接（不含历史）和凭证库（含密码、口令、托管私钥与外部私钥路径元数据）。恢复会完整替换本机这六类数据，不是合并；本机为空时不会用空快照清空服务器。"),
            if protocol::endpoint(&self.endpoint).is_ok_and(|url| url.scheme() == "http") {
                caption("HTTP 不隐藏请求元数据，也无法防止连接被阻断。建议使用 HTTPS；HTTP 请走可信内网、VPN 或 SSH 隧道。").style(RED.text_style())
            } else {
                caption("HTTPS 需要可信证书。验证连接不会改动本机或服务器的同步数据。")
            }
                .size(style::type_size(style::Type::Small)),
        ]
        .spacing(10)
        .width(Fill);
        if let Some(pending) = &self.pending {
            let info = match pending.as_ref() {
                Pending::Upload {
                    base_revision,
                    summary,
                    changes,
                    replacing,
                    ..
                } if *replacing => format!(
                    "本机将上传{}。服务器当前快照（版本 {base_revision}）会被完整替换；本机数据不变。服务器侧的预计变更：{}。",
                    summary_text(summary),
                    changes_text(changes)
                ),
                Pending::Upload {
                    summary, changes, ..
                } => {
                    format!(
                        "本机将上传{}。服务器当前没有快照。将新增：{}。",
                        summary_text(summary),
                        changes_text(changes)
                    )
                }
                Pending::Restore {
                    revision,
                    summary,
                    local,
                    changes,
                    ..
                } => format!(
                    "服务器快照（版本 {revision}）包含{}；本机当前{}。确认后将完整替换本机这六类数据（不是合并），本机多出的记录会被删除。预计变更：{}。",
                    summary_text(summary),
                    summary_text(local),
                    changes_text(changes)
                ),
            };
            let upload = matches!(pending.as_ref(), Pending::Upload { .. });
            form = form.push(caption(info)).push(
                row![
                    button(ui_text("取消"))
                        .style(secondary)
                        .padding([6, 10])
                        .on_press(Message::CancelTransfer),
                    button(ui_text(if upload {
                        "确认上传"
                    } else {
                        "确认恢复"
                    }))
                    .style(primary)
                    .padding([6, 10])
                    .on_press(Message::ConfirmTransfer),
                ]
                .spacing(8),
            );
        }
        if let Some((ok, info)) = &self.info {
            form = form.push(
                ui_text(info)
                    .style(if *ok { SUCCESS } else { RED }.text_style())
                    .size(style::type_size(style::Type::Body)),
            );
        }
        style::panel::card(
            container(form)
                .max_width(620)
                .width(Fill)
                .padding(style::SPACE_LG),
            FIELD,
            12.0,
        )
    }
}

fn sync_warning(warning: Option<String>) -> String {
    warning.map_or_else(String::new, |reason| {
        format!("自动同步基线未更新：{reason}")
    })
}

fn summary_text(summary: &snapshot::Summary) -> String {
    format!(
        "{} 台主机、{} 个分组、{} 条凭证、{} 条笔记、{} 条命令、{} 个 SQL 连接",
        summary.hosts,
        summary.groups,
        summary.credentials,
        summary.notes,
        summary.commands,
        summary.sql
    )
}

fn changes_text(changes: &snapshot::Changes) -> String {
    let item = |label: &str, change: &snapshot::Change| {
        format!(
            "{label} 新增{}、更新{}、删除{}",
            change.added, change.updated, change.removed
        )
    };
    [
        item("主机库", &changes.hosts),
        item("凭证库", &changes.credentials),
        item("System", &changes.system),
        item("命令库", &changes.commands),
        item("笔记", &changes.notes),
        item("SQL 连接", &changes.sql),
    ]
    .join("；")
}

async fn prepare(
    endpoint: reqwest::Url,
    phrase: Secret,
    upload: bool,
) -> Result<Arc<Pending>, String> {
    snapshot::validate_phrase(&phrase)?;
    let endpoint_string = endpoint.to_string();
    let session = protocol::Session::connect(endpoint, phrase.clone()).await?;
    let remote = session.download().await?;
    let instance_id = B64.encode(remote.sync_instance_id);
    if upload {
        let had_remote = remote.ciphertext.is_some();
        let base_revision = remote.revision;
        let phrase_for_encrypt = phrase.clone();
        let instance_for_encrypt = instance_id.clone();
        let previous_ciphertext = remote.ciphertext.clone();
        let (summary, changes, ciphertext, snapshot) =
            tokio::task::spawn_blocking(move || -> Result<_, String> {
                let snapshot = snapshot::Snapshot::capture()?;
                if snapshot.is_empty_data() {
                    return Err(if had_remote {
                        "本机没有可上传的同步数据；不会用空快照清空服务器。".into()
                    } else {
                        "本机没有可上传的同步数据。".into()
                    });
                }
                let previous = match previous_ciphertext {
                    Some(bytes) => {
                        let plain = snapshot_crypto::decrypt(
                            &phrase_for_encrypt,
                            &bytes,
                            &instance_for_encrypt,
                            base_revision,
                        )?;
                        Some(snapshot::Snapshot::parse(&plain)?)
                    }
                    None => None,
                };
                let summary = snapshot.summary();
                let changes = snapshot.changes(previous.as_ref())?;
                let plain = snapshot.to_json()?;
                let ciphertext = snapshot_crypto::encrypt(
                    &phrase_for_encrypt,
                    &instance_for_encrypt,
                    base_revision,
                    plain,
                )?;
                Ok((summary, changes, ciphertext, snapshot))
            })
            .await
            .map_err(|_| "加密同步快照未完成。")??;
        Ok(Arc::new(Pending::Upload {
            session,
            endpoint: endpoint_string,
            instance_id,
            snapshot,
            base_revision,
            summary,
            changes,
            replacing: had_remote,
            ciphertext,
        }))
    } else {
        let ciphertext = remote.ciphertext.ok_or("服务器还没有快照。")?;
        let revision = remote.revision;
        let restore_ciphertext = ciphertext.clone();
        let phrase_for_decrypt = phrase.clone();
        let instance_for_decrypt = instance_id.clone();
        let (snapshot, local, local_digest, changes) =
            tokio::task::spawn_blocking(move || -> Result<_, String> {
                let local = snapshot::Snapshot::capture()?;
                let local_summary = local.summary();
                let local_digest = local.content_digest()?;
                let decrypted = snapshot_crypto::decrypt(
                    &phrase_for_decrypt,
                    &ciphertext,
                    &instance_for_decrypt,
                    revision,
                )?;
                let snapshot = snapshot::Snapshot::parse(&decrypted)?;
                let changes = snapshot.changes(Some(&local))?;
                Ok((snapshot, local_summary, local_digest, changes))
            })
            .await
            .map_err(|_| "解密同步快照未完成。")??;
        let summary = snapshot.summary();
        Ok(Arc::new(Pending::Restore {
            session,
            snapshot,
            ciphertext: restore_ciphertext,
            revision,
            endpoint: endpoint_string,
            instance_id,
            summary,
            local,
            local_digest,
            changes,
        }))
    }
}

async fn transfer(pending: Arc<Pending>) -> Result<Transfer, String> {
    match pending.as_ref() {
        Pending::Upload {
            session,
            base_revision,
            ciphertext,
            snapshot,
            endpoint,
            instance_id,
            ..
        } => {
            let expected = snapshot.clone();
            let current_unchanged = tokio::task::spawn_blocking(move || -> Result<bool, String> {
                let current = snapshot::Snapshot::capture()?;
                Ok(current.to_json()? == expected.to_json()?)
            })
            .await
            .map_err(|_| "检查本地数据是否变化未完成。".to_owned())??;
            if !current_unchanged {
                return Err("本地数据在预览后发生变化，请重新准备上传。".into());
            }
            let revision = session.upload(*base_revision, ciphertext.clone()).await?;
            let warning =
                auto_sync::record_manual_sync(endpoint, instance_id, revision, snapshot).err();
            Ok(Transfer::Uploaded { revision, warning })
        }
        Pending::Restore {
            session,
            snapshot,
            ciphertext,
            revision,
            endpoint,
            instance_id,
            local_digest,
            ..
        } => {
            let expected = *local_digest;
            let local_unchanged = tokio::task::spawn_blocking(move || -> Result<bool, String> {
                Ok(snapshot::Snapshot::capture()?.content_digest()? == expected)
            })
            .await
            .map_err(|_| "检查本地数据是否变化未完成。".to_owned())??;
            if !local_unchanged {
                return Err("本地数据在预览后发生变化，请重新准备恢复。".into());
            }
            let remote = session.download().await?;
            if B64.encode(remote.sync_instance_id) != *instance_id
                || remote.revision != *revision
                || remote.ciphertext.as_ref() != Some(ciphertext)
            {
                return Err("服务器快照在预览后发生变化，请重新准备恢复。".into());
            }
            let to_apply = snapshot.clone();
            let summary = tokio::task::spawn_blocking(move || to_apply.apply())
                .await
                .map_err(|_| "应用同步快照未完成。".to_owned())?
                .map_err(|reason| format!("应用同步快照失败，已尝试回滚本机改动：{reason}"))?;
            let warning =
                auto_sync::record_manual_sync(endpoint, instance_id, *revision, snapshot).err();
            Ok(Transfer::Restored { summary, warning })
        }
    }
}

fn address_file() -> Option<PathBuf> {
    config::config_path().and_then(|p| p.parent().map(|dir| dir.join("sync-endpoint.toml")))
}

fn load_address() -> Option<String> {
    let text = fs::read_to_string(address_file()?).ok()?;
    let setting: Stored = toml::from_str(&text).ok()?;
    protocol::endpoint(&setting.endpoint)
        .ok()
        .map(|url| url.to_string())
}

fn save_address(endpoint: &str) -> Result<(), String> {
    let path = address_file().ok_or("找不到可写入的 oShell 配置目录。")?;
    write_address(&path, endpoint).map_err(|_| "无法保存同步服务器地址。".into())
}

fn write_address(path: &Path, endpoint: &str) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("missing config directory"))?;
    fs::create_dir_all(directory)?;
    let text = toml::to_string(&Stored {
        endpoint: endpoint.into(),
    })
    .map_err(io::Error::other)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saving_address_only_records_endpoint() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings {
            endpoint: "https://sync.example.com/private".into(),
            phrase: Secret::new("should-not-be-saved".into()),
            busy: false,
            info: None,
            generation: 0,
            pending: None,
            auto_enabled: false,
            auto_busy: false,
            auto_info: None,
            auto_generation: 0,
        };
        let path = tmp.path().join("sync-endpoint.toml");
        write_address(&path, &settings.endpoint).unwrap();
        let text = fs::read_to_string(path).unwrap();
        assert!(!text.contains("should-not-be-saved"));
        assert_eq!(
            toml::from_str::<Stored>(&text).unwrap().endpoint,
            settings.endpoint
        );
    }
}
