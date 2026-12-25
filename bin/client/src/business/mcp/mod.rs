//! Local-only MCP settings, snapshots and human confirmation.
use crate::style::{self as style, control::button};
pub(crate) mod remote;
mod server;

pub(crate) use server::{Diagnostic, Host};
use server::{Operation, Policy, Service, Snapshot};

use iced::{
    Center, Element, Fill,
    widget::{checkbox, column, container, row, scrollable},
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

use crate::style::{
    ACCENT, FIELD, Icon, MUTED, caption, heading, icon, quiet, raw_caption, secondary, surface,
    ui_text,
};

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Open,
    Close,
    Toggle(bool),
    Execute(i64, bool),
    Host(i64, bool),
    Copy,
    Tick,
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
    Execute {
        request: Uuid,
        host: i64,
        command: String,
    },
    Clipboard(String),
}

#[derive(Default)]
pub(crate) struct Hub {
    service: Option<Service>,
    allowed: BTreeSet<i64>,
    execute: BTreeSet<i64>,
    known_routes: BTreeMap<i64, String>,
    notice: Option<&'static str>,
    history: Vec<(Uuid, String, &'static str, &'static str)>,
}

impl Hub {
    pub(crate) fn running(&self) -> bool {
        self.service.is_some()
    }

    pub(crate) fn sync(&mut self, hosts: Vec<Host>) {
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
        self.execute.retain(|id| self.allowed.contains(id));
        let Some(service) = &self.service else { return };
        let snapshot = Snapshot { hosts };
        let mut policy = service.data.lock().unwrap_or_else(|e| e.into_inner());
        policy.snapshot = snapshot;
        policy.allowed = self.allowed.clone();
        policy.execute = self.execute.clone();
        policy.prune();
        self.history = policy.history();
    }

    pub(crate) fn update(&mut self, message: Message) -> Action {
        match message {
            Message::Toggle(true) if self.service.is_none() => {
                let mut policy = Policy::default();
                policy.allowed = self.allowed.clone();
                policy.execute = self.execute.clone();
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
                self.history.clear();
                self.notice = None;
            }
            Message::Execute(id, enabled) => {
                if enabled && self.allowed.contains(&id) {
                    self.execute.insert(id);
                } else {
                    self.execute.remove(&id);
                }
                let choices = self.execute.clone();
                self.edit(|state| state.execute = choices);
            }
            Message::Host(id, allowed) => {
                if allowed && self.known_routes.contains_key(&id) {
                    self.allowed.insert(id);
                } else {
                    self.allowed.remove(&id);
                    self.execute.remove(&id);
                }
                let allowed = self.allowed.clone();
                let execute = self.execute.clone();
                self.edit(|state| {
                    state.allowed = allowed;
                    state.execute = execute;
                });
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
            Message::Tick => {
                return self.next_job();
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

    fn next_job(&mut self) -> Action {
        let Some(service) = &self.service else {
            return Action::None;
        };
        let mut policy = service.data.lock().unwrap_or_else(|e| e.into_inner());
        let job = policy.claim_next();
        self.history = policy.history();
        let Some(job) = job else { return Action::None };
        let request = job.id;
        let host = job.host.id;
        match job.operation {
            Operation::Connect => Action::Connect { request, host },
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
        }
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Policy)) {
        if let Some(service) = &self.service {
            let mut policy = service.data.lock().unwrap_or_else(|e| e.into_inner());
            edit(&mut policy);
            policy.prune();
            self.history = policy.history();
        }
    }

    pub(crate) fn finish(&mut self, id: Uuid, status: &'static str, text: String) {
        self.edit(|policy| policy.finish(id, status, text));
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
            caption("模型只能访问下方勾选的主机；是否允许在这些主机上执行远程命令由第二组勾选单独控制。SSH 密码及指纹仍由用户确认。"),
        ]
        .spacing(9);
        options = options
            .push(heading("允许访问的主机").size(style::type_size(style::Type::Body)))
            .push(caption(
                "仅允许明确勾选的主机；模型可通过 oShell 已配置的 SSH 主机连接并查看连接状态，不访问本机 Shell，不导出 SSH 凭证。",
            ));
        if hosts.is_empty() {
            options = options.push(caption("主机库还没有可授权的机器。"));
        }
        for host in &hosts {
            let id = host.id;
            options = options.push(
                checkbox(self.allowed.contains(&id))
                    .label(host.name.clone())
                    .on_toggle(move |checked| Message::Host(id, checked)),
            );
        }
        options = options
            .push(heading("允许执行远程命令的主机").size(style::type_size(style::Type::Body)))
            .push(caption(
                "仅可勾选已允许访问的主机；勾选后模型可无需逐条确认在这些主机执行远程命令，不接受本地 Shell 或交互输入。",
            ));
        if !hosts.iter().any(|host| self.allowed.contains(&host.id)) {
            options = options.push(caption("请先勾选允许访问的主机。"));
        }
        for host in hosts.iter().filter(|host| self.allowed.contains(&host.id)) {
            let id = host.id;
            options = options.push(
                checkbox(self.execute.contains(&id))
                    .label(host.name.clone())
                    .on_toggle(move |checked| Message::Execute(id, checked)),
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
