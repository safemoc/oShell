//! 文件管理：左侧本机目录与右侧远程工作区。
use crate::style::control::button;
mod context;
mod layout;
mod remote;
use crate::{
    style::{
        self, ACCENT, CANVAS, GOLD, HOSTS_PANEL, Icon, MUTED, PANEL, RED, TEXT, caption, heading,
        icon, quiet, raw_caption, secondary, surface, ui_input, ui_pick_list, ui_text,
    },
    system::transfer::{self, Entry, Kind, Listing},
};
use iced::{
    Element, Fill, Task,
    widget::{
        Space, button as native_button, column, container, mouse_area, row, rule, scrollable,
        sensor, text::Wrapping,
    },
};
use std::{
    fmt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const ROWS: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostChoice {
    pub id: i64,
    pub name: String,
}
impl fmt::Display for HostChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Resize(f32),
    ContextPosition(iced::Point),
    ContextOpen(context::Target),
    ContextPick(context::Action),
    ContextClose,
    Search(String),
    ChangePath(String),
    Submit,
    Go(PathBuf),
    Select(PathBuf),
    Clear,
    OpenRename,
    RenameText(String),
    OpenDelete,
    CancelLocalAction,
    ConfirmLocalAction,
    LocalActionDone(PathBuf, Result<(), String>),
    Back,
    Forward,
    Up,
    Home,
    Refresh,
    Pick(HostChoice),
    Connect,
    IndependentPrompt(u64, crate::system::ssh::Prompt),
    IndependentReady(u64, Result<transfer::sftp::Target, String>),
    IndependentAnswer(crate::system::credentials::Secret),
    ConfirmIndependent,
    CancelIndependent,
    Test,
    RemoteTestDone(u64, Result<String, String>),
    Disconnect,
    RemotePath(String),
    RemoteSubmit,
    RemoteGo(String),
    RemoteUp,
    RemoteBack,
    RemoteForward,
    RemoteHome,
    RemoteClear,
    RemoteOpenRename,
    RemoteRenameText(String),
    RemoteOpenDelete,
    RemoteCancelAction,
    RemoteConfirmAction,
    RemoteActionDone(u64, Result<(), String>),
    RemoteRefresh,
    RemoteSelect(String),
    RemoteLoaded(u64, Move, Result<transfer::sftp::Directory, String>),
    Upload,
    Download,
    TransferDone(u64, remote::Direction, Result<(u64, usize, usize), String>),
    Loaded(u64, PathBuf, Move, Result<Listing, String>),
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Move {
    New,
    Back,
    Forward,
    Refresh,
}

enum LocalAction {
    Rename { name: String },
    Delete,
}

pub(crate) struct Files {
    context_menu: Option<context::Target>,
    context_position: iced::Point,
    home: PathBuf,
    path: PathBuf,
    path_input: String,
    search: String,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    selected: Option<PathBuf>,
    local_action: Option<LocalAction>,
    editing_local: bool,
    terminal_dir: Option<String>,
    pending_dir: Option<String>,
    remote: Option<i64>,
    sftp: remote::Pane,
    independent: Option<remote::Authentication>,
    independent_nonce: u64,
    listing: Option<Listing>,
    error: Option<String>,
    request: u64,
    loading: bool,
    width: f32,
}

impl Default for Files {
    fn default() -> Self {
        let home = transfer::home();
        Self {
            context_menu: None,
            context_position: iced::Point::ORIGIN,
            path: home.clone(),
            path_input: home.to_string_lossy().into(),
            home,
            search: String::new(),
            back: vec![],
            forward: vec![],
            selected: None,
            local_action: None,
            editing_local: false,
            terminal_dir: None,
            pending_dir: None,
            remote: None,
            sftp: remote::Pane::default(),
            independent: None,
            independent_nonce: 0,
            listing: None,
            error: None,
            request: 0,
            loading: false,
            width: 0.0,
        }
    }
}

impl Files {
    // Remember the last shell report independently from manual file navigation.
    // A transfer or initial SFTP home lookup can delay a change; only keep the latest.
    pub(crate) fn follow_directory(&mut self, cwd: Option<&str>, reopen: bool) -> Task<Message> {
        if reopen || self.terminal_dir.as_deref() != cwd {
            self.dismiss_context();
            self.terminal_dir = cwd.map(str::to_owned);
            self.pending_dir = self.terminal_dir.clone();
        }
        let Some(path) = self.pending_dir.as_ref() else {
            return Task::none();
        };
        if self.remote.is_some() {
            if !self.sftp.can_browse() {
                return Task::none();
            }
            let path = path.clone();
            self.pending_dir = None;
            return self.sftp.load(path, Move::New);
        }
        if self.editing_local {
            return Task::none();
        }
        let path = PathBuf::from(path);
        self.pending_dir = None;
        self.load(path, Move::New)
    }

    pub(crate) fn enter(&mut self) -> Task<Message> {
        if self.listing.is_none() && !self.loading {
            self.load(self.path.clone(), Move::Refresh)
        } else {
            Task::none()
        }
    }
    fn load(&mut self, path: PathBuf, direction: Move) -> Task<Message> {
        self.dismiss_context();
        self.local_action = None;
        self.request = self.request.wrapping_add(1);
        self.loading = true;
        self.error = None;
        let request = self.request;
        Task::perform(
            async move {
                let source = path.clone();
                let result = tokio::task::spawn_blocking(move || transfer::list(&source))
                    .await
                    .map_err(|_| "无法读取目录".to_owned())
                    .and_then(|r| r.map_err(|e| e.to_string()));
                (path, result)
            },
            move |(path, result)| Message::Loaded(request, path, direction, result),
        )
    }
    pub(crate) fn update(&mut self, msg: Message) -> Task<Message> {
        if !matches!(
            &msg,
            Message::ContextPosition(_) | Message::ContextOpen(_) | Message::ContextPick(_)
        ) {
            self.dismiss_context();
        }
        match msg {
            Message::ContextPosition(position) => self.context_position = position,
            Message::ContextOpen(target) => self.open_context(target),
            Message::ContextPick(action) => return self.pick_context(action),
            Message::ContextClose => {}

            Message::IndependentPrompt(nonce, prompt) => {
                return self.independent_prompt(nonce, prompt);
            }
            Message::IndependentReady(nonce, result) => {
                return self.independent_ready(nonce, result);
            }
            Message::IndependentAnswer(answer) => self.edit_independent(answer),
            Message::ConfirmIndependent => self.confirm_independent(),
            Message::CancelIndependent => self.cancel_independent(),
            Message::Resize(w) => self.width = w,
            Message::Search(s) => self.search = s,
            Message::ChangePath(s) => self.path_input = s,
            Message::Submit => {
                let s = self.path_input.trim();
                if !s.is_empty() {
                    let raw = Path::new(s);
                    let path = if s == "~" {
                        self.home.clone()
                    } else if let Some(rest) = s.strip_prefix("~/") {
                        self.home.join(rest)
                    } else if raw.is_absolute() {
                        raw.to_path_buf()
                    } else {
                        self.path.join(raw)
                    };
                    return self.load(path, Move::New);
                }
            }
            Message::Go(path) => return self.load(path, Move::New),
            Message::Select(path) => {
                self.selected = Some(path);
                self.local_action = None;
            }
            Message::Clear => {
                self.selected = None;
                self.local_action = None;
            }
            Message::OpenRename => {
                if let Some(entry) = self.editable_local_entry() {
                    self.local_action = Some(LocalAction::Rename {
                        name: entry.name.clone(),
                    });
                }
            }
            Message::RenameText(value) => {
                if let Some(LocalAction::Rename { name }) = &mut self.local_action {
                    *name = value;
                }
            }
            Message::OpenDelete => {
                if self.editable_local_entry().is_some() {
                    self.local_action = Some(LocalAction::Delete);
                }
            }
            Message::CancelLocalAction => self.local_action = None,
            Message::ConfirmLocalAction => return self.commit_local_action(),
            Message::LocalActionDone(directory, result) => {
                self.editing_local = false;
                if self.path == directory && !self.loading {
                    match result {
                        Ok(()) => return self.load(directory, Move::Refresh),
                        Err(error) => self.error = Some(error),
                    }
                }
            }
            Message::Pick(host) => {
                if self.remote != Some(host.id) && !self.sftp.busy() && self.sftp.pending.is_none()
                {
                    self.remote = Some(host.id);
                    self.sftp.reset();
                }
            }
            Message::Connect | Message::Test => {}
            Message::RemoteTestDone(nonce, result) => self.sftp.test_done(nonce, result),
            Message::Disconnect => {
                if !self.sftp.busy() {
                    self.sftp.reset();
                }
            }
            Message::RemotePath(path) => self.sftp.path_input = path,
            Message::RemoteSubmit => {
                if !self.sftp.path_input.trim().is_empty() {
                    let path = self.sftp.resolve(&self.sftp.path_input);
                    return self.sftp.load(path, Move::New);
                }
            }
            Message::RemoteGo(path) => return self.sftp.load(path, Move::New),
            Message::RemoteUp => return self.sftp.up(),
            Message::RemoteBack => return self.sftp.back(),
            Message::RemoteForward => return self.sftp.forward(),
            Message::RemoteHome => return self.sftp.home(),
            Message::RemoteRefresh => return self.sftp.load(self.sftp.current(), Move::Refresh),
            Message::RemoteSelect(path) => self.sftp.select(path),
            Message::RemoteClear => self.sftp.clear_selection(),
            Message::RemoteOpenRename => self.sftp.open_rename(),
            Message::RemoteRenameText(name) => self.sftp.rename_text(name),
            Message::RemoteOpenDelete => self.sftp.open_delete(),
            Message::RemoteCancelAction => self.sftp.action = None,
            Message::RemoteConfirmAction => return self.sftp.commit_action(),
            Message::RemoteActionDone(nonce, result) => {
                return self.sftp.action_done(nonce, result);
            }
            Message::RemoteLoaded(id, direction, result) => self.sftp.loaded(id, direction, result),
            Message::Upload => {
                if !self.editing_local
                    && let Some((file, kind)) = self.local_upload()
                {
                    return self.sftp.upload(file, kind);
                }
            }
            Message::Download if !self.editing_local => {
                return self.sftp.download(self.path.clone());
            }
            Message::Download => {}
            Message::TransferDone(id, direction, result) => {
                use crate::system::logging::{self, Event};
                logging::record(if result.is_ok() {
                    Event::TransferSucceeded
                } else {
                    Event::TransferFailed
                });
                if self.sftp.finished(id, direction, result) {
                    return match direction {
                        remote::Direction::Upload => {
                            self.sftp.load(self.sftp.current(), Move::Refresh)
                        }
                        remote::Direction::Download if self.listing.is_some() || self.loading => {
                            self.load(self.path.clone(), Move::Refresh)
                        }
                        remote::Direction::Download => Task::none(),
                    };
                }
            }
            Message::Back => {
                if let Some(p) = self.back.last() {
                    return self.load(p.clone(), Move::Back);
                }
            }
            Message::Forward => {
                if let Some(p) = self.forward.last() {
                    return self.load(p.clone(), Move::Forward);
                }
            }
            Message::Up => {
                if let Some(p) = self.path.parent() {
                    return self.load(p.to_path_buf(), Move::New);
                }
            }
            Message::Home => return self.load(self.home.clone(), Move::New),
            Message::Refresh => return self.load(self.path.clone(), Move::Refresh),
            Message::Loaded(id, path, direction, result) if id == self.request => {
                self.loading = false;
                match result {
                    Ok(listing) => {
                        if path != self.path {
                            let previous = std::mem::replace(&mut self.path, path);
                            match direction {
                                Move::New => {
                                    self.back.push(previous);
                                    self.forward.clear();
                                }
                                Move::Back => {
                                    self.back.pop();
                                    self.forward.push(previous);
                                }
                                Move::Forward => {
                                    self.forward.pop();
                                    self.back.push(previous);
                                }
                                Move::Refresh => {}
                            }
                            self.search.clear();
                            self.selected = None;
                        } else if self
                            .selected
                            .as_ref()
                            .is_some_and(|p| !listing.entries.iter().any(|e| &e.path == p))
                        {
                            self.selected = None;
                        }
                        self.path_input = self.path.to_string_lossy().into_owned();
                        self.listing = Some(listing);
                    }
                    Err(e) => self.error = Some(format!("无法打开目录：{e}")),
                }
            }
            Message::Loaded(..) => {}
        }
        Task::none()
    }

    pub(crate) fn view(&self, hosts: Vec<HostChoice>) -> Element<'_, Message> {
        let wide = self.width >= 880.0;
        let narrow = self.width < 560.0;
        let content = style::panel::workspace(row![
            self.local_pane(wide, narrow, false),
            self.remote_pane(hosts, wide, narrow, false)
        ]);
        let base: Element<'_, Message> = sensor(content)
            .on_show(|s| Message::Resize(s.width))
            .on_resize(|s| Message::Resize(s.width))
            .into();
        if let Some(prompt) = self.independent_overlay() {
            iced::widget::stack![base, prompt].into()
        } else {
            base
        }
    }

    pub(crate) fn terminal_view(&self, host: HostChoice, width: f32) -> Element<'_, Message> {
        let base =
            self.context_layer(self.remote_pane(vec![host], width >= 560.0, width < 560.0, true));
        if let Some(prompt) = self.independent_overlay() {
            iced::widget::stack![base, prompt].into()
        } else {
            base
        }
    }

    pub(crate) fn terminal_local_view(&self, width: f32) -> Element<'_, Message> {
        self.context_layer(self.local_pane(width >= 560.0, width < 560.0, true))
    }

    fn local_pane(&self, wide: bool, narrow: bool, terminal: bool) -> Element<'_, Message> {
        let title = row![icon(Icon::Folder, ACCENT, 15), heading("本机")]
            .align_y(iced::Center)
            .spacing(6);
        let search = ui_input("搜索文件", &self.search)
            .on_input(Message::Search)
            .padding([4, 7])
            .width(if narrow { 96 } else { 138 })
            .style(style::input);
        let controls = row![Space::new().width(Fill), search].align_y(iced::Center);
        let top = pane_heading(title.into(), controls.into());
        let navigation = navigation_row(
            (!self.loading && !self.back.is_empty()).then_some(Message::Back),
            (!self.loading && !self.forward.is_empty()).then_some(Message::Forward),
            (!self.loading && self.path.parent().is_some()).then_some(Message::Up),
            ui_input("路径", &self.path_input)
                .on_input(Message::ChangePath)
                .on_submit(Message::Submit)
                .padding([4, 6])
                .width(Fill)
                .style(style::input)
                .into(),
            (!self.loading).then_some(Message::Refresh),
        );
        let editable = self.editable_local_entry().is_some();
        let upload = (!terminal).then(|| {
            (
                "上传",
                self.local_upload()
                    .filter(|_| !self.editing_local && self.sftp.can_transfer())
                    .map(|_| Message::Upload),
            )
        });
        let actions = action_row(upload.into_iter().chain([
            ("主目录", Some(Message::Home)),
            ("重命名", editable.then_some(Message::OpenRename)),
            ("删除", editable.then_some(Message::OpenDelete)),
            (
                "取消选择",
                self.selected.is_some().then_some(Message::Clear),
            ),
        ]));
        let needle = self.search.trim().to_lowercase();
        let matches: Vec<_> = self
            .listing
            .as_ref()
            .into_iter()
            .flat_map(|listing| &listing.entries)
            .filter(|entry| needle.is_empty() || entry.name.to_lowercase().contains(&needle))
            .collect();
        let mut list = column![].spacing(style::panel::NAV_ITEM_GAP);
        for entry in matches.iter().take(ROWS) {
            list = list.push(self.file_row(entry, wide, terminal));
        }
        if matches.is_empty() {
            let message = if self.loading {
                "正在读取目录…"
            } else if self.listing.is_none() {
                "暂无可显示的文件"
            } else if needle.is_empty() {
                "此目录为空"
            } else {
                "没有匹配的文件"
            };
            list = list.push(container(caption(message)).padding(12));
        }
        let badge = if self.loading {
            "正在读取…".into()
        } else if self.listing.as_ref().is_some_and(|l| l.limited) {
            format!("显示 {} 条 · 读取达到上限", matches.len().min(ROWS))
        } else if matches.len() > ROWS {
            format!(
                "显示前 {ROWS} 条，共 {} 条；可用搜索缩小范围",
                matches.len()
            )
        } else if let Some(l) = self.listing.as_ref().filter(|l| l.skipped > 0) {
            format!("{} 项 · {} 项无法读取", matches.len(), l.skipped)
        } else {
            format!("{} 项", matches.len())
        };
        let mut pane = column![top, navigation, actions].spacing(style::panel::PAGE_GAP);
        if let Some((action, entry)) = self.local_action.as_ref().zip(self.editable_local_entry()) {
            pane = pane.push(file_action_prompt(action, &entry.name, false));
        }
        if let Some(error) = &self.error {
            pane = pane.push(caption(error).style(RED.text_style()));
        }
        pane_card(
            pane.push(table_header(wide))
                .push(scrollable(list).height(Fill).width(Fill))
                .push(caption(badge)),
            narrow,
        )
    }

    fn file_row<'a>(&self, entry: &'a Entry, wide: bool, terminal: bool) -> Element<'a, Message> {
        let chosen = self.selected.as_ref() == Some(&entry.path);
        let kind = match entry.kind {
            Kind::Folder => "文件夹",
            Kind::Link => "链接",
            Kind::File => "文件",
            Kind::Other => "其他",
        };
        let name = row![
            icon(
                if entry.kind == Kind::Folder {
                    Icon::Folder
                } else {
                    Icon::Notebook
                },
                if entry.kind == Kind::Folder {
                    GOLD
                } else {
                    MUTED
                },
                14
            ),
            layout::filename(
                entry.name.clone(),
                style::type_size(style::Type::Body),
                false
            )
        ]
        .align_y(iced::Center)
        .spacing(6)
        .width(Fill);
        let mut cells = row![name].align_y(iced::Center).spacing(8);
        if wide {
            cells =
                cells.push(caption(entry.modified.map_or_else(|| "—".into(), modified)).width(96));
        }
        cells = cells.push(
            caption(entry.bytes.map_or_else(|| "—".into(), readable_size))
                .size(style::type_size(style::Type::Body))
                .wrapping(Wrapping::None)
                .width(layout::size_column_width()),
        );
        if wide {
            cells = cells.push(caption(kind).width(44));
        }
        let line = container(cells)
            .padding([0, style::panel::NAV_ROW_PAD_X])
            .height(style::panel::NAV_ITEM_HEIGHT - 1)
            .align_y(iced::Center)
            .clip(true)
            .width(Fill)
            .style(move |theme| {
                if chosen {
                    surface(theme, PANEL, 5)
                } else {
                    container::Style::default()
                }
            });
        let mut area = mouse_area(line).on_press(Message::Select(entry.path.clone()));
        if terminal {
            area = area.on_right_press(Message::ContextOpen(context::Target::Local(
                entry.path.clone(),
            )));
        }
        if entry.kind == Kind::Folder {
            area = area.on_double_click(Message::Go(entry.path.clone()));
        }
        column![area, rule::horizontal(1).style(thin_rule)].into()
    }

    fn editable_local_entry(&self) -> Option<&Entry> {
        if self.loading || self.editing_local || self.sftp.transferring {
            return None;
        }
        let selected = self.selected.as_ref()?;
        self.listing
            .as_ref()?
            .entries
            .iter()
            .find(|entry| &entry.path == selected && entry.kind != Kind::Other)
    }

    fn commit_local_action(&mut self) -> Task<Message> {
        let Some(source) = self.editable_local_entry().map(|entry| entry.path.clone()) else {
            return Task::none();
        };
        let Some(action) = self.local_action.take() else {
            return Task::none();
        };
        self.editing_local = true;
        self.error = None;
        let directory = self.path.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || match action {
                    LocalAction::Rename { name } => transfer::rename_local(&source, &name)
                        .map(|_| ())
                        .map_err(|error| format!("重命名失败：{error}")),
                    LocalAction::Delete => transfer::delete_local(&source)
                        .map_err(|error| format!("删除失败：{error}")),
                })
                .await
                .unwrap_or_else(|_| Err("本机文件操作异常中止".into()))
            },
            move |result| Message::LocalActionDone(directory.clone(), result),
        )
    }

    fn local_upload(&self) -> Option<(PathBuf, Kind)> {
        let selected = self.selected.as_ref()?;
        self.listing
            .as_ref()?
            .entries
            .iter()
            .find(|entry| {
                &entry.path == selected && matches!(entry.kind, Kind::File | Kind::Folder)
            })
            .map(|entry| (entry.path.clone(), entry.kind))
    }
}

/// The picker uses Iced's overlay to avoid moving the remote toolbar when it opens.
fn host_picker(hosts: Vec<HostChoice>, selected: Option<i64>) -> Element<'static, Message> {
    if hosts.is_empty() {
        return container(
            row![
                icon(Icon::Server, MUTED, 14),
                caption("暂无主机").size(style::type_size(style::Type::Body)),
            ]
            .align_y(iced::Center)
            .spacing(7),
        )
        .width(Fill)
        .padding([6, 8])
        .style(|theme| surface(theme, PANEL, 8))
        .into();
    }

    let selected = hosts.iter().find(|host| Some(host.id) == selected).cloned();
    ui_pick_list(hosts, selected, Message::Pick)
        .placeholder(crate::i18n::localize("选择 SSH 主机"))
        .padding([6, 8])
        .text_size(12)
        .into()
}

fn pane_card<'a>(pane: iced::widget::Column<'a, Message>, _narrow: bool) -> Element<'a, Message> {
    style::panel::continuous(
        container(pane)
            .width(Fill)
            .height(Fill)
            .padding(style::panel::NAV_INSET)
            .into(),
        HOSTS_PANEL,
    )
}

fn tool(kind: Icon, message: Option<Message>) -> Element<'static, Message> {
    button(icon(kind, MUTED, 13))
        .compact()
        .padding([5, 4])
        .style(quiet)
        .on_press_maybe(message)
        .into()
}
fn file_action_prompt<'a>(
    action: &'a LocalAction,
    filename: &str,
    remote: bool,
) -> Element<'a, Message> {
    let (cancel, confirm) = if remote {
        (Message::RemoteCancelAction, Message::RemoteConfirmAction)
    } else {
        (Message::CancelLocalAction, Message::ConfirmLocalAction)
    };
    let cancel = compact_action("取消", Some(cancel));
    let fields: Element<'_, _> = match action {
        LocalAction::Rename { name } => {
            let confirm = (!name.trim().is_empty()).then_some(confirm.clone());
            row![
                ui_input("新文件名", name)
                    .padding([3, 6])
                    .width(Fill)
                    .style(style::input)
                    .on_input(if remote {
                        Message::RemoteRenameText
                    } else {
                        Message::RenameText
                    })
                    .on_submit_maybe(confirm.clone()),
                cancel,
                compact_action("保存", confirm),
            ]
            .align_y(iced::Center)
            .spacing(4)
            .into()
        }
        LocalAction::Delete => column![
            caption(format!(
                "永久删除「{filename}」？不会移入回收站，且不支持删除非空目录。"
            )),
            row![cancel, compact_action("确认删除", Some(confirm.clone()))].spacing(4),
        ]
        .spacing(4)
        .into(),
    };
    container(fields)
        .width(Fill)
        .padding(6)
        .style(|theme| surface(theme, PANEL, 6))
        .into()
}

fn compact_action(label: &'static str, message: Option<Message>) -> Element<'static, Message> {
    let size = style::type_size(style::Type::Small);
    button(
        container(ui_text(label).wrapping(Wrapping::None).size(size))
            .align_x(iced::Center)
            .center_y((size * 1.3).max(24.0)),
    )
    .compact()
    .padding([0, 8])
    .style(action_style)
    .on_press_maybe(message)
    .into()
}

fn pane_heading<'a>(
    title: Element<'a, Message>,
    controls: Element<'a, Message>,
) -> Element<'a, Message> {
    container(row![title, controls].spacing(6).align_y(iced::Center))
        .width(Fill)
        .height(style::panel::NAV_SECTION_HEIGHT)
        .align_y(iced::Center)
        .into()
}

fn navigation_row<'a>(
    back: Option<Message>,
    forward: Option<Message>,
    up: Option<Message>,
    path: Element<'a, Message>,
    refresh: Option<Message>,
) -> Element<'a, Message> {
    row![
        tool(Icon::ChevronLeft, back),
        tool(Icon::Chevron, forward),
        tool(Icon::ChevronDown, up),
        path,
        tool(Icon::Refresh, refresh),
    ]
    .spacing(3)
    .align_y(iced::Center)
    .into()
}

fn action_row(
    items: impl IntoIterator<Item = (&'static str, Option<Message>)>,
) -> Element<'static, Message> {
    row(items
        .into_iter()
        .map(|(label, message)| compact_action(label, message)))
    .align_y(iced::Center)
    .spacing(4)
    .width(Fill)
    .wrap()
    .into()
}

fn action_style(theme: &iced::Theme, status: native_button::Status) -> native_button::Style {
    if status == native_button::Status::Disabled {
        native_button::Style {
            text_color: MUTED.resolve(theme).scale_alpha(0.6),
            ..Default::default()
        }
    } else {
        secondary(theme, status)
    }
}

fn thin_rule(theme: &iced::Theme) -> rule::Style {
    rule::Style {
        color: TEXT.resolve(theme).scale_alpha(0.07),
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}
fn table_header(wide: bool) -> Element<'static, Message> {
    let mut cols = row![caption("名称").width(Fill)].spacing(8);
    if wide {
        cols = cols.push(caption("修改时间 UTC").width(96));
    }
    cols = cols.push(caption("大小").width(layout::size_column_width()));
    if wide {
        cols = cols.push(caption("种类").width(44));
    }
    container(cols)
        .width(Fill)
        .padding([0, style::panel::NAV_ROW_PAD_X])
        .height(style::panel::NAV_ITEM_HEIGHT)
        .align_y(iced::Center)
        .style(|t| surface(t, CANVAS, 5))
        .into()
}
fn readable_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    for unit in ["KiB", "MiB", "GiB", "TiB", "PiB"] {
        value /= 1024.;
        if value < 1024. || unit == "PiB" {
            return format!("{value:.1} {unit}");
        }
    }
    unreachable!()
}
// Convert the UTC epoch day to a Gregorian month/day without platform shell commands.
fn modified(time: SystemTime) -> String {
    let Ok(t) = time.duration_since(UNIX_EPOCH) else {
        return "—".into();
    };
    let seconds = t.as_secs();
    let z = (seconds / 86_400) as i64 + 719_468;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    format!(
        "{month:02}-{day:02} {:02}:{:02}",
        seconds / 3600 % 24,
        seconds / 60 % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_cards_follow_workspace_insets_and_gap() {
        use iced::{
            Font, Pixels, Renderer, Size,
            advanced::{layout::Limits, renderer::Headless, widget::Tree},
        };

        let renderer = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(Renderer::new(
                Font::DEFAULT,
                Pixels(13.0),
                Some("tiny-skia"),
            ))
            .expect("headless renderer");
        for width in [600.0, 1200.0] {
            let files = Files {
                width,
                ..Files::default()
            };
            let mut view = files.view(Vec::new());
            let mut tree = Tree::new(view.as_widget());
            let size = Size::new(width, 700.0);
            let layout =
                view.as_widget_mut()
                    .layout(&mut tree, &renderer, &Limits::new(size, size));
            let [local, remote] = layout.children() else {
                panic!("expected local and remote cards");
            };
            let (local, remote) = (local.bounds(), remote.bounds());
            assert_eq!(local.x, style::panel::PAGE_INSET as f32);
            assert_eq!(local.y, style::panel::PAGE_INSET as f32);
            assert_eq!(
                remote.x - local.x - local.width,
                style::panel::PAGE_GAP as f32
            );
            assert_eq!(
                width - remote.x - remote.width,
                style::panel::PAGE_INSET as f32
            );
            assert_eq!(local.height, 700.0 - 2.0 * style::panel::PAGE_INSET as f32);
            assert_eq!(remote.height, local.height);
        }
    }

    #[test]
    fn file_manager_starts_at_home_and_remote_selection_does_not_change_local_path() {
        let mut files = Files::default();
        let home = transfer::home();
        assert_eq!(files.path, home);
        assert_eq!(Path::new(&files.path_input), home);
        let _ = files.update(Message::Pick(HostChoice {
            id: 3,
            name: "测试主机".into(),
        }));
        assert_eq!(files.remote, Some(3));
        assert_eq!(files.path, home);
        assert_eq!(files.request, 0);
    }

    #[test]
    fn date_and_size_are_stable() {
        assert_eq!(modified(UNIX_EPOCH), "01-01 00:00");
        assert_eq!(
            modified(UNIX_EPOCH + std::time::Duration::from_secs(951_782_400)),
            "02-29 00:00"
        );
        assert_eq!(readable_size(1024), "1.0 KiB");
    }

    #[test]
    fn terminal_directory_changes_supersede_stale_results_and_preserve_manual_navigation() {
        let mut files = Files::default();
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a ; b");
        let second = root.path().join("中文");
        let listing = || {
            Ok(Listing {
                entries: Vec::new(),
                skipped: 0,
                limited: false,
            })
        };
        let _ = files.follow_directory(first.to_str(), true);
        let before = files.request;
        let _ = files.follow_directory(second.to_str(), false);
        let current = files.request;
        assert_ne!(current, before);
        let _ = files.update(Message::Loaded(before, first.clone(), Move::New, listing()));
        assert!(files.listing.is_none());
        let _ = files.update(Message::Loaded(
            current,
            second.clone(),
            Move::New,
            listing(),
        ));
        assert_eq!(files.path, second);
        let _ = files.update(Message::Go(first.clone()));
        let _ = files.update(Message::Loaded(
            files.request,
            first.clone(),
            Move::New,
            listing(),
        ));
        let manual = files.request;
        let _ = files.follow_directory(second.to_str(), false);
        assert_eq!(manual, files.request);
        assert_eq!(files.path, first);
        let _ = files.follow_directory(second.to_str(), true);
        assert_ne!(manual, files.request);
        let stale = files.request;
        files.bind_terminal(Some(1));
        let _ = files.update(Message::Loaded(stale, second, Move::New, listing()));
        assert!(files.listing.is_none());
        let _ = files.follow_directory(Some("/srv/one"), true);
        let _ = files.follow_directory(Some("/srv/two"), false);
        assert_eq!(files.pending_dir.as_deref(), Some("/srv/two"));
        files.bind_terminal(Some(2));
        assert!(files.pending_dir.is_none());
        assert!(files.terminal_dir.is_none());
    }

    #[test]
    fn failed_and_stale_loads_do_not_change_current_directory_or_history() {
        let mut files = Files::default();
        let original = files.path.clone();
        let empty = Listing {
            entries: Vec::new(),
            limited: false,
            skipped: 0,
        };
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().to_path_buf();
        let _ = files.update(Message::Go(dest.clone()));
        let id = files.request;
        let _ = files.update(Message::Loaded(
            id.wrapping_sub(1),
            dest.clone(),
            Move::New,
            Ok(empty.clone()),
        ));
        assert_eq!(files.path, original);
        let _ = files.update(Message::Loaded(
            id,
            dest.clone(),
            Move::New,
            Err("not readable".into()),
        ));
        assert_eq!(files.path, original);
        assert!(files.back.is_empty());
        let _ = files.update(Message::Go(dest.clone()));
        let _ = files.update(Message::Loaded(
            files.request,
            dest.clone(),
            Move::New,
            Ok(empty.clone()),
        ));
        assert_eq!(files.path, dest);
        assert_eq!(files.back, [original.clone()]);
        let _ = files.update(Message::Back);
        let _ = files.update(Message::Loaded(
            files.request,
            original.clone(),
            Move::Back,
            Ok(empty),
        ));
        assert_eq!(files.path, original);
        assert_eq!(files.forward, [dest]);
    }
}

#[cfg(test)]
mod local_actions_tests {
    use super::*;
    use futures_util::StreamExt;
    use iced_runtime::{Action, task};

    async fn update(files: &mut Files, first: Message) {
        let mut tasks = std::collections::VecDeque::from([files.update(first)]);
        while let Some(task) = tasks.pop_front() {
            if let Some(mut stream) = task::into_stream(task) {
                while let Some(Action::Output(message)) = stream.next().await {
                    tasks.push_back(files.update(message));
                }
            }
        }
    }

    #[test]
    fn local_actions_require_selection_and_confirm_and_refresh_the_list() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_path_buf();
        let before = home.join("before.txt");
        let after = home.join("after.txt");
        let child = home.join("folder");
        std::fs::write(&before, "fixture").unwrap();
        std::fs::create_dir(&child).unwrap();
        let mut files = Files {
            home: home.clone(),
            path: child.clone(),
            path_input: child.display().to_string(),
            ..Default::default()
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                update(&mut files, Message::Home).await;
                assert_eq!(files.path, home);
                update(&mut files, Message::ConfirmLocalAction).await;
                assert!(before.exists());
                update(&mut files, Message::Select(before.clone())).await;
                update(&mut files, Message::OpenRename).await;
                update(&mut files, Message::RenameText("after.txt".into())).await;
                update(&mut files, Message::ConfirmLocalAction).await;
                assert_eq!(std::fs::read_to_string(&after).unwrap(), "fixture");
                assert!(!before.exists());
                assert!(files.selected.is_none());
                assert!(
                    files
                        .listing
                        .as_ref()
                        .unwrap()
                        .entries
                        .iter()
                        .any(|e| e.path == after)
                );
                update(&mut files, Message::Select(after.clone())).await;
                update(&mut files, Message::OpenDelete).await;
                assert!(
                    after.exists(),
                    "opening confirmation cannot delete anything"
                );
                update(&mut files, Message::CancelLocalAction).await;
                update(&mut files, Message::ConfirmLocalAction).await;
                assert!(after.exists());
                update(&mut files, Message::OpenDelete).await;
                update(&mut files, Message::Clear).await;
                update(&mut files, Message::ConfirmLocalAction).await;
                assert!(
                    after.exists(),
                    "clearing the selection cancels confirmation"
                );
                update(&mut files, Message::Select(after.clone())).await;
                update(&mut files, Message::OpenDelete).await;
                update(&mut files, Message::ConfirmLocalAction).await;
                assert!(!after.exists());
                assert!(files.selected.is_none());
            });
    }
}
