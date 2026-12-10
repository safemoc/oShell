//! 笔记随记原型：工作区内的临时笔记，不读写数据库或凭据。
mod view;

use iced::{
    Element, Task,
    widget::{operation, text_editor},
};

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
            Self::Standalone => note.host.is_empty(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Resize(f32),
    Filter(Filter),
    Search(String),
    Select(usize),
    ToggleMenu,
    ToggleSort,
    New,
    Edit,
    Title(String),
    Host(String),
    Tags(String),
    Body(text_editor::Action),
    Save,
    Cancel,
    Pin,
    Delete,
    ConfirmDelete,
}

struct Note {
    id: usize,
    title: String,
    host: String,
    tags: String,
    body: String,
    pinned: bool,
}

struct Draft {
    id: Option<usize>,
    title: String,
    host: String,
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
            tags: note.map_or_else(String::new, |note| note.tags.clone()),
            body: note.map_or_else(text_editor::Content::new, |note| {
                text_editor::Content::with_text(&note.body)
            }),
            error: false,
        }
    }
}

pub(crate) struct Notes {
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
    pub(crate) fn focus_search(&self) -> Task<Message> {
        operation::focus(SEARCH_ID)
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

    fn visible(&self) -> Vec<&Note> {
        let query = self.query.trim().to_lowercase();
        let mut notes: Vec<_> = self
            .notes
            .iter()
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
        self.notes
            .iter()
            .find(|note| Some(note.id) == self.selected)
    }

    fn reconcile(&mut self) {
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
            host: draft.host.trim().into(),
            tags: draft.tags.trim().into(),
            body: draft.body.text().trim_end_matches('\n').into(),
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
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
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
                self.draft = Some(Draft::from_note(None));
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
                    draft.host = host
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
            Message::Save => self.save(),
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
                }
                self.confirm_delete = false;
                self.reconcile();
            }
            Message::Delete => self.confirm_delete = self.selected.is_some(),
            Message::ConfirmDelete => {
                if self.confirm_delete {
                    self.notes.retain(|note| Some(note.id) != self.selected);
                    self.confirm_delete = false;
                    self.reconcile();
                }
            }
        }
        Task::none()
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        view::render(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(notes: &mut Notes, msg: Message) {
        drop(notes.update(msg));
    }

    fn create(notes: &mut Notes, title: &str, host: &str) {
        send(notes, Message::New);
        send(notes, Message::Title(title.into()));
        send(notes, Message::Host(host.into()));
        send(notes, Message::Save);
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
    fn search_matches_tag_body_title_and_host_and_never_shows_an_old_detail() {
        let mut notes = Notes::default();
        send(&mut notes, Message::New);
        send(&mut notes, Message::Title("APAC".into()));
        send(&mut notes, Message::Host("db-staging".into()));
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
        send(&mut notes, Message::Host("开发机".into()));
        send(&mut notes, Message::Save);
        assert_eq!(notes.filter, Filter::All);
        send(&mut notes, Message::Filter(Filter::Standalone));
        assert!(notes.visible().is_empty());
    }
}
