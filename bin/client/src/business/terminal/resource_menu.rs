use super::{EventMessage, Message, Terminals, msg};
use crate::{
    style::{self, BORDER, Icon, MUTED, RED, TEXT, heading, icon, quiet, raw_text, ui_text},
    system::terminal::metrics::{MonitorResource, ResourceAction, Target},
};
use iced::{
    Color, Element, Fill, Point, Shadow, Task, Vector,
    widget::{
        Space, button, column, container, mouse_area, opaque, pin, responsive, row, rule,
        scrollable, stack,
    },
};

pub(super) struct Selection {
    pub(super) session: u64,
    host: String,
    resource: MonitorResource,
    mode: Mode,
}
enum Mode {
    Menu,
    Confirm(ResourceAction),
    Pending(ResourceAction),
    Result(ResourceAction, Result<String, String>),
}

fn label(resource: &MonitorResource, action: ResourceAction) -> (&'static str, Icon, bool) {
    use ResourceAction::*;
    let interface = matches!(resource, MonitorResource::Interface(_));
    match action {
        Details => ("查看详情", Icon::Info, false),
        Start => ("启动服务", Icon::Play, false),
        Stop => ("停止服务", Icon::Close, true),
        Restart => ("重启服务", Icon::Refresh, true),
        Enable if interface => ("启用接口", Icon::Check, false),
        Disable if interface => ("禁用接口", Icon::Offline, true),
        Enable => ("启用开机自启", Icon::Check, false),
        Disable => ("取消开机自启", Icon::Close, true),
    }
}

impl Terminals {
    pub(super) fn resource_event(
        &mut self,
        event: EventMessage,
        active: Option<u64>,
        current: Option<u64>,
    ) -> Task<Message> {
        use EventMessage::*;
        let menu = &mut self.process_menu;
        if let OpenResource(id, resource) = event {
            if Some(id) != current {
                return Task::none();
            }
            let Some(session) = self.sessions.iter().find(|s| s.terminal.id == id) else {
                return Task::none();
            };
            let host = session.ssh.as_ref().map_or_else(
                || crate::i18n::localize("本机"),
                |(request, _)| {
                    format!(
                        "{} · {}@{}:{}",
                        request.title,
                        request.endpoint.user,
                        request.endpoint.address,
                        request.endpoint.port
                    )
                },
            );
            menu.selection = None;
            menu.resource = Some(Selection {
                session: id,
                host,
                resource,
                mode: Mode::Menu,
            });
            return Task::none();
        }
        if matches!(event, Close) {
            menu.resource = None;
            return Task::none();
        }
        let Some(sel) = menu.resource.as_mut() else {
            return Task::none();
        };
        if Some(sel.session) != current {
            menu.resource = None;
            return Task::none();
        }
        let action = match event {
            Copy => {
                let name = sel.resource.name().to_owned();
                menu.resource = None;
                return iced::clipboard::write(name);
            }
            ResourceChoose(action)
                if matches!(sel.mode, Mode::Menu) && sel.resource.actions().contains(&action) =>
            {
                if action != ResourceAction::Details {
                    sel.mode = Mode::Confirm(action);
                    return Task::none();
                }
                action
            }
            Confirm => {
                let Mode::Confirm(action) = sel.mode else {
                    return Task::none();
                };
                action
            }
            ResourceDone(request, result) if request == menu.request => {
                let Mode::Pending(action) = sel.mode else {
                    return Task::none();
                };
                let refresh = result.is_ok() && action != ResourceAction::Details;
                sel.mode = Mode::Result(action, result);
                if refresh {
                    self.monitor.invalidate_services();
                    return self.refresh_monitor(active);
                }
                return Task::none();
            }
            _ => return Task::none(),
        };
        let Some(session) = self.sessions.iter().find(|s| s.terminal.id == sel.session) else {
            menu.resource = None;
            return Task::none();
        };
        let target = match &session.ssh {
            None => Target::Local,
            Some((request, ssh)) => {
                let Some(socket) = ssh.monitor_socket().filter(|_| !ssh.pending) else {
                    sel.mode = Mode::Result(action, Err("当前 SSH 会话没有可用的共享通道".into()));
                    return Task::none();
                };
                Target::Remote {
                    socket,
                    endpoint: request.endpoint.clone(),
                }
            }
        };
        let resource = sel.resource.clone();
        sel.mode = Mode::Pending(action);
        menu.request = menu.request.wrapping_add(1);
        let request = menu.request;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || target.resource_action(&resource, action))
                    .await
                    .unwrap_or_else(|_| Err("操作未确认成功".into()))
            },
            move |result| msg(ResourceDone(request, result)),
        )
    }
}

pub(super) fn overlay(at: Point, sel: &Selection) -> Element<'static, Message> {
    if !matches!(sel.mode, Mode::Menu) {
        return dialog(sel);
    }
    use EventMessage::*;
    let resource = sel.resource.clone();
    let dismiss = mouse_area(Space::new().width(Fill).height(Fill))
        .on_press(msg(Close))
        .on_right_press(msg(Close));
    stack![
        dismiss,
        responsive(move |bounds| {
            let item = |glyph, title, event, dangerous| {
                style::control::button(
                    row![
                        icon(glyph, if dangerous { RED } else { MUTED }, 15),
                        ui_text(title)
                            .style(if dangerous { RED } else { TEXT }.text_style())
                            .width(Fill),
                    ]
                    .spacing(9)
                    .align_y(iced::Center),
                )
                .padding([5, 8])
                .width(Fill)
                .style(quiet)
                .on_press(msg(event))
            };
            let divider = || {
                container(rule::horizontal(1).style(|theme| rule::Style {
                    color: BORDER.resolve(theme),
                    radius: 0.0.into(),
                    fill_mode: rule::FillMode::Full,
                    snap: true,
                }))
                .padding([3, 5])
            };
            let mut items = column![
                container(
                    row![
                        icon(
                            if matches!(resource, MonitorResource::Interface(_)) {
                                Icon::Link
                            } else {
                                Icon::Server
                            },
                            MUTED,
                            15
                        ),
                        raw_text(resource.name().to_owned())
                            .size(12)
                            .style(MUTED.text_style())
                            .wrapping(iced::widget::text::Wrapping::None)
                            .width(Fill),
                    ]
                    .spacing(9)
                    .align_y(iced::Center)
                )
                .clip(true)
                .padding([6, 8]),
                divider(),
                item(
                    Icon::Info,
                    "查看详情",
                    ResourceChoose(ResourceAction::Details),
                    false
                ),
                item(Icon::Copy, "复制名称", Copy, false),
            ]
            .spacing(1);
            let actions = resource.actions();
            if actions.len() > 1 {
                items = items.push(divider());
            }
            for action in actions
                .iter()
                .copied()
                .filter(|a| *a != ResourceAction::Details)
            {
                let (title, glyph, dangerous) = label(&resource, action);
                items = items.push(item(glyph, title, ResourceChoose(action), dangerous));
            }
            let margin = 6.0;
            let width = 216_f32.min((bounds.width - margin * 2.0).max(0.0));
            let height = (125.0 + actions.len().saturating_sub(1) as f32 * 34.0)
                .min((bounds.height - margin * 2.0).max(0.0));
            let menu = container(scrollable(items).height(iced::Shrink))
                .width(width)
                .max_height(height)
                .padding(5)
                .style(|t| {
                    style::card(t, style::PANEL, 9).shadow(Shadow {
                        color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                        offset: Vector::new(0.0, 6.0),
                        blur_radius: 16.0,
                    })
                });
            pin(opaque(menu))
                .x(at
                    .x
                    .clamp(margin, (bounds.width - width - margin).max(margin)))
                .y(at
                    .y
                    .clamp(margin, (bounds.height - height - margin).max(margin)))
                .into()
        })
    ]
    .into()
}

fn dialog(sel: &Selection) -> Element<'static, Message> {
    let interface = matches!(sel.resource, MonitorResource::Interface(_));
    let mut body = column![
        heading(if interface {
            "网络接口"
        } else {
            "服务操作"
        }),
        raw_text(sel.host.clone()),
        raw_text(sel.resource.name().to_owned())
    ]
    .spacing(12);
    let mut footer = row![
        Space::new().width(Fill),
        button(ui_text(if matches!(sel.mode, Mode::Confirm(_)) {
            "取消"
        } else {
            "关闭"
        }))
        .style(quiet)
        .on_press(msg(EventMessage::Close))
    ]
    .spacing(8);
    match &sel.mode {
        Mode::Confirm(action) => {
            let (title, _, dangerous) = label(&sel.resource, *action);
            body = body
                .push(ui_text(format!("确认{title}？")))
                .push(ui_text(if interface {
                    "修改网络接口可能导致当前 SSH 或其他网络连接中断。"
                } else {
                    "修改服务可能影响业务或当前连接。将使用当前账户权限，不自动提权。"
                }));
            let confirm = button(ui_text(title)).on_press(msg(EventMessage::Confirm));
            footer = footer.push(if dangerous {
                confirm.style(iced::widget::button::danger)
            } else {
                confirm.style(iced::widget::button::primary)
            });
        }
        Mode::Pending(action) => {
            body = body.push(ui_text(format!(
                "{}处理中…",
                label(&sel.resource, *action).0
            )))
        }
        Mode::Result(action, result) => {
            body = body.push(ui_text(label(&sel.resource, *action).0));
            match result {
                Ok(info) => {
                    body = body.push(
                        container(
                            scrollable(
                                raw_text(info.clone())
                                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                            )
                            .height(iced::Shrink),
                        )
                        .max_height(320),
                    )
                }
                Err(error) => body = body.push(ui_text(error.clone()).style(RED.text_style())),
            }
        }
        Mode::Menu => {}
    }
    opaque(
        container(
            container(body.push(footer))
                .padding(20)
                .width(Fill)
                .max_width(490)
                .style(|t| style::card(t, style::PANEL, 11)),
        )
        .center(Fill)
        .padding(16)
        .style(|t| style::surface(t, style::SCRIM, 0)),
    )
    .into()
}
