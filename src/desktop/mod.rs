pub(crate) mod askpass;
mod chrome;
mod ssh_prompt;
pub(crate) mod style;
mod terminal;

use std::time::Duration;

use iced::{
    Element, Fill, Size, Subscription, Task, Theme, keyboard,
    widget::{Space, button, column, container, row, scrollable, sensor, stack, text},
};
use iced_term::{BackendCommand, Command, Event, Terminal, TerminalView, actions::Action};

use crate::{
    hosts::{self, ConnectionResult, Library, Request, credentials::Secret},
    settings::{self, Settings},
};
use chrome::WindowAction;
use style::{RED, SIDEBAR, SMALL_TEXT_SIZE, quiet, selected};
use terminal::SshSession;

pub(crate) fn run() -> iced::Result {
    iced::application(Desktop::new, Desktop::update, Desktop::view)
        .title("oShell")
        .default_font(style::UI_FONT)
        .theme(|desktop: &Desktop| desktop.theme.clone())
        .subscription(Desktop::subscription)
        .window(iced::window::Settings {
            size: Size::new(1120.0, 760.0),
            min_size: Some(Size::new(720.0, 460.0)),
            decorations: false,
            ..iced::window::Settings::default()
        })
        .run()
}

struct Desktop {
    theme: Theme,
    hosts: Library,
    terminals: Vec<Session>,
    settings: Settings,
    page: Page,
    next_id: u64,
    navigation_expanded: bool,
    monitor_visible: bool,
    terminal_error: Option<String>,
    ssh_prompt: Option<ssh_prompt::Pending>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Hosts,
    Settings,
    Terminal(u64),
}

struct Session {
    terminal: Terminal,
    title: String,
    ssh: Option<SshSession>,
}

#[derive(Debug, Clone)]
enum Message {
    Hosts(hosts::Message),
    ShowHosts,
    ShowSettings,
    Settings(settings::Message),
    Window(WindowAction),
    OpenTerminal,
    SelectTerminal(u64),
    CloseTerminal(u64),
    TerminalEvent(Event),
    CheckConnections,
    EditSshInput(Secret),
    ConfirmSshPrompt,
    CancelSshPrompt,
    FocusSearch,
    Escape,
    ToggleNavigation,
    ToggleTheme,
    ToggleMonitor,
    DismissTerminalError,
}

impl Desktop {
    fn new() -> Self {
        Self {
            theme: style::theme(false),
            hosts: Library::new(),
            terminals: Vec::new(),
            settings: Settings::default(),
            page: Page::Hosts,
            next_id: 1,
            navigation_expanded: false,
            monitor_visible: false,
            terminal_error: None,
            ssh_prompt: None,
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Hosts(message) => {
                return match self.hosts.update(message) {
                    hosts::Effect::Ui(task) => task.map(Message::Hosts),
                    hosts::Effect::Connect(request) => self.open_ssh(request),
                };
            }
            Message::ShowHosts => self.page = Page::Hosts,
            Message::ShowSettings => self.page = Page::Settings,
            Message::Settings(message) => self.settings.update(message),
            Message::Window(action) => return action.run(),
            Message::OpenTerminal => match terminal::open_local(self.next_id) {
                Ok(terminal) => {
                    let title = format!("本地 {}", self.next_id);
                    return self.add_terminal(terminal, title, None);
                }
                Err(error) => self.terminal_error = Some(format!("无法打开本地终端。{error}")),
            },
            Message::SelectTerminal(id) => return self.select_terminal(id),
            Message::CloseTerminal(id) => return self.close_terminal(id, true),
            Message::TerminalEvent(Event::BackendCall(id, command)) => {
                if let Some(session) = self
                    .terminals
                    .iter_mut()
                    .find(|session| session.terminal.id == id)
                    && session.terminal.handle(Command::ProxyToBackend(command)) == Action::Shutdown
                {
                    return self.close_terminal(id, false);
                }
            }
            Message::CheckConnections => return self.check_connections(),
            Message::EditSshInput(input) => {
                if let Some(prompt) = &mut self.ssh_prompt {
                    prompt.input = input;
                }
            }
            Message::ConfirmSshPrompt => {
                if self
                    .ssh_prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.input.valid())
                    && let Some(pending) = self.ssh_prompt.take()
                {
                    let value = match pending.prompt.kind {
                        askpass::PromptKind::HostKey { fingerprint, .. } => {
                            Secret::new(fingerprint)
                        }
                        askpass::PromptKind::Input(_) => pending.input,
                    };
                    let _ = pending.prompt.reply.send(value);
                    if let Page::Terminal(id) = self.page {
                        return self.select_terminal(id);
                    }
                }
            }
            Message::CancelSshPrompt => {
                if let Some(prompt) = self.ssh_prompt.take() {
                    return self.close_terminal(prompt.session, true);
                }
            }
            Message::FocusSearch if self.ssh_prompt.is_some() => {}
            Message::FocusSearch => {
                if self.page == Page::Settings {
                    return self.settings.focus_search().map(Message::Settings);
                }
                self.page = Page::Hosts;
                if !self.hosts.dialog_open() {
                    return self.hosts.focus_search().map(Message::Hosts);
                }
            }
            Message::Escape if self.ssh_prompt.is_some() => {
                return self.update(Message::CancelSshPrompt);
            }
            Message::Escape if self.page == Page::Hosts => self.hosts.dismiss(),
            Message::Escape if self.page == Page::Settings => {
                self.settings.update(settings::Message::Back)
            }
            Message::ToggleNavigation => self.navigation_expanded = !self.navigation_expanded,
            Message::ToggleTheme => {
                let light = !style::is_light(&self.theme);
                self.theme = style::theme(light);
                for session in &mut self.terminals {
                    session.terminal.handle(Command::ChangeTheme(Box::new(
                        terminal::color_palette(light),
                    )));
                }
            }
            Message::ToggleMonitor => self.monitor_visible = !self.monitor_visible,
            Message::DismissTerminalError => self.terminal_error = None,
            Message::Escape => {}
        }
        Task::none()
    }

    fn check_connections(&mut self) -> Task<Message> {
        let mut focus = false;
        for session in &mut self.terminals {
            if let Some(ssh) = &mut session.ssh {
                if let Some(result) = ssh.observe(false, false) {
                    self.hosts.record(&ssh.request, result);
                }
                if self.ssh_prompt.is_none()
                    && let Some(prompt) = ssh.next_prompt()
                {
                    focus = matches!(prompt.kind, askpass::PromptKind::Input(_));
                    self.ssh_prompt = Some(ssh_prompt::Pending {
                        session: session.terminal.id,
                        host: ssh.request.endpoint.address.clone(),
                        prompt,
                        input: Secret::default(),
                    });
                }
            }
        }
        if focus {
            iced::widget::operation::focus(iced::widget::Id::new(ssh_prompt::INPUT_ID))
        } else {
            Task::none()
        }
    }

    fn open_ssh(&mut self, request: Box<Request>) -> Task<Message> {
        match SshSession::open(self.next_id, request) {
            Ok((terminal, ssh)) => {
                self.add_terminal(terminal, ssh.request.title.clone(), Some(ssh))
            }
            Err((request, error)) => {
                let error = format!("无法启动系统 OpenSSH。{error}");
                self.hosts
                    .record(&request, ConnectionResult::Failed(error.clone()));
                if !request.test {
                    self.terminal_error = Some(error);
                }
                Task::none()
            }
        }
    }

    fn add_terminal(
        &mut self,
        mut terminal: Terminal,
        title: String,
        ssh: Option<SshSession>,
    ) -> Task<Message> {
        let id = terminal.id;
        if style::is_light(&self.theme) {
            terminal.handle(Command::ChangeTheme(Box::new(terminal::color_palette(
                true,
            ))));
        }
        self.next_id += 1;
        self.terminal_error = None;
        self.terminals.push(Session {
            terminal,
            title,
            ssh,
        });
        self.select_terminal(id)
    }

    fn select_terminal(&mut self, id: u64) -> Task<Message> {
        if let Some(session) = self
            .terminals
            .iter()
            .find(|session| session.terminal.id == id)
        {
            self.page = Page::Terminal(id);
            return TerminalView::focus(session.terminal.widget_id().clone());
        }
        Task::none()
    }

    fn close_terminal(&mut self, id: u64, cancelled: bool) -> Task<Message> {
        let Some(index) = self
            .terminals
            .iter()
            .position(|session| session.terminal.id == id)
        else {
            return Task::none();
        };
        if self
            .ssh_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.session == id)
        {
            self.ssh_prompt = None;
        }
        let Session {
            terminal, mut ssh, ..
        } = self.terminals.remove(index);
        let mut return_to_hosts = false;
        if let Some(ssh) = &mut ssh {
            return_to_hosts = ssh.request.test;
            if let Some(result) = ssh.observe(true, cancelled) {
                if let ConnectionResult::Failed(error) = &result
                    && !ssh.request.test
                {
                    self.terminal_error = Some(error.clone());
                    return_to_hosts = true;
                }
                self.hosts.record(&ssh.request, result);
            }
        }
        drop(terminal);
        if self.page == Page::Terminal(id) {
            self.page = Page::Hosts;
            let neighbor = self.terminals.get(index).or_else(|| self.terminals.last());
            if !return_to_hosts && let Some(neighbor) = neighbor {
                return self.select_terminal(neighbor.terminal.id);
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = self
            .terminals
            .iter()
            .map(|session| session.terminal.subscription().map(Message::TerminalEvent))
            .collect::<Vec<_>>();
        if self
            .terminals
            .iter()
            .any(|session| session.ssh.as_ref().is_some_and(|ssh| ssh.pending))
        {
            subscriptions.push(
                iced::time::every(Duration::from_millis(200)).map(|_| Message::CheckConnections),
            );
        }
        if !matches!(self.page, Page::Terminal(_)) || self.ssh_prompt.is_some() {
            subscriptions.push(iced::event::listen_with(|event, _, _| match event {
                iced::Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(keyboard::key::Named::Escape),
                    ..
                }) => Some(Message::Escape),
                iced::Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Character(key),
                    modifiers,
                    ..
                }) if modifiers.command() && key.eq_ignore_ascii_case("k") => {
                    Some(Message::FocusSearch)
                }
                _ => None,
            }));
        }
        Subscription::batch(subscriptions)
    }

    fn view(&self) -> Element<'_, Message> {
        let mut layout = column![chrome::titlebar(self.page)]
            .width(Fill)
            .height(Fill);
        if let Some(error) = &self.terminal_error {
            layout = layout.push(
                container(
                    row![
                        text(error).style(RED.text_style()).size(13).width(Fill),
                        button(text("关闭").size(SMALL_TEXT_SIZE))
                            .style(button::text)
                            .on_press(Message::DismissTerminalError),
                    ]
                    .align_y(iced::Center)
                    .spacing(8),
                )
                .width(Fill)
                .padding([5, 16])
                .style(|theme| style::surface(theme, SIDEBAR, 0)),
            );
        }
        let page = match self.page {
            Page::Hosts => self.hosts.view().map(Message::Hosts),
            Page::Settings => self.settings.view().map(Message::Settings),
            Page::Terminal(id) => match self
                .terminals
                .iter()
                .find(|session| session.terminal.id == id)
            {
                Some(session) => self.terminal_workspace(session),
                None => self.hosts.view().map(Message::Hosts),
            },
        };
        let mut body = column![].width(Fill).height(Fill);
        if !self.terminals.is_empty() {
            body = body.push(self.tabs());
        }
        let shell = chrome::resizable(
            layout
                .push(
                    row![
                        chrome::navigation(self.page, self.navigation_expanded),
                        body.push(page),
                    ]
                    .height(Fill),
                )
                .push(chrome::footer(
                    self.hosts.counts(),
                    self.terminals.len(),
                    style::is_light(&self.theme),
                ))
                .into(),
        );
        if let Some(prompt) = &self.ssh_prompt {
            stack![shell, prompt.view()].into()
        } else {
            shell
        }
    }

    fn terminal_workspace<'a>(&self, session: &'a Session) -> Element<'a, Message> {
        let terminal = if self.ssh_prompt.is_some() {
            Space::new().width(Fill).height(Fill).into()
        } else {
            self.terminal_view(&session.terminal)
        };
        let mut workspace = row![terminal].height(Fill);
        if self.monitor_visible {
            workspace = workspace.push(
                container(
                    column![text("监控").size(17), text("等待监控数据").size(13)].spacing(10),
                )
                .padding(14)
                .width(180)
                .height(Fill)
                .style(container::rounded_box),
            );
        }
        column![]
            .push(
                container(
                    row![
                        text(&session.title).size(SMALL_TEXT_SIZE).width(Fill),
                        button(text("监控").size(SMALL_TEXT_SIZE))
                            .style(button::text)
                            .on_press(Message::ToggleMonitor),
                    ]
                    .align_y(iced::Center),
                )
                .padding([2, 12]),
            )
            .push(workspace)
            .into()
    }

    fn tabs(&self) -> Element<'_, Message> {
        let items = self
            .terminals
            .iter()
            .fold(row![].spacing(6), |tabs, session| {
                let id = session.terminal.id;
                let style = if self.page == Page::Terminal(id) {
                    selected
                } else {
                    quiet
                };
                let mut label = session.title.chars().take(24).collect::<String>();
                if session.title.chars().count() > 24 {
                    label.push('…');
                }
                tabs.push(
                    row![
                        button(text(label).size(SMALL_TEXT_SIZE))
                            .style(style)
                            .on_press(Message::SelectTerminal(id)),
                        button("×")
                            .style(button::text)
                            .padding([4, 6])
                            .on_press(Message::CloseTerminal(id)),
                    ]
                    .align_y(iced::Center),
                )
            });
        container(
            scrollable(items)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(3).scroller_width(3),
                ))
                .width(Fill),
        )
        .padding([5, 8])
        .style(|theme| style::surface(theme, SIDEBAR, 0))
        .into()
    }

    fn terminal_view<'a>(&self, terminal: &'a Terminal) -> Element<'a, Message> {
        let id = terminal.id;
        // The widget can retain its last layout size across a tab switch.
        sensor(TerminalView::show(terminal).map(Message::TerminalEvent))
            .key(id)
            .on_show(move |size| {
                Message::TerminalEvent(Event::BackendCall(
                    id,
                    BackendCommand::Resize(Some(size), None),
                ))
            })
            .into()
    }
}
