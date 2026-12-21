//! Local-only MCP settings, snapshots and human confirmation.
use crate::style::{self as style, control::button};
mod server;

pub(crate) use server::{Diagnostic, Host, Template};
use server::{Job, Operation, Permission, Permissions, Policy, Service, Snapshot};

use iced::{
    Center, Element, Fill,
    widget::{checkbox, column, container, row, scrollable},
};
use std::collections::BTreeSet;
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
    Clipboard(String),
}

const PERMISSIONS: [(Permission, &str); 4] = [
    (Permission::Hosts, "允许读取主机库（名称与 ID）"),
    (Permission::Commands, "允许读取命令库（个人片段只显示名称）"),
    (Permission::Connect, "允许申请连接授权主机"),
    (Permission::Diagnostics, "允许申请只读诊断"),
];

#[derive(Default)]
pub(crate) struct Hub {
    service: Option<Service>,
    permissions: Permissions,
    allowed: BTreeSet<i64>,
    pending: Vec<Job>,
    notice: Option<&'static str>,
}

impl Hub {
    pub(crate) fn running(&self) -> bool {
        self.service.is_some()
    }

    pub(crate) fn sync(&mut self, hosts: Vec<Host>, commands: impl FnOnce() -> Vec<Template>) {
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
        policy.prune();
        self.pending = policy.dashboard();
    }

    pub(crate) fn update(&mut self, message: Message) -> Action {
        match message {
            Message::Toggle(true) if self.service.is_none() => {
                let mut policy = Policy::default();
                policy.permissions = self.permissions;
                policy.allowed = self.allowed.clone();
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
                self.notice = None;
            }
            Message::Permission(index, enabled) => {
                if let Some((permission, _)) = PERMISSIONS.get(usize::from(index)) {
                    self.permissions.set(*permission, enabled);
                    self.edit(|state| state.permissions.set(*permission, enabled));
                }
            }
            Message::Host(id, allowed) => {
                if allowed {
                    self.allowed.insert(id);
                } else {
                    self.allowed.remove(&id);
                }
                let choices = self.allowed.clone();
                self.edit(|state| state.allowed = choices);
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
                let Some(service) = &self.service else {
                    return Action::None;
                };
                let mut policy = service.data.lock().unwrap_or_else(|e| e.into_inner());
                let job = policy.begin(id);
                self.pending = policy.dashboard();
                if let Some(job) = job {
                    return match job.operation {
                        Operation::Connect => Action::Connect {
                            request: id,
                            host: job.host.id,
                        },
                        Operation::Diagnostic(check) => Action::Diagnostic {
                            request: id,
                            host: job.host.id,
                            check,
                        },
                    };
                }
            }
            Message::Deny(id) => self.edit(|state| state.deny(id)),
            Message::Finished(id, result) => match result {
                Ok(output) => self.finish(id, "completed", output),
                Err(reason) => self.finish(id, "failed", reason),
            },
            Message::Open | Message::Close | Message::Tick | Message::Toggle(true) => {}
        }
        Action::None
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Policy)) {
        if let Some(service) = &self.service {
            let mut policy = service.data.lock().unwrap_or_else(|e| e.into_inner());
            edit(&mut policy);
            policy.prune();
            self.pending = policy.dashboard();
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
        let description = match job.operation {
            Operation::Connect => crate::i18n::localize("连接此主机"),
            Operation::Diagnostic(check) => crate::i18n::localize(&format!(
                "执行只读命令：{}",
                check.command()
            )),
        };
        let target = review(job.host.id);
        let request = match &target {
            Some(target) => crate::i18n::localize(&format!("MCP 请求：{description} · {target}")),
            None => crate::i18n::localize(&format!(
                "MCP 请求：{description} · 主机已不可用"
            )),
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
            caption("默认关闭。连接和诊断需要选定主机并逐条批准。"),
        ]
        .spacing(9);
        for (index, (permission, label)) in PERMISSIONS.iter().enumerate() {
            options = options.push(
                checkbox(self.permissions.allows(*permission))
                    .label(*label)
                    .on_toggle(move |checked| Message::Permission(index as u8, checked)),
            );
        }
        options = options
            .push(heading("可申请操作的主机").size(style::type_size(style::Type::Body)))
            .push(caption("不共享 SSH 凭证，不接受外部任意命令。"));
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
