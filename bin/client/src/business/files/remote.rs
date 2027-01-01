use super::{
    ACCENT, Element, Files, Fill, GOLD, HostChoice, Icon, Kind, LocalAction, MUTED, Message, Move,
    PANEL, Path, PathBuf, RED, ROWS, Space, Task, Wrapping, action_row, caption, compact_action,
    container, file_action_prompt, heading, host_picker, icon, modified, mouse_area,
    navigation_row, pane_card, pane_heading, raw_caption, readable_size, rule,
    scrollable, style, surface, table_header, thin_rule, ui_input,
};
use crate::system::ssh::Endpoint;
use crate::system::transfer::sftp::{self, Directory, Entry as RemoteEntry, Target};
use crate::{
    business::ssh_prompt,
    system::{credentials::Secret, ssh::Prompt},
};
use futures_util::SinkExt;
use iced::widget::{column, row};
use std::time::Duration;

const INDEPENDENT_INPUT: &str = "sftp-auth-input";
pub(super) struct Authentication {
    nonce: u64,
    title: String,
    prompt: Option<ssh_prompt::Pending>,
    _task: iced::task::Handle,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Direction {
    Upload,
    Download,
}

#[derive(Default)]
pub(super) struct Pane {
    pub(super) target: Option<Target>,
    pub(super) path_input: String,
    directory: Option<Directory>,
    home: Option<String>,
    back: Vec<String>,
    forward: Vec<String>,
    pub(super) action: Option<LocalAction>,
    editing: bool,
    testing: bool,
    test_nonce: u64,
    test_notice: Option<Result<String, String>>,
    pub(super) selected: Option<String>,
    error: Option<String>,
    notice: Option<String>,
    loading: bool,
    pub(super) transferring: bool,
    pub(super) pending: Option<u64>,
    nonce: u64,
}

impl Files {
    pub(crate) fn remote_host(&self) -> Option<i64> {
        self.remote
    }
    pub(crate) fn remote_progress(&self) -> bool {
        self.sftp.pending.is_some() || self.sftp.target.is_some() || self.independent.is_some()
    }
    pub(crate) fn test_remote(&mut self, endpoint: Option<(Endpoint, bool)>) -> Task<Message> {
        if self.sftp.testing
            || self.sftp.pending.is_some()
            || self.independent.is_some()
            || self.sftp.transferring
            || self.sftp.editing
        {
            return Task::none();
        }
        self.sftp.test_notice = None;
        let target = self.sftp.target.clone();
        if target.is_none() && endpoint.is_none() {
            self.sftp.test_notice = Some(Err("主机不存在或跳板配置无效。".into()));
            return Task::none();
        }
        if target.is_none() && endpoint.as_ref().is_some_and(|(_, has_jumps)| *has_jumps) {
            self.sftp.test_notice =
                Some(Err("该主机使用跳板，请先连接，再测试 SFTP 通道。".into()));
            return Task::none();
        }
        self.sftp.testing = true;
        self.sftp.test_nonce = self.sftp.test_nonce.wrapping_add(1);
        let nonce = self.sftp.test_nonce;
        Task::perform(
            async move {
                if let Some(target) = target {
                    sftp::check(target)
                        .await
                        .map(|_| "SFTP 通道可用。".into())
                        .map_err(|error| format!("SFTP 测试失败：{error}"))
                } else if let Some((endpoint, _)) = endpoint {
                    match tokio::time::timeout(
                        Duration::from_secs(3),
                        tokio::net::TcpStream::connect((endpoint.address.as_str(), endpoint.port)),
                    )
                    .await
                    {
                        Ok(Ok(_)) => Ok("SSH 端口可达，尚未验证登录。".into()),
                        _ => Err("SSH 端口不可达。".into()),
                    }
                } else {
                    Err("未选择主机。".into())
                }
            },
            move |result| Message::RemoteTestDone(nonce, result),
        )
    }

    pub(crate) fn connect_independent(
        &mut self,
        endpoint: Endpoint,
        route: crate::system::ssh::Route,
        credential: crate::system::credentials::Source,
        title: String,
    ) -> Task<Message> {
        self.sftp.reset();
        self.independent_nonce = self.independent_nonce.wrapping_add(1);
        let nonce = self.independent_nonce;
        let (task, handle) = Task::run(
            iced::stream::channel(8, async move |mut updates| {
                let result = sftp::open_independent(endpoint, route, credential, |prompt| {
                    updates
                        .try_send(Message::IndependentPrompt(nonce, prompt))
                        .is_ok()
                })
                .await
                .map_err(|e| e.to_string());
                let _ = updates.send(Message::IndependentReady(nonce, result)).await;
            }),
            std::convert::identity,
        )
        .abortable();
        self.independent = Some(Authentication {
            nonce,
            title,
            prompt: None,
            _task: handle.abort_on_drop(),
        });
        task
    }

    pub(crate) fn cancel_independent(&mut self) {
        self.independent = None;
    }
    pub(crate) fn has_independent(&self) -> bool {
        self.independent.is_some()
    }
    pub(super) fn independent_prompt(&mut self, nonce: u64, prompt: Prompt) -> Task<Message> {
        let Some(state) = self.independent.as_mut().filter(|a| a.nonce == nonce) else {
            return Task::none();
        };
        let pending = ssh_prompt::Pending::new(prompt);
        let focus = pending.requires_input();
        state.prompt = Some(pending);
        if focus {
            iced::widget::operation::focus(INDEPENDENT_INPUT)
        } else {
            Task::none()
        }
    }
    pub(super) fn independent_ready(
        &mut self,
        nonce: u64,
        result: Result<Target, String>,
    ) -> Task<Message> {
        if !self.independent.as_ref().is_some_and(|a| a.nonce == nonce) {
            return Task::none();
        }
        self.independent = None;
        match result {
            Ok(target) => self.attach_remote(target),
            Err(reason) => {
                self.sftp.reset();
                self.sftp.error = Some(format!("SFTP 连接失败：{reason}"));
                Task::none()
            }
        }
    }
    pub(super) fn edit_independent(&mut self, answer: Secret) {
        if let Some(prompt) = self.independent.as_mut().and_then(|a| a.prompt.as_mut()) {
            prompt.edit(answer);
        }
    }
    pub(super) fn confirm_independent(&mut self) {
        if let Some(state) = &mut self.independent
            && state.prompt.as_ref().is_some_and(|p| p.can_confirm())
            && let Some(prompt) = state.prompt.take()
        {
            prompt.confirm();
        }
    }
    pub(super) fn independent_overlay(&self) -> Option<Element<'_, Message>> {
        let state = self.independent.as_ref()?;
        Some(state.prompt.as_ref()?.view(
            &state.title,
            INDEPENDENT_INPUT,
            Message::IndependentAnswer,
            Message::ConfirmIndependent,
            Message::CancelIndependent,
        ))
    }

    pub(crate) fn remote_session(&self) -> Option<u64> {
        self.sftp.pending
    }

    pub(crate) fn remote_error(&mut self, error: &'static str) {
        self.dismiss_context();
        self.sftp.reset();
        self.sftp.error = Some(error.into());
    }
    pub(crate) fn wait_remote(&mut self, session: u64) {
        self.sftp.reset();
        self.sftp.pending = Some(session);
    }
    pub(crate) fn attach_remote(&mut self, target: Target) -> Task<Message> {
        self.sftp.reset();
        self.sftp.target = Some(target);
        self.sftp.load(".".into(), Move::Refresh)
    }
    pub(crate) fn validate_independent_route(
        &mut self,
        route: Option<(&Endpoint, crate::system::ssh::Route)>,
    ) {
        if self.sftp.target.as_ref().is_some_and(|t| {
            t.independent()
                && !route.is_some_and(|(endpoint, route)| t.matches_route(endpoint, &route))
        }) {
            self.remote_error("主机地址或跳板路线已更改，请重新连接 SFTP。");
        }
    }
    pub(crate) fn check_remote(&mut self, target: Option<Target>, alive: bool) -> Task<Message> {
        if let Some(old) = &self.sftp.target {
            if old.independent() {
                return Task::none();
            }
            if !old.socket.exists()
                || target
                    .as_ref()
                    .is_none_or(|new| new.endpoint != old.endpoint || new.socket != old.socket)
            {
                self.remote_error("SSH 共享通道已断开，请重新连接。");
            }
        } else if self.sftp.pending.is_some() {
            if let Some(target) = target {
                return self.attach_remote(target);
            }
            if !alive {
                self.remote_error("SSH 连接已关闭或取消，请重新连接。");
            }
        }
        Task::none()
    }

    pub(crate) fn bind_terminal(&mut self, host: Option<i64>) {
        self.dismiss_context();
        self.cancel_independent();
        self.sftp.reset();
        self.remote = host;
        self.terminal_dir = None;
        self.pending_dir = None;
        if self.loading {
            self.request = self.request.wrapping_add(1);
            self.loading = false;
        }
        self.listing = None;
        self.path.clone_from(&self.home);
        self.path_input = self.path.to_string_lossy().into_owned();
        self.back.clear();
        self.forward.clear();
        self.selected = None;
        self.search.clear();
        self.local_action = None;
        self.error = None;
    }

    pub(super) fn remote_pane(
        &self,
        hosts: Vec<HostChoice>,
        wide: bool,
        narrow: bool,
        terminal: bool,
    ) -> Element<'_, Message> {
        let has_host = hosts.iter().any(|h| Some(h.id) == self.remote);
        let connected = self.sftp.target.is_some();
        let busy = self.sftp.transferring
            || self.sftp.editing
            || self.sftp.pending.is_some()
            || self.independent.is_some();
        let choice = if busy || terminal {
            let label = hosts
                .iter()
                .find(|h| Some(h.id) == self.remote)
                .map_or_else(
                    || crate::i18n::localize("SSH 主机"),
                    |host| host.name.clone(),
                );
            container(raw_caption(label).wrapping(Wrapping::None))
                .padding([6, 8])
                .width(Fill)
                .clip(true)
                .style(|theme| surface(theme, PANEL, 8))
                .into()
        } else {
            host_picker(hosts, self.remote)
        };
        let connect = if self.independent.is_some() {
            compact_action("取消连接", Some(Message::CancelIndependent))
        } else if self.sftp.pending.is_some() {
            compact_action("连接中", None)
        } else if connected {
            compact_action("断开", (!busy).then_some(Message::Disconnect))
        } else {
            compact_action(
                "连接",
                (has_host && cfg!(any(unix, windows)) && !self.sftp.testing)
                    .then_some(Message::Connect),
            )
        };
        let test = compact_action(
            if self.sftp.testing {
                "测试中"
            } else {
                "测试"
            },
            (has_host && cfg!(any(unix, windows)) && !busy && !self.sftp.testing)
                .then_some(Message::Test),
        );
        let header_wide = !terminal && self.width >= 900.0;
        let controls = if header_wide {
            row![Space::new().width(Fill)]
        } else {
            row![]
        };
        let controls = controls.push(container(choice).width(if header_wide {
            iced::Length::Fixed(244.0)
        } else {
            Fill
        }));
        let controls = if terminal {
            if connected {
                controls
            } else {
                controls.push(connect)
            }
        } else {
            controls.push(test).push(connect)
        };
        let controls = controls.width(Fill).align_y(iced::Center).spacing(4);
        let title = row![icon(Icon::Server, ACCENT, 15), heading("远程")]
            .align_y(iced::Center)
            .spacing(6);
        let enabled = self.sftp.can_browse();
        let mut path = ui_input("路径", &self.sftp.path_input)
            .padding([4, 6])
            .width(Fill)
            .style(style::input);
        if enabled {
            path = path
                .on_input(Message::RemotePath)
                .on_submit(Message::RemoteSubmit);
        }
        let nav = navigation_row(
            (enabled && !self.sftp.back.is_empty()).then_some(Message::RemoteBack),
            (enabled && !self.sftp.forward.is_empty()).then_some(Message::RemoteForward),
            (enabled && self.sftp.current() != "/").then_some(Message::RemoteUp),
            path.into(),
            enabled.then_some(Message::RemoteRefresh),
        );
        let editable = self.sftp.editable().is_some();
        let actions = action_row([
            (
                "下载",
                (self.sftp.selected_entry().is_some()
                    && self.sftp.can_transfer()
                    && (terminal || self.listing.is_some())
                    && !self.loading
                    && !self.editing_local)
                    .then_some(Message::Download),
            ),
            (
                "主目录",
                (enabled && self.sftp.home.is_some()).then_some(Message::RemoteHome),
            ),
            ("重命名", editable.then_some(Message::RemoteOpenRename)),
            ("删除", editable.then_some(Message::RemoteOpenDelete)),
            (
                "取消选择",
                self.sftp.selected.is_some().then_some(Message::RemoteClear),
            ),
        ]);
        let mut pane = column![pane_heading(title.into(), controls.into()), nav, actions]
            .width(Fill)
            .height(Fill)
            .spacing(style::panel::PAGE_GAP);
        if let Some((action, entry)) = self.sftp.action.as_ref().zip(self.sftp.editable()) {
            pane = pane.push(file_action_prompt(action, &entry.name, true));
        }
        if let Some(error) = &self.sftp.error {
            pane = pane.push(caption(error).style(RED.text_style()));
        }
        if let Some(notice) = &self.sftp.notice {
            pane = pane.push(caption(notice));
            if terminal {
                pane = pane.push(raw_caption(self.path.display().to_string()));
            }
        }
        if let Some(dir) = &self.sftp.directory {
            let mut entries = column![].width(Fill).spacing(style::panel::NAV_ITEM_GAP);
            for entry in dir.entries.iter().take(ROWS) {
                entries = entries.push(self.remote_row(entry, wide, terminal));
            }
            if dir.entries.is_empty() {
                entries = entries.push(container(caption("此目录为空")).padding(12));
            }
            let mut count = if self.sftp.loading {
                "正在读取…".into()
            } else {
                format!("{} 项", dir.entries.len())
            };
            if dir.entries.len() > ROWS {
                count.push_str(" · 显示前 400 项");
            }
            if dir.limited {
                count.push_str(" · 达到读取上限");
            }
            if dir.skipped > 0 {
                count.push_str(&format!(" · 跳过 {} 个不支持的名称", dir.skipped));
            }
            pane = pane
                .push(table_header(wide))
                .push(scrollable(entries).height(Fill).width(Fill))
                .push(test_footer(count, self.sftp.test_notice.as_ref()));
        } else {
            let hint = if terminal && !connected && cfg!(windows) {
                "点击连接，浏览当前主机的远程文件。"
            } else if terminal && !connected {
                "当前 SSH 会话没有可用的共享通道"
            } else if connected {
                "读取远程目录中；失败可点击刷新。"
            } else {
                "选择主机后连接。认证与主机指纹验证与终端共享。"
            };
            let empty = column![container(caption(hint)).padding(12)].width(Fill);
            pane = pane
                .push(table_header(wide))
                .push(scrollable(empty).height(Fill).width(Fill))
                .push(test_footer("0 项".into(), self.sftp.test_notice.as_ref()));
        }
        pane_card(pane, narrow)
    }

    fn remote_row<'a>(
        &self,
        entry: &'a RemoteEntry,
        wide: bool,
        terminal: bool,
    ) -> Element<'a, Message> {
        let chosen = self.sftp.selected.as_ref() == Some(&entry.path);
        let folder = entry.kind == Kind::Folder;
        let name = row![
            icon(
                if folder { Icon::Folder } else { Icon::Notebook },
                if folder { GOLD } else { MUTED },
                14
            ),
            super::layout::filename(
                entry.name.clone(),
                style::type_size(style::Type::Body),
                false
            ),
        ]
        .spacing(6)
        .width(Fill)
        .align_y(iced::Center);
        let mut cells = row![name].spacing(8).align_y(iced::Center);
        if wide {
            cells =
                cells.push(caption(entry.modified.map_or_else(|| "—".into(), modified)).width(96));
        }
        cells = cells.push(
            caption(entry.bytes.map_or_else(|| "—".into(), readable_size))
                .size(style::type_size(style::Type::Body))
                .wrapping(Wrapping::None)
                .width(super::layout::size_column_width()),
        );
        if wide {
            cells = cells.push(
                caption(match entry.kind {
                    Kind::File => "文件",
                    Kind::Folder => "文件夹",
                    Kind::Link => "链接",
                    Kind::Other => "其他",
                })
                .width(44),
            );
        }
        let line = container(cells)
            .clip(true)
            .width(Fill)
            .padding([0, style::panel::NAV_ROW_PAD_X])
            .height(style::panel::NAV_ITEM_HEIGHT - 1)
            .align_y(iced::Center)
            .style(move |theme| {
                if chosen {
                    surface(theme, PANEL, 5)
                } else {
                    container::Style::default()
                }
            });
        let mut item = mouse_area(line).on_press(Message::RemoteSelect(entry.path.clone()));
        if terminal {
            item = item.on_right_press(Message::ContextOpen(super::context::Target::Remote(
                entry.path.clone(),
            )));
        }
        if folder && self.sftp.can_browse() {
            item = item.on_double_click(Message::RemoteGo(entry.path.clone()));
        }
        column![item, rule::horizontal(1).style(thin_rule)].into()
    }
}

fn test_footer(count: String, notice: Option<&Result<String, String>>) -> Element<'_, Message> {
    let Some(notice) = notice else {
        return caption(count).into();
    };
    row![
        caption(count),
        caption("·"),
        match notice {
            Ok(note) => caption(note),
            Err(error) => caption(error).style(RED.text_style()),
        },
    ]
    .spacing(5)
    .align_y(iced::Center)
    .into()
}

impl Pane {
    pub(super) fn busy(&self) -> bool {
        self.transferring || self.editing
    }

    pub(super) fn reset(&mut self) {
        let nonce = self.nonce.wrapping_add(1);
        let test_nonce = self.test_nonce.wrapping_add(1);
        *self = Self {
            nonce,
            test_nonce,
            ..Self::default()
        };
    }

    pub(super) fn can_browse(&self) -> bool {
        self.target.is_some() && !self.transferring && !self.loading && !self.editing
    }
    pub(super) fn can_transfer(&self) -> bool {
        self.can_browse() && self.directory.is_some()
    }

    pub(super) fn current(&self) -> String {
        self.directory
            .as_ref()
            .map_or(".".into(), |dir| dir.path.clone())
    }
    pub(super) fn resolve(&self, entered: &str) -> String {
        let entered = entered.trim();
        if entered.starts_with('/') {
            entered.into()
        } else if let Some(home) = self.home.as_ref().filter(|_| entered == "~") {
            home.clone()
        } else if let Some((home, rest)) = self.home.as_ref().zip(entered.strip_prefix("~/")) {
            format!("{}/{}", home.trim_end_matches('/'), rest)
        } else {
            format!("{}/{}", self.current().trim_end_matches('/'), entered)
        }
    }
    pub(super) fn up(&mut self) -> Task<Message> {
        let current = self.current();
        if current == "/" {
            return Task::none();
        }
        let Some((parent, _)) = current.rsplit_once('/') else {
            return Task::none();
        };
        self.load(
            if parent.is_empty() {
                "/".into()
            } else {
                parent.into()
            },
            Move::New,
        )
    }
    pub(super) fn back(&mut self) -> Task<Message> {
        self.back
            .last()
            .cloned()
            .map_or_else(Task::none, |path| self.load(path, Move::Back))
    }
    pub(super) fn forward(&mut self) -> Task<Message> {
        self.forward
            .last()
            .cloned()
            .map_or_else(Task::none, |path| self.load(path, Move::Forward))
    }
    pub(super) fn home(&mut self) -> Task<Message> {
        self.home
            .clone()
            .map_or_else(Task::none, |path| self.load(path, Move::New))
    }
    pub(super) fn load(&mut self, path: String, direction: Move) -> Task<Message> {
        let Some(target) = self.target.clone().filter(|_| self.can_browse()) else {
            return Task::none();
        };
        self.nonce = self.nonce.wrapping_add(1);
        let nonce = self.nonce;
        self.action = None;
        self.loading = true;
        self.error = None;
        Task::perform(
            async move { sftp::list(target, path).await.map_err(|e| e.to_string()) },
            move |result| Message::RemoteLoaded(nonce, direction, result),
        )
    }
    pub(super) fn loaded(
        &mut self,
        nonce: u64,
        direction: Move,
        result: Result<Directory, String>,
    ) {
        if nonce != self.nonce {
            return;
        }
        self.loading = false;
        match result {
            Ok(dir) => {
                if let Some(previous) = self
                    .directory
                    .as_ref()
                    .map(|d| &d.path)
                    .filter(|p| **p != dir.path)
                {
                    match direction {
                        Move::New => {
                            self.back.push(previous.clone());
                            self.forward.clear();
                        }
                        Move::Back => {
                            self.back.pop();
                            self.forward.push(previous.clone());
                        }
                        Move::Forward => {
                            self.forward.pop();
                            self.back.push(previous.clone());
                        }
                        Move::Refresh => {}
                    }
                }
                self.home.get_or_insert_with(|| dir.path.clone());
                self.path_input.clone_from(&dir.path);
                self.clear_selection();
                self.directory = Some(dir);
            }
            Err(error) => {
                self.error = Some(format!("无法浏览远程目录：{error}"));
                self.path_input = self.current();
            }
        }
    }

    pub(super) fn select(&mut self, path: String) {
        self.selected = Some(path);
        self.action = None;
    }

    pub(super) fn clear_selection(&mut self) {
        self.selected = None;
        self.action = None;
    }

    fn editable(&self) -> Option<&RemoteEntry> {
        let selected = self.selected.as_ref().filter(|_| self.can_transfer())?;
        self.directory
            .as_ref()?
            .entries
            .iter()
            .find(|entry| &entry.path == selected && entry.kind != Kind::Other)
    }

    pub(super) fn open_rename(&mut self) {
        if let Some(entry) = self.editable() {
            self.action = Some(LocalAction::Rename {
                name: entry.name.clone(),
            });
        }
    }

    pub(super) fn rename_text(&mut self, value: String) {
        if let Some(LocalAction::Rename { name }) = self.action.as_mut() {
            *name = value;
        }
    }

    pub(super) fn open_delete(&mut self) {
        if self.editable().is_some() {
            self.action = Some(LocalAction::Delete);
        }
    }

    pub(super) fn commit_action(&mut self) -> Task<Message> {
        let Some((target, entry)) = self.target.clone().zip(self.editable().cloned()) else {
            return Task::none();
        };
        let Some(action) = self.action.take() else {
            return Task::none();
        };
        self.nonce = self.nonce.wrapping_add(1);
        self.editing = true;
        self.error = None;
        self.notice = None;
        let nonce = self.nonce;
        let current = self.current();
        Task::perform(
            async move {
                match action {
                    LocalAction::Rename { name } => {
                        sftp::rename(target, &current, &entry.name, &name)
                            .await
                            .map_err(|error| format!("远程重命名失败：{error}"))
                    }
                    LocalAction::Delete => sftp::delete(target, &current, &entry.name, entry.kind)
                        .await
                        .map_err(|error| format!("远程删除失败：{error}")),
                }
            },
            move |result| Message::RemoteActionDone(nonce, result),
        )
    }

    pub(super) fn action_done(&mut self, nonce: u64, result: Result<(), String>) -> Task<Message> {
        if nonce != self.nonce {
            return Task::none();
        }
        self.editing = false;
        match result {
            Ok(()) => self.load(self.current(), Move::Refresh),
            Err(error) => {
                self.error = Some(error);
                Task::none()
            }
        }
    }

    pub(super) fn test_done(&mut self, nonce: u64, result: Result<String, String>) {
        if nonce == self.test_nonce {
            self.testing = false;
            self.test_notice = Some(result);
        }
    }
    pub(super) fn context_entry(&self, path: &str) -> Option<&RemoteEntry> {
        self.directory
            .as_ref()?
            .entries
            .iter()
            .find(|entry| entry.path == path)
    }

    fn selected_entry(&self) -> Option<&RemoteEntry> {
        let path = self.selected.as_ref()?;
        self.directory
            .as_ref()?
            .entries
            .iter()
            .find(|entry| &entry.path == path && matches!(entry.kind, Kind::File | Kind::Folder))
    }

    pub(super) fn upload(&mut self, source: PathBuf, kind: Kind) -> Task<Message> {
        let Some(target) = self.target.clone().filter(|_| self.can_transfer()) else {
            return Task::none();
        };
        let Some(name) = source.file_name().and_then(|name| name.to_str()) else {
            self.error = Some("不支持此文件名。".into());
            return Task::none();
        };
        if sftp::child(&self.current(), name).is_none() {
            self.error = Some("不支持此文件名。".into());
            return Task::none();
        }
        let dest_dir = self.current();
        let nonce = self.start_transfer();
        Task::perform(
            async move {
                sftp::upload_tree(target, source, dest_dir, kind)
                    .await
                    .map(|report| (report.bytes, report.files, report.skipped))
                    .map_err(|e| e.to_string())
            },
            move |r| Message::TransferDone(nonce, Direction::Upload, r),
        )
    }

    pub(super) fn download(&mut self, folder: PathBuf) -> Task<Message> {
        let Some(target) = self.target.clone().filter(|_| self.can_transfer()) else {
            return Task::none();
        };
        let Some(entry) = self.selected_entry() else {
            return Task::none();
        };
        let component = Path::new(&entry.name);
        let mut parts = component.components();
        if !matches!(parts.next(), Some(std::path::Component::Normal(_)))
            || parts.next().is_some()
            || cfg!(windows)
                && (entry.name.contains(['\\', ':']) || entry.name.ends_with(['.', ' ']))
        {
            self.error = Some("本机不支持此文件名。".into());
            return Task::none();
        }
        let source = entry.path.clone();
        let kind = entry.kind;
        let dest = folder.join(component);
        let nonce = self.start_transfer();
        Task::perform(
            async move {
                sftp::download_tree(target, source, dest, kind)
                    .await
                    .map(|report| (report.bytes, report.files, report.skipped))
                    .map_err(|e| e.to_string())
            },
            move |r| Message::TransferDone(nonce, Direction::Download, r),
        )
    }
    fn start_transfer(&mut self) -> u64 {
        self.nonce = self.nonce.wrapping_add(1);
        self.transferring = true;
        self.notice = None;
        self.error = None;
        self.nonce
    }
    pub(super) fn finished(
        &mut self,
        nonce: u64,
        direction: Direction,
        result: Result<(u64, usize, usize), String>,
    ) -> bool {
        if nonce != self.nonce {
            return false;
        }
        self.transferring = false;
        let label = crate::i18n::localize(match direction {
            Direction::Upload => "上传",
            Direction::Download => "下载",
        });
        match result {
            Ok((bytes, files, skipped)) => {
                let mut notice = format!("{label}完成 · {files} 个文件 · {}", readable_size(bytes));
                if skipped > 0 {
                    notice.push_str(&crate::i18n::localize(&format!(
                        " · 跳过 {skipped} 个同名或不支持条目"
                    )));
                }
                self.notice = Some(notice);
                true
            }
            Err(error) => {
                self.error = Some(format!("{label}失败：{}", crate::i18n::localize(&error)));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(path: &str, entries: Vec<RemoteEntry>) -> Result<Directory, String> {
        Ok(Directory {
            path: path.into(),
            entries,
            limited: false,
            skipped: 0,
        })
    }

    #[test]
    fn remote_context_menu_targets_selected_entry_without_performing_mutation() {
        use super::super::context::{Action, Target as ContextTarget};
        let mut files = Files::default();
        files.bind_terminal(Some(7));
        files.sftp.target = Some(Target::multiplexed(
            PathBuf::from("/tmp/fixture-nonexistent"),
            Endpoint {
                address: "127.0.0.1".into(),
                port: 22,
                user: "fixture".into(),
                auth: Default::default(),
                key_path: String::new(),
            },
        ));
        let file = RemoteEntry {
            name: "test.txt".into(),
            path: "/fixture/test.txt".into(),
            kind: Kind::File,
            bytes: Some(1),
            modified: None,
        };
        files.sftp.loaded(
            files.sftp.nonce,
            Move::New,
            directory("/fixture", vec![file]),
        );
        files.open_context(ContextTarget::Remote("/fixture/test.txt".into()));
        assert_eq!(files.sftp.selected.as_deref(), Some("/fixture/test.txt"));
        drop(files.pick_context(Action::Rename));
        assert!(matches!(
            files.sftp.action,
            Some(LocalAction::Rename { .. })
        ));
        assert!(!files.sftp.editing);
        files.open_context(ContextTarget::Remote("/fixture/test.txt".into()));
        files.bind_terminal(Some(8));
        drop(files.pick_context(Action::Delete));
        assert!(files.sftp.action.is_none());
        assert!(!files.sftp.editing);
    }

    #[test]
    fn remote_history_moves_only_after_a_successful_current_listing() {
        let mut pane = Pane::default();
        pane.loaded(0, Move::Refresh, directory("/home/tester", vec![]));
        assert_eq!(pane.home.as_deref(), Some("/home/tester"));
        assert_eq!(pane.resolve("~/folders"), "/home/tester/folders");
        pane.loaded(0, Move::New, directory("/home/tester/folders", vec![]));
        pane.loaded(1, Move::New, directory("/stale", vec![]));
        pane.loaded(0, Move::Back, Err("fixture".into()));
        assert_eq!(pane.current(), "/home/tester/folders");
        assert_eq!(pane.back, ["/home/tester"]);
        assert!(pane.forward.is_empty());
        pane.loaded(0, Move::Back, directory("/home/tester", vec![]));
        assert!(pane.back.is_empty());
        assert_eq!(pane.forward, ["/home/tester/folders"]);
        pane.loaded(0, Move::Forward, directory("/home/tester/folders", vec![]));
        assert_eq!(pane.back, ["/home/tester"]);
        assert!(pane.forward.is_empty());
    }

    #[test]
    fn terminal_switch_discards_old_remote_state_without_loading_local_files() {
        let mut files = Files::default();
        files.bind_terminal(Some(7));
        files.sftp.path_input = "/private/old-host".into();
        files.sftp.selected = Some("/private/old-host/file".into());
        let old_request = files.sftp.nonce;
        files.bind_terminal(Some(8));
        assert_eq!(files.remote_host(), Some(8));
        assert_ne!(files.sftp.nonce, old_request);
        assert!(files.sftp.selected.is_none());
        assert!(!files.sftp.path_input.contains("old-host"));
        assert_eq!(files.request, 0);
        files.bind_terminal(None);
        assert!(files.remote_host().is_none());
    }

    #[test]
    fn remote_test_cannot_modify_listing_and_stale_probe_is_ignored() {
        let mut pane = Pane::default();
        pane.loaded(0, Move::Refresh, directory("/home/tester", vec![]));
        pane.test_done(0, Ok("fixture".into()));
        assert_eq!(pane.current(), "/home/tester");
        assert!(pane.test_notice.is_some());
        pane.reset();
        pane.test_done(0, Ok("stale".into()));
        assert!(pane.test_notice.is_none());
    }
}
