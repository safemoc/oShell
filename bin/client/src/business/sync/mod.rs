//! Desktop-side setup and verification for the personal sync service.
use crate::style::control::button;
mod auto_sync;
mod protocol;
mod snapshot_crypto;
#[cfg(test)]
pub(crate) use snapshot_crypto::{
    decrypt as test_decrypt_snapshot, encrypt as test_encrypt_snapshot,
};

use crate::{
    config,
    style::{
        self, ACCENT, FIELD, Icon, RED, SUCCESS, caption, heading, icon, primary, secondary,
        ui_input, ui_text,
    },
    system::{credentials::Secret, storage::hosts::snapshot::Backup},
};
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
        revision: u64,
        count: usize,
        credentials: usize,
        ciphertext: Vec<u8>,
    },
    Restore(Backup),
}
impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncPending(..)")
    }
}
#[derive(Debug, Clone)]
pub(crate) enum Transfer {
    Uploaded(u64),
    Restored(usize, usize),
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
            Message::Prepare(upload) if !self.busy && self.pending.is_none() => {
                let endpoint = match protocol::endpoint(&self.endpoint) {
                    Ok(endpoint) => endpoint,
                    Err(reason) => {
                        self.info = Some((false, reason));
                        return Task::none();
                    }
                };
                let phrase = std::mem::take(&mut self.phrase);
                if phrase.expose().chars().count() < 6 {
                    self.info = Some((
                        false,
                        "口令短语至少需要 6 个字符。建议使用 16 个以上。".into(),
                    ));
                    return Task::none();
                }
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
                    Ok(pending) => self.pending = Some(pending),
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
                    Ok(Transfer::Uploaded(revision)) => {
                        (true, format!("已加密备份到服务器（版本 {revision}）。"))
                    }
                    Ok(Transfer::Restored(added, existing)) => (
                        true,
                        format!("恢复完成：新增 {added} 台，跳过已有 {existing} 台。"),
                    ),
                    Err(reason) => (false, reason),
                });
            }
            Message::ToggleAuto(on) if !on || !self.auto_busy => {
                if on {
                    let phrase = std::mem::take(&mut self.phrase);
                    match auto_sync::enable(&self.endpoint, phrase) {
                        Ok(()) => {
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
            Message::AutoTick if self.auto_enabled && !self.auto_busy => {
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
                                "自动同步完成：合并主机配置并上传（版本 {}）。",
                                report.revision
                            )
                        } else if report.restored > 0 {
                            format!(
                                "自动同步完成：新增 {} 台主机（版本 {}）。",
                                report.restored, report.revision
                            )
                        } else {
                            format!("自动同步已是最新（版本 {}）。", report.revision)
                        },
                    ),
                    Err(reason) => (false, reason),
                });
            }
            Message::EditEndpoint(value)
                if !self.busy && self.pending.is_none() && value.len() <= 768 =>
            {
                self.endpoint = value;
                self.info = None;
            }
            Message::EditPhrase(phrase)
                if !self.busy && self.pending.is_none() && phrase.expose().len() <= 512 =>
            {
                self.phrase = phrase;
                self.info = None;
            }
            Message::SaveAddress if !self.busy => {
                let result =
                    protocol::endpoint(&self.endpoint).and_then(|url| save_address(url.as_str()));
                self.info = Some(match result {
                    Ok(()) => (true, "已保存服务器地址。不保存口令短语。".into()),
                    Err(reason) => (false, reason),
                });
            }
            Message::Verify if !self.busy && self.pending.is_none() => {
                let endpoint = match protocol::endpoint(&self.endpoint) {
                    Ok(endpoint) => endpoint,
                    Err(reason) => {
                        self.info = Some((false, reason));
                        return Task::none();
                    }
                };
                let phrase = std::mem::take(&mut self.phrase);
                if phrase.expose().chars().count() < 6 {
                    self.info = Some((
                        false,
                        "口令短语至少需要 6 个字符。建议使用 16 个以上。".into(),
                    ));
                    return Task::none();
                }
                self.busy = true;
                self.info = None;
                let id = self.generation;
                return Task::perform(protocol::verify(endpoint, phrase), move |result| {
                    Message::Verified(id, result)
                });
            }
            Message::Verified(id, result) if self.generation == id => {
                self.busy = false;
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
        let ready = !self.busy && self.pending.is_none();
        let mut form = column![
            row![
                icon(Icon::Cloud, ACCENT, 21),
                heading("自建同步服务").size(style::type_size(style::Type::Title))
            ]
            .align_y(Center)
            .spacing(8),
            caption("不用账号或设备绑定。服务器地址可以保存；口令短语不会落盘。"),
            heading("服务器地址（HTTP / HTTPS）").size(style::type_size(style::Type::Body)),
            ui_input("http://192.168.1.10:9797", &self.endpoint)
                .padding([8, 10])
                .style(style::input)
                .on_input(Message::EditEndpoint),
            heading("同步口令短语").size(style::type_size(style::Type::Body)),
            ui_input("至少 6 个字符，建议 16 个以上", self.phrase.expose())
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
                    "正在验证…"
                }))
                .style(primary)
                .padding([6, 10])
                .on_press_maybe(ready.then_some(Message::Verify)),
            ]
            .spacing(8),
            heading("自动同步（仅主机配置）").size(style::type_size(style::Type::Body)),
            caption("使用上方服务器地址和口令短语，每 5 分钟检查一次。只新增主机、分组和跳板关系；不传播修改或删除，不包含密码、私钥路径、备注或笔记。口令短语保存在系统钥匙串中；遇到冲突会停止并提示。"),
            row![
                button(ui_text(if self.auto_enabled {
                    "关闭自动同步"
                } else {
                    "开启自动同步"
                }))
                .style(secondary)
                .padding([6, 10])
                .on_press_maybe(
                    (!self.auto_busy || self.auto_enabled).then_some(Message::ToggleAuto(!self.auto_enabled))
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
                button(ui_text("备份主机库")).style(secondary).padding([6,10])
                    .on_press_maybe(ready.then_some(Message::Prepare(true))),
                button(ui_text("从服务器恢复")).style(secondary).padding([6,10])
                    .on_press_maybe(ready.then_some(Message::Prepare(false))),
            ].spacing(8),
            caption("同步主机、分组、标签、跳板关系及凭证库中的托管私钥（含已保存口令）。不包含密码凭证、旧版私钥路径、主机备注或笔记。恢复只新增，不覆盖本机已有主机。"),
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
                    revision,
                    count,
                    credentials,
                    ..
                } if *revision > 0 => {
                    format!(
                        "将用 {count} 台主机、{credentials} 条托管私钥凭证的加密备份替换服务器快照（当前版本 {revision}）。"
                    )
                }
                Pending::Upload {
                    count, credentials, ..
                } => format!("将 {count} 台主机和 {credentials} 条托管私钥凭证加密后上传。"),
                Pending::Restore(backup) => format!(
                    "快照有 {} 台主机和 {} 条托管私钥凭证。确认后只新增本机缺少的记录。",
                    backup.count(),
                    backup.credential_count()
                ),
            };
            form = form.push(caption(info)).push(
                row![
                    button(ui_text("取消"))
                        .style(secondary)
                        .padding([6, 10])
                        .on_press(Message::CancelTransfer),
                    button(ui_text("确认"))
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

async fn prepare(
    endpoint: reqwest::Url,
    phrase: Secret,
    upload: bool,
) -> Result<Arc<Pending>, String> {
    let session = protocol::Session::connect(endpoint, phrase.clone()).await?;
    let (revision, ciphertext) = session.download().await?;
    if upload {
        let (count, credentials, ciphertext) =
            tokio::task::spawn_blocking(move || -> Result<_, String> {
                let backup = Backup::capture().map_err(|_| "无法读取本机主机库。")?;
                if backup.count() == 0 && backup.credential_count() == 0 {
                    return Err("没有主机或托管私钥凭证可上传。".into());
                }
                let plain = zeroize::Zeroizing::new(
                    serde_json::to_vec(&backup).map_err(|_| "无法生成快照。")?,
                );
                Ok((
                    backup.count(),
                    backup.credential_count(),
                    snapshot_crypto::encrypt(&phrase, plain)?,
                ))
            })
            .await
            .map_err(|_| "加密备份未完成。")??;
        Ok(Arc::new(Pending::Upload {
            session,
            revision,
            count,
            credentials,
            ciphertext,
        }))
    } else {
        let ciphertext = ciphertext.ok_or("服务器还没有备份。")?;
        let backup = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let decrypted = snapshot_crypto::decrypt(&phrase, &ciphertext)?;
            Backup::parse(&decrypted).map_err(|_| "快照内容格式无效，未修改本机数据。".into())
        })
        .await
        .map_err(|_| "解密备份未完成。")??;
        Ok(Arc::new(Pending::Restore(backup)))
    }
}

async fn transfer(pending: Arc<Pending>) -> Result<Transfer, String> {
    match pending.as_ref() {
        Pending::Upload {
            session,
            revision,
            ciphertext,
            ..
        } => session
            .upload(*revision, ciphertext.clone())
            .await
            .map(Transfer::Uploaded),
        Pending::Restore(_) => tokio::task::spawn_blocking(move || {
            let Pending::Restore(backup) = pending.as_ref() else {
                unreachable!()
            };
            backup
                .restore()
                .map(|(added, existing)| Transfer::Restored(added, existing))
                .map_err(|_| {
                    "恢复失败：请检查数据库、系统凭据库，或本地的跳板与凭证冲突。没有写入部分快照。"
                        .into()
                })
        })
        .await
        .map_err(|_| "恢复任务未完成。")?,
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
