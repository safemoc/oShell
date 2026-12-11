use super::{
    ACCENT, Element, Files, Fill, GOLD, HostChoice, Icon, Kind, MUTED, Message, PANEL, Path,
    PathBuf, RED, ROWS, Space, Task, Wrapping, action, caption, container, heading, host_picker,
    icon, modified, mouse_area, pane_card, readable_size, rule, scrollable, style, surface,
    table_header, thin_rule, tool, ui_input, ui_text,
};
use crate::system::transfer::sftp::{self, Directory, Entry as RemoteEntry, Target};
use iced::widget::{column, row};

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
        self.sftp.pending.is_some() || self.sftp.target.is_some()
    }
    pub(crate) fn remote_session(&self) -> Option<u64> {
        self.sftp.pending
    }

    pub(crate) fn remote_error(&mut self, error: &'static str) {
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
        self.sftp.load(".".into())
    }
    pub(crate) fn check_remote(&mut self, target: Option<Target>, alive: bool) -> Task<Message> {
        if let Some(old) = &self.sftp.target {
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

    pub(super) fn remote_pane(
        &self,
        hosts: Vec<HostChoice>,
        wide: bool,
        narrow: bool,
    ) -> Element<'_, Message> {
        let has_host = hosts.iter().any(|h| Some(h.id) == self.remote);
        let connected = self.sftp.target.is_some();
        let busy = self.sftp.transferring || self.sftp.pending.is_some();
        let choice = if busy {
            let label = hosts
                .iter()
                .find(|h| Some(h.id) == self.remote)
                .map_or_else(|| "SSH 主机".into(), |host| host.name.clone());
            container(caption(label))
                .padding([8, 11])
                .width(Fill)
                .style(|theme| surface(theme, PANEL, 8))
                .into()
        } else {
            host_picker(hosts, self.remote)
        };
        let controls = if self.sftp.pending.is_some() {
            action("连接中…", None)
        } else if connected {
            action("关闭文件视图", (!busy).then_some(Message::Disconnect))
        } else {
            action("连接", (has_host && cfg!(unix)).then_some(Message::Connect))
        };
        let title = row![
            icon(Icon::Server, ACCENT, 15),
            heading("远程"),
            Space::new().width(Fill),
            controls
        ]
        .align_y(iced::Center)
        .spacing(5);
        let mut pane = column![title, choice].width(Fill).height(Fill).spacing(7);
        if connected {
            let enabled = self.sftp.can_browse();
            let mut path = ui_input("远程路径", &self.sftp.path_input)
                .padding([4, 6])
                .width(Fill)
                .style(style::input);
            if enabled {
                path = path
                    .on_input(Message::RemotePath)
                    .on_submit(Message::RemoteSubmit);
            }
            pane = pane
                .push(
                    row![
                        tool(Icon::ChevronDown, enabled.then_some(Message::RemoteUp)),
                        path,
                        tool(Icon::Refresh, enabled.then_some(Message::RemoteRefresh))
                    ]
                    .spacing(4)
                    .align_y(iced::Center),
                )
                .push(
                    row![
                        action(
                            "下载",
                            (self.sftp.selected_file().is_some()
                                && self.sftp.can_transfer()
                                && self.listing.is_some()
                                && !self.loading)
                                .then_some(Message::Download)
                        ),
                        caption(if self.sftp.transferring {
                            "正在传输…"
                        } else {
                            "下载到左侧目录 · 不覆盖同名文件"
                        })
                        .size(style::type_size(style::Type::Small)),
                    ]
                    .spacing(5)
                    .align_y(iced::Center),
                );
        }
        if let Some(error) = &self.sftp.error {
            pane = pane.push(caption(error).style(RED.text_style()));
        }
        if let Some(notice) = &self.sftp.notice {
            pane = pane.push(caption(notice));
        }
        if let Some(dir) = &self.sftp.directory {
            let mut entries = column![].width(Fill);
            for entry in dir.entries.iter().take(ROWS) {
                entries = entries.push(self.remote_row(entry, wide));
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
                .push(caption(count));
        } else {
            let hint = if !cfg!(unix) {
                "当前系统尚不支持复用 OpenSSH 通道。"
            } else if connected {
                "读取远程目录中；失败可点击刷新。"
            } else {
                "选择主机后连接。认证与主机指纹验证与终端共享。"
            };
            let empty = column![
                icon(Icon::Server, MUTED, 25),
                heading("SFTP 文件浏览"),
                caption(hint)
            ]
            .align_x(iced::Center)
            .spacing(8);
            pane = pane.push(container(empty).center_x(Fill).center_y(Fill).padding(8));
        }
        pane_card(pane, narrow)
    }

    fn remote_row<'a>(&self, entry: &'a RemoteEntry, wide: bool) -> Element<'a, Message> {
        let chosen = self.sftp.selected.as_ref() == Some(&entry.path);
        let folder = entry.kind == Kind::Folder;
        let name = row![
            icon(
                if folder { Icon::Folder } else { Icon::Notebook },
                if folder { GOLD } else { MUTED },
                14
            ),
            ui_text(&entry.name).wrapping(Wrapping::None).width(Fill),
        ]
        .spacing(6)
        .width(Fill)
        .align_y(iced::Center);
        let mut cells = row![name].spacing(8).align_y(iced::Center);
        if wide {
            cells =
                cells.push(caption(entry.modified.map_or_else(|| "—".into(), modified)).width(96));
        }
        cells =
            cells.push(caption(entry.bytes.map_or_else(|| "—".into(), readable_size)).width(60));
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
            .padding([5, 6])
            .style(move |theme| {
                if chosen {
                    surface(theme, PANEL, 5)
                } else {
                    container::Style::default()
                }
            });
        let mut item = mouse_area(line).on_press(Message::RemoteSelect(entry.path.clone()));
        if folder && self.sftp.can_browse() {
            item = item.on_double_click(Message::RemoteGo(entry.path.clone()));
        }
        column![item, rule::horizontal(1).style(thin_rule)].into()
    }
}

impl Pane {
    pub(super) fn reset(&mut self) {
        let nonce = self.nonce.wrapping_add(1);
        *self = Self {
            nonce,
            ..Self::default()
        };
    }

    fn can_browse(&self) -> bool {
        self.target.is_some() && !self.transferring && !self.loading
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
        if entered.starts_with('/') {
            entered.into()
        } else {
            format!("{}/{}", self.current().trim_end_matches('/'), entered)
        }
    }
    pub(super) fn up(&mut self) -> Task<Message> {
        let current = self.current();
        let Some((parent, _)) = current.rsplit_once('/') else {
            return Task::none();
        };
        self.load(if parent.is_empty() {
            "/".into()
        } else {
            parent.into()
        })
    }
    pub(super) fn load(&mut self, path: String) -> Task<Message> {
        let Some(target) = self.target.clone().filter(|_| self.can_browse()) else {
            return Task::none();
        };
        self.nonce = self.nonce.wrapping_add(1);
        let nonce = self.nonce;
        self.loading = true;
        self.error = None;
        Task::perform(
            async move { sftp::list(target, path).await.map_err(|e| e.to_string()) },
            move |result| Message::RemoteLoaded(nonce, result),
        )
    }
    pub(super) fn loaded(&mut self, nonce: u64, result: Result<Directory, String>) {
        if nonce != self.nonce {
            return;
        }
        self.loading = false;
        match result {
            Ok(dir) => {
                self.path_input.clone_from(&dir.path);
                self.selected = None;
                self.directory = Some(dir);
            }
            Err(error) => {
                self.error = Some(format!("无法浏览远程目录：{error}"));
                self.path_input = self.current();
            }
        }
    }
    fn selected_file(&self) -> Option<&RemoteEntry> {
        let path = self.selected.as_ref()?;
        self.directory
            .as_ref()?
            .entries
            .iter()
            .find(|entry| &entry.path == path && entry.kind == Kind::File)
    }

    pub(super) fn upload(&mut self, source: PathBuf) -> Task<Message> {
        let Some(target) = self.target.clone().filter(|_| self.can_transfer()) else {
            return Task::none();
        };
        let Some(dest) = source
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| sftp::child(&self.current(), name))
        else {
            self.error = Some("不支持此文件名。".into());
            return Task::none();
        };
        let nonce = self.start_transfer();
        Task::perform(
            async move {
                sftp::upload(target, source, dest)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |r| Message::TransferDone(nonce, Direction::Upload, r),
        )
    }

    pub(super) fn download(&mut self, folder: PathBuf) -> Task<Message> {
        let Some(target) = self.target.clone().filter(|_| self.can_transfer()) else {
            return Task::none();
        };
        let Some(entry) = self.selected_file() else {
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
        let dest = folder.join(component);
        let nonce = self.start_transfer();
        Task::perform(
            async move {
                sftp::download(target, source, dest)
                    .await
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
        result: Result<u64, String>,
    ) -> bool {
        if nonce != self.nonce {
            return false;
        }
        self.transferring = false;
        let label = match direction {
            Direction::Upload => "上传",
            Direction::Download => "下载",
        };
        match result {
            Ok(bytes) => {
                self.notice = Some(format!("{label}完成 · {}", readable_size(bytes)));
                true
            }
            Err(error) => {
                self.error = Some(format!("{label}失败：{error}"));
                false
            }
        }
    }
}
