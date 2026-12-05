mod model;
mod store;
mod view;

pub(crate) use model::{Auth, Endpoint};

use iced::{Element, Task, widget};
use model::{Draft, Group, Host, Inventory, Status, valid_name};
use store::Store;

pub(crate) struct Library {
    store: Option<Store>,
    inventory: Inventory,
    error: Option<String>,
    scope: Scope,
    status: Option<Status>,
    search: String,
    dialog: Option<Dialog>,
    next_test: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Group(Group),
    Tag(String),
}

#[derive(Debug, Clone)]
enum Dialog {
    Host(Box<Editor>),
    Category(CategoryEditor),
}

#[derive(Debug, Clone)]
struct Editor {
    draft: Draft,
    error: Option<String>,
    pending: Option<u64>,
    result: Option<(Endpoint, Status, String)>,
}

#[derive(Debug, Clone, Copy)]
enum Category {
    Group,
    Tag,
}

#[derive(Debug, Clone)]
struct CategoryEditor {
    kind: Category,
    name: String,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy)]
enum Field {
    Name,
    Address,
    Port,
    User,
    Notes,
    NewTag,
    KeyPath,
    Command,
}

#[derive(Debug, Clone)]
pub(crate) struct Message(Event);

#[derive(Debug, Clone)]
enum Event {
    Select(Scope),
    Filter(Option<Status>),
    Search(String),
    ClearFilters,
    OpenHost(Option<i64>),
    OpenCategory(Category),
    CloseDialog,
    EditCategory(String),
    SaveCategory,
    EditField(Field, String),
    SelectGroup(Group),
    SelectAuth(Auth),
    ToggleTag(String),
    AddTag,
    Import,
    SaveHost,
    Test,
    Connect(i64),
}

pub(crate) struct Request {
    pub(crate) endpoint: Endpoint,
    pub(crate) title: String,
    pub(crate) test: bool,
    target: Target,
}

struct Target {
    saved: Option<(i64, i64)>,
    draft: Option<u64>,
}

pub(crate) enum ConnectionResult {
    Connected,
    Failed(String),
    Cancelled,
}

pub(crate) enum Effect {
    Ui(Task<Message>),
    Connect(Box<Request>),
}

impl Library {
    pub(crate) fn new() -> Self {
        let mut library = Self {
            store: None,
            inventory: Inventory::default(),
            error: None,
            scope: Scope::All,
            status: None,
            search: String::new(),
            dialog: None,
            next_test: 0,
        };
        match Store::open() {
            Ok(store) => {
                library.store = Some(store);
                library.reload();
            }
            Err(error) => library.error = Some(format!("无法打开主机库。{error}")),
        }
        library
    }

    pub(crate) fn update(&mut self, Message(event): Message) -> Effect {
        match event {
            Event::Select(scope) => self.scope = scope,
            Event::Filter(status) => self.status = status,
            Event::Search(query) => self.search = query,
            Event::ClearFilters => {
                self.scope = Scope::All;
                self.status = None;
                self.search.clear();
            }
            Event::OpenHost(id) => {
                let draft = match id {
                    Some(id) => self.host(id).map(Draft::edit),
                    None => {
                        let group = match &self.scope {
                            Scope::Group(group) => group.clone(),
                            _ => Group::ungrouped(),
                        };
                        let tag = match &self.scope {
                            Scope::Tag(tag) => Some(tag.as_str()),
                            _ => None,
                        };
                        Some(Draft::new(group, tag))
                    }
                };
                if let Some(draft) = draft {
                    let focus = if id.is_some() {
                        "host-name"
                    } else {
                        "host-address"
                    };
                    self.dialog = Some(Dialog::Host(Box::new(Editor {
                        draft,
                        error: None,
                        pending: None,
                        result: None,
                    })));
                    return Effect::Ui(widget::operation::focus(widget::Id::new(focus)));
                }
            }
            Event::CloseDialog => self.dismiss(),
            Event::OpenCategory(kind) => {
                self.dialog = Some(Dialog::Category(CategoryEditor {
                    kind,
                    name: String::new(),
                    error: None,
                }));
                return Effect::Ui(widget::operation::focus(widget::Id::new("category-name")));
            }
            Event::EditCategory(name) => {
                if let Some(Dialog::Category(editor)) = &mut self.dialog {
                    editor.name = name;
                    editor.error = None;
                }
            }
            Event::SaveCategory => self.save_category(),
            Event::SaveHost => self.save_host(),
            Event::Connect(id) => {
                if let Some(host) = self.host(id).cloned()
                    && let Some(saved) = self.start_attempt(id, &host.endpoint)
                {
                    return Effect::Connect(Box::new(Request {
                        endpoint: host.endpoint,
                        title: host.name,
                        test: false,
                        target: Target {
                            saved: Some(saved),
                            draft: None,
                        },
                    }));
                }
            }
            Event::Test => {
                if let Some(request) = self.test_request() {
                    return Effect::Connect(Box::new(request));
                }
            }
            event => {
                if let Some(Dialog::Host(editor)) = &mut self.dialog {
                    editor.update(event);
                }
            }
        }
        Effect::Ui(Task::none())
    }

    pub(crate) fn dismiss(&mut self) {
        self.dialog = None;
    }

    pub(crate) fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(crate) fn focus_search(&self) -> Task<Message> {
        widget::operation::focus(widget::Id::new("host-search"))
    }

    pub(crate) fn record(&mut self, request: &Request, result: ConnectionResult) {
        let (status, detail) = match result {
            ConnectionResult::Connected => (Some(Status::Online), "SSH 连接成功。".to_owned()),
            ConnectionResult::Failed(error) => (Some(Status::Offline), error),
            ConnectionResult::Cancelled => (None, String::new()),
        };
        if let (Some(status), Some((id, attempt)), Some(store)) =
            (status, request.target.saved, &self.store)
        {
            match store.record_attempt(id, attempt, status) {
                Ok(()) => self.reload(),
                Err(error) => self.error = Some(format!("无法保存连接状态。{error}")),
            }
        }
        if let Some(token) = request.target.draft
            && let Some(Dialog::Host(editor)) = &mut self.dialog
            && editor.pending == Some(token)
        {
            editor.pending = None;
            editor.result = status.map(|status| (request.endpoint.clone(), status, detail));
        }
    }

    fn host(&self, id: i64) -> Option<&Host> {
        self.inventory.hosts.iter().find(|host| host.id == id)
    }

    fn reload(&mut self) {
        if let Some(store) = &self.store {
            match store.read() {
                Ok(inventory) => {
                    self.inventory = inventory;
                    self.error = None;
                }
                Err(error) => self.error = Some(format!("无法读取主机库。{error}")),
            }
        }
    }

    fn start_attempt(&mut self, id: i64, endpoint: &Endpoint) -> Option<(i64, i64)> {
        match self.store.as_ref()?.start_attempt(id, endpoint) {
            Ok(Some(attempt)) => Some((id, attempt)),
            Ok(None) => {
                self.reload();
                self.error = Some("主机连接设置已改变，请重新打开连接。".to_owned());
                None
            }
            Err(error) => {
                self.error = Some(format!("无法记录连接尝试。{error}"));
                None
            }
        }
    }

    fn test_request(&mut self) -> Option<Request> {
        let Some(Dialog::Host(editor)) = &mut self.dialog else {
            return None;
        };
        if editor.pending.is_some() {
            return None;
        }
        let endpoint = editor.endpoint()?;
        self.next_test += 1;
        let token = self.next_test;
        editor.pending = Some(token);
        editor.result = None;
        let id = editor.draft.id;
        let saved = id
            .filter(|id| self.host(*id).is_some_and(|host| host.endpoint == endpoint))
            .and_then(|id| self.start_attempt(id, &endpoint));
        Some(Request {
            title: format!("测试 · {}", endpoint.address),
            endpoint,
            test: true,
            target: Target {
                saved,
                draft: Some(token),
            },
        })
    }

    fn save_category(&mut self) {
        let (Some(store), Some(Dialog::Category(editor))) = (&self.store, &mut self.dialog) else {
            return;
        };
        let name = editor.name.trim();
        if !valid_name(name) {
            editor.error = Some("请输入 1–40 个字符。".to_owned());
            return;
        }
        let scope = match editor.kind {
            Category::Group
                if name == Group::ungrouped().name
                    || self
                        .inventory
                        .groups
                        .iter()
                        .any(|group| group.name.eq_ignore_ascii_case(name)) =>
            {
                editor.error = Some("该分组名称已存在。".to_owned());
                return;
            }
            Category::Group => store.create_group(name).map(Scope::Group),
            Category::Tag
                if self
                    .inventory
                    .tags
                    .iter()
                    .any(|tag| tag.eq_ignore_ascii_case(name)) =>
            {
                editor.error = Some("该标签名称已存在。".to_owned());
                return;
            }
            Category::Tag => store.create_tag(name).map(|()| Scope::Tag(name.to_owned())),
        };
        match scope {
            Ok(scope) => {
                self.dialog = None;
                self.scope = scope;
                self.status = None;
                self.search.clear();
                self.reload();
            }
            Err(error) => editor.error = Some(format!("保存失败。{error}")),
        }
    }

    fn save_host(&mut self) {
        let (Some(store), Some(Dialog::Host(editor))) = (&mut self.store, &mut self.dialog) else {
            return;
        };
        if editor.pending.is_some()
            || (!editor.draft.new_tag.trim().is_empty() && !editor.add_tag())
        {
            return;
        }
        let Some(endpoint) = editor.endpoint() else {
            return;
        };
        let status = editor
            .result
            .as_ref()
            .filter(|(tested, ..)| tested == &endpoint)
            .map(|(_, status, _)| *status);
        match store.save(&editor.draft, &endpoint, status) {
            Ok(()) => {
                self.dialog = None;
                self.status = None;
                self.search.clear();
                self.reload();
            }
            Err(error) => editor.error = Some(format!("保存主机失败。{error}")),
        }
    }

    pub(crate) fn counts(&self) -> (usize, usize) {
        let hosts = &self.inventory.hosts;
        (
            hosts.len(),
            hosts
                .iter()
                .filter(|host| host.status == Status::Online)
                .count(),
        )
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        self.page()
    }
}

impl Editor {
    fn endpoint(&mut self) -> Option<Endpoint> {
        match self.draft.endpoint() {
            Ok(endpoint) => {
                self.error = None;
                Some(endpoint)
            }
            Err(error) => {
                self.error = Some(error.to_owned());
                None
            }
        }
    }

    fn add_tag(&mut self) -> bool {
        let name = self.draft.new_tag.trim();
        if !valid_name(name) {
            self.error = Some("标签名称需要 1–40 个字符。".to_owned());
            return false;
        }
        if !self
            .draft
            .tags
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case(name))
        {
            self.draft.tags.push(name.to_owned());
        }
        self.draft.new_tag.clear();
        true
    }

    fn update(&mut self, event: Event) {
        self.error = None;
        match event {
            Event::EditField(field, value) => match field {
                Field::Name => self.draft.name = value,
                Field::Address => self.draft.address = value,
                Field::Port => self.draft.port = value,
                Field::User => self.draft.user = value,
                Field::Notes => self.draft.notes = value,
                Field::NewTag => self.draft.new_tag = value,
                Field::KeyPath => self.draft.key_path = value,
                Field::Command => self.draft.command = value,
            },
            Event::SelectGroup(group) => self.draft.group = group,
            Event::SelectAuth(auth) => self.draft.auth = auth,
            Event::ToggleTag(tag) => {
                if let Some(index) = self
                    .draft
                    .tags
                    .iter()
                    .position(|value| value.eq_ignore_ascii_case(&tag))
                {
                    self.draft.tags.remove(index);
                } else {
                    self.draft.tags.push(tag);
                }
            }
            Event::AddTag => {
                self.add_tag();
            }
            Event::Import => {
                if let Err(error) = self.draft.import_command() {
                    self.error = Some(error.to_owned());
                }
            }
            _ => {}
        }
    }
}
