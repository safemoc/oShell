mod collection_glow;
mod completion;
mod completion_catalog;
mod monitor;
mod paste_prompt;
mod tab_strip;

use std::time::Duration;

use iced::{
    Element, Fill, Size, Subscription, Task,
    animation::Animation,
    time::Instant,
    widget::{
        Space, button, column, container, pin, row, scrollable, sensor, stack, text::Wrapping,
        tooltip,
    },
};
use iced_term::{
    AlacrittyEvent, BackendCommand, Command, Event, Terminal, TerminalView, actions::Action,
};

use super::{
    command_templates::Commands,
    hosts::{Library, Request},
    ssh_prompt,
};
use crate::{
    config::{self, MultilinePaste},
    style::{self, Icon, MUTED, RED, SIDEBAR, TEXT, icon, quiet, selected, ui_text},
    system::{
        credentials::Secret,
        ssh::{ConnectionResult, SshSession},
        terminal::{
            BashPrompt, color_palette,
            metrics::{Sample, Target},
            open_local,
        },
    },
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SplitLayout {
    #[default]
    Single,
    SideBySide,
    Stacked,
    Columns,
}

impl SplitLayout {
    fn capacity(self) -> usize {
        match self {
            Self::Single => 1,
            Self::SideBySide | Self::Stacked => 2,
            Self::Columns => 4,
        }
    }

    fn minimum(self) -> usize {
        match self {
            Self::Columns => 3,
            other => other.capacity(),
        }
    }

    fn visible(self, ordered: impl Iterator<Item = u64>, active: u64) -> Vec<u64> {
        if self == Self::Single {
            return vec![active];
        }
        let mut ids: Vec<_> = ordered.take(self.capacity()).collect();
        if !ids.contains(&active) && ids.len() >= self.capacity() {
            ids.pop();
            ids.push(active);
        }
        ids
    }
}

const SSH_INPUT_ID: &str = "ssh-auth-prompt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaneSide {
    Left,
    Right,
}

struct Pane {
    tabs: Vec<u64>,
    active: u64,
}

struct SplitPanes {
    left: Pane,
    right: Pane,
}

impl SplitPanes {
    fn pane(&self, side: PaneSide) -> &Pane {
        match side {
            PaneSide::Left => &self.left,
            PaneSide::Right => &self.right,
        }
    }

    fn pane_mut(&mut self, side: PaneSide) -> &mut Pane {
        match side {
            PaneSide::Left => &mut self.left,
            PaneSide::Right => &mut self.right,
        }
    }

    fn side_of(&self, id: u64) -> Option<PaneSide> {
        if self.left.tabs.contains(&id) {
            Some(PaneSide::Left)
        } else if self.right.tabs.contains(&id) {
            Some(PaneSide::Right)
        } else {
            None
        }
    }

    /// Moves an existing tab to the other pane. Returns whether the source pane
    /// became empty, in which case the caller collapses the split layout.
    fn move_to_pane(&mut self, id: u64, target: PaneSide) -> Option<bool> {
        let source = self.side_of(id)?;
        if source == target {
            return None;
        }
        let empty = {
            let pane = self.pane_mut(source);
            let index = pane.tabs.iter().position(|tab| *tab == id)?;
            pane.tabs.remove(index);
            if pane.active == id {
                let next = pane
                    .tabs
                    .get(index)
                    .or_else(|| index.checked_sub(1).and_then(|index| pane.tabs.get(index)));
                if let Some(next) = next {
                    pane.active = *next;
                }
            }
            pane.tabs.is_empty()
        };
        let pane = self.pane_mut(target);
        pane.tabs.push(id);
        pane.active = id;
        Some(empty)
    }
}

struct SessionPrompt {
    session: u64,
    host: String,
    pending: ssh_prompt::Pending,
}

pub(crate) struct Terminals {
    sessions: Vec<Session>,
    layout: SplitLayout,
    split_panes: Option<SplitPanes>,
    highlights: std::sync::Arc<super::terminal_highlights::Plan>,
    next_id: u64,
    last_selected: Option<u64>,
    monitor_visibility: Animation<bool>,
    monitor_frame: Instant,
    catalog: completion_catalog::Catalog,
    path_scan_started: bool,
    monitor: monitor::Monitor,
    terminal_error: Option<String>,
    ssh_prompt: Option<SessionPrompt>,
    context_menu: Option<(u64, iced::Point, Size)>,
    paste_policy: MultilinePaste,
    paste_generation: u64,
    pending_paste: Option<paste_prompt::Pending>,
}

struct Session {
    terminal: Terminal,
    title: String,
    surface_seen: bool,
    prompt_hook: Option<BashPrompt>,
    line: completion::Line,
    completion_refresh_queued: bool,
    ssh: Option<(Box<Request>, SshSession)>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    OpenWorkspace,
    Open,
    OpenInPane(PaneSide),
    Select(u64),
    Split(SplitLayout),
    MoveTab {
        id: u64,
        before: Option<u64>,
    },
    MoveTabToPane {
        id: u64,
        side: PaneSide,
    },
    Close(u64),
    TerminalEvent(Event),
    InsertCompletion(u64, Option<String>),
    LoadedExecutables(std::collections::BTreeSet<String>),
    SyncCompletion(u64),
    SurfaceReady(u64, Size),
    Latest(u64),
    CheckConnections,
    EditSshInput(Secret),
    ConfirmSshPrompt,
    CancelSshPrompt,
    ToggleMonitor,
    RefreshMonitor,
    ToggleMonitorCollection,
    SelectMonitorTab(monitor::Tab),
    SortMonitorProcesses(monitor::ProcessSort),
    MonitorSample {
        id: u64,
        request: u64,
        result: Result<Sample, String>,
    },
    DismissTerminalError,
    ContextCopy(u64),
    ContextPaste(u64),
    ContextPasteRead(u64, u64, Option<Secret>),
    RememberPaste(bool),
    ResolvePaste(bool),
    ContextClear(u64),
}

pub(crate) enum Navigation {
    Stay,
    Select(u64),
    Hosts,
}

impl Terminals {
    pub(crate) fn new() -> Self {
        Self {
            sessions: Vec::new(),
            layout: SplitLayout::default(),
            split_panes: None,
            highlights: std::sync::Arc::new(
                super::terminal_highlights::Plan::compile(&config::terminal_highlights())
                    .unwrap_or_default(),
            ),
            next_id: 1,
            last_selected: None,
            monitor_visibility: style::sidebar_animation(),
            monitor_frame: Instant::now(),
            catalog: completion_catalog::Catalog::default(),
            path_scan_started: false,
            monitor: monitor::Monitor::default(),
            terminal_error: None,
            ssh_prompt: None,
            context_menu: None,
            paste_policy: config::multiline_paste(),
            paste_generation: 0,
            pending_paste: None,
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.sessions.len()
    }

    pub(crate) fn has_paste_prompt(&self) -> bool {
        self.pending_paste.is_some()
    }

    pub(crate) fn discard_paste(&mut self) {
        self.pending_paste = None;
        self.paste_generation = self.paste_generation.wrapping_add(1);
    }

    pub(crate) fn paste_policy(&self) -> MultilinePaste {
        self.paste_policy
    }

    pub(crate) fn apply_saved_paste_policy(&mut self, policy: MultilinePaste) {
        self.discard_paste();
        self.paste_policy = policy;
    }

    pub(crate) fn set_paste_policy(&mut self, policy: MultilinePaste) {
        match config::save_multiline_paste(policy) {
            Ok(()) => self.paste_policy = policy,
            Err(_) => self.terminal_error = Some("无法保存粘贴设置，本次选择不会被记住。".into()),
        }
    }

    pub(crate) fn paste_prompt_view(&self) -> Option<Element<'_, Message>> {
        self.pending_paste.as_ref().map(paste_prompt::Pending::view)
    }

    pub(crate) fn command_target(&self) -> Option<(u64, String)> {
        let id = self.last_selected?;
        self.sessions
            .iter()
            .find(|s| s.terminal.id == id && s.prompt_hook.is_some() && s.line.entered().is_some())
            .map(|s| (id, s.title.clone()))
    }

    pub(crate) fn open_command_terminal(&mut self, light: bool) -> Navigation {
        self.open_local(light)
    }

    pub(crate) fn send_template(&mut self, id: u64, value: &Secret, execute: bool) -> bool {
        if self.ssh_prompt.is_some() || self.pending_paste.is_some() {
            return false;
        }
        let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id) else {
            return false;
        };
        if session.prompt_hook.is_none()
            || session.line.entered() != Some("")
            || session.terminal.completion_anchor("").is_none()
        {
            return false;
        }
        let mut input = session.terminal.clipboard_input(value.expose());
        if input.is_empty() {
            return false;
        }
        if execute {
            input.push(b'\r');
        }
        session.line.reset();
        session
            .terminal
            .handle(Command::ProxyToBackend(BackendCommand::Write(input)));
        true
    }

    pub(crate) fn template_unavailable(&mut self) {
        self.terminal_error =
            Some("终端不在可写入的空白本地 Bash 提示符；命令没有发送。可以复制后手动使用。".into());
    }

    fn paste_text(&mut self, id: u64, text: Secret) {
        if let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id) {
            let input = session.terminal.clipboard_input(text.expose());
            if !input.is_empty() {
                session.line.wrote(&input);
                session
                    .terminal
                    .handle(Command::ProxyToBackend(BackendCommand::Write(input)));
            }
        }
    }

    pub(crate) fn has_prompt(&self) -> bool {
        self.ssh_prompt.is_some()
    }

    pub(crate) fn update(
        &mut self,
        message: Message,
        active: Option<u64>,
        light: bool,
        hosts: &mut Library,
        commands: &Commands,
    ) -> (Navigation, Task<Message>) {
        let path_scan = if matches!(
            message,
            Message::Open | Message::OpenWorkspace | Message::OpenInPane(_) | Message::Split(_)
        ) && !std::mem::replace(&mut self.path_scan_started, true)
        {
            Task::perform(
                async {
                    tokio::task::spawn_blocking(completion_catalog::executables)
                        .await
                        .unwrap_or_default()
                },
                Message::LoadedExecutables,
            )
        } else {
            Task::none()
        };

        if self
            .context_menu
            .is_some_and(|(id, _, _)| Some(id) != active)
            || matches!(
                &message,
                Message::Select(_)
                    | Message::Open
                    | Message::OpenWorkspace
                    | Message::OpenInPane(_)
                    | Message::MoveTabToPane { .. }
                    | Message::Close(_)
                    | Message::Split(_)
            )
        {
            self.context_menu = None;
        }
        if self
            .pending_paste
            .as_ref()
            .is_some_and(|p| active != Some(p.id))
            || matches!(
                &message,
                Message::Select(_)
                    | Message::Open
                    | Message::OpenWorkspace
                    | Message::OpenInPane(_)
                    | Message::MoveTabToPane { .. }
                    | Message::Close(_)
                    | Message::Split(_)
            )
        {
            self.discard_paste();
        }
        if self.pending_paste.is_some()
            && matches!(
                &message,
                Message::TerminalEvent(Event::Complete(_)) | Message::InsertCompletion(..)
            )
        {
            return (Navigation::Stay, Task::none());
        }
        if let Some(active) = active {
            self.last_selected = Some(active);
            self.set_pane_active(active);
        }
        let mut completion_refresh = Task::none();
        let navigation = match message {
            Message::TerminalEvent(Event::PaneFocused(id)) => {
                if active
                    .is_some_and(|active| active != id && self.visible_ids(active).contains(&id))
                    && self.ssh_prompt.is_none()
                    && self.pending_paste.is_none()
                {
                    self.context_menu = None;
                    Navigation::Select(id)
                } else {
                    Navigation::Stay
                }
            }

            Message::TerminalEvent(Event::OpenContextMenu(id, point, size)) => {
                if active.is_some_and(|active| self.visible_ids(active).contains(&id))
                    && self.ssh_prompt.is_none()
                    && self.pending_paste.is_none()
                {
                    self.context_menu = Some((id, point, size));
                    if active != Some(id) {
                        return (Navigation::Select(id), Task::none());
                    }
                }
                Navigation::Stay
            }
            Message::TerminalEvent(Event::CloseContextMenu(id)) => {
                if self.context_menu.is_some_and(|(open, _, _)| open == id) {
                    self.context_menu = None;
                }
                Navigation::Stay
            }
            Message::ContextCopy(id) | Message::ContextClear(id) => {
                self.context_menu = None;
                if active == Some(id)
                    && self.ssh_prompt.is_none()
                    && self.pending_paste.is_none()
                    && let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id)
                {
                    let task = if matches!(message, Message::ContextCopy(_)) {
                        let text = session.terminal.selected_text();
                        if text.is_empty() {
                            Task::none()
                        } else {
                            iced::clipboard::write(text)
                        }
                    } else {
                        session.terminal.clear_selection();
                        Task::none()
                    };
                    return (
                        Navigation::Stay,
                        Task::batch([
                            task,
                            TerminalView::focus(session.terminal.widget_id().clone()),
                        ]),
                    );
                }
                Navigation::Stay
            }
            Message::ContextPaste(id)
            | Message::TerminalEvent(Event::RequestClipboardPaste(id)) => {
                self.context_menu = None;
                if active == Some(id) && self.ssh_prompt.is_none() && self.pending_paste.is_none() {
                    self.paste_generation = self.paste_generation.wrapping_add(1);
                    let generation = self.paste_generation;
                    let read = iced::clipboard::read().map(move |text| {
                        Message::ContextPasteRead(id, generation, text.map(Secret::new))
                    });
                    return (Navigation::Stay, read);
                }
                Navigation::Stay
            }
            Message::ContextPasteRead(id, generation, text) => {
                if active == Some(id)
                    && generation == self.paste_generation
                    && self.ssh_prompt.is_none()
                    && self.pending_paste.is_none()
                    && let Some(text) = text
                {
                    match paste_prompt::decision(text.expose(), self.paste_policy) {
                        MultilinePaste::Allow => self.paste_text(id, text),
                        MultilinePaste::Ask => {
                            self.pending_paste = Some(paste_prompt::Pending {
                                id,
                                text,
                                remember: false,
                            });
                        }
                        MultilinePaste::Deny => {}
                    }
                    if self.pending_paste.is_none() {
                        return (Navigation::Stay, self.focus(id).unwrap_or_else(Task::none));
                    }
                }
                Navigation::Stay
            }
            Message::RememberPaste(remember) => {
                if let Some(pending) = &mut self.pending_paste {
                    pending.remember = remember;
                }
                Navigation::Stay
            }
            Message::ResolvePaste(allow) => {
                if let Some(pending) = self.pending_paste.take()
                    && active == Some(pending.id)
                    && self.ssh_prompt.is_none()
                {
                    if pending.remember {
                        self.set_paste_policy(if allow {
                            MultilinePaste::Allow
                        } else {
                            MultilinePaste::Deny
                        });
                    }
                    if allow {
                        self.paste_text(pending.id, pending.text);
                    }
                    return (
                        Navigation::Stay,
                        self.focus(pending.id).unwrap_or_else(Task::none),
                    );
                }
                Navigation::Stay
            }
            Message::SyncCompletion(id) => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id) {
                    session.completion_refresh_queued = false;
                    if active == Some(id) && session.line.query().is_some() {
                        session.terminal.handle(Command::ProxyToBackend(
                            BackendCommand::ProcessAlacrittyEvent(AlacrittyEvent::Wakeup),
                        ));
                    }
                }
                Navigation::Stay
            }
            Message::LoadedExecutables(names) => {
                self.catalog.executables = names;
                Navigation::Stay
            }
            Message::TerminalEvent(Event::NavigateCompletion(id, delta)) => {
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|s| Some(id) == active && s.terminal.id == id)
                    && let Some(input) = session.line.query()
                    && session.terminal.completion_anchor(input).is_some()
                {
                    let count = self
                        .catalog
                        .list(input, commands, session.ssh.is_none())
                        .len();
                    session.line.move_choice(delta, count);
                }
                Navigation::Stay
            }
            Message::TerminalEvent(Event::DismissCompletion(id)) => {
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|s| Some(id) == active && s.terminal.id == id)
                {
                    session.line.hide();
                }
                Navigation::Stay
            }
            Message::OpenWorkspace | Message::Open => {
                if matches!(message, Message::OpenWorkspace)
                    && let Some(id) = active
                        .or(self.last_selected)
                        .or_else(|| self.sessions.last().map(|session| session.terminal.id))
                {
                    Navigation::Select(id)
                } else {
                    self.open_local(light)
                }
            }
            Message::OpenInPane(side) => self.open_local_in(light, Some(side)),
            Message::Select(id) => {
                self.set_pane_active(id);
                Navigation::Select(id)
            }
            Message::Split(layout) => {
                let Some(id) = active else {
                    return (Navigation::Stay, path_scan);
                };
                if self.ssh_prompt.is_some() {
                    return (Navigation::Stay, path_scan);
                }
                if layout == SplitLayout::SideBySide {
                    if self.split_panes.is_some() {
                        self.set_pane_active(id);
                        return (Navigation::Select(id), path_scan);
                    }
                    let left_tabs: Vec<u64> = self
                        .sessions
                        .iter()
                        .map(|session| session.terminal.id)
                        .collect();
                    let Some(copy) = self.duplicate_session(id, light, hosts) else {
                        return (Navigation::Stay, path_scan);
                    };
                    self.layout = SplitLayout::SideBySide;
                    self.split_panes = Some(SplitPanes {
                        left: Pane {
                            tabs: left_tabs,
                            active: id,
                        },
                        right: Pane {
                            tabs: vec![copy],
                            active: copy,
                        },
                    });
                    return (Navigation::Select(id), path_scan);
                }
                self.split_panes = None;
                while self.sessions.len() < layout.minimum() {
                    if !matches!(self.open_local_in(light, None), Navigation::Select(_)) {
                        break;
                    }
                }
                self.layout = layout;
                return (Navigation::Select(id), path_scan);
            }
            Message::MoveTab { id, before } => {
                let before_target = self.monitor_target(active);
                if let Some(panes) = &mut self.split_panes {
                    if let Some(side) = panes.side_of(id) {
                        let pane = panes.pane_mut(side);
                        tab_strip::move_tab(&mut pane.tabs, id, before, |id| *id);
                    }
                } else {
                    tab_strip::move_tab(&mut self.sessions, id, before, |s| s.terminal.id);
                }
                if before_target != self.monitor_target(active) {
                    return (Navigation::Stay, self.refresh_monitor(active));
                }
                Navigation::Stay
            }
            Message::MoveTabToPane { id, side } => {
                let before_target = self.monitor_target(active);
                let Some(empty) = self
                    .split_panes
                    .as_mut()
                    .and_then(|panes| panes.move_to_pane(id, side))
                else {
                    return (Navigation::Stay, Task::none());
                };
                if empty {
                    self.split_panes = None;
                    self.layout = SplitLayout::Single;
                }
                let after_target = self.monitor_target(Some(id));
                let task = if before_target != after_target {
                    self.refresh_monitor(Some(id))
                } else {
                    Task::none()
                };
                return (Navigation::Select(id), task);
            }
            Message::Close(id) => {
                let next = self.close_terminal(id, true, active, hosts);
                if matches!(next, Navigation::Stay) {
                    return (next, self.refresh_monitor_if_changed(active));
                }
                next
            }
            Message::SurfaceReady(id, size) => {
                if active.is_some_and(|active| self.visible_ids(active).contains(&id))
                    && self.ssh_prompt.is_none()
                    && let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id)
                {
                    session
                        .terminal
                        .handle(Command::ProxyToBackend(BackendCommand::Resize(
                            Some(size),
                            None,
                        )));
                    if !std::mem::replace(&mut session.surface_seen, true) {
                        latest(&mut session.terminal);
                    }
                    return (
                        Navigation::Stay,
                        if active == Some(id) {
                            TerminalView::focus(session.terminal.widget_id().clone())
                        } else {
                            Task::none()
                        },
                    );
                }
                Navigation::Stay
            }
            Message::Latest(id) => {
                if active == Some(id)
                    && self.ssh_prompt.is_none()
                    && let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id)
                {
                    latest(&mut session.terminal);
                    return (
                        Navigation::Stay,
                        TerminalView::focus(session.terminal.widget_id().clone()),
                    );
                }
                Navigation::Stay
            }
            Message::TerminalEvent(Event::Complete(id)) => {
                return self.update(
                    Message::InsertCompletion(id, None),
                    active,
                    light,
                    hosts,
                    commands,
                );
            }
            Message::InsertCompletion(id, requested) => {
                if active == Some(id)
                    && self.ssh_prompt.is_none()
                    && let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id)
                    && let Some(query) = session.line.query()
                    && session.terminal.completion_anchor(query).is_some()
                    && let Some(suggestion) = {
                        let list = self.catalog.list(query, commands, session.ssh.is_none());
                        let index = session
                            .line
                            .choice
                            .unwrap_or(0)
                            .min(list.len().saturating_sub(1));
                        list.into_iter()
                            .enumerate()
                            .find(|(i, item)| {
                                requested
                                    .as_deref()
                                    .map_or(*i == index, |expected| expected == item.command)
                            })
                            .map(|(_, item)| item)
                    }
                    && let Some(suffix) = session.line.suffix(&suggestion.command)
                {
                    session.line.wrote(&suffix);
                    let mut paste = b"\x1b[200~".to_vec();
                    paste.extend(suffix);
                    paste.extend_from_slice(b"\x1b[201~");
                    session
                        .terminal
                        .handle(Command::ProxyToBackend(BackendCommand::Write(paste)));
                    return (
                        Navigation::Stay,
                        TerminalView::focus(session.terminal.widget_id().clone()),
                    );
                }
                Navigation::Stay
            }
            Message::TerminalEvent(Event::BackendCall(id, command)) => {
                if matches!(&command, BackendCommand::Write(_))
                    && (self.pending_paste.is_some()
                        || self.ssh_prompt.is_some()
                        || (self.layout != SplitLayout::Single
                            && active.is_some()
                            && active != Some(id)))
                {
                    return (Navigation::Stay, Task::none());
                }
                let ended = self
                    .sessions
                    .iter_mut()
                    .find(|session| session.terminal.id == id)
                    .is_some_and(|session| {
                        if let Some(hook) = &session.prompt_hook {
                            match &command {
                                BackendCommand::ProcessAlacrittyEvent(AlacrittyEvent::Title(
                                    title,
                                )) => {
                                    match title.strip_prefix(&hook.marker) {
                                        Some(":ready") => {
                                            session.line.prompt();
                                            // Sync the cursor without changing the user's shell title.
                                            session.terminal.handle(Command::ProxyToBackend(
                                                BackendCommand::ProcessAlacrittyEvent(
                                                    AlacrittyEvent::Wakeup,
                                                ),
                                            ));
                                            return false;
                                        }
                                        Some(":busy") => {
                                            session.line.reset();
                                            return false;
                                        }
                                        _ => {}
                                    }
                                }
                                BackendCommand::Write(bytes) if active == Some(id) => {
                                    if session.ssh.is_none()
                                        && matches!(bytes.as_slice(), [b'\r' | b'\n'])
                                        && let Some(line) = session.line.entered()
                                    {
                                        self.catalog.record(line);
                                    }
                                    session.line.wrote(bytes);
                                    if !bytes.is_empty()
                                        && session.line.query().is_some()
                                        && !std::mem::replace(
                                            &mut session.completion_refresh_queued,
                                            true,
                                        )
                                    {
                                        // Refresh once after the shell has had time to echo the suffix.
                                        completion_refresh = Task::perform(
                                            async move {
                                                tokio::time::sleep(Duration::from_millis(40)).await;
                                                id
                                            },
                                            Message::SyncCompletion,
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                        session.terminal.handle(Command::ProxyToBackend(command))
                            == Action::Shutdown
                    });
                if ended {
                    let next = self.close_terminal(id, false, active, hosts);
                    if matches!(next, Navigation::Stay) {
                        return (next, self.refresh_monitor_if_changed(active));
                    }
                    next
                } else {
                    Navigation::Stay
                }
            }
            Message::CheckConnections => {
                return (Navigation::Stay, self.check_connections(hosts));
            }
            Message::EditSshInput(input) => {
                if let Some(prompt) = &mut self.ssh_prompt {
                    prompt.pending.edit(input);
                }
                Navigation::Stay
            }
            Message::ConfirmSshPrompt => self.confirm_prompt(active),
            Message::CancelSshPrompt => match self.ssh_prompt.take() {
                Some(prompt) => self.close_terminal(prompt.session, true, active, hosts),
                None => Navigation::Stay,
            },
            Message::ToggleMonitor => {
                let open = !self.monitor_visibility.value();
                self.monitor_frame = Instant::now();
                self.monitor_visibility.go_mut(open, self.monitor_frame);
                if open {
                    self.monitor.sync(self.monitor_target(active));
                } else {
                    self.monitor.set_collecting(false);
                }
                Navigation::Stay
            }
            Message::SelectMonitorTab(tab) => {
                self.monitor.select(tab);
                Navigation::Stay
            }
            Message::SortMonitorProcesses(sort) => {
                self.monitor.sort = sort;
                Navigation::Stay
            }
            Message::RefreshMonitor if self.monitor_visibility.value() => {
                return (Navigation::Stay, self.refresh_monitor(active));
            }
            Message::RefreshMonitor => Navigation::Stay,
            Message::ToggleMonitorCollection => {
                if self.monitor_visibility.value() && active.is_some() {
                    let enable = !self.monitor.collecting();
                    self.monitor.set_collecting(enable);
                    if enable {
                        return (Navigation::Stay, self.refresh_monitor(active));
                    }
                }
                Navigation::Stay
            }
            Message::MonitorSample {
                id,
                request,
                result,
            } => {
                let visible = self.monitor_visibility.value()
                    && active.is_some()
                    && self.ssh_prompt.is_none();
                if visible {
                    self.monitor.sync(self.monitor_target(active));
                } else {
                    self.monitor.discard_pending();
                }
                if self.monitor.receive(id, request, result) && visible {
                    return (Navigation::Stay, self.refresh_monitor(active));
                }
                Navigation::Stay
            }
            Message::DismissTerminalError => {
                self.terminal_error = None;
                Navigation::Stay
            }
        };
        (navigation, Task::batch([path_scan, completion_refresh]))
    }

    fn set_pane_active(&mut self, id: u64) {
        if let Some(panes) = &mut self.split_panes
            && let Some(side) = panes.side_of(id)
        {
            panes.pane_mut(side).active = id;
        }
    }

    fn focused_pane_side(&self) -> Option<PaneSide> {
        let panes = self.split_panes.as_ref()?;
        Some(
            self.last_selected
                .and_then(|id| panes.side_of(id))
                .unwrap_or(PaneSide::Left),
        )
    }

    fn insert_into_pane(&mut self, side: PaneSide, id: u64) {
        if let Some(panes) = &mut self.split_panes {
            let pane = panes.pane_mut(side);
            pane.tabs.push(id);
            pane.active = id;
        }
    }

    fn open_local(&mut self, light: bool) -> Navigation {
        self.open_local_in(light, None)
    }

    fn open_local_in(&mut self, light: bool, side: Option<PaneSide>) -> Navigation {
        let side = side.or_else(|| self.focused_pane_side());
        match self.open_local_session(light) {
            Ok(id) => {
                if let Some(side) = side {
                    self.insert_into_pane(side, id);
                }
                Navigation::Select(id)
            }
            Err(error) => {
                self.terminal_error = Some(format!("无法打开本地终端。{error}"));
                Navigation::Stay
            }
        }
    }

    fn open_local_session(&mut self, light: bool) -> Result<u64, String> {
        use crate::system::logging::{self, Event};
        let requested = self.next_id;
        let result = open_local(requested);
        logging::record(if result.is_ok() {
            Event::LocalTerminalOpened
        } else {
            Event::LocalTerminalFailed
        });
        let (terminal, hook) = result.map_err(|error| error.to_string())?;
        let title = format!("本地 {requested}");
        let id = self.add_terminal(terminal, title, None, light);
        if let Some(session) = self.sessions.last_mut() {
            session.prompt_hook = hook;
        }
        Ok(id)
    }

    fn duplicate_session(&mut self, id: u64, light: bool, hosts: &mut Library) -> Option<u64> {
        let host = self
            .sessions
            .iter()
            .find(|session| session.terminal.id == id)?
            .ssh
            .as_ref()
            .map(|(request, _)| request.saved_host());
        let Some(host) = host else {
            return match self.open_local_session(light) {
                Ok(id) => Some(id),
                Err(error) => {
                    self.terminal_error = Some(format!("无法打开本地终端。{error}"));
                    None
                }
            };
        };
        let Some(mut request) = hosts.mcp_connect(host) else {
            self.terminal_error =
                Some("无法复制当前 SSH 标签：主机不存在或连接信息不完整。".into());
            return None;
        };
        let credential = std::mem::take(&mut request.credential);
        match SshSession::open(self.next_id, &request.endpoint, &request.hops, credential) {
            Ok((terminal, ssh)) => {
                let hook = ssh
                    .prompt_marker()
                    .map(|marker| crate::system::terminal::remote_prompt(marker.to_owned()));
                let id =
                    self.add_terminal(terminal, request.title.clone(), Some((request, ssh)), light);
                if let Some(hook) = hook
                    && let Some(session) = self.sessions.last_mut()
                {
                    session.prompt_hook = Some(hook);
                }
                Some(id)
            }
            Err(error) => {
                let error = format!("无法启动系统 OpenSSH。{error}");
                hosts.record(&request, ConnectionResult::Failed(error.clone()));
                self.terminal_error = Some(error);
                None
            }
        }
    }

    fn confirm_prompt(&mut self, active: Option<u64>) -> Navigation {
        if self
            .ssh_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.pending.can_confirm())
            && let Some(prompt) = self.ssh_prompt.take()
        {
            prompt.pending.confirm();
            return active.map_or(Navigation::Stay, Navigation::Select);
        }
        Navigation::Stay
    }

    pub(crate) fn apply_highlights(&mut self, plan: super::terminal_highlights::Plan) {
        self.highlights = std::sync::Arc::new(plan);
        for session in &mut self.sessions {
            session
                .terminal
                .set_highlighter(Self::highlighter(&self.highlights, session.ssh.is_some()));
        }
    }

    fn highlighter(
        plan: &std::sync::Arc<super::terminal_highlights::Plan>,
        remote: bool,
    ) -> Option<iced_term::Highlighter> {
        (!plan.is_empty()).then(|| {
            let plan = plan.clone();
            std::sync::Arc::new(move |line: &str| plan.spans(line, remote))
                as iced_term::Highlighter
        })
    }

    pub(crate) fn set_theme(&mut self, light: bool) {
        for session in &mut self.sessions {
            session
                .terminal
                .handle(Command::ChangeTheme(Box::new(color_palette(light))));
        }
    }

    pub(crate) fn open_ssh(
        &mut self,
        mut request: Box<Request>,
        light: bool,
        hosts: &mut Library,
    ) -> Navigation {
        let credential = std::mem::take(&mut request.credential);
        match SshSession::open(self.next_id, &request.endpoint, &request.hops, credential) {
            Ok((terminal, ssh)) => {
                let hook = ssh
                    .prompt_marker()
                    .map(|marker| crate::system::terminal::remote_prompt(marker.to_owned()));
                let id =
                    self.add_terminal(terminal, request.title.clone(), Some((request, ssh)), light);
                if let Some(hook) = hook
                    && let Some(session) = self.sessions.last_mut()
                {
                    session.prompt_hook = Some(hook);
                }
                if let Some(side) = self.focused_pane_side() {
                    self.insert_into_pane(side, id);
                }
                Navigation::Select(id)
            }
            Err(error) => {
                let error = format!("无法启动系统 OpenSSH。{error}");
                hosts.record(&request, ConnectionResult::Failed(error.clone()));
                self.terminal_error = Some(error);
                Navigation::Stay
            }
        }
    }

    pub(crate) fn focus(&mut self, id: u64) -> Option<Task<Message>> {
        let session = self
            .sessions
            .iter()
            .find(|session| session.terminal.id == id)?;
        let widget = session.terminal.widget_id().clone();
        self.last_selected = Some(id);
        self.set_pane_active(id);
        Some(TerminalView::focus(widget))
    }

    fn check_connections(&mut self, hosts: &mut Library) -> Task<Message> {
        let mut focus = false;
        for session in &mut self.sessions {
            if let Some((request, ssh)) = &mut session.ssh {
                if let Some(result) = ssh.observe(false, false) {
                    hosts.record(request, result);
                }
                if self.ssh_prompt.is_none()
                    && let Some(prompt) = ssh.next_prompt()
                {
                    let pending = ssh_prompt::Pending::new(prompt);
                    focus = pending.requires_input();
                    self.pending_paste = None;
                    self.paste_generation = self.paste_generation.wrapping_add(1);
                    self.ssh_prompt = Some(SessionPrompt {
                        session: session.terminal.id,
                        host: request.endpoint.address.clone(),
                        pending,
                    });
                }
            }
        }
        if focus {
            iced::widget::operation::focus(iced::widget::Id::new(SSH_INPUT_ID))
        } else {
            Task::none()
        }
    }

    fn add_terminal(
        &mut self,
        mut terminal: Terminal,
        title: String,
        ssh: Option<(Box<Request>, SshSession)>,
        light: bool,
    ) -> u64 {
        let id = terminal.id;
        terminal.set_highlighter(Self::highlighter(&self.highlights, ssh.is_some()));
        if light {
            terminal.handle(Command::ChangeTheme(Box::new(color_palette(true))));
        }
        self.next_id += 1;
        self.terminal_error = None;
        self.sessions.push(Session {
            terminal,
            title,
            surface_seen: false,
            prompt_hook: None,
            line: completion::Line::default(),
            completion_refresh_queued: false,
            ssh,
        });
        id
    }

    fn close_terminal(
        &mut self,
        id: u64,
        cancelled: bool,
        active: Option<u64>,
        hosts: &mut Library,
    ) -> Navigation {
        let Some(index) = self
            .sessions
            .iter()
            .position(|session| session.terminal.id == id)
        else {
            return Navigation::Stay;
        };
        if self
            .ssh_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.session == id)
        {
            self.ssh_prompt = None;
        }
        let pane_close = self.split_panes.as_ref().and_then(|panes| {
            let side = panes.side_of(id)?;
            let pane = panes.pane(side);
            let index = pane.tabs.iter().position(|tab| *tab == id)?;
            if pane.tabs.len() == 1 {
                let other = match side {
                    PaneSide::Left => &panes.right,
                    PaneSide::Right => &panes.left,
                };
                Some((side, true, Some(other.active)))
            } else {
                let neighbor = if index + 1 < pane.tabs.len() {
                    pane.tabs[index + 1]
                } else {
                    pane.tabs[index - 1]
                };
                Some((side, false, Some(neighbor)))
            }
        });
        let Session {
            terminal, mut ssh, ..
        } = self.sessions.remove(index);
        if self.last_selected == Some(id) {
            self.last_selected = None;
        }
        let mut return_to_hosts = false;
        if let Some((request, ssh)) = &mut ssh
            && let Some(result) = ssh.observe(true, cancelled)
        {
            if let ConnectionResult::Failed(error) = &result {
                self.terminal_error = Some(error.clone());
                return_to_hosts = true;
            }
            hosts.record(request, result);
        }
        drop(terminal);
        if let Some((side, empty, neighbor)) = pane_close {
            if let Some(panes) = &mut self.split_panes {
                let pane = panes.pane_mut(side);
                pane.tabs.retain(|tab| *tab != id);
                if !empty
                    && pane.active == id
                    && let Some(neighbor) = neighbor
                {
                    pane.active = neighbor;
                }
            }
            if empty {
                self.split_panes = None;
                self.layout = SplitLayout::Single;
            }
            if active == Some(id) {
                if return_to_hosts {
                    return Navigation::Hosts;
                }
                if let Some(neighbor) = neighbor {
                    return Navigation::Select(neighbor);
                }
            }
            if self.sessions.is_empty() && active == Some(id) {
                return Navigation::Hosts;
            }
            return Navigation::Stay;
        }
        if active == Some(id) {
            let neighbor = self.sessions.get(index).or_else(|| self.sessions.last());
            if !return_to_hosts && let Some(neighbor) = neighbor {
                return Navigation::Select(neighbor.terminal.id);
            }
            return Navigation::Hosts;
        }
        Navigation::Stay
    }

    pub(crate) fn has_session(&self, id: u64) -> bool {
        self.sessions
            .iter()
            .any(|session| session.terminal.id == id)
    }

    pub(crate) fn diagnostic_target(
        &self,
        host: i64,
        endpoint: &crate::system::ssh::Endpoint,
        hops: &[crate::system::ssh::Endpoint],
    ) -> Option<Target> {
        self.sessions.iter().rev().find_map(|session| {
            let (request, ssh) = session.ssh.as_ref()?;
            if ssh.pending
                || request.saved_host() != host
                || &request.endpoint != endpoint
                || request.hops != hops
            {
                return None;
            }
            ssh.monitor_socket()
                .filter(|path| path.exists())
                .map(|socket| Target::Remote {
                    socket,
                    endpoint: request.endpoint.clone(),
                })
        })
    }

    pub(crate) fn monitor_animating(&self) -> bool {
        self.monitor_visibility.is_animating(self.monitor_frame)
    }

    pub(crate) fn advance_monitor_animation(&mut self, at: Instant) {
        self.monitor_frame = self.monitor_frame.max(at);
    }

    pub(crate) fn refresh_monitor_if_changed(&mut self, active: Option<u64>) -> Task<Message> {
        if self.monitor.target() != self.monitor_target(active) {
            self.refresh_monitor(active)
        } else {
            Task::none()
        }
    }

    pub(crate) fn refresh_monitor(&mut self, active: Option<u64>) -> Task<Message> {
        if !self.monitor_visibility.value() || self.ssh_prompt.is_some() {
            return Task::none();
        }
        let target_id = self.monitor_target(active);
        self.monitor.sync(target_id);
        if !self.monitor.collecting() {
            return Task::none();
        }
        let Some(id) = target_id else {
            return Task::none();
        };
        let Some(session) = self.sessions.iter().find(|s| s.terminal.id == id) else {
            return Task::none();
        };
        let target = match &session.ssh {
            None => Ok(Some(Target::Local)),
            Some((_, ssh)) if ssh.pending => Ok(None),
            Some((request, ssh)) => ssh
                .monitor_socket()
                .map(|socket| {
                    Some(Target::Remote {
                        socket,
                        endpoint: request.endpoint.clone(),
                    })
                })
                .ok_or("当前 SSH 客户端不支持复用会话采样"),
        };
        self.monitor.refresh(id, target)
    }

    pub(crate) fn subscription(&self, active: Option<u64>) -> Subscription<Message> {
        let mut subscriptions = self
            .sessions
            .iter()
            .map(|session| session.terminal.subscription().map(Message::TerminalEvent))
            .collect::<Vec<_>>();
        if self
            .sessions
            .iter()
            .any(|session| session.ssh.as_ref().is_some_and(|(_, ssh)| ssh.pending))
        {
            subscriptions.push(
                iced::time::every(Duration::from_millis(200)).map(|_| Message::CheckConnections),
            );
        }
        if self.monitor.collecting()
            && self.monitor_visibility.value()
            && active.is_some()
            && self.ssh_prompt.is_none()
        {
            subscriptions
                .push(iced::time::every(monitor::SAMPLE_INTERVAL).map(|_| Message::RefreshMonitor));
        }
        Subscription::batch(subscriptions)
    }

    pub(crate) fn error_view(&self) -> Option<Element<'_, Message>> {
        let error = self.terminal_error.as_deref()?;
        Some(
            container(
                row![
                    ui_text(error).style(RED.text_style()).width(Fill),
                    button(ui_text("关闭"))
                        .style(button::text)
                        .on_press(Message::DismissTerminalError),
                ]
                .align_y(iced::Center)
                .spacing(8),
            )
            .width(Fill)
            .padding([5, 16])
            .style(|theme| style::surface(theme, SIDEBAR, 0))
            .into(),
        )
    }

    pub(crate) fn prompt_view(&self) -> Option<Element<'_, Message>> {
        let prompt = self.ssh_prompt.as_ref()?;
        Some(prompt.pending.view(
            &prompt.host,
            SSH_INPUT_ID,
            Message::EditSshInput,
            Message::ConfirmSshPrompt,
            Message::CancelSshPrompt,
        ))
    }

    fn visible_ids(&self, id: u64) -> Vec<u64> {
        if self.layout == SplitLayout::SideBySide
            && let Some(panes) = &self.split_panes
        {
            return vec![panes.left.active, panes.right.active];
        }
        self.layout
            .visible(self.sessions.iter().map(|session| session.terminal.id), id)
    }

    fn monitor_target(&self, active: Option<u64>) -> Option<u64> {
        let id = active?;
        if self.layout == SplitLayout::Single {
            Some(id)
        } else if let Some(panes) = &self.split_panes {
            panes.left.tabs.first().copied()
        } else {
            self.sessions.first().map(|session| session.terminal.id)
        }
    }

    pub(crate) fn view(
        &self,
        id: u64,
        commands: &Commands,
        shortcuts: iced_term::TerminalShortcuts,
    ) -> Option<Element<'_, Message>> {
        self.sessions
            .iter()
            .find(|session| session.terminal.id == id)?;
        let panes: Element<'_, Message> = if self.layout == SplitLayout::SideBySide
            && let Some(split) = &self.split_panes
        {
            row![
                self.pane_view(&split.left, PaneSide::Left, id, commands, shortcuts),
                self.pane_view(&split.right, PaneSide::Right, id, commands, shortcuts),
            ]
            .spacing(6)
            .height(Fill)
            .width(Fill)
            .into()
        } else {
            let visible = self.visible_ids(id);
            let panes = visible.iter().filter_map(|pane| {
                let session = self.sessions.iter().find(|s| s.terminal.id == *pane)?;
                Some((
                    *pane,
                    self.render_pane(session, id == *pane, visible.len() > 1, commands, shortcuts),
                ))
            });
            if self.layout == SplitLayout::Stacked {
                iced::widget::keyed_column(panes)
                    .spacing(6)
                    .height(Fill)
                    .width(Fill)
                    .into()
            } else {
                row(panes.map(|(_, pane)| pane))
                    .spacing(6)
                    .height(Fill)
                    .width(Fill)
                    .into()
            }
        };
        let progress = self
            .monitor_visibility
            .interpolate(0.0_f32, 1.0, self.monitor_frame)
            .clamp(0.0, 1.0);
        let mut workspace = row![panes].height(Fill);
        if progress > 0.0
            && let Some(target) = self.monitor_target(Some(id))
            && let Some(session) = self.sessions.iter().find(|s| s.terminal.id == target)
        {
            let label = if self.layout == SplitLayout::Single && session.ssh.is_none() {
                "本机"
            } else {
                session.title.as_str()
            };
            // Like the host details drawer, reveal the fixed-width content
            // from the right without relaying out the monitor cards.
            let drawer = scrollable(self.monitor.view(target, label))
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::hidden(),
                ))
                .width(monitor::PANEL_WIDTH * progress)
                .height(Fill);
            workspace = workspace.spacing(8.0 * progress).push(drawer);
        }
        let tabs: Element<'_, Message> = if self.layout == SplitLayout::SideBySide {
            Space::new().width(Fill).into()
        } else {
            self.tabs(id)
        };
        Some(
            column![]
                .push(
                    container(
                        row![
                            tabs,
                            self.split_controls(),
                            terminal_icon_button(
                                Icon::ArrowDownToLine,
                                "回到底部",
                                Message::Latest(id),
                                false,
                            ),
                            terminal_icon_button(
                                Icon::Activity,
                                if self.monitor_visibility.value() {
                                    "隐藏监控"
                                } else {
                                    "显示监控"
                                },
                                Message::ToggleMonitor,
                                self.monitor_visibility.value(),
                            ),
                        ]
                        .align_y(iced::Center)
                        .spacing(8),
                    )
                    .padding([2, 12]),
                )
                .push(workspace)
                .into(),
        )
    }

    fn render_pane<'a>(
        &self,
        session: &'a Session,
        active: bool,
        split: bool,
        commands: &Commands,
        shortcuts: iced_term::TerminalShortcuts,
    ) -> Element<'a, Message> {
        let terminal = if self.ssh_prompt.is_some() {
            Space::new().width(Fill).height(Fill).into()
        } else if active {
            self.terminal_with_completion(session, commands, shortcuts)
        } else {
            self.terminal_view(&session.terminal, false, false, false, shortcuts)
        };
        let mut body = column![].width(Fill).height(Fill);
        if split {
            let id = session.terminal.id;
            body = body.push(
                button(style::raw_caption(session.title.clone()).wrapping(Wrapping::WordOrGlyph))
                    .width(Fill)
                    .padding([2, 6])
                    .style(if active { selected } else { quiet })
                    .on_press(Message::Select(id)),
            );
        }
        style::panel::continuous(
            container(body.push(terminal))
                .padding(8)
                .width(Fill)
                .height(Fill)
                .clip(true)
                .into(),
            style::TERMINAL_CANVAS,
        )
    }

    fn pane_view<'a>(
        &'a self,
        pane: &'a Pane,
        side: PaneSide,
        focused_id: u64,
        commands: &Commands,
        shortcuts: iced_term::TerminalShortcuts,
    ) -> Element<'a, Message> {
        let Some(session) = self
            .sessions
            .iter()
            .find(|session| session.terminal.id == pane.active)
        else {
            return Space::new().width(Fill).height(Fill).into();
        };
        column![
            self.pane_tabs(side, pane),
            self.render_pane(
                session,
                pane.active == focused_id,
                false,
                commands,
                shortcuts,
            ),
        ]
        .spacing(6)
        .height(Fill)
        .width(Fill)
        .into()
    }

    fn pane_tabs(&self, side: PaneSide, pane: &Pane) -> Element<'_, Message> {
        let active = pane.active;
        let items = pane.tabs.iter().fold(row![].spacing(6), |tabs, id| {
            let Some(session) = self
                .sessions
                .iter()
                .find(|session| session.terminal.id == *id)
            else {
                return tabs;
            };
            let style = if *id == active { selected } else { quiet };
            let mut label = session.title.chars().take(24).collect::<String>();
            if session.title.chars().count() > 24 {
                label.push('…');
            }
            tabs.push(
                row![
                    button(ui_text(label))
                        .style(style)
                        .on_press(Message::Select(*id)),
                    button(ui_text("×"))
                        .style(button::text)
                        .padding([4, 6])
                        .on_press(Message::Close(*id)),
                ]
                .align_y(iced::Center),
            )
        });
        scrollable(tab_strip::view_in_pane(
            items.push(terminal_icon_button(
                Icon::Plus,
                "新建终端",
                Message::OpenInPane(side),
                false,
            )),
            pane.tabs.clone(),
            side,
        ))
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(3).scroller_width(3),
        ))
        .width(Fill)
        .into()
    }

    fn split_controls(&self) -> Element<'static, Message> {
        row![
            terminal_icon_button(
                Icon::Terminal,
                "单屏",
                Message::Split(SplitLayout::Single),
                self.layout == SplitLayout::Single
            ),
            terminal_icon_button(
                Icon::Split,
                "左右分屏",
                Message::Split(SplitLayout::SideBySide),
                self.layout == SplitLayout::SideBySide
            ),
            tooltip(
                button(style::caption("上下"))
                    .style(if self.layout == SplitLayout::Stacked {
                        selected
                    } else {
                        quiet
                    })
                    .padding([5, 6])
                    .on_press(Message::Split(SplitLayout::Stacked)),
                container(style::caption("上下分屏")).padding(5),
                tooltip::Position::Bottom,
            ),
            terminal_icon_button(
                Icon::Grid,
                "多栏分屏",
                Message::Split(SplitLayout::Columns),
                self.layout == SplitLayout::Columns
            ),
        ]
        .spacing(2)
        .align_y(iced::Center)
        .into()
    }

    fn tabs(&self, active: u64) -> Element<'_, Message> {
        let items = self
            .sessions
            .iter()
            .fold(row![].spacing(6), |tabs, session| {
                let id = session.terminal.id;
                let style = if id == active { selected } else { quiet };
                let mut label = session.title.chars().take(24).collect::<String>();
                if session.title.chars().count() > 24 {
                    label.push('…');
                }
                tabs.push(
                    row![
                        button(ui_text(label))
                            .style(style)
                            .on_press(Message::Select(id)),
                        button(ui_text("×"))
                            .style(button::text)
                            .padding([4, 6])
                            .on_press(Message::Close(id)),
                    ]
                    .align_y(iced::Center),
                )
            });
        // Keep the add button in the tab strip, so it remains after the last
        // tab even when the strip is wider than its viewport.
        let ids = self.sessions.iter().map(|s| s.terminal.id).collect();
        scrollable(tab_strip::view(
            items.push(terminal_icon_button(
                Icon::Plus,
                "新建终端",
                Message::Open,
                false,
            )),
            ids,
        ))
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(3).scroller_width(3),
        ))
        .width(Fill)
        .into()
    }

    fn terminal_with_completion<'a>(
        &self,
        session: &'a Session,
        commands: &Commands,
        shortcuts: iced_term::TerminalShortcuts,
    ) -> Element<'a, Message> {
        let id = session.terminal.id;
        if let Some((_, point, bounds)) = self
            .context_menu
            .filter(|(id, _, _)| *id == session.terminal.id)
        {
            let id = session.terminal.id;
            let can_copy = session.terminal.has_selection();
            let width = bounds.width.min(130.0);
            let menu = container(
                column![
                    button(ui_text("复制"))
                        .width(Fill)
                        .style(quiet)
                        .on_press_maybe(can_copy.then_some(Message::ContextCopy(id))),
                    button(ui_text("粘贴"))
                        .width(Fill)
                        .style(quiet)
                        .on_press(Message::ContextPaste(id)),
                    button(ui_text("清除选区"))
                        .width(Fill)
                        .style(quiet)
                        .on_press_maybe(can_copy.then_some(Message::ContextClear(id))),
                ]
                .spacing(2),
            )
            .width(width)
            .padding(4)
            .style(|t| style::card(t, style::PANEL, 8));
            return stack![
                self.terminal_view(&session.terminal, false, false, true, shortcuts),
                pin(menu)
                    .x(point.x.min((bounds.width - width).max(0.0)))
                    .y(point.y.min((bounds.height - 110.0).max(0.0))),
            ]
            .into();
        }
        let items = session
            .line
            .query()
            .map(|query| self.catalog.list(query, commands, session.ssh.is_none()))
            .unwrap_or_default();
        let anchor = session
            .line
            .query()
            .and_then(|query| session.terminal.completion_anchor(query));
        let terminal = stack![self.terminal_view(
            &session.terminal,
            !items.is_empty() && anchor.is_some(),
            session.line.choice.is_some(),
            false,
            shortcuts,
        )];
        let Some((point, viewport, cell)) = anchor else {
            return terminal.into();
        };
        if items.is_empty() {
            return terminal.into();
        }

        let width = viewport.width.min(335.0);
        let height = 30.0 + 26.0 * items.len() as f32;
        let highlight = session
            .line
            .choice
            .map(|index| index.min(items.len().saturating_sub(1)));
        let x = point.x.min((viewport.width - width).max(0.0));
        let y = if point.y + cell + height <= viewport.height {
            point.y + cell
        } else {
            (point.y - height).max(0.0)
        };
        let mut options = column![
            container(row![
                style::caption("命令建议"),
                Space::new().width(Fill),
                style::caption("↓ 选建议 · ↑ 查历史 · Tab 填入"),
            ])
            .padding([4, 7])
        ];
        for (index, item) in items.into_iter().enumerate() {
            let content = row![
                style::raw_heading(item.command.trim_end().to_owned())
                    .size(11)
                    .width(140)
                    .wrapping(Wrapping::None),
                style::caption(item.hint)
                    .size(11)
                    .width(Fill)
                    .wrapping(Wrapping::None),
            ]
            .spacing(6)
            .align_y(iced::Center);
            options = options.push(
                button(container(content).clip(true))
                    .height(25)
                    .width(Fill)
                    .padding([4, 7])
                    .style(if Some(index) == highlight {
                        selected
                    } else {
                        quiet
                    })
                    .on_press(Message::InsertCompletion(id, Some(item.command))),
            );
        }
        let bubble = container(options)
            .width(width)
            .padding(4)
            .style(|t| style::card(t, style::PANEL, 8));
        terminal.push(pin(bubble).x(x).y(y)).into()
    }

    fn terminal_view<'a>(
        &self,
        terminal: &'a Terminal,
        completion: bool,
        selected: bool,
        menu_open: bool,
        shortcuts: iced_term::TerminalShortcuts,
    ) -> Element<'a, Message> {
        let id = terminal.id;
        // The widget can retain its last layout size across a tab switch.
        sensor(
            TerminalView::show_with_shortcuts(
                terminal,
                completion,
                selected,
                Some(menu_open),
                Some(shortcuts),
            )
            .map(Message::TerminalEvent),
        )
        .key(id)
        .on_show(move |size| Message::SurfaceReady(id, size))
        .on_resize(move |size| {
            Message::TerminalEvent(Event::BackendCall(
                id,
                BackendCommand::Resize(Some(size), None),
            ))
        })
        .into()
    }
}

fn terminal_icon_button(
    symbol: Icon,
    label: &'static str,
    message: Message,
    active: bool,
) -> Element<'static, Message> {
    tooltip(
        button(icon(symbol, if active { TEXT } else { MUTED }, 15))
            .style(if active { selected } else { quiet })
            .padding(6)
            .on_press(message),
        container(style::caption(label))
            .padding(5)
            .style(|theme| style::surface(theme, style::FIELD, 5)),
        tooltip::Position::Bottom,
    )
    .into()
}

// iced_term scrolls its viewport to Bottom for Write; Alacritty ignores a zero-length
// notification. This never sends an escape sequence or key to the user's shell.
fn latest(terminal: &mut Terminal) {
    terminal.handle(Command::ProxyToBackend(BackendCommand::Write(Vec::new())));
}

#[cfg(test)]
#[test]
fn split_layout_keeps_first_tab_visible_and_never_duplicates_active() {
    let ordered = || 1..=6;
    assert_eq!(SplitLayout::Single.visible(ordered(), 5), [5]);
    assert_eq!(SplitLayout::SideBySide.visible(ordered(), 2), [1, 2]);
    assert_eq!(SplitLayout::Stacked.visible(ordered(), 6), [1, 6]);
    assert_eq!(SplitLayout::Columns.visible(ordered(), 3), [1, 2, 3, 4]);
    assert_eq!(SplitLayout::Columns.visible(ordered(), 5), [1, 2, 3, 5]);
}

#[cfg(test)]
#[test]
fn moving_tabs_between_panes_updates_active_and_reports_last_tab() {
    let mut panes = SplitPanes {
        left: Pane {
            tabs: vec![1, 2, 3],
            active: 2,
        },
        right: Pane {
            tabs: vec![4, 5],
            active: 4,
        },
    };
    assert_eq!(panes.move_to_pane(3, PaneSide::Right), Some(false));
    assert_eq!(panes.left.tabs, [1, 2]);
    assert_eq!(panes.left.active, 2);
    assert_eq!(panes.right.tabs, [4, 5, 3]);
    assert_eq!(panes.right.active, 3);

    assert_eq!(panes.move_to_pane(2, PaneSide::Right), Some(false));
    assert_eq!(panes.left.tabs, [1]);
    assert_eq!(panes.left.active, 1);
    assert_eq!(panes.right.tabs, [4, 5, 3, 2]);
    assert_eq!(panes.right.active, 2);

    assert_eq!(panes.move_to_pane(1, PaneSide::Right), Some(true));
    assert!(panes.left.tabs.is_empty());
    assert_eq!(panes.right.tabs, [4, 5, 3, 2, 1]);
    assert_eq!(panes.right.active, 1);

    assert_eq!(panes.move_to_pane(4, PaneSide::Right), None);
    assert_eq!(panes.move_to_pane(99, PaneSide::Left), None);
}

#[cfg(all(test, unix))]
#[test]
#[ignore = "requires isolated HOME and real local PTYs"]
fn split_workspace_keeps_real_sessions_and_monitors_first_tab() {
    assert!(
        std::env::var("HOME")
            .unwrap_or_default()
            .starts_with("/tmp/oshell-split-pty.")
    );
    let mut terminals = Terminals::new();
    let mut hosts = Library::new();
    let commands = Commands::new();
    let Navigation::Select(first) = terminals.open_local(false) else {
        panic!("could not start PTY")
    };
    for (layout, expected) in [
        (SplitLayout::SideBySide, 2),
        (SplitLayout::Stacked, 2),
        (SplitLayout::Columns, 3),
    ] {
        let (nav, _) = terminals.update(
            Message::Split(layout),
            Some(first),
            false,
            &mut hosts,
            &commands,
        );
        assert!(matches!(nav, Navigation::Select(id) if id == first));
        let ids = terminals.visible_ids(first);
        assert_eq!(ids.len(), expected);
        assert_eq!(ids[0], first);
        let other = ids[1];
        assert!(matches!(terminals.update(
            Message::TerminalEvent(Event::PaneFocused(other)), Some(first), false, &mut hosts, &commands
        ).0, Navigation::Select(id) if id == other));
        assert_eq!(terminals.monitor_target(Some(other)), Some(first));
    }
    let sessions = terminals.count();
    let _ = terminals.update(
        Message::Split(SplitLayout::Single),
        Some(first),
        false,
        &mut hosts,
        &commands,
    );
    assert_eq!(terminals.count(), sessions);
    assert_eq!(terminals.visible_ids(first), [first]);
}
