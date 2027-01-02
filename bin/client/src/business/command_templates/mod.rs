//! 命令库：模板、个人片段、分组与参数预览。
mod shortcuts;
mod templates;
mod view;
pub(crate) use shortcuts::scope as shortcut_scope;

use iced::{Element, Point, Task, widget::text_editor};

use crate::system::ssh::HostSystem;
use crate::system::storage::workspace_state::{Result as StoreResult, Store};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Applicability {
    #[default]
    Universal,
    Windows,
    Linux,
    Macos,
}

impl Applicability {
    const ALL: [Self; 4] = [Self::Windows, Self::Linux, Self::Macos, Self::Universal];

    fn label(self) -> &'static str {
        match self {
            Self::Universal => "通用",
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::Macos => "macOS",
        }
    }

    fn is_universal(&self) -> bool {
        *self == Self::Universal
    }

    fn matches(self, system: HostSystem) -> bool {
        match self {
            Self::Universal => true,
            Self::Windows => system == HostSystem::Windows,
            Self::Macos => system == HostSystem::Macos,
            Self::Linux => matches!(
                system,
                HostSystem::Linux
                    | HostSystem::Ubuntu
                    | HostSystem::Debian
                    | HostSystem::Centos
                    | HostSystem::Fedora
                    | HostSystem::Rhel
                    | HostSystem::Rocky
                    | HostSystem::AlmaLinux
                    | HostSystem::Arch
                    | HostSystem::Alpine
                    | HostSystem::OpenSuse
                    | HostSystem::Kali
            ),
        }
    }
}

const STORAGE_KEY: &str = "commands.v1";
const QUERY_ID: &str = "commands.query";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerAction {
    Copy,
    Paste,
    Execute,
}

impl PickerAction {
    fn label(self) -> &'static str {
        match self {
            Self::Copy => "复制",
            Self::Paste => "粘贴到终端",
            Self::Execute => "直接执行",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PickerDispatch {
    Copy(String),
    Terminal { command: String, execute: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PickerPending {
    id: usize,
    action: PickerAction,
}
// From APT onward each placeholder represents a single shell argument or part of one.
const APT_CATEGORY: usize = 5;
const CATEGORIES: [&str; 13] = [
    "系统查询",
    "服务管理",
    "日志排查",
    "网络查询",
    "容器运维",
    "APT 软件包",
    "权限与账户",
    "文件与目录",
    "文本处理",
    "压缩与传输",
    "进程与资源",
    "网络与远程",
    "系统运维",
];

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snippet {
    id: usize,
    name: String,
    command: String,
    description: String,
    category: usize,
    builtin: bool,
    favorite: bool,
    // Older local/synchronized snapshots omit this field; retain their commands.
    #[serde(default, skip_serializing_if = "Applicability::is_universal")]
    applicability: Applicability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Filter {
    Library,
    All,
    Favorites,
    Recent,
    Group(usize),
    Templates,
    Category(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Menu {
    List,
    Detail,
    Target,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Resize(f32),
    Filter(Filter),
    SystemFilter(Option<Applicability>),
    Applicability(Applicability),
    Search(String),
    Select(usize),
    PickerSelect(usize),
    PickerDoubleClick(usize),
    PickerCopyShortcut,
    PickerBlur,
    PickerPosition(Point),
    PickerOpen(usize),
    PickerClose,
    PickerChoose(usize, PickerAction),
    PickerConfirm,
    PickerCancel,
    Favorite,
    Menu(Menu),
    Sort,
    New,
    Duplicate,
    Edit,
    Group,
    Name(String),
    Description(String),
    Command(text_editor::Action),
    GroupName(String),
    Save,
    Dismiss,
    Variable(usize, String),
    Target(bool),
    Copy,
    TerminalAction(bool),
    ConfirmRun,
}

struct Draft {
    id: Option<usize>,
    group: usize,
    name: String,
    description: String,
    command: text_editor::Content,
    applicability: Applicability,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Saved {
    groups: Vec<String>,
    snippets: Vec<Snippet>,
    builtin_favorites: Vec<(String, String)>,
}

impl Saved {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.groups.is_empty()
            || self.groups.len() > 256
            || self.snippets.len() > 8192
            || self.groups.iter().any(|group| {
                group.trim().is_empty() || group.len() > 256 || group.chars().any(char::is_control)
            })
            || self.snippets.iter().any(|snippet| {
                snippet.category >= self.groups.len()
                    || snippet.name.trim().is_empty()
                    || snippet.name.len() > 512
                    || snippet.name.chars().any(char::is_control)
                    || snippet.command.len() > 256 * 1024
                    || snippet.description.len() > 16 * 1024
            })
            || self.builtin_favorites.iter().any(|(name, command)| {
                name.trim().is_empty() || name.len() > 512 || command.len() > 256 * 1024
            })
        {
            return Err("无效的命令库快照。".into());
        }
        Ok(())
    }

    pub(crate) fn count(&self) -> usize {
        self.snippets.len()
    }

    pub(crate) fn change_records(&self) -> Result<Vec<(String, String)>, String> {
        let mut records = Vec::with_capacity(
            self.groups.len() + self.snippets.len() + self.builtin_favorites.len(),
        );
        for (index, group) in self.groups.iter().enumerate() {
            records.push((
                format!("group:{index}"),
                serde_json::to_string(group).map_err(|_| "无法生成同步预览。".to_owned())?,
            ));
        }
        for snippet in &self.snippets {
            records.push((
                format!("snippet:{}", snippet.id),
                serde_json::to_string(snippet).map_err(|_| "无法生成同步预览。".to_owned())?,
            ));
        }
        for (name, command) in &self.builtin_favorites {
            records.push((
                format!("builtin:{name}"),
                serde_json::to_string(&(name, command))
                    .map_err(|_| "无法生成同步预览。".to_owned())?,
            ));
        }
        Ok(records)
    }
}

pub(crate) struct Commands {
    store: Option<Store>,
    store_failed: bool,
    snippets: Vec<Snippet>,
    groups: Vec<String>,
    filter: Filter,
    system_filter: Option<Applicability>,
    picker_system: HostSystem,
    picker_keyboard_selection: Option<usize>,
    picker_context: Option<usize>,
    picker_position: Point,
    picker_pending: Option<PickerPending>,
    query: String,
    selected: Option<usize>,
    recent: Vec<usize>,
    menu: Option<Menu>,
    draft: Option<Draft>,
    group_name: Option<String>,
    variables: Vec<(String, String)>,
    sort: bool,
    use_new_local: bool,
    current_terminal: Option<(u64, String)>,
    armed: bool,
    notice: Option<&'static str>,
    width: f32,
}

impl Default for Commands {
    fn default() -> Self {
        Self {
            store: None,
            store_failed: false,
            snippets: templates::seed(),
            groups: vec!["默认".into()],
            filter: Filter::Templates,
            system_filter: None,
            picker_system: HostSystem::Unknown,
            picker_keyboard_selection: None,
            picker_context: None,
            picker_position: Point::ORIGIN,
            picker_pending: None,
            query: String::new(),
            selected: Some(0),
            recent: vec![],
            menu: None,
            draft: None,
            group_name: None,
            variables: vec![],
            sort: false,
            use_new_local: true,
            current_terminal: None,
            armed: false,
            notice: None,
            width: 1200.0,
        }
    }
}

impl Commands {
    pub(crate) fn sync_export() -> Result<Saved, String> {
        let store = Store::open().map_err(|_| "无法读取本机命令库。".to_owned())?;
        let saved = match store
            .load::<Saved>(STORAGE_KEY)
            .map_err(|_| "无法读取本机命令库。".to_owned())?
        {
            Some(saved) => saved,
            None => Saved {
                groups: vec!["默认".into()],
                snippets: Vec::new(),
                builtin_favorites: Vec::new(),
            },
        };
        saved.validate()?;
        Ok(saved)
    }

    pub(crate) fn sync_import(saved: Saved) -> Result<(), String> {
        saved.validate()?;
        let store = Store::open().map_err(|_| "无法打开本机命令库。".to_owned())?;
        store
            .save(STORAGE_KEY, &saved)
            .map_err(|_| "无法保存同步的命令库。".to_owned())
    }

    pub(crate) fn reload(&mut self) {
        *self = Self::new();
    }

    /// Record a user-confirmed command in the default personal group, without running it.
    pub(crate) fn assistant_record(
        &mut self,
        name: &str,
        command: &str,
        description: &str,
    ) -> Result<usize, String> {
        let store = self.store.as_ref().ok_or("本机命令库不可用")?;
        let command = command.trim_end_matches('\n');
        if command.trim().is_empty()
            || command
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Err("请输入有效命令".into());
        }
        let id = self.snippets.len();
        let item = Snippet {
            id,
            name: name.trim().to_owned(),
            command: command.to_owned(),
            description: description.to_owned(),
            category: 0,
            builtin: false,
            favorite: false,
            applicability: Applicability::Universal,
        };
        let mut saved = Saved {
            groups: self.groups.clone(),
            snippets: self
                .snippets
                .iter()
                .filter(|s| !s.builtin)
                .cloned()
                .collect(),
            builtin_favorites: self
                .snippets
                .iter()
                .filter(|s| s.builtin && s.favorite)
                .map(|s| (s.name.clone(), s.command.clone()))
                .collect(),
        };
        saved.snippets.push(item.clone());
        saved.validate()?;
        store
            .save(STORAGE_KEY, &saved)
            .map_err(|_| "保存命令失败")?;
        self.snippets.push(item);
        Ok(id)
    }

    pub(crate) fn quick_open_items(&self) -> Vec<(usize, String, String)> {
        self.snippets
            .iter()
            .map(|snippet| {
                (
                    snippet.id,
                    snippet.name.clone(),
                    snippet.description.clone(),
                )
            })
            .collect()
    }

    pub(crate) fn quick_open(&mut self, id: usize) {
        self.filter = Filter::All;
        self.system_filter = None;
        self.query.clear();
        self.menu = None;
        self.armed = false;
        self.select(Some(id));
        self.refresh_selection();
    }

    pub(crate) fn new() -> Self {
        Store::open()
            .and_then(Self::with_store)
            .unwrap_or_else(|_| Self {
                store_failed: true,
                ..Self::default()
            })
    }

    fn with_store(store: Store) -> StoreResult<Self> {
        let mut state = Self::default();
        if let Some(saved) = store.load::<Saved>(STORAGE_KEY)? {
            if saved.groups.is_empty()
                || saved
                    .snippets
                    .iter()
                    .any(|s| s.category >= saved.groups.len())
            {
                return Err("invalid command groups".into());
            }
            state.groups = saved.groups;
            for snippet in &mut state.snippets {
                snippet.favorite = saved
                    .builtin_favorites
                    .iter()
                    .any(|(name, cmd)| *name == snippet.name && *cmd == snippet.command);
            }
            for mut snippet in saved.snippets {
                snippet.id = state.snippets.len();
                snippet.builtin = false;
                state.snippets.push(snippet);
            }
        }
        state.store = Some(store);
        Ok(state)
    }

    fn persist(&mut self) {
        let Some(store) = &self.store else { return };
        let saved = Saved {
            groups: self.groups.clone(),
            snippets: self
                .snippets
                .iter()
                .filter(|s| !s.builtin)
                .cloned()
                .collect(),
            builtin_favorites: self
                .snippets
                .iter()
                .filter(|s| s.builtin && s.favorite)
                .map(|s| (s.name.clone(), s.command.clone()))
                .collect(),
        };
        if store.save(STORAGE_KEY, &saved).is_err() {
            self.notice = Some("保存失败，修改仅保留在本次会话");
        }
    }

    pub(crate) fn dismiss(&mut self) {
        self.armed = false;
        if self.menu.take().is_none() {
            if self.group_name.take().is_none() {
                self.draft = None;
            }
        }
        self.notice = None;
    }

    fn current(&self) -> Option<&Snippet> {
        self.selected.and_then(|id| self.snippets.get(id))
    }

    fn scope(&self, item: &Snippet, filter: Filter) -> bool {
        match filter {
            Filter::Library => true,
            Filter::All => !item.builtin,
            Filter::Favorites => item.favorite,
            Filter::Recent => self.recent.contains(&item.id),
            Filter::Group(group) => !item.builtin && item.category == group,
            Filter::Templates => item.builtin,
            Filter::Category(cat) => item.builtin && item.category == cat,
        }
    }

    #[cfg(test)]
    pub(crate) fn completions<'a>(&'a self, prefix: &str) -> Vec<(&'a str, &'a str)> {
        self.completions_for(prefix, HostSystem::Ubuntu)
    }

    pub(crate) fn completions_for<'a>(
        &'a self,
        prefix: &str,
        system: HostSystem,
    ) -> Vec<(&'a str, &'a str)> {
        let mut seen = std::collections::HashSet::new();
        self.snippets
            .iter()
            .filter(|s| !s.builtin || s.favorite)
            .chain(self.snippets.iter().filter(|s| s.builtin && !s.favorite))
            .filter(|s| s.applicability.matches(system))
            .map(|s| {
                // Only suggest the executable for parameterized built-ins.
                let command = if s.builtin && s.category > APT_CATEGORY && s.command.contains("{{")
                {
                    let command = s.command.strip_prefix("sudo ").unwrap_or(&s.command);
                    command.split_inclusive(' ').next().unwrap_or_default()
                } else {
                    &s.command
                };
                (s.name.as_str(), command)
            })
            .filter(|(_, command)| {
                command.len() > prefix.len()
                    && command.get(..prefix.len()).is_some_and(|head| {
                        if system == HostSystem::Windows {
                            head.eq_ignore_ascii_case(prefix)
                        } else {
                            head == prefix
                        }
                    })
            })
            .filter(|(_, command)| {
                command.len() <= 256
                    && command.bytes().all(|b| (b' '..=b'~').contains(&b))
                    && !command.contains("{{")
            })
            .filter(|(_, command)| seen.insert(*command))
            .take(4)
            .collect()
    }

    fn applicable(&self, item: &Snippet, filter: Filter) -> bool {
        if filter == Filter::Library {
            item.applicability.matches(self.picker_system)
        } else {
            self.system_filter
                .is_none_or(|system| item.applicability == system)
        }
    }

    fn visible(&self) -> Vec<&Snippet> {
        let query = self.query.trim().to_lowercase();
        let mut list: Vec<_> = self
            .snippets
            .iter()
            .filter(|s| self.scope(s, self.filter) && self.applicable(s, self.filter))
            .filter(|s| {
                query.is_empty()
                    || [&s.name[..], &s.command, &s.description, self.category(s)]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&query))
            })
            .collect();
        if self.sort {
            list.sort_by(|a, b| a.name.cmp(&b.name));
        } else if self.filter == Filter::Recent {
            list.sort_by_key(|item| self.recent.iter().position(|id| *id == item.id));
        }
        list
    }

    fn category(&self, s: &Snippet) -> &str {
        if s.builtin {
            CATEGORIES[s.category]
        } else {
            &self.groups[s.category]
        }
    }

    fn select(&mut self, id: Option<usize>) {
        self.selected = id;
        self.variables = self.current().map_or_else(Vec::new, |s| {
            variable_names(&s.command)
                .into_iter()
                .map(|name| (name.into(), String::new()))
                .collect()
        });
    }

    fn refresh_selection(&mut self) {
        let selection = {
            let visible = self.visible();
            if visible.iter().any(|s| Some(s.id) == self.selected) {
                self.selected
            } else {
                // A terminal detail drawer is opened by clicking a command,
                // never implicitly when search results or the active host change.
                if self.filter == Filter::Library {
                    None
                } else {
                    visible.first().map(|s| s.id)
                }
            }
        };
        if self.selected != selection {
            self.select(selection);
        }
    }

    fn mark_recent(&mut self) {
        if let Some(id) = self.selected {
            self.recent.retain(|entry| *entry != id);
            self.recent.insert(0, id);
        }
    }

    fn preview(&self, command: &str) -> String {
        // Iterate the original template so values that contain braces are not reinterpreted.
        let mut result = String::new();
        let mut rest = command;
        while let Some((head, tail)) = rest.split_once("{{") {
            result.push_str(head);
            let Some((name, after)) = tail.split_once("}}") else {
                result.push_str("{{");
                result.push_str(tail);
                return result;
            };
            if let Some((_, value)) = self
                .variables
                .iter()
                .find(|(key, val)| key == name && !val.trim().is_empty())
            {
                if self.current().is_some_and(|s| {
                    s.builtin
                        && s.applicability == Applicability::Linux
                        && s.category >= APT_CATEGORY
                }) {
                    result.push_str(&shell_words::quote(value.trim()));
                } else {
                    result.push_str(value);
                }
            } else {
                result.push_str("{{");
                result.push_str(name);
                result.push_str("}}");
            }
            rest = after;
        }
        result.push_str(rest);
        result
    }

    fn ready(&self) -> bool {
        self.current()
            .is_some_and(|s| !s.command.trim().is_empty() && self.applicable(s, self.filter))
            && self.variables.iter().all(|(_, v)| !v.trim().is_empty())
    }

    pub(crate) fn open_picker(&mut self, system: HostSystem) {
        self.picker_system = system;
        self.dismiss_picker_overlays();
        self.picker_position = Point::ORIGIN;
        self.query.clear();
        self.filter = Filter::Library;
        self.notice = None;
        self.armed = false;
        self.menu = None;
        self.select(None);
    }

    /// Called for tab changes and late SSH host detection while the drawer is open.
    pub(crate) fn set_picker_system(&mut self, system: HostSystem) {
        if self.filter == Filter::Library && self.picker_system != system {
            self.picker_system = system;
            self.dismiss_picker_overlays();
            self.armed = false;
            self.refresh_selection();
        }
    }

    pub(crate) fn picker_overlay_open(&self) -> bool {
        self.picker_context.is_some() || self.picker_pending.is_some()
    }

    pub(crate) fn picker_keyboard_owned(&self) -> bool {
        self.filter == Filter::Library
            && self.picker_keyboard_selection.is_some()
            && self.picker_keyboard_selection == self.selected
            && !self.picker_overlay_open()
    }

    pub(crate) fn dismiss_picker_overlays(&mut self) -> bool {
        self.picker_keyboard_selection = None;
        let menu = self.picker_context.take().is_some();
        let modal = self.picker_pending.take().is_some();
        menu || modal
    }

    fn open_picker_context(&mut self, id: usize) {
        self.dismiss_picker_overlays();
        if self.filter != Filter::Library || !self.visible().iter().any(|s| s.id == id) {
            return;
        }
        // Keep already-filled parameters only for the same selected snippet.
        if self.selected != Some(id) {
            self.select(Some(id));
        }
        self.picker_context = Some(id);
    }

    fn picker_select(&mut self, id: usize) -> bool {
        self.dismiss_picker_overlays();
        if self.filter != Filter::Library || !self.visible().iter().any(|s| s.id == id) {
            return false;
        }
        if self.selected != Some(id) {
            self.select(Some(id));
        }
        self.picker_keyboard_selection = Some(id);
        true
    }

    pub(crate) fn picker_shortcut_copy(&mut self) -> Option<PickerDispatch> {
        if !self.picker_keyboard_owned() {
            return None;
        }
        let id = self.picker_keyboard_selection?;
        self.begin_picker_action(id, PickerAction::Copy)
    }

    pub(crate) fn picker_double_click(&mut self, id: usize) -> Option<PickerDispatch> {
        if !self.picker_keyboard_owned() || self.picker_keyboard_selection != Some(id) {
            return None;
        }
        self.picker_keyboard_selection = None;
        self.begin_picker_action(id, PickerAction::Paste)
    }

    pub(crate) fn picker_choose(
        &mut self,
        id: usize,
        action: PickerAction,
    ) -> Option<PickerDispatch> {
        if self.picker_context.take() != Some(id)
            || self.filter != Filter::Library
            || self.selected != Some(id)
            || !self.visible().iter().any(|s| s.id == id)
        {
            return None;
        }
        self.begin_picker_action(id, action)
    }

    fn begin_picker_action(&mut self, id: usize, action: PickerAction) -> Option<PickerDispatch> {
        if self.filter != Filter::Library
            || self.selected != Some(id)
            || !self.visible().iter().any(|s| s.id == id)
        {
            return None;
        }
        self.notice = None;
        // Variable templates always require a preview/form. Any direct execution
        // requires explicit confirmation, even when it has no parameters.
        if !self.variables.is_empty() || action == PickerAction::Execute {
            self.picker_keyboard_selection = None;
            self.picker_pending = Some(PickerPending { id, action });
            return None;
        }
        self.dispatch_picker(action)
    }

    pub(crate) fn picker_confirm(&mut self) -> Option<PickerDispatch> {
        let pending = self.picker_pending?;
        if self.filter != Filter::Library
            || self.selected != Some(pending.id)
            || !self.visible().iter().any(|s| s.id == pending.id)
            || !self.ready()
        {
            return None;
        }
        let dispatch = self.dispatch_picker(pending.action)?;
        self.picker_pending = None;
        Some(dispatch)
    }

    fn dispatch_picker(&mut self, action: PickerAction) -> Option<PickerDispatch> {
        let execute = action == PickerAction::Execute;
        let command = self.picker_value(execute)?;
        Some(match action {
            PickerAction::Copy => PickerDispatch::Copy(command),
            PickerAction::Paste | PickerAction::Execute => {
                PickerDispatch::Terminal { command, execute }
            }
        })
    }

    pub(crate) fn picker_view(&self, width: f32) -> Element<'_, Message> {
        view::picker(self, width)
    }

    pub(crate) fn picker_value(&mut self, execute: bool) -> Option<String> {
        if !self.ready() {
            return None;
        }
        let value = self.preview(&self.current()?.command);
        if execute && !is_single_line(&value) {
            self.notice = Some("请复制多行或包含控制字符的命令，再到终端确认");
            return None;
        }
        self.notice = None;
        self.mark_recent();
        Some(value)
    }

    pub(crate) fn picker_unavailable(&mut self) {
        self.notice = Some("当前终端不可用");
    }

    pub(crate) fn set_terminal_target(&mut self, target: Option<(u64, String)>) {
        if self.filter == Filter::Library {
            self.dismiss_picker_overlays();
            self.filter = Filter::Templates;
            self.query.clear();
            self.refresh_selection();
        }
        self.current_terminal = target;
        if self.current_terminal.is_none() {
            self.use_new_local = true;
        }
        self.armed = false;
    }

    pub(crate) fn terminal_request(
        &mut self,
        msg: &Message,
    ) -> Option<(Option<u64>, String, bool)> {
        let execute = match msg {
            Message::TerminalAction(false) => false,
            Message::ConfirmRun if self.armed => true,
            _ => return None,
        };
        self.armed = false;
        self.notice = None;
        self.menu = None;
        if !self.ready() {
            return None;
        }
        let Some(value) = self.current().map(|s| self.preview(&s.command)) else {
            return None;
        };
        if !is_single_line(&value) {
            self.notice = Some("请复制多行或包含控制字符的命令，再到终端确认");
            return None;
        }
        let id = if self.use_new_local {
            None
        } else {
            Some(self.current_terminal.as_ref()?.0)
        };
        self.mark_recent();
        Some((id, value, execute))
    }

    pub(crate) fn update(&mut self, msg: Message) -> Task<Message> {
        if !matches!(msg, Message::Resize(_) | Message::ConfirmRun) {
            self.armed = false;
        }
        if !matches!(msg, Message::Resize(_)) {
            self.notice = None;
        }
        if !matches!(
            msg,
            Message::Menu(_) | Message::Resize(_) | Message::Dismiss
        ) {
            self.menu = None;
        }
        match msg {
            Message::Resize(width) => self.width = width,
            Message::Filter(filter) => {
                self.filter = filter;
                self.query.clear();
                self.draft = None;
                self.group_name = None;
                self.refresh_selection();
            }
            Message::SystemFilter(system) => {
                self.system_filter = system;
                self.refresh_selection();
            }
            Message::Applicability(system) => {
                if let Some(draft) = &mut self.draft {
                    draft.applicability = system;
                }
            }
            Message::Search(query) => {
                self.dismiss_picker_overlays();
                self.query = query;
                self.refresh_selection();
            }
            Message::Select(id) => {
                self.dismiss_picker_overlays();
                self.draft = None;
                self.group_name = None;
                self.select(Some(id));
            }
            Message::PickerSelect(id) => {
                if self.picker_select(id) {
                    return iced::widget::operation::focus(shortcuts::FOCUS_ID);
                }
            }
            Message::PickerBlur => self.picker_keyboard_selection = None,
            Message::PickerPosition(position) => self.picker_position = position,
            Message::PickerOpen(id) => self.open_picker_context(id),
            Message::PickerClose => {
                self.picker_context = None;
            }
            Message::PickerCancel => {
                self.picker_pending = None;
            }
            // Desktop routes these requests through the shared terminal/clipboard dispatch.
            Message::PickerChoose(..)
            | Message::PickerConfirm
            | Message::PickerDoubleClick(_)
            | Message::PickerCopyShortcut => {}
            Message::Favorite => {
                if let Some(s) = self.selected.and_then(|id| self.snippets.get_mut(id)) {
                    s.favorite = !s.favorite;
                    self.notice = Some(if s.favorite {
                        "已收藏"
                    } else {
                        "已取消收藏"
                    });
                    self.persist();
                }
                self.refresh_selection();
            }
            Message::Menu(menu) => {
                self.menu = if self.menu == Some(menu) {
                    None
                } else {
                    Some(menu)
                }
            }
            Message::Sort => self.sort = !self.sort,
            Message::New | Message::Duplicate | Message::Edit => {
                let group = if let Filter::Group(group) = self.filter {
                    group
                } else {
                    0
                };
                self.group_name = None;
                self.draft = match msg {
                    Message::New => Some(Draft {
                        id: None,
                        group,
                        name: String::new(),
                        description: String::new(),
                        command: text_editor::Content::new(),
                        applicability: self.system_filter.unwrap_or_default(),
                    }),
                    _ => self
                        .current()
                        .filter(|s| !matches!(msg, Message::Edit) || !s.builtin)
                        .map(|s| {
                            let editing = matches!(msg, Message::Edit);
                            Draft {
                                id: editing.then_some(s.id),
                                group: if editing { s.category } else { group },
                                name: if editing {
                                    s.name.clone()
                                } else {
                                    crate::i18n::localize(&format!("{} 副本", s.name))
                                },
                                description: s.description.clone(),
                                command: text_editor::Content::with_text(&s.command),
                                applicability: s.applicability,
                            }
                        }),
                };
            }
            Message::Group => {
                self.draft = None;
                self.group_name = Some(String::new());
            }
            Message::Name(value) => {
                if let Some(d) = &mut self.draft {
                    d.name = value;
                }
            }
            Message::Description(value) => {
                if let Some(d) = &mut self.draft {
                    d.description = value;
                }
            }
            Message::Command(action) => {
                if let Some(d) = &mut self.draft {
                    d.command.perform(action);
                }
            }
            Message::GroupName(value) => self.group_name = Some(value),
            Message::Save => {
                if let Some(name) = &self.group_name {
                    let name = name.trim();
                    if name.is_empty() || self.groups.iter().any(|group| group == name) {
                        self.notice = Some("请输入不重复的分组名称");
                    } else {
                        self.groups.push(name.into());
                        self.filter = Filter::Group(self.groups.len() - 1);
                        self.group_name = None;
                        self.query.clear();
                        self.refresh_selection();
                        self.notice = Some(if self.store.is_some() {
                            "已保存分组"
                        } else {
                            "分组仅保留在本次会话"
                        });
                        self.persist();
                    }
                } else if self.draft.as_ref().is_some_and(|d| {
                    !d.name.trim().is_empty() && !d.command.text().trim().is_empty()
                }) {
                    let d = self.draft.take().expect("draft was validated");
                    let id = d.id.unwrap_or(self.snippets.len());
                    let favorite = self.snippets.get(id).is_some_and(|s| s.favorite);
                    let item = Snippet {
                        id,
                        name: d.name.trim().into(),
                        command: d.command.text().trim_end_matches('\n').into(),
                        description: d.description,
                        category: d.group,
                        applicability: d.applicability,
                        favorite,
                        builtin: false,
                    };
                    if id == self.snippets.len() {
                        self.snippets.push(item);
                    } else {
                        self.snippets[id] = item;
                    }
                    self.filter = Filter::Group(d.group);
                    if self
                        .system_filter
                        .is_some_and(|system| system != d.applicability)
                    {
                        self.system_filter = Some(d.applicability);
                    }
                    self.query.clear();
                    self.select(Some(id));
                    self.notice = Some(if self.store.is_some() {
                        "已保存片段"
                    } else {
                        "片段仅保留在本次会话"
                    });
                    self.persist();
                } else {
                    self.notice = Some("请输入名称和命令");
                }
            }
            Message::Dismiss => self.dismiss(),
            Message::Variable(n, value) => {
                if let Some((_, old)) = self.variables.get_mut(n) {
                    *old = value;
                }
            }
            Message::Target(local) => self.use_new_local = local || self.current_terminal.is_none(),
            Message::Copy if self.ready() => {
                let preview = self
                    .current()
                    .map(|s| self.preview(&s.command))
                    .unwrap_or_default();
                self.mark_recent();
                self.notice = Some("已复制完整命令");
                return iced::clipboard::write(preview);
            }
            Message::TerminalAction(true) if self.ready() => self.armed = true,
            Message::Copy | Message::TerminalAction(_) | Message::ConfirmRun => {}
        }
        Task::none()
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        view::render(self)
    }
}

fn is_single_line(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 8192 && !value.chars().any(char::is_control)
}

fn variable_names(command: &str) -> Vec<&str> {
    let mut rest = command;
    let mut names = Vec::new();
    while let Some((_, tail)) = rest.split_once("{{") {
        let Some((name, after)) = tail.split_once("}}") else {
            break;
        };
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !names.contains(&name)
        {
            names.push(name);
        }
        rest = after;
    }
    names
}

#[cfg(test)]
mod tests {
    #[test]
    fn assistant_record_saves_without_running_and_validates_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.sqlite3");
        let mut commands = Commands::with_store(Store::test_at(&path).unwrap()).unwrap();
        assert!(commands.assistant_record("", "echo x", "").is_err());
        assert!(commands.assistant_record("x", "", "").is_err());
        assert!(commands.assistant_record("x", "echo x\u{1b}", "").is_err());
        let id = commands
            .assistant_record("查看日志", "journalctl -n 20", "诊断")
            .unwrap();
        let persisted = Commands::with_store(Store::test_at(&path).unwrap()).unwrap();
        assert_eq!(persisted.snippets[id].command, "journalctl -n 20");
        assert!(!persisted.snippets[id].builtin);
    }

    #[test]
    fn only_printable_single_line_commands_can_be_sent() {
        for denied in ["", "echo one\necho two", "echo x\r", "echo a\u{1b}"] {
            assert!(!super::is_single_line(denied));
        }
        assert!(super::is_single_line("echo 你好"));
    }

    #[test]
    fn local_snapshot_round_trips_groups_snippets_and_favorites() {
        use super::{Commands, Message, Snippet, Store};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.sqlite3");
        {
            let mut c = Commands::with_store(Store::test_at(&path).unwrap()).unwrap();
            let _ = c.update(Message::Group);
            let _ = c.update(Message::GroupName("部署".into()));
            let _ = c.update(Message::Save);
            c.snippets[0].favorite = true;
            c.snippets.push(Snippet {
                id: c.snippets.len(),
                name: "示例".into(),
                command: "echo hello".into(),
                description: "演练".into(),
                category: 1,
                builtin: false,
                favorite: true,
                applicability: Applicability::Windows,
            });
            c.persist();
        }
        let c = Commands::with_store(Store::test_at(&path).unwrap()).unwrap();
        assert_eq!(c.groups[1], "部署");
        assert!(c.snippets[0].favorite);
        let n = c.snippets.last().unwrap();
        assert!(n.favorite && !n.builtin);
        assert_eq!(n.applicability, Applicability::Windows);
        assert_eq!(
            (n.name.as_str(), n.command.as_str(), n.category),
            ("示例", "echo hello", 1)
        );
    }

    use super::*;

    #[test]
    fn ownership_templates_quote_arguments_and_complete_only_the_command() {
        let mut state = Commands::default();
        assert_eq!(state.completions("cho"), [("修改属主和属组", "chown ")]);
        apply(&mut state, Message::Search("chown".into()));
        assert_eq!(state.visible().len(), 3);
        for (index, value) in ["alice", "staff", "a file's $(id)"].iter().enumerate() {
            apply(&mut state, Message::Variable(index, value.to_string()));
        }
        assert!(state.ready());
        let preview = state.preview(&state.current().unwrap().command);
        assert_eq!(
            shell_words::split(&preview).unwrap(),
            ["chown", "--", "alice:staff", "a file's $(id)"]
        );
    }

    #[test]
    fn apt_category_supports_single_argument_preview_and_safe_defaults() {
        let mut state = Commands::default();
        let _ = state.update(Message::Filter(Filter::Category(APT_CATEGORY)));
        let snippets = state.visible();
        assert_eq!(snippets.len(), 19);
        assert!(
            snippets
                .iter()
                .all(|snippet| !snippet.command.contains(" -y"))
        );
        assert!(
            snippets
                .iter()
                .any(|snippet| snippet.command == "apt -s autoremove")
        );
        let local_deb = snippets
            .iter()
            .find(|snippet| snippet.command.contains("{{deb_path}}"))
            .unwrap()
            .id;
        let _ = state.update(Message::Select(local_deb));
        assert!(!state.ready());
        let value = "./a package's file.deb";
        let _ = state.update(Message::Variable(0, value.into()));
        assert!(state.ready());
        let preview = state.preview(&state.current().unwrap().command);
        assert_eq!(
            shell_words::split(&preview).unwrap(),
            ["sudo", "apt", "install", "--", value]
        );
        let _ = state.update(Message::Search("purge".into()));
        assert_eq!(state.visible().len(), 1);
    }

    fn apply(state: &mut Commands, msg: Message) {
        drop(state.update(msg));
    }
    #[test]
    fn picker_uses_the_selected_preview_and_never_opens_a_new_terminal() {
        let mut state = Commands::default();
        state.open_picker(HostSystem::Windows);
        assert!(state.picker_value(false).is_none());
        let id = state.snippets.len();
        state.snippets.push(Snippet {
            id,
            name: "测试片段".into(),
            command: "echo {{value}}".into(),
            description: String::new(),
            category: 0,
            favorite: false,
            builtin: false,
            applicability: Applicability::Universal,
        });
        apply(&mut state, Message::Search("测试片段".into()));
        assert_eq!(state.visible().len(), 1);
        apply(&mut state, Message::Select(id));
        assert!(state.picker_value(true).is_none());
        apply(&mut state, Message::Variable(0, "hello".into()));
        assert_eq!(state.picker_value(false).as_deref(), Some("echo hello"));
        assert_eq!(state.picker_value(true).as_deref(), Some("echo hello"));
        apply(&mut state, Message::Variable(0, "a\nb".into()));
        assert!(state.picker_value(true).is_none());
        assert_eq!(state.picker_value(false).as_deref(), Some("echo a\nb"));
    }

    #[test]
    fn category_search_and_empty_selection() {
        let mut state = Commands::default();
        assert_eq!(state.visible().len(), state.snippets.len());
        apply(&mut state, Message::Filter(Filter::Category(0)));
        apply(
            &mut state,
            Message::SystemFilter(Some(Applicability::Linux)),
        );
        assert_eq!(state.visible().len(), 10);
        apply(&mut state, Message::Search("free".into()));
        assert_eq!(state.visible().len(), 2);
        apply(&mut state, Message::Search("no-such-command".into()));
        assert!(state.current().is_none());
    }
    #[test]
    fn favorite_and_duplicate_do_not_modify_builtin() {
        let mut state = Commands::default();
        apply(&mut state, Message::Favorite);
        apply(&mut state, Message::Filter(Filter::Favorites));
        assert_eq!(state.visible().len(), 1);
        apply(&mut state, Message::Duplicate);
        apply(&mut state, Message::Name("私人命令".into()));
        apply(&mut state, Message::Save);
        assert_eq!(state.current().unwrap().name, "私人命令");
        assert!(!state.current().unwrap().builtin);
        assert_eq!(state.snippets[0].name, "系统概况");
        assert!(state.snippets[0].favorite);
    }
    #[test]
    fn variables_gate_actions_without_recursive_expansion() {
        let mut state = Commands::default();
        apply(&mut state, Message::Select(4));
        assert!(!state.ready());
        assert_eq!(state.variables[0].0, "path");
        apply(&mut state, Message::Variable(0, "/var/log".into()));
        assert!(state.ready());
        let cmd = &state.current().unwrap().command;
        assert!(state.preview(cmd).contains("/var/log"));
        apply(&mut state, Message::TerminalAction(true));
        assert!(state.armed);
        assert!(state.recent.is_empty());
        assert_eq!(variable_names("{{a}} {{b}} {{a}}"), ["a", "b"]);
    }
    #[test]
    fn picker_right_click_actions_are_scoped_and_confirmed() {
        let mut state = Commands::default();
        state.open_picker(HostSystem::Windows);
        apply(&mut state, Message::Search("tasklist".into()));
        let id = state.visible()[0].id;
        assert!(state.current().is_none());
        assert!(state.picker_choose(id, PickerAction::Copy).is_none());
        apply(&mut state, Message::PickerOpen(id));
        assert_eq!(
            state.picker_choose(id, PickerAction::Copy),
            Some(PickerDispatch::Copy("tasklist.exe".into()))
        );
        assert!(!state.picker_overlay_open());
        apply(&mut state, Message::PickerOpen(id));
        assert_eq!(state.picker_choose(id, PickerAction::Execute), None);
        assert!(state.picker_pending.is_some());
        assert_eq!(
            state.picker_confirm(),
            Some(PickerDispatch::Terminal {
                command: "tasklist.exe".into(),
                execute: true,
            })
        );
        assert!(!state.picker_overlay_open());
        apply(&mut state, Message::PickerOpen(id));
        assert!(
            state
                .picker_choose(id.wrapping_add(1), PickerAction::Execute)
                .is_none()
        );
        state.set_picker_system(HostSystem::Ubuntu);
        assert!(state.picker_confirm().is_none());
    }

    #[test]
    fn picker_shortcuts_respect_selection_focus_and_double_click_pastes_only() {
        let mut state = Commands::default();
        state.open_picker(HostSystem::Windows);
        apply(&mut state, Message::Search("tasklist".into()));
        let id = state.visible()[0].id;
        assert_eq!(state.picker_shortcut_copy(), None);
        assert_eq!(state.picker_double_click(id), None);
        assert!(state.picker_select(id));
        assert!(state.picker_keyboard_owned());
        assert_eq!(
            state.picker_shortcut_copy(),
            Some(PickerDispatch::Copy("tasklist.exe".into()))
        );
        assert_eq!(
            state.picker_double_click(id),
            Some(PickerDispatch::Terminal {
                command: "tasklist.exe".into(),
                execute: false,
            })
        );
        assert!(!state.picker_keyboard_owned());
        assert!(state.picker_select(id));
        apply(&mut state, Message::PickerBlur);
        assert_eq!(state.picker_shortcut_copy(), None);
        assert!(state.picker_select(id));
        apply(&mut state, Message::Search("tasklist".into()));
        assert_eq!(state.picker_shortcut_copy(), None);
        assert!(state.picker_select(id));
        state.set_picker_system(HostSystem::Linux);
        assert_eq!(state.picker_shortcut_copy(), None);

        state.open_picker(HostSystem::Linux);
        assert!(state.picker_select(4));
        assert_eq!(state.picker_double_click(4), None);
        assert!(
            state
                .picker_pending
                .is_some_and(|p| p.action == PickerAction::Paste)
        );
        assert!(!state.picker_keyboard_owned());
        assert_eq!(state.picker_shortcut_copy(), None);
        apply(&mut state, Message::PickerCancel);
        assert!(state.picker_select(4));
        assert_eq!(state.picker_shortcut_copy(), None);
        assert!(
            state
                .picker_pending
                .is_some_and(|p| p.action == PickerAction::Copy)
        );
    }

    #[test]
    fn picker_variables_require_input_before_copy_or_send() {
        let mut state = Commands::default();
        state.open_picker(HostSystem::Linux);
        let id = 4; // Existing directory usage template has a required path.
        apply(&mut state, Message::PickerOpen(id));
        assert_eq!(state.picker_choose(id, PickerAction::Paste), None);
        assert!(state.picker_pending.is_some());
        assert_eq!(state.picker_confirm(), None);
        apply(&mut state, Message::Variable(0, "/var/log".into()));
        let dispatch = state.picker_confirm().unwrap();
        assert!(
            matches!(dispatch, PickerDispatch::Terminal { command, execute: false } if command.contains("/var/log"))
        );
        assert!(!state.picker_overlay_open());
        apply(&mut state, Message::PickerOpen(id));
        assert_eq!(state.picker_choose(id, PickerAction::Copy), None);
        apply(&mut state, Message::PickerCancel);
        assert_eq!(state.picker_confirm(), None);
    }

    #[test]
    fn system_applicability_filters_and_legacy_snapshots_round_trip() {
        let old = r#"{"id":1,"name":"旧命令","command":"echo ok","description":"","category":0,"builtin":false,"favorite":false}"#;
        let old: Snippet = serde_json::from_str(old).unwrap();
        assert_eq!(old.applicability, Applicability::Universal);
        assert!(
            !serde_json::to_string(&old)
                .unwrap()
                .contains("applicability")
        );
        let mut state = Commands::default();
        for (app, host) in [
            (Applicability::Windows, HostSystem::Windows),
            (Applicability::Linux, HostSystem::Ubuntu),
            (Applicability::Macos, HostSystem::Macos),
        ] {
            apply(&mut state, Message::SystemFilter(Some(app)));
            assert!(!state.visible().is_empty());
            assert!(state.visible().iter().all(|s| s.applicability == app));
            state.open_picker(host);
            assert!(state.visible().iter().any(|s| s.applicability == app));
            assert!(
                state
                    .visible()
                    .iter()
                    .all(|s| s.applicability.matches(host))
            );
            state.set_picker_system(HostSystem::Unknown);
            assert!(
                state
                    .visible()
                    .iter()
                    .all(|s| s.applicability.is_universal())
            );
            state.set_terminal_target(None);
        }
        state.open_picker(HostSystem::Windows);
        apply(&mut state, Message::Search("tasklist".into()));
        let id = state.visible()[0].id;
        apply(&mut state, Message::Select(id));
        assert!(state.picker_value(false).is_some());
        state.set_picker_system(HostSystem::Debian);
        assert!(state.picker_value(false).is_none());
    }
    #[test]
    fn new_group_validates_name_and_dismiss_keeps_selection() {
        let mut state = Commands::default();
        apply(&mut state, Message::Group);
        apply(&mut state, Message::GroupName("默认".into()));
        apply(&mut state, Message::Save);
        assert_eq!(state.groups.len(), 1);
        apply(&mut state, Message::GroupName("临时命令".into()));
        apply(&mut state, Message::Save);
        assert_eq!(state.filter, Filter::Group(1));
        apply(&mut state, Message::New);
        state.dismiss();
        assert!(state.draft.is_none());
    }
}
