#[path = "resource_menu.rs"]
mod resource_menu;
use super::{Message, Terminals, monitor};
use crate::{
    style::{self, BORDER, Icon, MUTED, RED, TEXT, heading, icon, quiet, raw_text, ui_text},
    system::terminal::metrics::{MonitorResource, Process, ProcessAction, ResourceAction, Target},
};
use iced::{
    Color, Element, Event, Fill, Point, Rectangle, Renderer, Shadow, Task, Theme, Vector, mouse,
    widget::{
        Space, button, canvas, column, container, mouse_area, opaque, pin, responsive, row, rule,
        scrollable, stack,
    },
};

#[derive(Debug, Clone)]
pub(crate) enum EventMessage {
    Position(Point),
    Open(u64, Process, Option<f32>),
    More,
    OpenResource(u64, MonitorResource),
    ResourceChoose(ResourceAction),
    ResourceDone(u64, Result<String, String>),
    Copy,
    Choose(ProcessAction),
    Confirm,
    Done(u64, Result<String, String>),
    Close,
}

enum Mode {
    Menu(bool),
    Confirm(ProcessAction),
    Pending(ProcessAction),
    Result(ProcessAction, Result<String, String>),
}

struct Selection {
    session: u64,
    host: String,
    process: Process,
    cpu: Option<f32>,
    mode: Mode,
}

#[derive(Default)]
pub(super) struct Menu {
    position: Point,
    selection: Option<Selection>,
    request: u64,
    resource: Option<resource_menu::Selection>,
}

fn msg(event: EventMessage) -> Message {
    Message::ProcessMenu(event)
}

impl Terminals {
    pub(crate) fn dismiss_process_menu(&mut self) -> bool {
        let process = self.process_menu.selection.take().is_some();
        let resource = self.process_menu.resource.take().is_some();
        process || resource
    }

    pub(super) fn process_event(
        &mut self,
        event: EventMessage,
        active: Option<u64>,
    ) -> Task<Message> {
        use EventMessage::*;
        let current = self.monitor_target(active);
        if !self.monitor_open() || self.ssh_prompt.is_some() {
            self.dismiss_process_menu();
            return Task::none();
        }
        if matches!(
            event,
            OpenResource(..) | ResourceChoose(_) | ResourceDone(..)
        ) || (self.process_menu.resource.is_some() && matches!(event, Copy | Confirm | Close))
        {
            return self.resource_event(event, active, current);
        }
        let menu = &mut self.process_menu;
        match event {
            Position(point) => menu.position = point,
            Open(id, process, cpu) if Some(id) == current => {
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
                menu.resource = None;
                menu.selection = Some(Selection {
                    session: id,
                    host,
                    process,
                    cpu,
                    mode: Mode::Menu(false),
                });
            }
            Close => menu.selection = None,
            _ => {
                let Some(sel) = menu.selection.as_mut() else {
                    return Task::none();
                };
                if Some(sel.session) != current {
                    menu.selection = None;
                    return Task::none();
                }
                let action = match event {
                    More => {
                        sel.mode = Mode::Menu(true);
                        return Task::none();
                    }
                    Copy => {
                        let pid = sel.process.pid;
                        menu.selection = None;
                        return iced::clipboard::write(pid.to_string());
                    }
                    Choose(action) if matches!(sel.mode, Mode::Menu(_)) => {
                        if matches!(action, ProcessAction::Terminate | ProcessAction::Kill) {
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
                    Done(request, result) if request == menu.request => {
                        let Mode::Pending(action) = sel.mode else {
                            return Task::none();
                        };
                        if result.is_ok() && action != ProcessAction::Details {
                            menu.selection = None;
                            return self.refresh_monitor(active);
                        }
                        sel.mode = Mode::Result(action, result);
                        return Task::none();
                    }
                    _ => return Task::none(),
                };
                let Some(session) = self.sessions.iter().find(|s| s.terminal.id == sel.session)
                else {
                    menu.selection = None;
                    return Task::none();
                };
                let target = match &session.ssh {
                    None => Target::Local,
                    Some((request, ssh)) => {
                        let Some(socket) = ssh.monitor_socket().filter(|_| !ssh.pending) else {
                            sel.mode =
                                Mode::Result(action, Err("当前 SSH 会话没有可用的共享通道".into()));
                            return Task::none();
                        };
                        Target::Remote {
                            socket,
                            endpoint: request.endpoint.clone(),
                        }
                    }
                };
                let (pid, start) = (sel.process.pid, sel.process.start);
                sel.mode = Mode::Pending(action);
                menu.request = menu.request.wrapping_add(1);
                let request = menu.request;
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            target.process_action(pid, start, action)
                        })
                        .await
                        .unwrap_or_else(|_| Err("进程操作失败，请检查连接和系统支持。".into()))
                    },
                    move |result| msg(Done(request, result)),
                );
            }
        }
        Task::none()
    }

    pub(super) fn process_layer<'a, M: 'a>(
        &self,
        content: Element<'a, M>,
        id: u64,
        map: fn(Message) -> M,
    ) -> Element<'a, M> {
        if !self.monitor_open() {
            return content;
        }
        let base = stack![
            content,
            Element::from(canvas(PositionCapture).width(Fill).height(Fill)).map(map)
        ];
        if let Some(sel) = self
            .process_menu
            .resource
            .as_ref()
            .filter(|s| Some(s.session) == self.monitor_target(Some(id)))
        {
            return base
                .push(resource_menu::overlay(self.process_menu.position, sel).map(map))
                .into();
        }
        let Some(sel) = self
            .process_menu
            .selection
            .as_ref()
            .filter(|s| Some(s.session) == self.monitor_target(Some(id)))
        else {
            return base.into();
        };
        let overlay = match &sel.mode {
            Mode::Menu(more) => context(self.process_menu.position, *more, &sel.process),
            _ => dialog(sel),
        };
        base.push(overlay.map(map)).into()
    }
}

struct PositionCapture;
impl canvas::Program<Message> for PositionCapture {
    type State = ();
    fn update(
        &self,
        _: &mut (),
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
        ) {
            return Some(canvas::Action::publish(msg(EventMessage::Position(
                cursor.position_in(bounds)?,
            ))));
        }
        None
    }
    fn draw(
        &self,
        _: &(),
        _: &Renderer,
        _: &Theme,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        vec![]
    }
}

fn context(at: Point, more: bool, process: &Process) -> Element<'static, Message> {
    use EventMessage::*;
    use ProcessAction::*;
    let pid = process.pid;
    let name = process.name.clone();
    let dismiss = mouse_area(Space::new().width(Fill).height(Fill))
        .on_press(msg(Close))
        .on_right_press(msg(Close));
    stack![
        dismiss,
        responsive(move |bounds| {
            let item = |glyph, label: &'static str, event, dangerous: bool, more: bool| {
                let color = if dangerous { RED } else { TEXT };
                let mut line = row![
                    icon(glyph, if dangerous { RED } else { MUTED }, 15),
                    ui_text(label).style(color.text_style()).width(Fill),
                ]
                .spacing(9)
                .align_y(iced::Center);
                if more {
                    line = line.push(icon(Icon::Chevron, MUTED, 13));
                }
                style::control::button(line)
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
                        icon(Icon::Activity, MUTED, 15),
                        raw_text(format!("{name} · {pid}"))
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
                item(Icon::Info, "查看详情", Choose(Details), false, false),
                item(Icon::Copy, "复制 PID", Copy, false, false),
            ]
            .spacing(1);
            if pid > 1 {
                items = items.push(divider()).push(item(
                    Icon::Close,
                    "结束进程",
                    Choose(Terminate),
                    true,
                    false,
                ));
                if more {
                    items = items
                        .push(item(Icon::Pause, "暂停", Choose(Stop), false, false))
                        .push(item(Icon::Play, "继续", Choose(Resume), false, false))
                        .push(item(Icon::Trash, "强制结束", Choose(Kill), true, false));
                } else {
                    items = items.push(item(Icon::More, "更多操作", More, false, true));
                }
            }
            let margin = 6.0;
            let width = 216_f32.min((bounds.width - margin * 2.0).max(0.0));
            let height =
                (if more { 288_f32 } else { 216_f32 }).min((bounds.height - margin * 2.0).max(0.0));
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
    use ProcessAction::*;
    let p = &sel.process;
    let title = match sel.mode {
        Mode::Confirm(Kill) => "强制结束进程？",
        Mode::Confirm(_) => "结束进程？",
        Mode::Pending(Details) | Mode::Result(Details, _) => "进程详情",
        _ => "进程操作",
    };
    let mut body = column![
        heading(title),
        raw_text(sel.host.clone()),
        raw_text(format!("{}   ·   PID {}", p.name, p.pid))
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
            let force = *action == Kill;
            body = body.push(ui_text(if force {
                "将发送 SIGKILL，进程无法保存未写入的数据。"
            } else {
                "将发送 SIGTERM，请求进程清理资源后退出。"
            }));
            footer = footer.push(
                button(ui_text(if force {
                    "强制结束"
                } else {
                    "结束进程"
                }))
                .style(iced::widget::button::danger)
                .on_press(msg(EventMessage::Confirm)),
            );
        }
        Mode::Pending(_) => body = body.push(ui_text("处理中…")),
        Mode::Result(_, Err(error)) => body = body.push(ui_text(error.clone())),
        Mode::Result(Details, Ok(info)) => {
            let mut fields = info.split_whitespace();
            let mut details = column![raw_text(format!(
                "CPU  {}      RSS  {}",
                monitor::percent_label(sel.cpu),
                monitor::size(p.memory as f64)
            ))]
            .spacing(8);
            for label in ["用户", "父进程 PID", "进程状态", "运行时长"] {
                details = details.push(row![
                    ui_text(label).width(116),
                    raw_text(fields.next().unwrap_or("—"))
                ]);
            }
            let command = fields.collect::<Vec<_>>().join(" ");
            details = details
                .push(ui_text("启动命令"))
                .push(raw_text(command).wrapping(iced::widget::text::Wrapping::WordOrGlyph));
            body = body.push(container(scrollable(details).height(iced::Shrink)).max_height(320));
        }
        _ => {}
    }
    let panel = container(body.push(footer))
        .padding(20)
        .width(Fill)
        .max_width(490)
        .style(|t| style::card(t, style::PANEL, 11));
    opaque(
        container(panel)
            .center(Fill)
            .padding(16)
            .style(|t| style::surface(t, style::SCRIM, 0)),
    )
}
