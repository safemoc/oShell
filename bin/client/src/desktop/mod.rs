mod chrome;
mod fonts;

use iced::{
    Element, Fill, Pixels, Subscription, Task, Theme,
    animation::Animation,
    keyboard,
    time::{Duration, Instant},
    widget::{column, row, stack},
    window,
};

use crate::{
    business::{
        ai, command_templates, files,
        hosts::{self, Library},
        notes, plugins,
        settings::{self, Settings},
        sql, tasks,
        terminal::{self, Navigation, Terminals},
    },
    config, style,
};
use chrome::WindowAction;

pub(crate) fn run() -> iced::Result {
    let font = config::typography();
    fonts::configure(font.cjk_family());
    iced::application(Desktop::new, Desktop::update, Desktop::view)
        .title("oShell")
        .settings(iced::Settings {
            default_font: font.font(),
            default_text_size: Pixels(font.size),
            ..iced::Settings::default()
        })
        .theme(|desktop: &Desktop| desktop.theme.clone())
        .style(|_, theme| chrome::window_style(theme))
        .subscription(Desktop::subscription)
        .window(chrome::window_settings())
        .run()
}

struct Desktop {
    theme: Theme,
    hosts: Library,
    files: files::Files,
    commands: command_templates::Commands,
    notes: notes::Notes,
    assistant: ai::Assistant,
    terminals: Terminals,
    settings: Settings,
    page: Page,
    navigation: Animation<bool>,
    navigation_frame: Instant,
    maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Hosts,
    Terminal(u64),
    Files,
    CommandTemplates,
    Notes,
    Sql,
    Ai,
    Plugins,
    Tasks,
    Settings,
}

impl Page {
    fn terminal(self) -> Option<u64> {
        match self {
            Self::Terminal(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
enum Message {
    Hosts(hosts::Message),
    Files(files::Message),
    Commands(command_templates::Message),
    Notes(notes::Message),
    Assistant(ai::Message),
    ShowPage(Page),
    Settings(settings::Message),
    Window(WindowAction),
    WindowGeometryChanged(window::Id),
    WindowMaximized(bool),
    Terminal(terminal::Message),
    FocusSearch,
    Escape,
    ToggleNavigation,
    AnimationFrame(Instant),
    ToggleTheme,
}

impl Desktop {
    fn new() -> Self {
        Self {
            theme: style::theme(false),
            hosts: Library::new(),
            files: files::Files::default(),
            commands: command_templates::Commands::default(),
            notes: notes::Notes::default(),
            assistant: ai::Assistant::default(),
            terminals: Terminals::new(),
            settings: Settings::default(),
            page: Page::Hosts,
            navigation: style::sidebar_animation(),
            navigation_frame: Instant::now(),
            maximized: false,
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Hosts(message) => {
                return match self.hosts.update(message) {
                    hosts::Effect::Ui(task) => task.map(Message::Hosts),
                    hosts::Effect::Connect(request) => {
                        let navigation = self.terminals.open_ssh(
                            request,
                            style::is_light(&self.theme),
                            &mut self.hosts,
                        );
                        self.navigate_terminal(navigation)
                    }
                    hosts::Effect::OpenSyncSettings => {
                        self.settings
                            .update(settings::Message::Section(settings::Section::Sync));
                        self.page = Page::Settings;
                        Task::none()
                    }
                };
            }
            Message::ShowPage(page) => {
                self.page = page;
                if page == Page::Files {
                    return self.files.enter().map(Message::Files);
                }
            }
            Message::Files(message) => return self.files.update(message).map(Message::Files),
            Message::Commands(message) => {
                return self.commands.update(message).map(Message::Commands);
            }
            Message::Notes(message) => return self.notes.update(message).map(Message::Notes),
            Message::Assistant(message) => {
                return self.assistant.update(message).map(Message::Assistant);
            }
            Message::Settings(message) => self.settings.update(message),
            Message::Window(action) => return action.run(),
            Message::WindowGeometryChanged(id) => {
                return window::is_maximized(id).map(Message::WindowMaximized);
            }
            Message::WindowMaximized(maximized) => self.maximized = maximized,
            Message::Terminal(message) => {
                let (navigation, task) = self.terminals.update(
                    message,
                    self.page.terminal(),
                    style::is_light(&self.theme),
                    &mut self.hosts,
                );
                return Task::batch([
                    task.map(Message::Terminal),
                    self.navigate_terminal(navigation),
                ]);
            }
            Message::FocusSearch if self.terminals.has_prompt() => {}
            Message::FocusSearch => {
                if self.page == Page::CommandTemplates {
                    return self.commands.focus_search().map(Message::Commands);
                }
                if self.page == Page::Notes {
                    return self.notes.focus_search().map(Message::Notes);
                }
                if self.page == Page::Ai {
                    return self.assistant.focus_search().map(Message::Assistant);
                }
                if self.page == Page::Settings {
                    return self.settings.focus_search().map(Message::Settings);
                }
                self.page = Page::Hosts;
                if !self.hosts.dialog_open() {
                    return self.hosts.focus_search().map(Message::Hosts);
                }
            }
            Message::Escape if self.terminals.has_prompt() => {
                return self.update(Message::Terminal(terminal::Message::CancelSshPrompt));
            }
            Message::Escape if self.page == Page::Hosts => self.hosts.dismiss(),
            Message::Escape if self.page == Page::CommandTemplates => self.commands.dismiss(),
            Message::Escape if self.page == Page::Notes => self.notes.dismiss(),
            Message::Escape if self.page == Page::Ai => self.assistant.dismiss(),
            Message::Escape if self.page == Page::Settings => {
                self.settings.update(settings::Message::Back)
            }
            Message::ToggleNavigation => {
                self.navigation_frame = Instant::now();
                self.navigation
                    .go_mut(!self.navigation.value(), self.navigation_frame);
            }
            Message::AnimationFrame(at) => {
                self.navigation_frame = self.navigation_frame.max(at);
                self.hosts.advance_animations(at);
            }
            Message::ToggleTheme => {
                let light = !style::is_light(&self.theme);
                self.theme = style::theme(light);
                self.terminals.set_theme(light);
            }
            Message::Escape => {}
        }
        Task::none()
    }

    fn navigate_terminal(&mut self, navigation: Navigation) -> Task<Message> {
        match navigation {
            Navigation::Select(id) => {
                if let Some(focus) = self.terminals.focus(id) {
                    self.page = Page::Terminal(id);
                    return Task::batch([
                        focus.map(Message::Terminal),
                        self.terminals
                            .refresh_monitor(Some(id))
                            .map(Message::Terminal),
                    ]);
                }
            }
            Navigation::Hosts => self.page = Page::Hosts,
            Navigation::Stay => {}
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            self.terminals
                .subscription(self.page.terminal())
                .map(Message::Terminal),
        ];
        if cfg!(target_os = "linux") {
            subscriptions.push(window::events().filter_map(|(id, event)| match event {
                window::Event::Opened { .. } | window::Event::Resized(_) => {
                    Some(Message::WindowGeometryChanged(id))
                }
                _ => None,
            }));
        }
        if self.navigation.is_animating(self.navigation_frame)
            || (self.page == Page::Hosts && self.hosts.animations_running())
        {
            subscriptions
                .push(iced::time::every(Duration::from_millis(16)).map(Message::AnimationFrame));
        }
        if !matches!(self.page, Page::Terminal(_)) || self.terminals.has_prompt() {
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
        let light = style::is_light(&self.theme);
        let mut layout = column![chrome::titlebar(self.page)]
            .width(Fill)
            .height(Fill);
        let footer = chrome::footer(self.hosts.counts(), self.terminals.count(), light);

        if let Some(error) = self.terminals.error_view() {
            layout = layout.push(error.map(Message::Terminal));
        }
        let page = match self.page {
            Page::Hosts => self.hosts.view().map(Message::Hosts),
            Page::Settings => self.settings.view().map(Message::Settings),
            Page::Terminal(id) => self.terminals.view(id).map_or_else(
                || self.hosts.view().map(Message::Hosts),
                |terminal| terminal.map(Message::Terminal),
            ),
            Page::Files => self
                .files
                .view(
                    self.hosts
                        .file_hosts()
                        .map(|(id, name)| files::HostChoice {
                            id,
                            name: name.to_owned(),
                        })
                        .collect(),
                )
                .map(Message::Files),
            Page::CommandTemplates => self.commands.view().map(Message::Commands),
            Page::Notes => self.notes.view().map(Message::Notes),
            Page::Sql => sql::view(),
            Page::Ai => self.assistant.view().map(Message::Assistant),
            Page::Plugins => plugins::view(),
            Page::Tasks => tasks::view(),
        };
        let body = column![page].width(Fill).height(Fill);
        let shell = chrome::window_frame(
            layout
                .push(
                    row![
                        chrome::navigation(
                            self.page,
                            self.navigation.value(),
                            self.navigation.interpolate(0.0, 1.0, self.navigation_frame),
                            self.terminals.count(),
                        ),
                        body,
                    ]
                    .height(Fill),
                )
                .push(footer)
                .into(),
            light,
        );
        let shell = if let Some(prompt) = self.terminals.prompt_view() {
            stack![shell, prompt.map(Message::Terminal)].into()
        } else {
            shell
        };
        chrome::window_surface(shell, self.maximized)
    }
}
