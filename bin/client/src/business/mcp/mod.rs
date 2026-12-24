//! Local-only MCP settings, snapshots and human confirmation.
use crate::style::{self as style, control::button};
pub(crate) mod remote;
mod server;

pub(crate) use server::{Diagnostic, Host, Template};
use server::{Job, Operation, Permission, Permissions, Policy, Service, Snapshot};

use iced::{
    Center, Element, Fill,
    widget::{checkbox, column, container, row, scrollable},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use uuid::Uuid;

use crate::style::{
    ACCENT, FIELD, Icon, MUTED, PANEL, caption, heading, icon, primary, quiet, raw_caption,
    secondary, surface, ui_text,
};

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Open,
    Close,
    Toggle(bool),
    Permission(u8, bool),
    Host(i64, bool),
    Copy,
    Tick,
    Approve(Uuid),
    Deny(Uuid),
    Finished(Uuid, Result<String, String>),
    UploadDirectory(String),
    AddUploadDirectory,
    RemoveUploadDirectory(PathBuf),
}

pub(crate) enum Action {
    None,
    Connect {
        request: Uuid,
        host: i64,
    },
    Diagnostic {
        request: Uuid,
        host: i64,
        check: Diagnostic,
    },
    Execute {
        request: Uuid,
        host: i64,
        command: String,
    },
    Upload {
        request: Uuid,
        host: i64,
        source: PathBuf,
        destination: String,
    },
    Clipboard(String),
}

const PERMISSIONS: [(Permission, &str); 7] = [
    (Permission::Hosts, "允许读取已勾选主机（仅名称与 ID）"),
    (Permission::Commands, "允许读取命令库（个人片段只显示名称）"),
    (Permission::Connect, "允许申请连接授权主机"),
    (Permission::Diagnostics, "允许申请只读诊断"),
    (
        Permission::AutoConnect,
        "允许自动连接已授权主机（无需逐次确认）",
    ),
    (Permission::Execute, "允许自动执行远程命令（无需逐条确认）"),
    (Permission::Upload, "允许自动上传授权目录中的文件"),
];

#[derive(Default)]
pub(crate) struct Hub {
    service: Option<Service>,
    permissions: Permissions,
    allowed: BTreeSet<i64>,
    known_routes: BTreeMap<i64, String>,
    pending: Vec<Job>,
    notice: Option<&'static str>,
    upload_dirs: BTreeSet<PathBuf>,
    directory_input: String,
    history: Vec<(Uuid, String, &'static str, &'static str)>,
}

impl Hub {
    pub(crate) fn running(&self) -> bool {
        self.service.is_some()
    }

    pub(crate) fn sync(&mut self, hosts: Vec<Host>, commands: impl FnOnce() -> Vec<Template>) {
        let routes: BTreeMap<_, _> = hosts
            .iter()
            .filter_map(|h| h.review.clone().map(|route| (h.id, route)))
            .collect();
        // Editing the saved endpoint or jump route revokes the previous authorization.
        self.allowed.retain(|id| {
            self.known_routes
                .get(id)
                .is_some_and(|route| routes.get(id) == Some(route))
        });
        self.known_routes = routes;
        let Some(service) = &self.service else { return };
        let snapshot = Snapshot {
            hosts,
            commands: if self.permissions.allows(Permission::Commands) {
                commands()
            } else {
                vec![]
            },
        };
        let mut policy = service.data.lock().unwrap_or_else(|e| e.into_inner());
        policy.snapshot = snapshot;
        policy.allowed = self.allowed.clone();
        policy.prune();
        self.pending = policy.dashboard();
        self.history = policy.history();
    }

    pub(crate) fn update(&mut self, message: Message) -> Action {
        match message {
            Message::Toggle(true) if self.service.is_none() => {
                let mut policy = Policy::default();
                policy.permissions = self.permissions;
                policy.allowed = self.allowed.clone();
                policy.upload_dirs = self.upload_dirs.clone();
                match Service::start(policy) {
                    Ok(service) => {
                        self.service = Some(service);
                        self.notice = None;
                    }
                    Err(_) => self.notice = Some("无法启动本地 MCP 服务"),
                }
            }
            Message::Toggle(false) => {
                self.service = None;
                self.pending.clear();
                self.history.clear();
                self.notice = None;
            }
            Message::Permission(index, enabled) => {
                if let Some((permission, _)) = PERMISSIONS.get(usize::from(index)) {
                    self.permissions.set(*permission, enabled);
                    self.edit(|state| state.permissions.set(*permission, enabled));
                }
            }
            Message::Host(id, allowed) => {
                if allowed && self.known_routes.contains_key(&id) {
                    self.allowed.insert(id);
                } else {
                    self.allowed.remove(&id);
                }
                let choices = self.allowed.clone();
                self.edit(|state| state.allowed = choices);
            }
            Message::UploadDirectory(dir) => self.directory_input = dir,
            Message::AddUploadDirectory => match server::authorize_dir(&self.directory_input) {
                Ok(path) => {
                    if self.upload_dirs.len() >= 16 {
                        self.notice = Some("最多授权 16 个上传目录");
                    } else {
                        self.upload_dirs.insert(path);
                        let dirs = self.upload_dirs.clone();
                        self.edit(|state| state.upload_dirs = dirs);
                        self.directory_input.clear();
                        self.notice = Some("上传源目录已授权");
                    }
                }
                Err(error) => self.notice = Some(error),
            },
            Message::RemoveUploadDirectory(path) => {
                self.upload_dirs.remove(&path);
                let dirs = self.upload_dirs.clone();
                self.edit(|state| state.upload_dirs = dirs);
            }
            Message::Copy => {
                if let Some(service) = &self.service {
                    // Client snippets are placed on the clipboard only by an explicit GUI action.
                    let config = serde_json::json!({
                        "url": service.url,
                        "headers": { "Authorization": format!("Bearer {}", service.token) }
                    });
                    self.notice = Some("连接配置（含令牌）已复制，请仅粘贴到你信任的 MCP 客户端");
                    return Action::Clipboard(config.to_string());
                }
            }
            Message::Approve(id) => {
                return self.next_job(Some(id));
            }
            Message::Tick => {
                return self.next_job(None);
            }
            Message::Deny(id) => self.edit(|state| state.deny(id)),
            Message::Finished(id, result) => match result {
                Ok(output) => self.finish(id, "completed", output),
                Err(reason) => self.finish(id, "failed", reason),
            },
            Message::Open | Message::Close | Message::Toggle(true) => {}
        }
        Action::None
    }

    fn next_job(&mut self, approval: Option<Uuid>) -> Action {
        let Some(service) = &self.service else {
            return Action::None;
        };
        let mut policy = service.data.lock().unwrap_or_else(|e| e.into_inner());
        let job = if let Some(id) = approval {
            policy.begin(id)
        } else {
            policy.claim_automatic()
        };
        self.pending = policy.dashboard();
        self.history = policy.history();
        let Some(job) = job else { return Action::None };
        let request = job.id;
        let host = job.host.id;
        match job.operation {
            Operation::Connect | Operation::AutoConnect => Action::Connect { request, host },
            Operation::Diagnostic(check) => Action::Diagnostic {
                request,
                host,
                check,
            },
            Operation::Execute(command) => Action::Execute {
                request,
                host,
                command,
            },
            Operation::Upload {
                source,
                destination,
            } => {
                // A moved or replaced path must not escape the configured scope.
                if source
                    .to_str()
                    .and_then(|s| server::source_path(s).ok())
                    .as_ref()
                    != Some(&source)
                {
                    policy.finish(request, "failed", "本机源文件已变化，禁止上传".into());
                    self.history = policy.history();
                    return Action::None;
                }
                Action::Upload {
                    request,
                    host,
                    source,
                    destination,
                }
            }
        }
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Policy)) {
        if let Some(service) = &self.service {
            let mut policy = service.data.lock().unwrap_or_else(|e| e.into_inner());
            edit(&mut policy);
            policy.prune();
            self.pending = policy.dashboard();
            self.history = policy.history();
        }
    }

    pub(crate) fn finish(&mut self, id: Uuid, status: &'static str, text: String) {
        self.edit(|policy| policy.finish(id, status, text));
    }

    pub(crate) fn banner(
        &self,
        review: impl Fn(i64) -> Option<String>,
    ) -> Option<Element<'_, Message>> {
        let job = self.pending.first()?;
        let description = match &job.operation {
            Operation::Connect => crate::i18n::localize("连接此主机"),
            Operation::Diagnostic(check) => {
                crate::i18n::localize(&format!("执行只读命令：{}", check.command()))
            }
            _ => return None,
        };
        let target =
            review(job.host.id).filter(|current| Some(current) == job.host.review.as_ref());
        let request = match &target {
            Some(target) => crate::i18n::localize(&format!("MCP 请求：{description} · {target}")),
            None => crate::i18n::localize(&format!("MCP 请求：{description} · 主机已不可用")),
        };
        Some(
            container(
                row![
                    icon(Icon::Shield, ACCENT, 16),
                    heading(request).width(Fill),
                    button(ui_text("拒绝"))
                        .style(secondary)
                        .on_press(Message::Deny(job.id)),
                    button(ui_text("确认一次"))
                        .style(primary)
                        .on_press_maybe(target.map(|_| Message::Approve(job.id))),
                ]
                .align_y(Center)
                .spacing(9),
            )
            .padding([7, 12])
            .width(Fill)
            .style(|t| surface(t, PANEL, 6))
            .into(),
        )
    }

    pub(crate) fn view(&self, hosts: Vec<Host>, width: u32) -> Element<'_, Message> {
        let top = row![
            heading("本地 MCP 服务")
                .size(style::type_size(style::Type::Section))
                .width(Fill),
            button(icon(Icon::Close, MUTED, 16))
                .style(quiet)
                .on_press(Message::Close),
        ]
        .align_y(Center)
        .spacing(6);
        let mut options = column![
            checkbox(self.running())
                .label(crate::i18n::localize("启用本地 MCP"))
                .on_toggle(Message::Toggle),
            heading("权限").size(style::type_size(style::Type::Body)),
            caption("默认关闭。自动权限适用于所有已勾选主机，无逐条确认；关闭权限将拒绝后续和排队请求。SSH 密码及指纹仍由用户确认。"),
        ]
        .spacing(9);
        for (index, (permission, label)) in PERMISSIONS.iter().enumerate() {
            options = options.push(
                checkbox(self.permissions.allows(*permission))
                    .label(crate::i18n::localize(label))
                    .on_toggle(move |checked| Message::Permission(index as u8, checked)),
            );
        }
        options = options
            .push(heading("可申请操作的主机").size(style::type_size(style::Type::Body)))
            .push(caption(
                "仅允许明确勾选的主机；远程命令不访问本机 Shell，不导出 SSH 凭证。",
            ));
        if hosts.is_empty() {
            options = options.push(caption("主机库还没有可授权的机器。"));
        }
        for host in hosts {
            let id = host.id;
            options = options.push(
                checkbox(self.allowed.contains(&id))
                    .label(host.name)
                    .on_toggle(move |checked| Message::Host(id, checked)),
            );
        }
        options = options
            .push(heading("允许上传的本机源目录").size(style::type_size(style::Type::Body)))
            .push(caption(
                "仅上传授权目录内普通文件，不覆盖远端文件；禁止凭证与密钥文件。",
            ))
            .push(
                style::ui_input("绝对目录路径", &self.directory_input)
                    .on_input(Message::UploadDirectory),
            )
            .push(
                button(ui_text("授权目录"))
                    .style(secondary)
                    .on_press(Message::AddUploadDirectory),
            );
        for dir in &self.upload_dirs {
            options = options.push(
                row![
                    raw_caption(dir.display().to_string()).width(Fill),
                    button(ui_text("移除"))
                        .style(quiet)
                        .on_press(Message::RemoveUploadDirectory(dir.clone())),
                ]
                .align_y(Center),
            );
        }
        options = options
            .push(heading("连接配置").size(style::type_size(style::Type::Body)))
            .push(caption("独立于聊天。只监听本机，令牌每次启动刷新。"));
        if let Some(service) = &self.service {
            options = options.push(
                column![
                    raw_caption(&service.url),
                    button(ui_text("复制连接配置"))
                        .style(secondary)
                        .on_press(Message::Copy),
                ]
                .spacing(5),
            );
        }
        if !self.history.is_empty() {
            options =
                options.push(heading("本次会话操作记录").size(style::type_size(style::Type::Body)));
            for (id, host, operation, status) in &self.history {
                let details = column![
                    raw_caption(format!("{host} · {operation} · {status}")),
                    raw_caption(id.to_string()),
                ]
                .spacing(2)
                .width(Fill);
                let mut line = row![details].align_y(Center);
                if *status == "排队中" {
                    line = line.push(
                        button(ui_text("取消"))
                            .style(quiet)
                            .on_press(Message::Deny(*id)),
                    );
                }
                options = options.push(line);
            }
        }
        if let Some(notice) = self.notice {
            options = options.push(caption(notice));
        }
        container(
            column![
                top,
                scrollable(
                    container(options)
                        .padding(10)
                        .width(Fill)
                        .style(|t| surface(t, FIELD, 8))
                )
                .height(Fill)
            ]
            .spacing(9),
        )
        .padding(10)
        .width(width)
        .height(Fill)
        .into()
    }

    pub(crate) fn badge(&self, opened: bool) -> Element<'static, Message> {
        button(
            row![
                icon(Icon::Shield, ACCENT, 14),
                ui_text(if self.running() {
                    "本地 MCP · 已开启"
                } else {
                    "本地 MCP"
                }),
            ]
            .spacing(5)
            .align_y(Center),
        )
        .padding([5, 8])
        .style(secondary)
        .on_press(if opened {
            Message::Close
        } else {
            Message::Open
        })
        .into()
    }
}
