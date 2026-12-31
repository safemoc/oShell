//! 笔记随记：本机 SQLite 与主机库关联，不连接主机或读取凭据。
mod view;

use iced::{
    Element, Task,
    widget::{operation, text_editor},
};

use crate::system::storage::workspace_state::{Result as StoreResult, Store};
use serde::{Deserialize, Serialize};

const STORAGE_KEY: &str = "notes.v1";
pub(crate) const LOCAL_HOST: &str = "oshell:local";
const SEARCH_ID: &str = "notes-search";
const TITLE_ID: &str = "notes-title";

#[derive(Debug, Copy, Clone, Eq, PartialEq, Default)]
pub(crate) enum Filter {
    #[default]
    All,
    Pinned,
    Standalone,
}

impl Filter {
    const ALL: [Self; 3] = [Self::All, Self::Pinned, Self::Standalone];

    fn label(self) -> &'static str {
        match self {
            Self::All => "全部笔记",
            Self::Pinned => "置顶",
            Self::Standalone => "独立笔记",
        }
    }

    fn allows(self, note: &Note) -> bool {
        match self {
            Self::All => true,
            Self::Pinned => note.pinned,
            Self::Standalone => note.host_id.is_none(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Resize(f32),
    Filter(Filter),
    Search(String),
    Select(usize),
    MarkdownLink,
    ToggleMenu,
    ToggleSort,
    New,
    Edit,
    Title(String),
    Host(HostChoice),
    Tags(String),
    Body(text_editor::Action),
    Save,
    Cancel,
    Pin,
    Delete,
    ConfirmDelete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostChoice {
    id: Option<String>,
    name: String,
}
impl std::fmt::Display for HostChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Note {
    id: usize,
    title: String,
    host: String,
    host_id: Option<String>,
    tags: String,
    body: String,
    pinned: bool,
}

struct Draft {
    id: Option<usize>,
    title: String,
    host: String,
    host_id: Option<String>,
    tags: String,
    body: text_editor::Content,
    error: bool,
}

impl Draft {
    fn from_note(note: Option<&Note>) -> Self {
        Self {
            id: note.map(|note| note.id),
            title: note.map_or_else(String::new, |note| note.title.clone()),
            host: note.map_or_else(String::new, |note| note.host.clone()),
            host_id: note.and_then(|n| n.host_id.clone()),
            tags: note.map_or_else(String::new, |note| note.tags.clone()),
            body: note.map_or_else(text_editor::Content::new, |note| {
                text_editor::Content::with_text(&note.body)
            }),
            error: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Saved {
    notes: Vec<Note>,
    next_id: usize,
}

impl Saved {
    pub(crate) fn empty() -> Self {
        Self {
            notes: Vec::new(),
            next_id: 0,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.notes.len() > 4096 {
            return Err("笔记数量超过限制。".into());
        }
        let mut ids = std::collections::HashSet::new();
        for note in &self.notes {
            if note.id >= self.next_id
                || !ids.insert(note.id)
                || note.title.trim().is_empty()
                || note.title.len() > 1024
                || note.title.chars().any(char::is_control)
                || note.host.len() > 512
                || note.tags.len() > 4096
                || note.body.len() > 1024 * 1024
                || note.host_id.as_ref().is_some_and(|id| {
                    id.is_empty() || id.len() > 64 || id.chars().any(char::is_control)
                })
            {
                return Err("无效的笔记快照。".into());
            }
        }
        Ok(())
    }

    pub(crate) fn count(&self) -> usize {
        self.notes.len()
    }

    pub(crate) fn change_records(&self) -> Result<Vec<(String, String)>, String> {
        self.notes
            .iter()
            .map(|note| {
                Ok((
                    format!("note:{}", note.id),
                    serde_json::to_string(note).map_err(|_| "无法生成同步预览。".to_owned())?,
                ))
            })
            .collect()
    }
}

pub(crate) struct Notes {
    store: Option<Store>,
    scope: Option<String>,
    markdown_cache: std::cell::OnceCell<Vec<iced::widget::markdown::Item>>,
    host_options: Vec<HostChoice>,
    storage_message: Option<&'static str>,
    notes: Vec<Note>,
    next_id: usize,
    selected: Option<usize>,
    filter: Filter,
    query: String,
    sort_by_title: bool,
    show_menu: bool,
    confirm_delete: bool,
    draft: Option<Draft>,
    width: f32,
}

impl Default for Notes {
    fn default() -> Self {
        Self {
            store: None,
            scope: None,
            markdown_cache: std::cell::OnceCell::new(),
            host_options: vec![],
            storage_message: None,
            notes: vec![],
            next_id: 0,
            selected: None,
            filter: Filter::default(),
            query: String::new(),
            sort_by_title: false,
            show_menu: false,
            confirm_delete: false,
            draft: None,
            width: 1200.0,
        }
    }
}

impl Notes {
    pub(crate) fn sync_export() -> Result<Saved, String> {
        let store = Store::open().map_err(|_| "无法读取本机笔记库。".to_owned())?;
        let saved = store
            .load::<Saved>(STORAGE_KEY)
            .map_err(|_| "无法读取本机笔记库。".to_owned())?
            .unwrap_or_else(Saved::empty);
        saved.validate()?;
        Ok(saved)
    }

    pub(crate) fn sync_import(saved: Saved) -> Result<(), String> {
        saved.validate()?;
        let store = Store::open().map_err(|_| "无法打开本机笔记库。".to_owned())?;
        store
            .save(STORAGE_KEY, &saved)
            .map_err(|_| "无法保存同步的笔记。".to_owned())
    }

    pub(crate) fn reload(&mut self) {
        let host_options = self.host_options.clone();
        *self = Self::new();
        self.host_options = host_options;
        self.reconcile();
    }

    /// Persist a confirmed new note without altering an open editor or executing content.
    /// The host is taken from the live application catalog, never from model-supplied metadata.
    pub(crate) fn assistant_create(
        &mut self,
        title: &str,
        body: &str,
        tags: &str,
        host_id: Option<&str>,
    ) -> Result<usize, String> {
        let store = self.store.as_ref().ok_or("本机笔记库不可用")?;
        let host = match host_id {
            Some(id) => self
                .host_options
                .iter()
                .find(|h| h.id.as_deref() == Some(id))
                .map(|h| h.name.clone())
                .ok_or("关联主机已不存在")?,
            None => String::new(),
        };
        if body.trim().is_empty() {
            return Err("笔记内容不能为空".into());
        }
        let id = self.next_id;
        let next_id = id.checked_add(1).ok_or("笔记编号超过限制")?;
        let note = Note {
            id,
            title: title.trim().to_owned(),
            host,
            host_id: host_id.map(str::to_owned),
            tags: tags.trim().to_owned(),
            body: body.to_owned(),
            pinned: false,
        };
        let mut saved = Saved {
            notes: self.notes.clone(),
            next_id,
        };
        saved.notes.push(note.clone());
        saved.validate()?;
        store
            .save(STORAGE_KEY, &saved)
            .map_err(|_| "保存笔记失败")?;
        self.notes.push(note);
        self.next_id = next_id;
        self.storage_message = None;
        Ok(id)
    }

    pub(crate) fn quick_open_items(&self) -> Vec<(usize, String, String)> {
        self.notes
            .iter()
            .map(|note| (note.id, note.title.clone(), note.host.clone()))
            .collect()
    }

    pub(crate) fn quick_open(&mut self, id: usize) {
        self.markdown_cache.take();
        self.filter = Filter::All;
        self.query.clear();
        self.selected = Some(id);
        self.show_menu = false;
        self.confirm_delete = false;
        self.draft = None;
    }

    pub(crate) fn new() -> Self {
        Store::open()
            .and_then(Self::with_store)
            .unwrap_or_else(|_| Self {
                storage_message: Some("本地存储不可用，本次修改不会保存"),
                ..Self::default()
            })
    }

    fn with_store(store: Store) -> StoreResult<Self> {
        let mut state = Self::default();
        if let Some(saved) = store.load::<Saved>(STORAGE_KEY)? {
            let mut ids = std::collections::HashSet::new();
            if saved
                .notes
                .iter()
                .any(|n| n.id >= saved.next_id || !ids.insert(n.id))
            {
                return Err("invalid note IDs".into());
            }
            state.notes = saved.notes;
            state.next_id = saved.next_id;
            state.reconcile();
        }
        state.store = Some(store);
        Ok(state)
    }

    pub(crate) fn set_hosts<'a>(&mut self, hosts: impl Iterator<Item = (&'a str, &'a str)>) {
        self.host_options = hosts
            .map(|(id, name)| HostChoice {
                id: Some(id.into()),
                name: name.into(),
            })
            .collect();
        self.host_options.push(HostChoice {
            id: Some(LOCAL_HOST.into()),
            name: crate::i18n::localize("本机"),
        });
        self.host_options
            .sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        for note in &mut self.notes {
            if let Some(host) = self.host_options.iter().find(|h| h.id == note.host_id) {
                note.host.clone_from(&host.name);
            }
        }
        self.reconcile();
    }

    fn picker(&self, draft: &Draft) -> (Vec<HostChoice>, HostChoice) {
        let none = HostChoice {
            id: None,
            name: crate::i18n::localize("不关联主机"),
        };
        let mut choices = vec![none.clone()];
        choices.extend(self.host_options.iter().cloned());
        let value = if let Some(ref id) = draft.host_id {
            if let Some(host) = self.host_options.iter().find(|h| h.id.as_ref() == Some(id)) {
                host.clone()
            } else {
                let missing = HostChoice {
                    id: Some(id.clone()),
                    name: crate::i18n::localize(&format!("{}（主机已移除）", draft.host)),
                };
                choices.push(missing.clone());
                missing
            }
        } else {
            none
        };
        if self.scope.is_some() {
            choices = vec![value.clone()];
        }
        (choices, value)
    }

    fn persist(&mut self) {
        if let Some(store) = &self.store {
            #[derive(Serialize)]
            struct Snapshot<'a> {
                notes: &'a [Note],
                next_id: usize,
            }
            self.storage_message = store
                .save(
                    STORAGE_KEY,
                    &Snapshot {
                        notes: &self.notes,
                        next_id: self.next_id,
                    },
                )
                .err()
                .map(|_| "保存失败，修改仅保留在本次会话");
        }
    }

    pub(crate) fn dismiss(&mut self) {
        if self.show_menu {
            self.show_menu = false;
        } else if self.confirm_delete {
            self.confirm_delete = false;
        } else {
            self.draft = None;
        }
    }

    pub(crate) fn set_scope(&mut self, host: Option<&str>) {
        if self.scope.as_deref() != host {
            self.scope = host.map(str::to_owned);
            self.filter = Filter::All;
            self.query.clear();
            self.draft = None;
            self.show_menu = false;
            self.confirm_delete = false;
            self.reconcile();
        }
    }

    fn scoped(&self) -> impl Iterator<Item = &Note> {
        self.notes
            .iter()
            .filter(|note| self.scope.is_none() || note.host_id == self.scope)
    }

    fn visible(&self) -> Vec<&Note> {
        let query = self.query.trim().to_lowercase();
        let mut notes: Vec<_> = self
            .scoped()
            .filter(|note| self.filter.allows(note))
            .filter(|note| {
                query.is_empty()
                    || [&note.title, &note.body, &note.host, &note.tags]
                        .iter()
                        .any(|value| value.to_lowercase().contains(&query))
            })
            .collect();
        if self.sort_by_title {
            notes.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| b.id.cmp(&a.id)));
        } else {
            notes.sort_by_key(|note| std::cmp::Reverse(note.id));
        }
        notes
    }

    fn current(&self) -> Option<&Note> {
        self.scoped().find(|note| Some(note.id) == self.selected)
    }

    fn reconcile(&mut self) {
        self.markdown_cache.take();
        let visible = self.visible();
        if !visible.iter().any(|note| Some(note.id) == self.selected) {
            self.selected = visible.first().map(|note| note.id);
        }
    }

    fn save(&mut self) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        if draft.title.trim().is_empty() {
            draft.error = true;
            return;
        }
        let Some(draft) = self.draft.take() else {
            return;
        };
        let existing = draft
            .id
            .and_then(|id| self.notes.iter().position(|note| note.id == id));
        let (id, pinned) = existing.map_or_else(
            || {
                let id = self.next_id;
                self.next_id += 1;
                (id, self.filter == Filter::Pinned)
            },
            |position| {
                let note = &self.notes[position];
                (note.id, note.pinned)
            },
        );
        let note = Note {
            id,
            title: draft.title.trim().into(),
            host: draft.host,
            host_id: draft.host_id,
            tags: draft.tags.trim().into(),
            body: draft.body.text(),
            pinned,
        };
        if !self.filter.allows(&note) {
            self.filter = Filter::All;
        }
        self.query.clear();
        if let Some(position) = existing {
            self.notes[position] = note;
        } else {
            self.notes.push(note);
        }
        self.selected = Some(id);
        self.persist();
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        if matches!(&message, Message::Select(_) | Message::Save) {
            self.markdown_cache.take();
        }
        match message {
            Message::Resize(width) => self.width = width,
            Message::Filter(filter) => {
                self.filter = filter;
                self.query.clear();
                self.confirm_delete = false;
                self.show_menu = false;
                self.reconcile();
            }
            Message::Search(query) => {
                self.query = query;
                self.show_menu = false;
                self.confirm_delete = false;
                self.reconcile();
            }
            Message::MarkdownLink => {}
            Message::Select(id) => {
                self.selected = Some(id);
                self.show_menu = false;
                self.confirm_delete = false;
            }
            Message::ToggleMenu => self.show_menu = !self.show_menu,
            Message::ToggleSort => {
                self.sort_by_title = !self.sort_by_title;
                self.show_menu = false;
            }
            Message::New => {
                self.show_menu = false;
                self.confirm_delete = false;
                let mut draft = Draft::from_note(None);
                if let Some(id) = &self.scope {
                    draft.host_id = Some(id.clone());
                    if let Some(host) = self.host_options.iter().find(|h| h.id == self.scope) {
                        draft.host.clone_from(&host.name);
                    }
                }
                self.draft = Some(draft);
                return operation::focus(TITLE_ID);
            }
            Message::Edit => {
                self.draft = self.current().map(|note| Draft::from_note(Some(note)));
                return operation::focus(TITLE_ID);
            }
            Message::Title(title) => {
                if let Some(draft) = &mut self.draft {
                    draft.title = title;
                    draft.error = false;
                }
            }
            Message::Host(host) => {
                if let Some(draft) = &mut self.draft {
                    if host.id.is_none() {
                        draft.host_id = None;
                        draft.host.clear();
                    } else if let Some(current) = self.host_options.iter().find(|h| h.id == host.id)
                    {
                        draft.host_id.clone_from(&current.id);
                        draft.host.clone_from(&current.name);
                    }
                }
            }
            Message::Tags(tags) => {
                if let Some(draft) = &mut self.draft {
                    draft.tags = tags
                }
            }
            Message::Body(action) => {
                if let Some(draft) = &mut self.draft {
                    draft.body.perform(action)
                }
            }
            Message::Save => {
                self.save();
            }
            Message::Cancel => {
                self.draft = None;
                self.confirm_delete = false;
            }
            Message::Pin => {
                if let Some(note) = self
                    .notes
                    .iter_mut()
                    .find(|note| Some(note.id) == self.selected)
                {
                    note.pinned = !note.pinned;
                    self.persist();
                }
                self.confirm_delete = false;
                self.reconcile();
            }
            Message::Delete => self.confirm_delete = self.selected.is_some(),
            Message::ConfirmDelete => {
                if self.confirm_delete {
                    self.notes.retain(|note| Some(note.id) != self.selected);
                    self.persist();
                    self.confirm_delete = false;
                    self.reconcile();
                }
            }
        }
        Task::none()
    }

    fn markdown_items(&self) -> &[iced::widget::markdown::Item] {
        self.markdown_cache.get_or_init(|| {
            self.current().map_or_else(Vec::new, |note| {
                iced::widget::markdown::parse(&note.body).collect()
            })
        })
    }

    pub(crate) fn terminal_view(&self, theme: &iced::Theme) -> Element<'_, Message> {
        view::terminal(self, theme.clone())
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        view::render(self)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn assistant_note_is_persisted_and_validates_scope() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.sqlite3");
        let mut notes = Notes::with_store(Store::test_at(&path).unwrap()).unwrap();
        notes.set_hosts([("fixture-host", "服务器")].into_iter());
        assert!(notes.assistant_create("", "body", "", None).is_err());
        assert!(
            notes
                .assistant_create("x", "body", "", Some("missing"))
                .is_err()
        );
        let id = notes
            .assistant_create("诊断", "检查记录", "运维", Some("fixture-host"))
            .unwrap();
        let persisted = Notes::with_store(Store::test_at(&path).unwrap()).unwrap();
        assert_eq!(persisted.notes.len(), 1);
        assert_eq!(persisted.notes[0].id, id);
        assert_eq!(persisted.notes[0].host_id.as_deref(), Some("fixture-host"));
        assert_eq!(persisted.notes[0].body, "检查记录");
    }

    #[test]
    fn notes_reopen_and_keep_id_across_host_rename_or_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.sqlite3");
        {
            let mut notes = Notes::with_store(Store::test_at(&path).unwrap()).unwrap();
            create(&mut notes, "排查步骤", "旧主机名");
            send(&mut notes, Message::Pin);
        }
        let mut notes = Notes::with_store(Store::test_at(&path).unwrap()).unwrap();
        assert!(notes.notes[0].pinned);
        assert_eq!(notes.notes[0].host_id.as_deref(), Some("fixture-host"));
        notes.set_hosts([("fixture-host", "新主机名")].into_iter());
        assert_eq!(notes.notes[0].host, "新主机名");
        notes.set_hosts(std::iter::empty());
        let draft = Draft::from_note(Some(&notes.notes[0]));
        assert!(notes.picker(&draft).1.name.ends_with("（主机已移除）"));
        send(&mut notes, Message::Delete);
        send(&mut notes, Message::ConfirmDelete);
        let notes = Notes::with_store(Store::test_at(&path).unwrap()).unwrap();
        assert!(notes.notes.is_empty());
    }

    use super::*;

    fn send(notes: &mut Notes, msg: Message) {
        drop(notes.update(msg));
    }

    fn create(notes: &mut Notes, title: &str, host: &str) {
        send(notes, Message::New);
        send(notes, Message::Title(title.into()));
        if !host.is_empty() {
            notes.set_hosts([("fixture-host", host)].into_iter());
            send(
                notes,
                Message::Host(HostChoice {
                    id: Some("fixture-host".into()),
                    name: host.into(),
                }),
            );
        }
        send(notes, Message::Save);
    }

    #[test]
    fn local_terminal_notes_are_distinct_from_unassigned_and_ssh_notes() {
        let mut notes = Notes::default();
        create(&mut notes, "独立", "");
        create(&mut notes, "远程", "db");
        notes.set_hosts([("fixture-host", "db")].into_iter());
        notes.set_scope(Some(LOCAL_HOST));
        assert!(notes.visible().is_empty());
        create(&mut notes, "本机记录", "");
        let note = notes.current().unwrap();
        assert_eq!(note.host_id.as_deref(), Some(LOCAL_HOST));
        assert_eq!(notes.visible().len(), 1);
        notes.set_scope(Some("fixture-host"));
        assert_eq!(notes.visible()[0].title, "远程");
        notes.set_scope(None);
        assert_eq!(notes.visible().len(), 3);
    }

    #[test]
    fn terminal_scope_limits_list_detail_and_new_notes_to_the_host_id() {
        let mut notes = Notes::default();
        create(&mut notes, "本机", "");
        create(&mut notes, "第一台", "db");
        notes.set_hosts([("fixture-host", "db"), ("other", "db")].into_iter());
        notes.set_scope(Some("other"));
        assert!(notes.visible().is_empty());
        assert!(notes.current().is_none());
        create(&mut notes, "第二台", "");
        assert_eq!(notes.current().unwrap().host_id.as_deref(), Some("other"));
        notes.set_scope(Some("fixture-host"));
        assert_eq!(notes.visible().len(), 1);
        assert_eq!(notes.current().unwrap().title, "第一台");
        send(&mut notes, Message::Search("第二台".into()));
        assert!(notes.visible().is_empty());
        assert!(notes.current().is_none());
        notes.set_scope(None);
        assert_eq!(notes.visible().len(), 3);
    }

    #[test]
    fn starts_empty_and_filter_counts_follow_pins() {
        let mut notes = Notes::default();
        assert!(notes.current().is_none());
        assert!(notes.visible().is_empty());
        create(&mut notes, "部署说明", "");
        send(&mut notes, Message::Pin);
        send(&mut notes, Message::Filter(Filter::Pinned));
        assert_eq!(notes.visible().len(), 1);
        send(&mut notes, Message::Pin);
        assert!(notes.current().is_none());
    }

    #[test]
    fn terminal_markdown_cache_changes_with_selected_and_filtered_notes() {
        use iced::widget::markdown::Item;
        let mut notes = Notes::default();
        notes.set_scope(Some(LOCAL_HOST));
        for (title, body) in [
            ("first", "# Heading\\n\\n- one"),
            ("second", "regular text"),
        ] {
            send(&mut notes, Message::New);
            send(&mut notes, Message::Title(title.into()));
            notes.draft.as_mut().unwrap().body = text_editor::Content::with_text(body);
            send(&mut notes, Message::Save);
        }
        assert!(matches!(notes.markdown_items()[0], Item::Paragraph(_)));
        send(&mut notes, Message::Select(0));
        assert!(matches!(notes.markdown_items()[0], Item::Heading(..)));
        send(&mut notes, Message::Search("second".into()));
        assert!(matches!(notes.markdown_items()[0], Item::Paragraph(_)));
        send(&mut notes, Message::Search("missing".into()));
        assert!(notes.markdown_items().is_empty());
        notes.set_scope(Some("other-host"));
        assert!(notes.markdown_items().is_empty());
    }

    #[test]
    fn search_matches_tag_body_title_and_host_and_never_shows_an_old_detail() {
        let mut notes = Notes::default();
        send(&mut notes, Message::New);
        send(&mut notes, Message::Title("APAC".into()));
        notes.set_hosts([("fixture-host", "db-staging")].into_iter());
        send(
            &mut notes,
            Message::Host(HostChoice {
                id: Some("fixture-host".into()),
                name: "db-staging".into(),
            }),
        );
        send(&mut notes, Message::Tags("Deploy".into()));
        notes.draft.as_mut().unwrap().body = text_editor::Content::with_text("备份后启动");
        send(&mut notes, Message::Save);
        for query in ["apac", "STAGING", "deploy", "备份"] {
            send(&mut notes, Message::Search(query.into()));
            assert_eq!(notes.current().unwrap().id, 0);
        }
        send(&mut notes, Message::Search("not found".into()));
        assert!(notes.current().is_none());
    }

    #[test]
    fn save_validation_cancel_and_delete_confirm() {
        let mut notes = Notes::default();
        send(&mut notes, Message::New);
        send(&mut notes, Message::Save);
        assert!(notes.draft.as_ref().unwrap().error);
        create(&mut notes, "原名", "");
        send(&mut notes, Message::Edit);
        send(&mut notes, Message::Title("新名".into()));
        send(&mut notes, Message::Cancel);
        assert_eq!(notes.current().unwrap().title, "原名");
        send(&mut notes, Message::Delete);
        notes.dismiss();
        send(&mut notes, Message::ConfirmDelete);
        assert_eq!(notes.notes.len(), 1);
        send(&mut notes, Message::Delete);
        send(&mut notes, Message::ConfirmDelete);
        assert!(notes.notes.is_empty());
    }

    #[test]
    fn adding_host_metadata_moves_note_out_of_standalone() {
        let mut notes = Notes::default();
        create(&mut notes, "开发", "");
        send(&mut notes, Message::Filter(Filter::Standalone));
        send(&mut notes, Message::Edit);
        notes.set_hosts([("fixture-host", "开发机")].into_iter());
        send(
            &mut notes,
            Message::Host(HostChoice {
                id: Some("fixture-host".into()),
                name: "开发机".into(),
            }),
        );
        send(&mut notes, Message::Save);
        assert_eq!(notes.filter, Filter::All);
        send(&mut notes, Message::Filter(Filter::Standalone));
        assert!(notes.visible().is_empty());
    }
}
