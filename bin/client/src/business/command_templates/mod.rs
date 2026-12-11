//! 命令库原型。交互状态只驻留当前进程，不接终端或存储。
mod templates;
mod view;

use iced::{
    Element, Task,
    widget::{operation, text_editor},
};

const QUERY_ID: &str = "commands.query";
const APT_CATEGORY: usize = 5;
const CATEGORIES: [&str; 6] = [
    "系统查询",
    "服务管理",
    "日志排查",
    "网络查询",
    "容器运维",
    "APT 软件包",
];

struct Snippet {
    id: usize,
    name: String,
    command: String,
    description: String,
    category: usize,
    builtin: bool,
    favorite: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Filter {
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
    Search(String),
    Select(usize),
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
}

struct Draft {
    id: Option<usize>,
    group: usize,
    name: String,
    description: String,
    command: text_editor::Content,
}

pub(crate) struct Commands {
    snippets: Vec<Snippet>,
    groups: Vec<String>,
    filter: Filter,
    query: String,
    selected: Option<usize>,
    recent: Vec<usize>,
    menu: Option<Menu>,
    draft: Option<Draft>,
    group_name: Option<String>,
    variables: Vec<(String, String)>,
    sort: bool,
    demo_local: bool,
    notice: Option<&'static str>,
    width: f32,
}

impl Default for Commands {
    fn default() -> Self {
        Self {
            snippets: templates::seed(),
            groups: vec!["默认".into()],
            filter: Filter::Templates,
            query: String::new(),
            selected: Some(0),
            recent: vec![],
            menu: None,
            draft: None,
            group_name: None,
            variables: vec![],
            sort: false,
            demo_local: false,
            notice: None,
            width: 1200.0,
        }
    }
}

impl Commands {
    pub(crate) fn focus_search(&self) -> Task<Message> {
        operation::focus(QUERY_ID)
    }

    pub(crate) fn dismiss(&mut self) {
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
            Filter::All => !item.builtin,
            Filter::Favorites => item.favorite,
            Filter::Recent => self.recent.contains(&item.id),
            Filter::Group(group) => !item.builtin && item.category == group,
            Filter::Templates => item.builtin,
            Filter::Category(cat) => item.builtin && item.category == cat,
        }
    }

    pub(crate) fn mcp_templates(&self) -> Vec<super::mcp::Template> {
        self.snippets
            .iter()
            .take(256)
            .map(|entry| super::mcp::Template {
                name: entry.name.chars().take(128).collect(),
                command: entry.builtin.then(|| entry.command.clone()),
            })
            .collect()
    }

    pub(crate) fn completions<'a>(&'a self, prefix: &str) -> Vec<(&'a str, &'a str)> {
        let mut seen = std::collections::HashSet::new();
        self.snippets
            .iter()
            .filter(|s| !s.builtin || s.favorite)
            .chain(self.snippets.iter().filter(|s| s.builtin && !s.favorite))
            .filter(|s| s.command.starts_with(prefix) && s.command.len() > prefix.len())
            .filter(|s| {
                s.command.len() <= 256
                    && s.command.bytes().all(|b| (b' '..=b'~').contains(&b))
                    && !s.command.contains("{{")
            })
            .filter(|s| seen.insert(s.command.as_str()))
            .take(4)
            .map(|s| (s.name.as_str(), s.command.as_str()))
            .collect()
    }

    fn visible(&self) -> Vec<&Snippet> {
        let query = self.query.trim().to_lowercase();
        let mut list: Vec<_> = self
            .snippets
            .iter()
            .filter(|s| self.scope(s, self.filter))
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
                visible.first().map(|s| s.id)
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
                if self
                    .current()
                    .is_some_and(|s| s.builtin && s.category == APT_CATEGORY)
                {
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
        self.current().is_some_and(|s| !s.command.trim().is_empty())
            && self.variables.iter().all(|(_, v)| !v.trim().is_empty())
    }

    pub(crate) fn update(&mut self, msg: Message) -> Task<Message> {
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
            Message::Search(query) => {
                self.query = query;
                self.refresh_selection();
            }
            Message::Select(id) => {
                self.draft = None;
                self.group_name = None;
                self.select(Some(id));
            }
            Message::Favorite => {
                if let Some(s) = self.selected.and_then(|id| self.snippets.get_mut(id)) {
                    s.favorite = !s.favorite;
                    self.notice = Some(if s.favorite {
                        "已收藏"
                    } else {
                        "已取消收藏"
                    });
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
                                    format!("{} 副本", s.name)
                                },
                                description: s.description.clone(),
                                command: text_editor::Content::with_text(&s.command),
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
                        favorite,
                        builtin: false,
                    };
                    if id == self.snippets.len() {
                        self.snippets.push(item);
                    } else {
                        self.snippets[id] = item;
                    }
                    self.filter = Filter::Group(d.group);
                    self.query.clear();
                    self.select(Some(id));
                    self.notice = Some("已保存到本次会话");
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
            Message::Target(local) => self.demo_local = local,
            Message::Copy if self.ready() => {
                let preview = self
                    .current()
                    .map(|s| self.preview(&s.command))
                    .unwrap_or_default();
                self.mark_recent();
                self.notice = Some("已复制完整命令");
                return iced::clipboard::write(preview);
            }
            Message::TerminalAction(execute) if self.ready() => {
                self.notice = Some(if execute {
                    "原型：不会执行命令"
                } else {
                    "原型：不会写入终端"
                });
            }
            Message::Copy | Message::TerminalAction(_) => {}
        }
        Task::none()
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        view::render(self)
    }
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
    use super::*;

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
    fn category_search_and_empty_selection() {
        let mut state = Commands::default();
        assert_eq!(state.visible().len(), 43);
        apply(&mut state, Message::Filter(Filter::Category(0)));
        assert_eq!(state.visible().len(), 5);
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
        assert_eq!(state.notice, Some("原型：不会执行命令"));
        assert!(state.recent.is_empty());
        assert_eq!(variable_names("{{a}} {{b}} {{a}}"), ["a", "b"]);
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
