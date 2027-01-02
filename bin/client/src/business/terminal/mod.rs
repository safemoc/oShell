pub(crate) mod click_outside;
mod completion;
mod completion_catalog;
mod completion_options;
mod completion_values;
mod monitor;
mod paste_prompt;
mod process_menu;
mod tab_strip;
mod visible_command;

use std::{
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use iced::{
    Element, Fill, Size, Subscription, Task,
    animation::Animation,
    time::Instant,
    widget::{
        Space, button, column, container, mouse_area, pane_grid, pin, row, scrollable, sensor,
        stack, text::Wrapping, tooltip,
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
        ssh::{ConnectionResult, HostHardware, HostSystem, SshSession},
        terminal::{
            ShellHook, color_palette,
            metrics::{Sample, ServiceSnapshot, Target},
            open_local,
        },
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawer {
    Monitor,
    Notes,
    Commands,
    Files,
    Ai,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SplitDirection {
    Right,
    Down,
}

fn split_axis(direction: SplitDirection) -> pane_grid::Axis {
    match direction {
        SplitDirection::Right => pane_grid::Axis::Vertical,
        SplitDirection::Down => pane_grid::Axis::Horizontal,
    }
}

fn walk_panes(node: &pane_grid::Node, out: &mut Vec<pane_grid::Pane>) {
    match node {
        pane_grid::Node::Split { a, b, .. } => {
            walk_panes(a, out);
            walk_panes(b, out);
        }
        pane_grid::Node::Pane(pane) => out.push(*pane),
    }
}

fn pane_order(state: &pane_grid::State<PaneState>) -> Vec<pane_grid::Pane> {
    let mut order = Vec::new();
    walk_panes(state.layout(), &mut order);
    order.retain(|pane| state.get(*pane).is_some());
    order
}

fn collect_top_panes(node: &pane_grid::Node, panes: &mut Vec<pane_grid::Pane>) {
    match node {
        pane_grid::Node::Pane(pane) => panes.push(*pane),
        pane_grid::Node::Split { axis, a, b, .. } => match axis {
            pane_grid::Axis::Vertical => {
                collect_top_panes(a, panes);
                collect_top_panes(b, panes);
            }
            pane_grid::Axis::Horizontal => collect_top_panes(a, panes),
        },
    }
}

fn top_pane_order(state: &pane_grid::State<PaneState>) -> Vec<pane_grid::Pane> {
    let mut panes = Vec::new();
    collect_top_panes(state.layout(), &mut panes);
    panes.retain(|pane| state.get(*pane).is_some());
    panes
}

const PANE_GRID_MIN_SIZE: f32 = 50.0;
const DRAWER_MAX_WIDTH: f32 = 384.0;
const DRAWER_MIN_WIDTH: f32 = 192.0;
const DRAWER_GAP: f32 = style::panel::PAGE_GAP as f32;
const HEADER_SPACING: f32 = style::panel::PAGE_GAP as f32;
// Seven 27px buttons separated by the toolbar's 8px gaps.
const TOOLBAR_WIDTH: f32 = 7.0 * 27.0 + 6.0 * HEADER_SPACING;
const MIN_TAB_VIEWPORT: f32 = 56.0;

fn shortcut_drawer_width(state: &pane_grid::State<PaneState>, workspace_width: f32) -> f32 {
    let available = (workspace_width - style::panel::page_padding().x() - DRAWER_GAP).max(0.0);
    let fits = |drawer_width: f32| {
        let grid_width = (available - drawer_width).max(0.0);
        state
            .layout()
            .pane_regions(
                style::panel::PAGE_GAP as f32,
                PANE_GRID_MIN_SIZE,
                Size::new(grid_width, 10_000.0),
            )
            .values()
            .all(|pane| pane.width >= drawer_width)
    };

    if fits(DRAWER_MAX_WIDTH) {
        return DRAWER_MAX_WIDTH;
    }
    if !fits(DRAWER_MIN_WIDTH) {
        return DRAWER_MIN_WIDTH;
    }

    // Find the widest drawer that does not exceed any terminal card.
    let (mut min, mut max) = (DRAWER_MIN_WIDTH, DRAWER_MAX_WIDTH);
    for _ in 0..12 {
        let width = (min + max) / 2.0;
        if fits(width) {
            min = width;
        } else {
            max = width;
        }
    }
    min
}

#[derive(Debug, Clone, Copy)]
struct TopTabSlot {
    pane: pane_grid::Pane,
    x: f32,
    width: f32,
}

fn top_tab_slots(
    state: &pane_grid::State<PaneState>,
    header_width: f32,
    drawer_width: f32,
) -> Option<Vec<TopTabSlot>> {
    let tabs_width = (header_width - TOOLBAR_WIDTH - HEADER_SPACING).max(0.0);
    let grid_width = (header_width - drawer_width).max(0.0);
    let regions = state.layout().pane_regions(
        style::panel::PAGE_GAP as f32,
        PANE_GRID_MIN_SIZE,
        Size::new(grid_width, 10_000.0),
    );
    top_pane_order(state)
        .into_iter()
        .map(|pane| {
            let region = regions.get(&pane)?;
            let width = ((region.x + region.width).min(tabs_width) - region.x).max(0.0);
            (width >= MIN_TAB_VIEWPORT).then_some(TopTabSlot {
                pane,
                x: region.x,
                width,
            })
        })
        .collect()
}

fn split_pane_state(
    state: &mut pane_grid::State<PaneState>,
    source: pane_grid::Pane,
    direction: SplitDirection,
    content: PaneState,
) -> Option<pane_grid::Pane> {
    state
        .split(split_axis(direction), source, content)
        .map(|(pane, _)| pane)
}

fn flush_panes(state: &pane_grid::State<PaneState>, active: Option<u64>) -> PaneState {
    let mut tabs = Vec::new();
    for pane in pane_order(state) {
        if let Some(content) = state.get(pane) {
            for id in &content.tabs {
                if !tabs.contains(id) {
                    tabs.push(*id);
                }
            }
        }
    }
    let active = active
        .filter(|id| tabs.contains(id))
        .or_else(|| tabs.first().copied())
        .unwrap_or(0);
    PaneState { tabs, active }
}

const SSH_INPUT_ID: &str = "ssh-auth-prompt";
const TAB_RENAME_INPUT_ID: &str = "terminal-tab-rename";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabMenuAction {
    Rename,
    SplitRight,
    SplitDown,
    Close,
    CloseOthers,
    CloseAll,
    KeepInGroup,
    CloseGroup,
}

struct PaneState {
    tabs: Vec<u64>,
    active: u64,
}

impl PaneState {
    fn new(active: u64) -> Self {
        Self {
            tabs: vec![active],
            active,
        }
    }

    fn push_tab(&mut self, id: u64) {
        self.tabs.push(id);
        self.active = id;
    }

    fn remove_tab(&mut self, id: u64) -> bool {
        if let Some(index) = self.tabs.iter().position(|tab| *tab == id) {
            self.tabs.remove(index);
            if self.active == id {
                self.active = self
                    .tabs
                    .get(index)
                    .or_else(|| index.checked_sub(1).and_then(|index| self.tabs.get(index)))
                    .copied()
                    .unwrap_or(0);
            }
        }
        self.tabs.is_empty()
    }

    fn clear(&mut self) {
        self.tabs.clear();
        self.active = 0;
    }
}

struct SessionPrompt {
    session: u64,
    host: String,
    pending: ssh_prompt::Pending,
}

struct TabRename {
    id: u64,
    value: String,
}

pub(crate) struct Terminals {
    sessions: Vec<Session>,
    visible_commands: visible_command::VisibleCommands,
    panes: pane_grid::State<PaneState>,
    highlights: std::sync::Arc<super::terminal_highlights::Plan>,
    next_id: u64,
    last_selected: Option<u64>,
    monitor_visibility: Animation<bool>,
    outgoing: Option<Drawer>,
    transition: Animation<bool>,
    drawer: Drawer,
    workspace_width: f32,
    monitor_frame: Instant,
    catalog: completion_catalog::Catalog,
    path_scan_started: bool,
    process_menu: process_menu::Menu,
    monitor: monitor::Monitor,
    terminal_error: Option<String>,
    ssh_prompt: Option<SessionPrompt>,
    context_menu: Option<(u64, iced::Point, Size)>,
    pane_bounds: tab_strip::PaneBounds,
    paste_policy: MultilinePaste,
    paste_generation: u64,
    pending_paste: Option<paste_prompt::Pending>,
    renaming: Option<TabRename>,
    rename_click_inside: Arc<AtomicBool>,
}

struct Session {
    terminal: Terminal,
    title: String,
    surface_seen: bool,
    prompt_hook: Option<ShellHook>,
    prompt_status_seen: bool,
    completion_system: HostSystem,
    cwd: Option<String>,
    line: completion::Line,
    completion_refresh_queued: bool,
    ssh: Option<(Box<Request>, SshSession)>,
}

impl Session {
    fn completion_shell(&self) -> crate::system::terminal::CompletionShell {
        self.prompt_hook
            .as_ref()
            .map_or(crate::system::terminal::CompletionShell::Unknown, |hook| {
                hook.completion_shell
            })
    }
    fn completion_anchor(&self, prefix: &str) -> Option<(iced::Point, iced::Size, f32)> {
        self.terminal
            .completion_anchor_for_prompt(prefix, !self.completion_shell().native_windows())
    }
    fn at_empty_prompt(&self) -> bool {
        self.line.entered() == Some("") && self.terminal.completion_anchor("").is_some()
    }

    fn write_template(&mut self, value: &Secret, execute: bool) -> bool {
        let mut input = self.terminal.clipboard_input(value.expose());
        if input.is_empty() {
            return false;
        }
        if execute {
            input.push(b'\r');
        }
        self.line.reset();
        self.terminal
            .handle(Command::ProxyToBackend(BackendCommand::Write(input)));
        true
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    OpenWorkspace,
    Open,
    OpenInPane(pane_grid::Pane),
    Select(u64),
    Split(SplitDirection),
    #[allow(dead_code)]
    MergePanes,
    FocusPane(pane_grid::Pane),
    PaneResized(pane_grid::ResizeEvent),
    MoveTab {
        id: u64,
        before: Option<u64>,
    },
    MoveTabToPane {
        id: u64,
        pane: pane_grid::Pane,
    },
    Close(u64),
    TabMenuAction {
        id: u64,
        action: TabMenuAction,
    },
    TabRenameInput(String),
    TabRenameCommit,
    TabRenameCancel,
    TerminalEvent(Event),
    InsertCompletion(u64, Option<String>),
    ScrollCompletion(u64, iced::mouse::ScrollDelta),
    LoadedExecutables(std::collections::BTreeSet<String>),
    SyncCompletion(u64),
    CompletionValues(u64, completion_values::Values),
    SurfaceReady(u64, Size),
    Latest(u64),
    CheckConnections,
    HostSystemDetected {
        saved: (i64, i64),
        system: HostSystem,
        target: Target,
    },
    HostHardwareDetected {
        saved: (i64, i64),
        system: HostSystem,
        hardware: HostHardware,
    },
    VisibleCommandTick,
    CancelVisibleCommand(u64),
    EditSshInput(Secret),
    ConfirmSshPrompt,
    CancelSshPrompt,
    ToggleDrawer(Drawer),
    ResizeWorkspace(f32),
    RefreshMonitor,
    ToggleMonitorCollection,
    SelectMonitorTab(monitor::Tab),
    FilterMonitorServices(String),
    MonitorServices {
        id: u64,
        request: u64,
        result: Result<ServiceSnapshot, String>,
    },
    SelectMonitorCpuRange(monitor::CpuRange),
    ProcessMenu(process_menu::EventMessage),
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
        let (panes, _) = pane_grid::State::new(PaneState {
            tabs: Vec::new(),
            active: 0,
        });
        Self {
            sessions: Vec::new(),
            visible_commands: visible_command::VisibleCommands::default(),
            panes,
            highlights: std::sync::Arc::new(
                super::terminal_highlights::Plan::compile(&config::terminal_highlights())
                    .unwrap_or_default(),
            ),
            next_id: 1,
            last_selected: None,
            monitor_visibility: style::sidebar_animation(),
            outgoing: None,
            transition: style::sidebar_animation(),
            drawer: Drawer::Monitor,
            workspace_width: 1100.0,
            monitor_frame: Instant::now(),
            catalog: completion_catalog::Catalog::default(),
            path_scan_started: false,
            process_menu: process_menu::Menu::default(),
            monitor: monitor::Monitor::default(),
            terminal_error: None,
            ssh_prompt: None,
            context_menu: None,
            pane_bounds: tab_strip::pane_bounds(),
            paste_policy: config::multiline_paste(),
            paste_generation: 0,
            pending_paste: None,
            renaming: None,
            rename_click_inside: Arc::new(AtomicBool::new(false)),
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

    pub(crate) fn send_picker_command(&mut self, id: u64, value: Secret, execute: bool) -> bool {
        if self.visible_commands.block_input(id) {
            return false;
        }
        if self.ssh_prompt.is_some()
            || self.pending_paste.is_some()
            || self.last_selected != Some(id)
        {
            return false;
        }
        let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id) else {
            return false;
        };
        if session.ssh.as_ref().is_some_and(|(_, ssh)| ssh.pending) {
            return false;
        }
        if !execute {
            match paste_prompt::decision(value.expose(), self.paste_policy) {
                MultilinePaste::Allow => self.paste_text(id, value),
                MultilinePaste::Ask => {
                    self.pending_paste = Some(paste_prompt::Pending {
                        id,
                        text: value,
                        remember: false,
                    });
                }
                MultilinePaste::Deny => return false,
            }
            return true;
        }
        if session
            .prompt_hook
            .as_ref()
            .is_some_and(|hook| hook.tracks_input)
            && !session.at_empty_prompt()
        {
            return false;
        }
        session.write_template(&value, true)
    }

    pub(crate) fn send_template(&mut self, id: u64, value: &Secret, execute: bool) -> bool {
        if self.visible_commands.block_input(id) {
            return false;
        }
        if self.ssh_prompt.is_some() || self.pending_paste.is_some() {
            return false;
        }
        let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id) else {
            return false;
        };
        session.prompt_hook.is_some()
            && session.at_empty_prompt()
            && session.write_template(value, execute)
    }

    pub(crate) fn template_unavailable(&mut self) {
        self.terminal_error =
            Some("终端不在可写入的空白本地 Bash 提示符；命令没有发送。可以复制后手动使用。".into());
    }

    fn paste_text(&mut self, id: u64, text: Secret) {
        if self.visible_commands.block_input(id) {
            return;
        }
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

    /// Begin a confirmed command in the exact selected remote interactive Bash session.
    /// We refuse unknown/nonempty prompts and unsupported shells, rather than injecting
    /// a command into a running program or a different host.
    pub(crate) fn assistant_start_visible(
        &mut self,
        id: u64,
        command: &str,
    ) -> Result<u64, String> {
        self.visible_commands.expire(std::time::Instant::now());
        if command.trim().is_empty()
            || command.len() > 16384
            || command.chars().any(char::is_control)
        {
            return Err(
                "显式执行只支持单行非空命令（最多 16 KiB），请使用隐式执行或拆分命令。".into(),
            );
        }
        if self.last_selected != Some(id)
            || self.ssh_prompt.is_some()
            || self.pending_paste.is_some()
        {
            return Err("请选择并确认当前 SSH 终端，关闭输入提示后重试。".into());
        }
        let session = self
            .sessions
            .iter()
            .find(|s| s.terminal.id == id)
            .ok_or("终端已关闭")?;
        if !session.ssh.as_ref().is_some_and(|(_, ssh)| {
            !ssh.pending && ssh.monitor_socket().is_some_and(|p| p.exists())
        }) {
            return Err("显式执行需要当前已连接的远程 SSH 会话。".into());
        }
        if !session.prompt_status_seen
            || !session.prompt_hook.as_ref().is_some_and(|h| h.tracks_input)
            || !session.at_empty_prompt()
        {
            return Err("无法验证当前空白 Bash 提示符和退出码支持；请使用 Bash 5+ 重新连接，或选择隐式执行。".into());
        }
        let token = self.visible_commands.begin(id, std::time::Instant::now())?;
        self.discard_paste();
        self.context_menu = None;
        let session = self
            .sessions
            .iter_mut()
            .find(|s| s.terminal.id == id)
            .expect("validated session");
        let succeeded = session.write_template(&Secret::new(command.to_owned()), true);
        if !succeeded {
            self.visible_commands
                .fail(token, "无法写入已选终端，命令未发送。".into());
            return Err("无法写入已选终端，命令未发送。".into());
        }
        Ok(token)
    }

    pub(crate) fn assistant_poll_visible(&mut self, token: u64) -> Option<Result<String, String>> {
        self.visible_commands.expire(std::time::Instant::now());
        self.visible_commands.poll(token)
    }

    pub(crate) fn assistant_cancel_visible(&mut self, token: u64) -> Result<(), String> {
        let id = self
            .visible_commands
            .cancel(token, std::time::Instant::now())?;
        if let Some(id) = id {
            if let Some(session) = self.sessions.iter_mut().find(|s| s.terminal.id == id) {
                // Reserved interruption route. User-originated PTY writes remain locked.
                session
                    .terminal
                    .handle(Command::ProxyToBackend(BackendCommand::Write(vec![3])));
            } else {
                self.visible_commands.closed(id);
            }
        }
        Ok(())
    }

    /// Only user-selected text, never hidden history or the complete terminal buffer.
    pub(crate) fn assistant_selected_evidence(&self, id: u64) -> Option<String> {
        if self.last_selected != Some(id) {
            return None;
        }
        let s = self.sessions.iter().find(|s| s.terminal.id == id)?;
        let value: String = s
            .terminal
            .selected_text()
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .take(8192)
            .collect();
        (!value.trim().is_empty()).then_some(value)
    }

    pub(crate) fn has_prompt(&self) -> bool {
        self.ssh_prompt.is_some()
    }

    pub(crate) fn renaming(&self) -> bool {
        self.renaming.is_some()
    }

    pub(crate) fn rename_click_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.rename_click_inside)
    }

    pub(crate) fn update(
        &mut self,
        message: Message,
        active: Option<u64>,
        light: bool,
        hosts: &mut Library,
        commands: &Commands,
    ) -> (Navigation, Task<Message>) {
        // Several input paths bypass normal key events. Reject them all while
        // this exact PTY is AI-owned, without blocking display/protocol updates.
        let input_session = user_input_target(&message, self.pending_paste.as_ref().map(|p| p.id));
        if input_session.is_some_and(|id| self.visible_commands.block_input(id)) {
            return (Navigation::Stay, Task::none());
        }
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
                    | Message::TabMenuAction { .. }
                    | Message::Split(_)
                    | Message::MergePanes
                    | Message::FocusPane(_)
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
                    | Message::TabMenuAction { .. }
                    | Message::Split(_)
                    | Message::MergePanes
                    | Message::FocusPane(_)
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
            Message::CompletionValues(id, values) => {
                if self.has_session(id) {
                    self.catalog.values(id).finish(values);
                    return (Navigation::Stay, self.load_completion_values(id, active));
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
                return (Navigation::Stay, self.load_completion_values(id, active));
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
                    && session.completion_anchor(input).is_some()
                {
                    let count = self
                        .catalog
                        .list_for(
                            id,
                            input,
                            commands,
                            session.ssh.is_none(),
                            session.completion_system,
                            session.completion_shell(),
                        )
                        .len();
                    session.line.move_choice(delta, count);
                }
                Navigation::Stay
            }
            Message::ScrollCompletion(id, delta) => {
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|s| Some(id) == active && s.terminal.id == id)
                    && let Some(input) = session.line.query()
                    && session.completion_anchor(input).is_some()
                {
                    let count = self
                        .catalog
                        .list_for(
                            id,
                            input,
                            commands,
                            session.ssh.is_none(),
                            session.completion_system,
                            session.completion_shell(),
                        )
                        .len();
                    let rows = match delta {
                        iced::mouse::ScrollDelta::Lines { y, .. } => {
                            -y.signum() * y.abs().ceil().min(5.0)
                        }
                        iced::mouse::ScrollDelta::Pixels { y, .. } => {
                            -y.signum() * (y.abs() / 25.0).ceil().min(5.0)
                        }
                    };
                    session.line.scroll_choices(rows as i32, count);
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
            Message::OpenInPane(pane) => self.open_local_in(light, Some(pane)),
            Message::Select(id) => {
                self.set_pane_active(id);
                Navigation::Select(id)
            }
            Message::Split(direction) => {
                let Some(id) = active.or(self.last_selected) else {
                    return (Navigation::Stay, path_scan);
                };
                let navigation = self.split_pane(id, direction, light, hosts);
                return (navigation, path_scan);
            }
            Message::MergePanes => {
                if self.panes.len() <= 1 {
                    return (Navigation::Stay, path_scan);
                }
                let active = active.or(self.last_selected);
                let merged = flush_panes(&self.panes, active);
                let selected = merged.active;
                let (mut panes, _) = pane_grid::State::new(merged);
                std::mem::swap(&mut self.panes, &mut panes);
                if let Ok(mut bounds) = self.pane_bounds.lock() {
                    bounds.clear();
                }
                return (
                    if selected == 0 {
                        Navigation::Stay
                    } else {
                        Navigation::Select(selected)
                    },
                    path_scan,
                );
            }
            Message::FocusPane(pane) => {
                if self.ssh_prompt.is_some()
                    || self.pending_paste.is_some()
                    || self.renaming.is_some()
                {
                    return (Navigation::Stay, Task::none());
                }
                let Some(id) = self.panes.get(pane).map(|content| content.active) else {
                    return (Navigation::Stay, Task::none());
                };
                if id != 0 && active != Some(id) && self.has_session(id) {
                    Navigation::Select(id)
                } else {
                    Navigation::Stay
                }
            }
            Message::PaneResized(event) => {
                self.panes.resize(event.split, event.ratio);
                Navigation::Stay
            }
            Message::MoveTab { id, before } => {
                let before_target = self.monitor_target(active);
                if let Some(pane) = self.pane_of(id)
                    && let Some(content) = self.panes.get_mut(pane)
                {
                    tab_strip::move_tab(&mut content.tabs, id, before, |id| *id);
                }
                if before_target != self.monitor_target(active) {
                    return (Navigation::Stay, self.refresh_monitor(active));
                }
                Navigation::Stay
            }
            Message::MoveTabToPane { id, pane } => {
                let before_target = self.monitor_target(active);
                if !self.move_tab_to_pane(id, pane) {
                    return (Navigation::Stay, Task::none());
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
            Message::TabMenuAction { id, action } => {
                if !self.has_session(id) {
                    return (Navigation::Stay, path_scan);
                }
                self.context_menu = None;
                let navigation = match action {
                    TabMenuAction::Rename => {
                        let Some(session) = self
                            .sessions
                            .iter()
                            .find(|session| session.terminal.id == id)
                        else {
                            return (Navigation::Stay, path_scan);
                        };
                        let value = session.title.clone();
                        self.renaming = Some(TabRename { id, value });
                        return (
                            Navigation::Stay,
                            Task::batch([
                                path_scan,
                                iced::widget::operation::focus(iced::widget::Id::new(
                                    TAB_RENAME_INPUT_ID,
                                )),
                            ]),
                        );
                    }
                    TabMenuAction::SplitRight => {
                        let navigation = self.split_pane(id, SplitDirection::Right, light, hosts);
                        return (navigation, path_scan);
                    }
                    TabMenuAction::SplitDown => {
                        let navigation = self.split_pane(id, SplitDirection::Down, light, hosts);
                        return (navigation, path_scan);
                    }
                    TabMenuAction::Close => self.close_terminal(id, true, active, hosts),
                    TabMenuAction::CloseOthers => self.close_other_tabs(id, hosts),
                    TabMenuAction::CloseAll => self.close_all_tabs(hosts),
                    TabMenuAction::KeepInGroup => self.keep_tab_in_group(id, hosts),
                    TabMenuAction::CloseGroup => self.close_group_tabs(id, active, hosts),
                };
                if matches!(navigation, Navigation::Stay) {
                    return (
                        navigation,
                        Task::batch([path_scan, self.refresh_monitor_if_changed(active)]),
                    );
                }
                navigation
            }
            Message::TabRenameInput(value) => {
                if let Some(rename) = &mut self.renaming {
                    rename.value = value;
                }
                Navigation::Stay
            }
            Message::TabRenameCommit => {
                if let Some(rename) = self.renaming.take() {
                    if let Some(session) = self
                        .sessions
                        .iter_mut()
                        .find(|session| session.terminal.id == rename.id)
                    {
                        let title = rename.value.trim();
                        if !title.is_empty() {
                            session.title = title.to_owned();
                        }
                    }
                    return (
                        Navigation::Stay,
                        Task::batch([path_scan, self.focus(rename.id).unwrap_or_else(Task::none)]),
                    );
                }
                Navigation::Stay
            }
            Message::TabRenameCancel => {
                if let Some(rename) = self.renaming.take() {
                    return (
                        Navigation::Stay,
                        Task::batch([path_scan, self.focus(rename.id).unwrap_or_else(Task::none)]),
                    );
                }
                Navigation::Stay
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
                    && session.completion_anchor(query).is_some()
                    && let Some(suggestion) = {
                        let list = self.catalog.list_for(
                            id,
                            query,
                            commands,
                            session.ssh.is_none(),
                            session.completion_system,
                            session.completion_shell(),
                        );
                        let index = session
                            .line
                            .choice
                            .unwrap_or_else(|| session.line.visible_start(list.len()))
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
                    let paste = session.terminal.clipboard_input(
                        std::str::from_utf8(&suffix).expect("ASCII completion suffix"),
                    );
                    session
                        .terminal
                        .handle(Command::ProxyToBackend(BackendCommand::Write(paste)));
                    return (
                        Navigation::Stay,
                        Task::batch([
                            TerminalView::focus(session.terminal.widget_id().clone()),
                            self.load_completion_values(id, active),
                        ]),
                    );
                }
                Navigation::Stay
            }
            Message::TerminalEvent(Event::BackendCall(id, command)) => {
                if matches!(&command, BackendCommand::Write(_))
                    && (self.pending_paste.is_some()
                        || self.ssh_prompt.is_some()
                        || (self.panes.len() > 1 && active.is_some() && active != Some(id)))
                {
                    return (Navigation::Stay, Task::none());
                }
                let ended = self
                    .sessions
                    .iter_mut()
                    .find(|session| session.terminal.id == id)
                    .is_some_and(|session| {
                        if let Some(hook) = &mut session.prompt_hook {
                            match &command {
                                BackendCommand::ProcessAlacrittyEvent(AlacrittyEvent::Title(
                                    title,
                                )) => {
                                    let event = title.strip_prefix(&hook.marker);
                                    if let Some(data) =
                                        event.and_then(|s| s.strip_prefix(":system:"))
                                    {
                                        if let Some((request, _)) = session.ssh.as_ref() {
                                            let system = HostSystem::from_login_marker(data);
                                            if system != HostSystem::Unknown {
                                                session.completion_system = system;
                                            }
                                            hosts.remember_host_system(
                                                request.saved_connection(),
                                                system,
                                            );
                                        }
                                        return false;
                                    }
                                    if let Some(data) = event.and_then(|s| s.strip_prefix(":cwd:"))
                                    {
                                        if let Some(path) =
                                            crate::system::terminal::directory::parse(
                                                data,
                                                session.ssh.is_some(),
                                            )
                                        {
                                            session.cwd = Some(path);
                                        }
                                        return false;
                                    }
                                    if let Some(event) = event {
                                        self.visible_commands.event(id, event);
                                    }
                                    match event {
                                        Some(event)
                                            if event
                                                .strip_prefix(":status:")
                                                .and_then(|v| v.parse::<u8>().ok())
                                                .is_some() =>
                                        {
                                            session.prompt_status_seen = true;
                                            return false;
                                        }
                                        Some(":ready") => {
                                            hook.tracks_input = true;
                                            hook.completion_shell =
                                                crate::system::terminal::CompletionShell::Bash;
                                            session.line.prompt();
                                            self.catalog.values(id).reset();
                                            // Sync the cursor without changing the user's shell title.
                                            session.terminal.handle(Command::ProxyToBackend(
                                                BackendCommand::ProcessAlacrittyEvent(
                                                    AlacrittyEvent::Wakeup,
                                                ),
                                            ));
                                            return false;
                                        }
                                        Some(":completion-ready")
                                            if hook.completion_shell.native_windows() =>
                                        {
                                            session.line.prompt();
                                            self.catalog.values(id).reset();
                                            session.terminal.handle(Command::ProxyToBackend(
                                                BackendCommand::ProcessAlacrittyEvent(
                                                    AlacrittyEvent::Wakeup,
                                                ),
                                            ));
                                            return false;
                                        }
                                        Some(":busy") => {
                                            if let Some(line) = session.line.executed() {
                                                self.catalog.record(id, &line);
                                            }
                                            return false;
                                        }
                                        _ => {}
                                    }
                                }
                                BackendCommand::Write(bytes) if active == Some(id) => {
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
            Message::VisibleCommandTick => {
                self.visible_commands.expire(std::time::Instant::now());
                Navigation::Stay
            }
            Message::CancelVisibleCommand(token) => {
                if let Err(error) = self.assistant_cancel_visible(token) {
                    self.terminal_error = Some(error);
                }
                Navigation::Stay
            }
            Message::CheckConnections => {
                return (Navigation::Stay, self.check_connections(hosts));
            }
            Message::HostSystemDetected {
                saved,
                system,
                target,
            } => {
                hosts.remember_host_system(saved, system);
                if system != HostSystem::Unknown {
                    for session in &mut self.sessions {
                        if session
                            .ssh
                            .as_ref()
                            .is_some_and(|(request, _)| request.saved_connection() == saved)
                        {
                            session.completion_system = system;
                        }
                    }
                    return (
                        Navigation::Stay,
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    crate::system::terminal::metrics::detect_host_hardware(
                                        target, system,
                                    )
                                })
                                .await
                                .unwrap_or_default()
                            },
                            move |hardware| Message::HostHardwareDetected {
                                saved,
                                system,
                                hardware,
                            },
                        ),
                    );
                }
                Navigation::Stay
            }
            Message::HostHardwareDetected {
                saved,
                system,
                hardware,
            } => {
                hosts.remember_host_hardware(saved, system, hardware);
                Navigation::Stay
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
            Message::ProcessMenu(event) => {
                return (Navigation::Stay, self.process_event(event, active));
            }
            Message::ToggleDrawer(drawer) => {
                self.dismiss_process_menu();
                return (Navigation::Stay, self.toggle_drawer(drawer, active));
            }
            Message::ResizeWorkspace(width) => {
                self.workspace_width = width;
                Navigation::Stay
            }
            Message::SelectMonitorTab(tab) => {
                self.dismiss_process_menu();
                self.monitor.select(tab);
                return (Navigation::Stay, self.refresh_monitor(active));
            }
            Message::FilterMonitorServices(filter) => {
                self.monitor.service_filter = filter;
                Navigation::Stay
            }
            Message::MonitorServices {
                id,
                request,
                result,
            } => {
                let visible = self.monitor_open() && active.is_some() && self.ssh_prompt.is_none();
                if visible {
                    self.monitor.sync(self.monitor_target(active));
                    self.monitor.receive_services(id, request, result);
                } else {
                    self.monitor.discard_pending();
                }
                Navigation::Stay
            }
            Message::SelectMonitorCpuRange(range) => {
                self.monitor.cpu_range = range;
                Navigation::Stay
            }
            Message::SortMonitorProcesses(sort) => {
                self.monitor.sort = sort;
                Navigation::Stay
            }
            Message::RefreshMonitor if self.monitor_open() => {
                return (Navigation::Stay, self.refresh_monitor(active));
            }
            Message::RefreshMonitor => Navigation::Stay,
            Message::ToggleMonitorCollection => {
                if self.monitor_open() && active.is_some() {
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
                let visible = self.monitor_open() && active.is_some() && self.ssh_prompt.is_none();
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

    fn tab_scope(&self, id: u64) -> Option<Vec<u64>> {
        let pane = self.pane_of(id)?;
        self.panes.get(pane).map(|content| content.tabs.clone())
    }

    fn pane_of(&self, id: u64) -> Option<pane_grid::Pane> {
        self.panes
            .iter()
            .find_map(|(pane, content)| content.tabs.contains(&id).then_some(*pane))
    }

    fn focused_pane(&self) -> Option<pane_grid::Pane> {
        self.last_selected
            .and_then(|id| self.pane_of(id))
            .or_else(|| {
                pane_order(&self.panes).into_iter().find(|pane| {
                    self.panes
                        .get(*pane)
                        .is_some_and(|content| !content.tabs.is_empty())
                })
            })
            .or_else(|| pane_order(&self.panes).into_iter().next())
    }

    fn add_tab_to_pane(&mut self, pane: Option<pane_grid::Pane>, id: u64) {
        let pane = pane
            .filter(|pane| self.panes.get(*pane).is_some())
            .or_else(|| self.focused_pane())
            .or_else(|| pane_order(&self.panes).into_iter().next());
        if let Some(pane) = pane
            && let Some(content) = self.panes.get_mut(pane)
        {
            content.push_tab(id);
        }
    }

    fn split_pane(
        &mut self,
        id: u64,
        direction: SplitDirection,
        light: bool,
        hosts: &mut Library,
    ) -> Navigation {
        if self.ssh_prompt.is_some() || self.pending_paste.is_some() {
            return Navigation::Stay;
        }
        let Some(source) = self.pane_of(id) else {
            return Navigation::Stay;
        };
        let Some(copy) = self.duplicate_session(id, light, hosts) else {
            return Navigation::Stay;
        };
        if split_pane_state(&mut self.panes, source, direction, PaneState::new(copy)).is_none() {
            if let Some(index) = self
                .sessions
                .iter()
                .position(|session| session.terminal.id == copy)
            {
                drop(self.sessions.remove(index));
            }
            return Navigation::Stay;
        }
        self.last_selected = Some(copy);
        Navigation::Select(copy)
    }

    fn move_tab_to_pane(&mut self, id: u64, target: pane_grid::Pane) -> bool {
        let Some(source) = self.pane_of(id) else {
            return false;
        };
        if source == target || self.panes.get(target).is_none() {
            return false;
        }
        let empty = self
            .panes
            .get_mut(source)
            .map(|content| content.remove_tab(id))
            .unwrap_or(false);
        if empty && self.panes.len() > 1 {
            let _ = self.panes.close(source);
        }
        if let Some(content) = self.panes.get_mut(target) {
            content.push_tab(id);
        }
        true
    }

    fn close_other_tabs(&mut self, id: u64, hosts: &mut Library) -> Navigation {
        let scope = self
            .sessions
            .iter()
            .map(|session| session.terminal.id)
            .collect();
        self.close_tabs_except(id, scope, hosts)
    }

    fn close_all_tabs(&mut self, hosts: &mut Library) -> Navigation {
        let scope: Vec<_> = self
            .sessions
            .iter()
            .map(|session| session.terminal.id)
            .collect();
        for target in scope {
            let _ = self.close_terminal(target, true, Some(target), hosts);
        }
        Navigation::Hosts
    }

    fn keep_tab_in_group(&mut self, id: u64, hosts: &mut Library) -> Navigation {
        if self.panes.len() <= 1 {
            return Navigation::Stay;
        }
        let Some(scope) = self.tab_scope(id) else {
            return Navigation::Stay;
        };
        self.close_tabs_except(id, scope, hosts)
    }

    fn close_tabs_except(&mut self, id: u64, scope: Vec<u64>, hosts: &mut Library) -> Navigation {
        if !scope.contains(&id) || !self.has_session(id) {
            return Navigation::Stay;
        }
        for target in scope.into_iter().filter(|target| *target != id) {
            let _ = self.close_terminal(target, true, Some(target), hosts);
        }
        self.last_selected = Some(id);
        self.set_pane_active(id);
        Navigation::Select(id)
    }

    fn close_group_tabs(
        &mut self,
        id: u64,
        active: Option<u64>,
        hosts: &mut Library,
    ) -> Navigation {
        if self.panes.len() <= 1 {
            return Navigation::Stay;
        }
        let Some(scope) = self.tab_scope(id) else {
            return Navigation::Stay;
        };
        let active_outside_group = active.filter(|active| !scope.contains(active));
        let source = self.pane_of(id);
        let fallback = pane_order(&self.panes)
            .into_iter()
            .filter(|pane| Some(*pane) != source)
            .find_map(|pane| {
                self.panes
                    .get(pane)
                    .and_then(|content| (!content.tabs.is_empty()).then_some(content.active))
            });
        for target in scope {
            let _ = self.close_terminal(target, true, Some(target), hosts);
        }
        let next = active_outside_group
            .filter(|id| self.has_session(*id))
            .or(fallback)
            .filter(|id| self.has_session(*id))
            .or_else(|| self.sessions.first().map(|session| session.terminal.id));
        if let Some(next) = next {
            self.last_selected = Some(next);
            self.set_pane_active(next);
            Navigation::Select(next)
        } else {
            Navigation::Hosts
        }
    }

    fn set_pane_active(&mut self, id: u64) {
        if let Some(pane) = self.pane_of(id)
            && let Some(content) = self.panes.get_mut(pane)
        {
            content.active = id;
        }
    }

    fn open_local(&mut self, light: bool) -> Navigation {
        self.open_local_in(light, None)
    }

    fn open_local_in(&mut self, light: bool, pane: Option<pane_grid::Pane>) -> Navigation {
        let pane = pane
            .filter(|pane| self.panes.get(*pane).is_some())
            .or_else(|| self.focused_pane());
        match self.open_local_session(light) {
            Ok(id) => {
                self.add_tab_to_pane(pane, id);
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
        let title = crate::i18n::localize("本地");
        let id = self.add_terminal(terminal, title, None, light);
        if let Some(session) = self.sessions.last_mut() {
            session.prompt_hook = hook;
        }
        Ok(id)
    }

    fn duplicate_session(&mut self, id: u64, light: bool, hosts: &mut Library) -> Option<u64> {
        let (host, source_title) = {
            let session = self
                .sessions
                .iter()
                .find(|session| session.terminal.id == id)?;
            (
                session
                    .ssh
                    .as_ref()
                    .map(|(request, _)| request.saved_host()),
                session.title.clone(),
            )
        };
        let id = if let Some(host) = host {
            let Some(mut request) = hosts.mcp_connect(host) else {
                self.terminal_error =
                    Some("无法复制当前 SSH 标签：主机不存在或连接信息不完整。".into());
                return None;
            };
            let credential = std::mem::take(&mut request.credential);
            match SshSession::open(
                self.next_id,
                &request.endpoint,
                &request.route,
                credential,
                &request.options,
            ) {
                Ok((terminal, ssh)) => {
                    let hook = ssh
                        .prompt_marker()
                        .map(|marker| crate::system::terminal::session_hook(marker.to_owned()));
                    let id = self.add_terminal(
                        terminal,
                        source_title.clone(),
                        Some((request, ssh)),
                        light,
                    );
                    if let Some(hook) = hook
                        && let Some(session) = self.sessions.last_mut()
                    {
                        session.prompt_hook = Some(hook);
                    }
                    id
                }
                Err(error) => {
                    let error = format!("无法启动系统 OpenSSH。{error}");
                    hosts.record(&request, ConnectionResult::Failed(error.clone()));
                    self.terminal_error = Some(error);
                    return None;
                }
            }
        } else {
            return match self.open_local_session(light) {
                Ok(id) => Some(id),
                Err(error) => {
                    self.terminal_error = Some(format!("无法打开本地终端。{error}"));
                    None
                }
            };
        };
        if let Some(session) = self
            .sessions
            .iter_mut()
            .find(|session| session.terminal.id == id)
        {
            session.title = source_title;
        }
        Some(id)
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
        match SshSession::open(
            self.next_id,
            &request.endpoint,
            &request.route,
            credential,
            &request.options,
        ) {
            Ok((terminal, ssh)) => {
                let hook = ssh
                    .prompt_marker()
                    .map(|marker| crate::system::terminal::session_hook(marker.to_owned()));
                let id =
                    self.add_terminal(terminal, request.title.clone(), Some((request, ssh)), light);
                if let Some(hook) = hook
                    && let Some(session) = self.sessions.last_mut()
                {
                    session.prompt_hook = Some(hook);
                }
                self.add_tab_to_pane(None, id);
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
        if self.last_selected != Some(id) {
            self.dismiss_process_menu();
        }
        self.last_selected = Some(id);
        self.set_pane_active(id);
        Some(TerminalView::focus(widget))
    }

    fn check_connections(&mut self, hosts: &mut Library) -> Task<Message> {
        let mut focus = false;
        let mut tasks = Vec::new();
        for session in &mut self.sessions {
            if let Some((request, ssh)) = &mut session.ssh {
                if let Some(result) = ssh.observe(false, false) {
                    if matches!(result, ConnectionResult::Connected) {
                        let saved = request.saved_connection();
                        let hint = ssh.host_system_hint();
                        if hint != HostSystem::Unknown {
                            session.completion_system = hint;
                        }
                        hosts.remember_host_system(saved, hint);
                        if let Some(socket) = ssh.monitor_socket() {
                            let target = Target::Remote {
                                socket,
                                endpoint: request.endpoint.clone(),
                            };
                            let hardware_target = target.clone();
                            tasks.push(Task::perform(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        crate::system::terminal::metrics::detect_host_system(target)
                                    })
                                    .await
                                    .unwrap_or(HostSystem::Unknown)
                                },
                                move |system| Message::HostSystemDetected {
                                    saved,
                                    system,
                                    target: hardware_target.clone(),
                                },
                            ));
                        }
                    }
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
            tasks.push(iced::widget::operation::focus(iced::widget::Id::new(
                SSH_INPUT_ID,
            )));
        }
        Task::batch(tasks)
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
            prompt_status_seen: false,
            completion_system: if ssh.is_none() {
                HostSystem::local()
            } else {
                HostSystem::Unknown
            },
            cwd: None,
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
        if self.renaming.as_ref().is_some_and(|rename| rename.id == id) {
            self.renaming = None;
        }
        if self
            .ssh_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.session == id)
        {
            self.ssh_prompt = None;
        }
        let pane = self.pane_of(id);
        let pane_becomes_empty = pane
            .and_then(|pane| self.panes.get(pane))
            .is_some_and(|content| content.tabs.len() == 1);
        let pane_neighbor = pane.and_then(|pane| {
            let content = self.panes.get(pane)?;
            if content.tabs.len() <= 1 {
                return None;
            }
            let index = content.tabs.iter().position(|tab| *tab == id)?;
            if index + 1 < content.tabs.len() {
                content.tabs.get(index + 1).copied()
            } else {
                index
                    .checked_sub(1)
                    .and_then(|index| content.tabs.get(index))
                    .copied()
            }
        });
        self.visible_commands.closed(id);
        self.catalog.close(id);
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
            if matches!(result, ConnectionResult::Connected) {
                hosts.remember_host_system(request.saved_connection(), ssh.host_system_hint());
            }
            hosts.record(request, result);
        }
        if let Some((request, _)) = &ssh {
            hosts.record_session_end(request);
        }
        drop(terminal);
        let mut sibling_active = None;
        if let Some(pane) = pane {
            if pane_becomes_empty {
                if self.panes.len() > 1 {
                    if let Some((_, sibling)) = self.panes.close(pane) {
                        sibling_active = self
                            .panes
                            .get(sibling)
                            .map(|content| content.active)
                            .filter(|id| *id != 0);
                    }
                } else if let Some(content) = self.panes.get_mut(pane) {
                    content.clear();
                }
            } else if let Some(content) = self.panes.get_mut(pane) {
                content.tabs.retain(|tab| *tab != id);
                if content.active == id {
                    content.active = pane_neighbor
                        .or_else(|| content.tabs.first().copied())
                        .unwrap_or(0);
                }
            }
        }
        let closing_active = active == Some(id);
        if closing_active {
            if return_to_hosts {
                return Navigation::Hosts;
            }
            let next = pane_neighbor
                .filter(|id| self.has_session(*id))
                .or_else(|| sibling_active.filter(|id| self.has_session(*id)))
                .or_else(|| {
                    if pane.is_some() && pane_becomes_empty {
                        self.focused_pane()
                            .filter(|pane| self.panes.get(*pane).is_some())
                            .and_then(|pane| self.panes.get(pane))
                            .map(|content| content.active)
                            .filter(|id| *id != 0 && self.has_session(*id))
                    } else {
                        None
                    }
                });
            if let Some(next) = next {
                return Navigation::Select(next);
            }
            if self.sessions.is_empty() {
                return Navigation::Hosts;
            }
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
        route: &crate::system::ssh::Route,
    ) -> Option<Target> {
        self.sessions.iter().rev().find_map(|session| {
            let (request, ssh) = session.ssh.as_ref()?;
            if ssh.pending
                || request.saved_host() != host
                || &request.endpoint != endpoint
                || &request.route != route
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

    fn toggle_drawer(&mut self, drawer: Drawer, active: Option<u64>) -> Task<Message> {
        let open = !self.monitor_visibility.value() || self.drawer != drawer;
        self.monitor_frame = Instant::now();
        if self.drawer != drawer && self.drawer_rendering() {
            self.outgoing = Some(self.drawer);
            self.transition = style::sidebar_animation().go(true, self.monitor_frame);
        }
        self.drawer = drawer;
        self.monitor_visibility.go_mut(open, self.monitor_frame);
        if self.monitor_open() {
            self.refresh_monitor(active)
        } else {
            self.monitor.discard_pending();
            Task::none()
        }
    }

    pub(crate) fn assistant_monitor_summary(&self, session_id: u64) -> Result<String, String> {
        if !self.has_session(session_id) {
            return Err("终端会话已关闭".into());
        }
        self.monitor.assistant_summary(session_id)
    }

    fn load_completion_values(&mut self, id: u64, active: Option<u64>) -> Task<Message> {
        let Some(session) = self
            .sessions
            .iter()
            .find(|s| s.terminal.id == id && active == Some(id))
        else {
            return Task::none();
        };
        if session.completion_shell() != crate::system::terminal::CompletionShell::Bash
            || !completion_catalog::linux(session.completion_system)
        {
            return Task::none();
        }
        let Some(input) = session.line.query() else {
            return Task::none();
        };
        let Some(source) = self.catalog.values(id).start(input) else {
            return Task::none();
        };
        let target = if session.ssh.is_some() {
            let Some(remote) = self.session_command_target(id) else {
                *self.catalog.values(id) = Default::default();
                return Task::none();
            };
            remote
        } else {
            Target::Local
        };
        Task::perform(
            completion_values::load(source, target, session.cwd.clone()),
            move |values| Message::CompletionValues(id, values),
        )
    }

    pub(crate) fn session_directory(&self, id: u64) -> Option<&str> {
        self.sessions
            .iter()
            .find(|s| s.terminal.id == id)?
            .cwd
            .as_deref()
    }

    pub(crate) fn session_host(&self, active: u64) -> Option<i64> {
        let session = self.sessions.iter().find(|s| s.terminal.id == active)?;
        session
            .ssh
            .as_ref()
            .map(|(request, _)| request.saved_host())
    }

    /// Only the exact currently selected, already authenticated SSH session is
    /// eligible for commands approved in the local AI assistant.
    pub(crate) fn session_command_target(&self, active: u64) -> Option<Target> {
        let session = self.sessions.iter().find(|s| s.terminal.id == active)?;
        let (request, ssh) = session.ssh.as_ref()?;
        if ssh.pending {
            return None;
        }
        let socket = ssh.monitor_socket().filter(|path| path.exists())?;
        Some(Target::Remote {
            socket,
            endpoint: request.endpoint.clone(),
        })
    }

    pub(crate) fn session_files(
        &self,
        active: u64,
    ) -> Option<crate::system::transfer::sftp::Target> {
        let session = self.sessions.iter().find(|s| s.terminal.id == active)?;
        let (request, ssh) = session.ssh.as_ref()?;
        if ssh.pending {
            return None;
        }
        let socket = ssh.monitor_socket().filter(|path| path.exists())?;
        Some(crate::system::transfer::sftp::Target::multiplexed(
            socket,
            request.endpoint.clone(),
        ))
    }

    pub(crate) fn outgoing_drawer(&self) -> Option<Drawer> {
        self.outgoing
    }

    pub(crate) fn open_drawer(&self) -> Option<Drawer> {
        self.monitor_visibility.value().then_some(self.drawer)
    }

    fn monitor_open(&self) -> bool {
        self.open_drawer() == Some(Drawer::Monitor)
    }

    pub(crate) fn drawer_rendering(&self) -> bool {
        self.monitor_visibility.value() || self.monitor_animating()
    }

    pub(crate) fn drawer(&self) -> Drawer {
        self.drawer
    }

    pub(crate) fn drawer_width(&self) -> f32 {
        shortcut_drawer_width(&self.panes, self.workspace_width)
    }

    pub(crate) fn monitor_animating(&self) -> bool {
        self.monitor_visibility.is_animating(self.monitor_frame)
            || self.transition.is_animating(self.monitor_frame)
    }

    pub(crate) fn advance_monitor_animation(&mut self, at: Instant) {
        self.monitor_frame = self.monitor_frame.max(at);
        if !self.transition.is_animating(self.monitor_frame) {
            self.outgoing = None;
        }
    }

    pub(crate) fn refresh_monitor_if_changed(&mut self, active: Option<u64>) -> Task<Message> {
        if self.monitor.target() != self.monitor_target(active) {
            self.refresh_monitor(active)
        } else {
            Task::none()
        }
    }

    pub(crate) fn refresh_monitor(&mut self, active: Option<u64>) -> Task<Message> {
        if !self.monitor_open() || self.ssh_prompt.is_some() {
            return Task::none();
        }
        let target_id = self.monitor_target(active);
        if self.monitor.target() != target_id {
            self.dismiss_process_menu();
        }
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
        if self.visible_commands.active() {
            subscriptions.push(
                iced::time::every(Duration::from_millis(250)).map(|_| Message::VisibleCommandTick),
            );
        }
        if self.monitor.collecting()
            && self.monitor_open()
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

    fn visible_ids(&self, _active: u64) -> Vec<u64> {
        pane_order(&self.panes)
            .into_iter()
            .filter_map(|pane| self.panes.get(pane))
            .filter(|content| !content.tabs.is_empty())
            .map(|content| content.active)
            .collect()
    }

    fn monitor_target(&self, active: Option<u64>) -> Option<u64> {
        let id = active?;
        let order = pane_order(&self.panes);
        if order.len() <= 1 {
            return Some(id);
        }
        order
            .into_iter()
            .find_map(|pane| {
                self.panes
                    .get(pane)
                    .and_then(|content| content.tabs.first().copied())
            })
            .or(Some(id))
    }

    pub(crate) fn view<'a, M: 'a>(
        &'a self,
        id: u64,
        commands: &Commands,
        hosts: &Library,
        shortcuts: iced_term::TerminalShortcuts,
        map: fn(Message) -> M,
        shortcut_content: [Option<Element<'a, M>>; 2],
    ) -> Option<Element<'a, M>> {
        self.sessions
            .iter()
            .find(|session| session.terminal.id == id)?;
        if let Ok(mut bounds) = self.pane_bounds.lock() {
            bounds.retain(|pane, _| self.panes.get(*pane).is_some());
        }
        let single = self.panes.len() == 1;
        let top_panes = top_pane_order(&self.panes);
        let panes: Element<'_, Message> =
            pane_grid::PaneGrid::new(&self.panes, |pane, content, _maximized| {
                pane_grid::Content::new(self.pane_view(
                    pane,
                    content,
                    id,
                    commands,
                    shortcuts,
                    !top_panes.contains(&pane),
                ))
            })
            .spacing(style::panel::PAGE_GAP)
            .min_size(PANE_GRID_MIN_SIZE)
            .on_resize(4.0, Message::PaneResized)
            .into();
        let progress = self
            .monitor_visibility
            .interpolate(0.0_f32, 1.0, self.monitor_frame)
            .clamp(0.0, 1.0);
        let mut workspace = row![panes.map(map)].height(Fill);
        let mut drawer_occupied = 0.0;
        let drawer_width = self.drawer_width();
        let incoming = self
            .transition
            .interpolate(0.0_f32, 1.0, self.monitor_frame);
        let layers = [
            (self.outgoing, 1.0 - incoming),
            (
                Some(self.drawer),
                if self.outgoing.is_some() {
                    incoming
                } else {
                    1.0
                },
            ),
        ];
        for ((drawer, share), shortcut) in layers.into_iter().zip(shortcut_content) {
            let Some(drawer) = drawer else { continue };
            let reveal = progress * share;
            if reveal <= 0.0 {
                continue;
            }
            let content = match drawer {
                Drawer::Monitor => self.monitor_target(Some(id)).and_then(|target| {
                    let session = self.sessions.iter().find(|s| s.terminal.id == target)?;
                    let label = if single && session.ssh.is_none() {
                        "本机"
                    } else {
                        session.title.as_str()
                    };
                    let system = session
                        .ssh
                        .as_ref()
                        .map_or_else(HostSystem::local, |(request, _)| {
                            hosts.host_system(request.saved_host())
                        });
                    Some(
                        self.monitor
                            .view(target, label, drawer_width, system)
                            .map(map),
                    )
                }),
                _ => shortcut,
            };
            if let Some(content) = content {
                drawer_occupied += (drawer_width + DRAWER_GAP) * reveal;
                let drawer = scrollable(container(content).width(drawer_width).height(Fill))
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::hidden(),
                    ))
                    .width(drawer_width * reveal)
                    .height(Fill);
                workspace = workspace
                    .push(Space::new().width(DRAWER_GAP * reveal))
                    .push(drawer);
            }
        }
        let toolbar = iced::widget::responsive(move |size| {
            let tabs: Element<'_, Message> = if let Some(slots) =
                top_tab_slots(&self.panes, size.width, drawer_occupied)
            {
                let mut tabs = row![].width(Fill);
                let mut cursor = 0.0;
                for slot in slots {
                    if slot.x > cursor {
                        tabs = tabs.push(Space::new().width(slot.x - cursor));
                    }
                    if let Some(content) = self.panes.get(slot.pane) {
                        tabs = tabs
                            .push(container(self.pane_tabs(slot.pane, content)).width(slot.width));
                    }
                    cursor = slot.x + slot.width;
                }
                tabs.into()
            } else {
                // If many very narrow panes leave no room for an aligned
                // strip, keep every tab reachable in one scrollable row.
                let tabs = top_panes.iter().fold(row![].spacing(12), |tabs, pane| {
                    match self.panes.get(*pane) {
                        Some(content) => tabs.push(self.pane_tab_strip(*pane, content)),
                        None => tabs,
                    }
                });
                scroll_tabs(tabs.into())
            };
            terminal_header(tabs, self.toolbar_controls(id))
        })
        .height(iced::Shrink);
        Some(
            sensor(
                container(column![
                    container(Element::from(toolbar).map(map))
                        .padding(iced::Padding::ZERO.bottom(4)),
                    self.process_layer(workspace.into(), id, map)
                ])
                .padding(style::panel::page_padding())
                .width(Fill)
                .height(Fill),
            )
            .on_show(move |size| map(Message::ResizeWorkspace(size.width)))
            .on_resize(move |size| map(Message::ResizeWorkspace(size.width)))
            .into(),
        )
    }

    fn render_pane<'a>(
        &self,
        session: &'a Session,
        active: bool,
        commands: &Commands,
        shortcuts: iced_term::TerminalShortcuts,
    ) -> Element<'a, Message> {
        let lock = self.visible_commands.lock_for(session.terminal.id);
        let terminal = if self.ssh_prompt.is_some() {
            Space::new().width(Fill).height(Fill).into()
        } else if lock.is_some() {
            self.terminal_view(&session.terminal, false, false, false, shortcuts)
        } else if active {
            self.terminal_with_completion(session, commands, shortcuts)
        } else {
            self.terminal_view(&session.terminal, false, false, false, shortcuts)
        };
        let terminal = if let Some((token, cancelling, blocked)) = lock {
            let text = if cancelling {
                "正在停止 AI 命令，等待终端返回提示符…"
            } else if blocked {
                "输入已拦截：AI 正在操作此终端，请等待或停止。"
            } else {
                "AI 正在操作此终端，输入暂时锁定。"
            };
            column![
                row![
                    style::caption(text).width(Fill),
                    button(style::caption("停止")).style(quiet).on_press_maybe(
                        (!cancelling).then_some(Message::CancelVisibleCommand(token))
                    )
                ]
                .align_y(iced::Center)
                .spacing(6),
                terminal
            ]
            .height(Fill)
            .spacing(4)
            .into()
        } else {
            terminal
        };
        style::panel::continuous(
            container(terminal)
                .padding(style::panel::NAV_INSET)
                .width(Fill)
                .height(Fill)
                .clip(true)
                .into(),
            style::TERMINAL_CANVAS,
        )
    }

    fn pane_view<'a>(
        &'a self,
        pane: pane_grid::Pane,
        content: &'a PaneState,
        focused_id: u64,
        commands: &Commands,
        shortcuts: iced_term::TerminalShortcuts,
        show_tabs: bool,
    ) -> Element<'a, Message> {
        let Some(session) = self
            .sessions
            .iter()
            .find(|session| session.terminal.id == content.active)
        else {
            return Space::new().width(Fill).height(Fill).into();
        };
        let mut body = column![];
        if show_tabs {
            body = body.push(self.pane_tabs(pane, content));
        }
        let body: Element<'a, Message> = body
            .push(
                mouse_area(self.render_pane(
                    session,
                    content.active == focused_id,
                    commands,
                    shortcuts,
                ))
                .on_press(Message::FocusPane(pane)),
            )
            .spacing(4)
            .height(Fill)
            .width(Fill)
            .into();
        tab_strip::track_pane(body, pane, Arc::clone(&self.pane_bounds))
    }

    fn pane_tabs(&self, pane: pane_grid::Pane, content: &PaneState) -> Element<'_, Message> {
        scroll_tabs(self.pane_tab_strip(pane, content))
    }

    fn pane_tab_strip(&self, pane: pane_grid::Pane, content: &PaneState) -> Element<'_, Message> {
        let active = content.active;
        let renaming = self.renaming.as_ref();
        let items = content.tabs.iter().fold(row![].spacing(6), |tabs, id| {
            let Some(session) = self
                .sessions
                .iter()
                .find(|session| session.terminal.id == *id)
            else {
                return tabs;
            };
            let is_active = *id == active;
            let mut label = session.title.chars().take(24).collect::<String>();
            if session.title.chars().count() > 24 {
                label.push('…');
            }
            let title: Element<'_, Message> = if renaming.is_some_and(|rename| rename.id == *id) {
                let value = renaming
                    .map(|rename| rename.value.as_str())
                    .unwrap_or_default();
                let input = style::ui_input("重命名标签", value)
                    .id(iced::widget::Id::new(TAB_RENAME_INPUT_ID))
                    .on_input(Message::TabRenameInput)
                    .on_submit(Message::TabRenameCommit)
                    .padding([4, 6])
                    .width(180);
                click_outside::marker(input, self.rename_click_flag())
            } else {
                button(if is_active {
                    style::raw_heading(label)
                } else {
                    style::raw_caption(label)
                })
                .style(quiet)
                .padding([4, 8])
                .on_press(Message::Select(*id))
                .into()
            };
            let close = button(icon(Icon::Close, MUTED, 12))
                .style(quiet)
                .padding(4)
                .on_press(Message::Close(*id));
            tabs.push(
                container(row![title, close].spacing(2).align_y(iced::Center))
                    .padding([2, 4])
                    .style(move |theme| {
                        if is_active {
                            let mut look = style::card(theme, style::ACCENT_SURFACE, 8);
                            look.border.color = style::ACCENT.resolve(theme).scale_alpha(0.45);
                            look
                        } else {
                            style::card(theme, style::PANEL, 8)
                        }
                    }),
            )
        });
        tab_strip::view(
            items.push(terminal_icon_button(
                Icon::Plus,
                "新建终端",
                Message::OpenInPane(pane),
                false,
            )),
            content.tabs.clone(),
            pane,
            Arc::clone(&self.pane_bounds),
            renaming.map(|rename| rename.id),
            self.panes.len() > 1,
        )
    }

    fn toolbar_controls(&self, id: u64) -> Element<'_, Message> {
        let mut toolbar = row![
            self.split_controls(),
            terminal_icon_button(
                Icon::ArrowDownToLine,
                "回到底部",
                Message::Latest(id),
                false
            ),
        ]
        .align_y(iced::Center)
        .spacing(8);
        for (drawer, symbol, label) in [
            (Drawer::Monitor, Icon::Activity, "系统监控"),
            (Drawer::Notes, Icon::Notebook, "笔记"),
            (Drawer::Commands, Icon::Code, "命令库"),
            (Drawer::Files, Icon::Folder, "文件"),
            (Drawer::Ai, Icon::Sparkles, "AI 助手"),
        ] {
            toolbar = toolbar.push(terminal_icon_button(
                symbol,
                label,
                Message::ToggleDrawer(drawer),
                self.open_drawer() == Some(drawer),
            ));
        }
        toolbar.into()
    }

    fn split_controls(&self) -> Element<'static, Message> {
        row![terminal_icon_button(
            Icon::Split,
            "拆分",
            Message::Split(SplitDirection::Right),
            false
        )]
        .spacing(2)
        .align_y(iced::Center)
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
            .map(|query| {
                self.catalog.list_for(
                    id,
                    query,
                    commands,
                    session.ssh.is_none(),
                    session.completion_system,
                    session.completion_shell(),
                )
            })
            .unwrap_or_default();
        let anchor = session
            .line
            .query()
            .and_then(|query| session.completion_anchor(query));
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
        let count = items.len();
        let first = session.line.visible_start(count);
        let visible = count.min(completion::VISIBLE_ROWS);
        let height = 30.0 + 26.0 * visible as f32;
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
        let mut options = column![];
        for (index, item) in items.into_iter().enumerate().skip(first).take(visible) {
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
        // Keep the keyboard hint as a quiet footer rather than using a title
        // and a row/count indicator above the suggestions.
        options = options.push(
            container(row![
                Space::new().width(Fill),
                style::caption("↑↓ 选择 · Tab 填入"),
            ])
            .padding([4, 7]),
        );
        let bubble = container(options)
            .width(width)
            .padding(4)
            .style(|t| style::card(t, style::PANEL, 8));
        // Capture the wheel even at the first / last page, so it never scrolls
        // the terminal behind the popup. The five-row window moves independently.
        let bubble =
            mouse_area(bubble).on_scroll(move |delta| Message::ScrollCompletion(id, delta));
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

fn scroll_tabs<'a>(tabs: Element<'a, Message>) -> Element<'a, Message> {
    tab_strip::horizontal_wheel(
        scrollable(tabs)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(3).scroller_width(3),
            ))
            .width(Fill),
    )
}

fn terminal_header<'a>(
    tabs: Element<'a, Message>,
    actions: Element<'a, Message>,
) -> Element<'a, Message> {
    row![tabs, actions]
        .spacing(HEADER_SPACING)
        .align_y(iced::Center)
        .width(Fill)
        .into()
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

// All keyboard, clipboard and suggestion interactions must pass the same
// exact-session lock. The recent completion popup wheel is also user input.
fn user_input_target(message: &Message, pending_paste: Option<u64>) -> Option<u64> {
    match message {
        Message::TerminalEvent(Event::BackendCall(
            id,
            BackendCommand::Write(_) | BackendCommand::MouseReport(..) | BackendCommand::Scroll(_),
        )) => Some(*id),
        Message::ContextPaste(id)
        | Message::ContextPasteRead(id, ..)
        | Message::TerminalEvent(
            Event::RequestClipboardPaste(id)
            | Event::Complete(id)
            | Event::NavigateCompletion(id, _)
            | Event::DismissCompletion(id),
        )
        | Message::InsertCompletion(id, _)
        | Message::ScrollCompletion(id, _) => Some(*id),
        Message::ResolvePaste(_) => pending_paste,
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn completion_popup_and_terminal_input_share_exact_ai_lock() {
    let id = 10;
    let mut commands = visible_command::VisibleCommands::default();
    let token = commands.begin(id, std::time::Instant::now()).unwrap();
    let input = [
        Message::ScrollCompletion(id, iced::mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 }),
        Message::InsertCompletion(id, Some("uptime".into())),
        Message::TerminalEvent(Event::NavigateCompletion(id, 1)),
        Message::TerminalEvent(Event::Complete(id)),
        Message::TerminalEvent(Event::DismissCompletion(id)),
        Message::TerminalEvent(Event::BackendCall(id, BackendCommand::Write(vec![b'a']))),
        Message::TerminalEvent(Event::BackendCall(id, BackendCommand::Scroll(1))),
        Message::ContextPaste(id),
        Message::ResolvePaste(true),
    ];
    for message in input {
        assert!(
            user_input_target(&message, Some(id))
                .is_some_and(|target| commands.block_input(target))
        );
    }
    assert!(
        !user_input_target(
            &Message::ScrollCompletion(11, iced::mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 }),
            Some(id)
        )
        .is_some_and(|target| commands.block_input(target))
    );
    assert!(user_input_target(&Message::ContextCopy(id), Some(id)).is_none());
    assert!(
        user_input_target(
            &Message::TerminalEvent(Event::BackendCall(
                id,
                BackendCommand::ProcessAlacrittyEvent(AlacrittyEvent::Wakeup)
            )),
            Some(id)
        )
        .is_none()
    );
    commands.event(id, ":busy");
    commands.event(id, ":status:0");
    commands.event(id, ":ready");
    assert!(commands.poll(token).unwrap().is_ok());
    assert!(!commands.block_input(id));
}

#[cfg(test)]
#[test]
fn shortcut_drawer_shrinks_with_the_terminal_card_and_restores_its_width() {
    let (state, _) = pane_grid::State::new(PaneState::new(1));

    assert_eq!(shortcut_drawer_width(&state, 1000.0), 384.0);
    assert_eq!(shortcut_drawer_width(&state, 784.0), 384.0);
    assert!((shortcut_drawer_width(&state, 616.0) - 300.0).abs() < 0.1);
    assert_eq!(shortcut_drawer_width(&state, 400.0), 192.0);
    assert_eq!(shortcut_drawer_width(&state, 320.0), 192.0);
    assert_eq!(shortcut_drawer_width(&state, 1000.0), 384.0);
}

#[cfg(test)]
#[test]
fn shortcut_drawer_respects_individual_split_terminal_cards() {
    let (mut state, left) = pane_grid::State::new(PaneState::new(1));
    let (_, split) = state
        .split(pane_grid::Axis::Vertical, left, PaneState::new(2))
        .expect("split right");

    assert_eq!(shortcut_drawer_width(&state, 1500.0), 384.0);
    let drawer = shortcut_drawer_width(&state, 1000.0);
    assert!((drawer - 325.3).abs() < 1.0);

    state.resize(split, 0.3);
    let drawer = shortcut_drawer_width(&state, 1000.0);
    let grid_width = 1000.0 - style::panel::page_padding().x() - DRAWER_GAP - drawer;
    let regions = state.layout().pane_regions(
        style::panel::PAGE_GAP as f32,
        PANE_GRID_MIN_SIZE,
        Size::new(grid_width, 10_000.0),
    );
    assert!(drawer >= DRAWER_MIN_WIDTH && drawer < DRAWER_MAX_WIDTH);
    assert!(regions.values().all(|pane| pane.width >= drawer));
    assert_eq!(shortcut_drawer_width(&state, 500.0), 192.0);
}

#[cfg(test)]
#[test]
fn shortcut_drawers_are_exclusive_and_stop_monitor_when_switched() {
    let mut terminals = Terminals::new();
    let _ = terminals.toggle_drawer(Drawer::Monitor, Some(1));
    assert_eq!(terminals.open_drawer(), Some(Drawer::Monitor));
    assert!(terminals.monitor.collecting());
    for drawer in [Drawer::Notes, Drawer::Commands, Drawer::Files, Drawer::Ai] {
        terminals.advance_monitor_animation(terminals.monitor_frame + Duration::from_secs(1));
        assert_eq!(terminals.outgoing_drawer(), None);
        let previous = terminals.open_drawer();
        let _ = terminals.toggle_drawer(drawer, Some(1));
        assert_eq!(terminals.open_drawer(), Some(drawer));
        assert_eq!(terminals.outgoing_drawer(), previous);
        terminals.advance_monitor_animation(terminals.monitor_frame + Duration::from_millis(100));
        let share = terminals
            .transition
            .interpolate(0.0_f32, 1.0, terminals.monitor_frame);
        assert!(share > 0.0 && share < 1.0);
        assert!(!terminals.monitor_open());
    }
    let _ = terminals.toggle_drawer(Drawer::Ai, Some(1));
    assert_eq!(terminals.open_drawer(), None);
    let _ = terminals.toggle_drawer(Drawer::Monitor, Some(1));
    assert_eq!(terminals.open_drawer(), Some(Drawer::Monitor));
    assert!(terminals.monitor.collecting());
    terminals.monitor.set_collecting(false);
    let _ = terminals.toggle_drawer(Drawer::Monitor, Some(1));
    let _ = terminals.toggle_drawer(Drawer::Monitor, Some(1));
    assert!(!terminals.monitor.collecting());
}

#[cfg(test)]
#[test]
fn splitting_right_then_down_nests_both_axes_in_one_grid() {
    let (mut state, root) = pane_grid::State::new(PaneState::new(1));
    let right = split_pane_state(&mut state, root, SplitDirection::Right, PaneState::new(2))
        .expect("split right");
    let down = split_pane_state(&mut state, right, SplitDirection::Down, PaneState::new(3))
        .expect("split down");
    assert_eq!(pane_order(&state), [root, right, down]);
    assert_eq!(top_pane_order(&state), [root, right]);
    assert_eq!(state.len(), 3);
    match state.layout() {
        pane_grid::Node::Split { axis, a, b, .. } => {
            assert_eq!(*axis, pane_grid::Axis::Vertical);
            assert!(matches!(**a, pane_grid::Node::Pane(pane) if pane == root));
            match &**b {
                pane_grid::Node::Split { axis, a, b, .. } => {
                    assert_eq!(*axis, pane_grid::Axis::Horizontal);
                    assert!(matches!(**a, pane_grid::Node::Pane(pane) if pane == right));
                    assert!(matches!(**b, pane_grid::Node::Pane(pane) if pane == down));
                }
                _ => panic!("expected the right column to split down"),
            }
        }
        _ => panic!("expected a split layout"),
    }
    let merged = flush_panes(&state, Some(3));
    assert_eq!(merged.tabs, [1, 2, 3]);
    assert_eq!(merged.active, 3);
}

#[cfg(test)]
#[test]
fn top_tab_strip_uses_only_panes_on_the_upper_edge() {
    let (mut state, root) = pane_grid::State::new(PaneState::new(1));
    let down = split_pane_state(&mut state, root, SplitDirection::Down, PaneState::new(2))
        .expect("split down");
    let _ = split_pane_state(&mut state, down, SplitDirection::Right, PaneState::new(3))
        .expect("split lower pane right");
    assert_eq!(top_pane_order(&state), [root]);
}

#[cfg(test)]
#[test]
fn top_tab_slots_follow_split_geometry_and_reserve_the_toolbar() {
    let (mut state, left) = pane_grid::State::new(PaneState::new(1));
    let (right, split) = state
        .split(pane_grid::Axis::Vertical, left, PaneState::new(2))
        .expect("split right");
    for (ratio, drawer_width) in [(0.5, 0.0), (0.35, 0.0), (0.5, 320.0)] {
        state.resize(split, ratio);
        let header_width = 1350.0;
        let slots = top_tab_slots(&state, header_width, drawer_width).expect("aligned tabs");
        let regions = state.layout().pane_regions(
            style::panel::PAGE_GAP as f32,
            PANE_GRID_MIN_SIZE,
            Size::new(header_width - drawer_width, 10_000.0),
        );
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].pane, left);
        assert_eq!(slots[0].x, regions[&left].x);
        assert_eq!(slots[1].pane, right);
        assert_eq!(slots[1].x, regions[&right].x);
        assert!(slots[1].x + slots[1].width <= header_width - TOOLBAR_WIDTH - HEADER_SPACING);
    }
}

#[cfg(test)]
#[test]
fn very_narrow_split_headers_use_the_scrollable_fallback() {
    let (mut state, left) = pane_grid::State::new(PaneState::new(1));
    let right = split_pane_state(&mut state, left, SplitDirection::Right, PaneState::new(2))
        .expect("split right");
    let _ = split_pane_state(&mut state, right, SplitDirection::Right, PaneState::new(3))
        .expect("split right again");
    assert!(top_tab_slots(&state, 600.0, 0.0).is_none());
}

#[cfg(test)]
#[test]
fn moving_tabs_between_nested_panes_updates_active_and_closes_empty_pane() {
    let mut terminals = Terminals::new();
    let (mut state, root) = pane_grid::State::new(PaneState {
        tabs: vec![1, 2, 3],
        active: 2,
    });
    let right = split_pane_state(
        &mut state,
        root,
        SplitDirection::Right,
        PaneState {
            tabs: vec![4, 5],
            active: 4,
        },
    )
    .expect("split right");
    terminals.panes = state;

    assert!(terminals.move_tab_to_pane(3, right));
    let source = terminals.panes.get(root).expect("source pane");
    assert_eq!(source.tabs, [1, 2]);
    assert_eq!(source.active, 2);
    let target = terminals.panes.get(right).expect("target pane");
    assert_eq!(target.tabs, [4, 5, 3]);
    assert_eq!(target.active, 3);

    assert!(terminals.move_tab_to_pane(2, right));
    let source = terminals.panes.get(root).expect("source pane");
    assert_eq!(source.tabs, [1]);
    assert_eq!(source.active, 1);
    let target = terminals.panes.get(right).expect("target pane");
    assert_eq!(target.tabs, [4, 5, 3, 2]);
    assert_eq!(target.active, 2);

    assert!(terminals.move_tab_to_pane(1, right));
    assert!(terminals.panes.get(root).is_none());
    assert_eq!(terminals.panes.len(), 1);
    let target = terminals.panes.get(right).expect("target pane");
    assert_eq!(target.tabs, [4, 5, 3, 2, 1]);
    assert_eq!(target.active, 1);

    assert!(!terminals.move_tab_to_pane(4, right));
    assert!(!terminals.move_tab_to_pane(99, right));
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
    let (nav, _) = terminals.update(
        Message::Split(SplitDirection::Right),
        Some(first),
        false,
        &mut hosts,
        &commands,
    );
    let Navigation::Select(second) = nav else {
        panic!("expected a split copy")
    };
    assert_ne!(second, first);
    assert_eq!(terminals.visible_ids(second), [first, second]);

    let (nav, _) = terminals.update(
        Message::Split(SplitDirection::Down),
        Some(second),
        false,
        &mut hosts,
        &commands,
    );
    let Navigation::Select(third) = nav else {
        panic!("expected a nested split copy")
    };
    assert_ne!(third, first);
    assert_ne!(third, second);
    assert_eq!(terminals.visible_ids(third), [first, second, third]);
    assert!(matches!(
        terminals
            .update(
                Message::TerminalEvent(Event::PaneFocused(second)),
                Some(third),
                false,
                &mut hosts,
                &commands
            )
            .0,
        Navigation::Select(id) if id == second
    ));
    assert_eq!(terminals.monitor_target(Some(second)), Some(first));

    let sessions = terminals.count();
    let (nav, _) = terminals.update(
        Message::MergePanes,
        Some(third),
        false,
        &mut hosts,
        &commands,
    );
    assert!(matches!(nav, Navigation::Select(id) if id == third));
    assert_eq!(terminals.count(), sessions);
    assert_eq!(terminals.visible_ids(third), [third]);
}

#[cfg(all(test, unix))]
#[test]
#[ignore = "requires isolated HOME and real local PTYs"]
fn tab_menu_closing_actions_distinguish_global_and_group_scope() {
    assert!(
        std::env::var("HOME")
            .unwrap_or_default()
            .starts_with("/tmp/oshell-split-pty.")
    );
    fn selected(nav: Navigation) -> u64 {
        match nav {
            Navigation::Select(id) => id,
            _ => panic!("expected a selected session"),
        }
    }
    fn action(
        terminals: &mut Terminals,
        hosts: &mut Library,
        commands: &Commands,
        id: u64,
        active: u64,
        action: TabMenuAction,
    ) -> Navigation {
        terminals
            .update(
                Message::TabMenuAction { id, action },
                Some(active),
                false,
                hosts,
                commands,
            )
            .0
    }
    let mut terminals = Terminals::new();
    let mut hosts = Library::new();
    let commands = Commands::new();

    let left_a = selected(terminals.open_local(false));
    let left = terminals.pane_of(left_a).unwrap();
    let left_b = selected(terminals.open_local_in(false, Some(left)));
    let right_a = selected(terminals.split_pane(left_b, SplitDirection::Right, false, &mut hosts));
    let right = terminals.pane_of(right_a).unwrap();
    let right_b = selected(terminals.open_local_in(false, Some(right)));
    let token = terminals
        .visible_commands
        .begin(right_a, Instant::now())
        .unwrap();

    // Keep a background tab in its group without closing another pane or AI-owned PTY.
    assert_eq!(
        selected(action(
            &mut terminals,
            &mut hosts,
            &commands,
            left_a,
            right_b,
            TabMenuAction::KeepInGroup
        )),
        left_a
    );
    assert!(!terminals.has_session(left_b));
    assert_eq!(terminals.tab_scope(left_a).unwrap(), [left_a]);
    assert_eq!(terminals.tab_scope(right_b).unwrap(), [right_a, right_b]);
    assert_eq!(terminals.panes.len(), 2);
    assert!(terminals.visible_commands.lock_for(right_a).is_some());

    // Closing the right group collapses its pane, preserves the active left tab,
    // and reports the closed AI session instead of leaving an orphaned lock.
    assert_eq!(
        selected(action(
            &mut terminals,
            &mut hosts,
            &commands,
            right_b,
            left_a,
            TabMenuAction::CloseGroup
        )),
        left_a
    );
    assert_eq!(terminals.count(), 1);
    assert_eq!(terminals.panes.len(), 1);
    assert!(terminals.visible_commands.poll(token).unwrap().is_err());
    assert!(!terminals.visible_commands.active());

    // The split-only commands cannot close the final single group via a stale menu.
    assert!(matches!(
        action(
            &mut terminals,
            &mut hosts,
            &commands,
            left_a,
            left_a,
            TabMenuAction::CloseGroup
        ),
        Navigation::Stay
    ));
    assert!(terminals.has_session(left_a));

    let right_a = selected(terminals.split_pane(left_a, SplitDirection::Right, false, &mut hosts));
    let right = terminals.pane_of(right_a).unwrap();
    let right_b = selected(terminals.open_local_in(false, Some(right)));
    let down = selected(terminals.split_pane(right_b, SplitDirection::Down, false, &mut hosts));
    // Close other tabs globally, not only in the selected tab's pane.
    assert_eq!(
        selected(action(
            &mut terminals,
            &mut hosts,
            &commands,
            right_a,
            down,
            TabMenuAction::CloseOthers
        )),
        right_a
    );
    assert_eq!(terminals.count(), 1);
    assert_eq!(terminals.panes.len(), 1);
    assert_eq!(terminals.tab_scope(right_a).unwrap(), [right_a]);
    assert_eq!(terminals.last_selected, Some(right_a));

    // Close all continues to be a global action across split groups.
    let new_pane =
        selected(terminals.split_pane(right_a, SplitDirection::Right, false, &mut hosts));
    assert!(matches!(
        action(
            &mut terminals,
            &mut hosts,
            &commands,
            right_a,
            new_pane,
            TabMenuAction::CloseAll
        ),
        Navigation::Hosts
    ));
    assert_eq!(terminals.count(), 0);
    assert_eq!(terminals.panes.len(), 1);
    assert!(terminals.panes.iter().all(|(_, pane)| pane.tabs.is_empty()));
}
