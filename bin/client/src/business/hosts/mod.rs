mod model;
mod panel;
mod route;
mod view;

use std::collections::{HashMap, HashSet};

use crate::system::credentials::identity::{self, PrivateKey};
use iced::{
    Element, Point, Task,
    animation::{Animation, Easing},
    futures::{SinkExt, StreamExt, stream},
    task,
    time::{Duration, Instant},
    widget,
};
use model::{Draft, host_address, host_info, ssh_command, valid_name, valid_username};
use route::{Jump, Mode, RouteField};

use super::ssh_prompt;
use crate::config::{self, HostPreferences, HostSortKey};
use crate::style::sidebar_animation;
use crate::system::{
    credentials::{self, Secret, Source},
    ssh::{
        Auth, ConnectionResult, ConnectionTest, Endpoint, Hop, HostHardware, HostOptions,
        HostSystem, MAX_HOPS, Prompt, ProxyKind, Route, TestUpdate, validate_hop,
        validate_jump_destination,
    },
    storage::hosts::{
        CredentialRecord, Group, Host, Inventory, SavedCredential, Status, StatusProbe, Store,
    },
};
use uuid::Uuid;

pub(crate) struct Library {
    store: Option<Store>,
    inventory: Inventory,
    active_session_attempts: HashSet<(i64, i64)>,
    error: Option<String>,
    notice: Option<String>,
    workspace_page: WorkspacePage,
    collection: Collection,
    scope: Scope,
    search: String,
    dialog: Option<Dialog>,
    next_test: u64,
    next_key_input: u64,
    pending_key_input: Option<u64>,
    refreshing_host_status: bool,
    probing_hosts: HashSet<i64>,
    collapsed: HashSet<i64>,
    group_expansion: HashMap<i64, Animation<bool>>,
    collapsed_sections: HashSet<Option<i64>>,
    section_expansion: HashMap<Option<i64>, Animation<bool>>,
    toast_shown_at: Option<Instant>,
    display: HostDisplay,
    selected_host: Option<i64>,
    checked_hosts: HashSet<i64>,
    details_host: Option<i64>,
    details_visibility: Animation<bool>,
    batch_bar_entry: Animation<bool>,
    animation_frame: Instant,
    new_host_animation: Option<(NewHostButton, Instant)>,
    context_position: Point,
    sort: HostPreferences,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkspacePage {
    Hosts,
    Credentials,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum HostDisplay {
    #[default]
    Cards,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Collection {
    All,
    Favorites,
    Recent,
    Offline,
}

impl Collection {
    #[cfg(test)]
    fn order(self, hosts: &mut [&Host]) {
        if self == Self::Recent {
            hosts.sort_by_key(|host| std::cmp::Reverse(host.last_used_order));
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::All => "全部主机",
            Self::Favorites => "收藏",
            Self::Recent => "最近使用",
            Self::Offline => "离线",
        }
    }

    fn includes(self, host: &Host) -> bool {
        match self {
            Self::All => true,
            Self::Favorites => host.favorite,
            Self::Recent => host.last_used_order.is_some(),
            Self::Offline => host.status == Status::Offline,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Group(Group),
    Tag(String),
    GroupTag(Group, String),
}

impl Scope {
    fn group(&self) -> Option<&Group> {
        match self {
            Self::Group(group) | Self::GroupTag(group, _) => Some(group),
            _ => None,
        }
    }

    fn tag(&self) -> Option<&str> {
        match self {
            Self::Tag(tag) | Self::GroupTag(_, tag) => Some(tag),
            _ => None,
        }
    }

    fn matches(&self, inventory: &Inventory, host: &Host) -> bool {
        self.group()
            .is_none_or(|group| inventory.in_group(host, group))
            && self
                .tag()
                .is_none_or(|tag| host.tags.iter().any(|value| value == tag))
    }

    fn select(&self, next: Scope) -> Scope {
        match next {
            Self::Group(group) => match self.tag() {
                Some(tag) => Self::GroupTag(group, tag.to_owned()),
                None => Self::Group(group),
            },
            Self::Tag(tag) => match self.group() {
                Some(group) => Self::GroupTag(group.clone(), tag),
                None => Self::Tag(tag),
            },
            other => other,
        }
    }
}

enum Dialog {
    Host(Box<Editor>),
    Credential(CredentialDraft),
    Category(CategoryEditor),
    HostActions,
    HostContext(i64, Point),
    HostDetailActions(i64, Point),
    HostTags(TagEditor),
    HostNotes(i64),
    CategoryManager(CategoryManager),
    HostSort,
    MoveHosts {
        ids: Vec<i64>,
        error: Option<String>,
    },
    DeleteHosts {
        ids: Vec<i64>,
        error: Option<String>,
    },
    BatchTags {
        ids: Vec<i64>,
        tag: String,
        error: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct TagEditor {
    host_id: i64,
    anchor: Point,
    query: String,
    initial: HashSet<String>,
    selected: HashSet<String>,
    error: Option<String>,
}

impl TagEditor {
    fn new_tag(&self, known: &[String]) -> Option<&str> {
        let name = self.query.trim();
        (valid_name(name)
            && !known
                .iter()
                .chain(&self.selected)
                .any(|tag| tag.eq_ignore_ascii_case(name)))
        .then_some(name)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum CredentialKind {
    #[default]
    Password,
    SshKey,
}

#[derive(Debug, Clone, Default)]
struct CredentialDraft {
    kind: CredentialKind,
    name: String,
    username: String,
    password: Secret,
    passphrase: Secret,
    private_key: Option<PrivateKey>,
    saving: bool,
    error: Option<String>,
}

enum CredentialInput {
    Password(Secret),
    SshKey(PrivateKey, Option<Secret>),
}

impl CredentialDraft {
    fn validated_input(&self) -> Result<(String, CredentialInput), &'static str> {
        let name = self.name.trim();
        if !valid_name(name) {
            return Err("凭证名称需要 1–40 个字符，且不能包含控制字符。");
        }
        if !valid_username(self.username.trim()) {
            return Err("用户名含有无效字符。");
        }
        let input = match self.kind {
            CredentialKind::Password => {
                if self.password.expose().is_empty() {
                    return Err("请输入密码。");
                }
                if !self.password.valid() {
                    return Err("密码不能包含换行或空字符，且不能超过 1022 字节。");
                }
                CredentialInput::Password(self.password.clone())
            }
            CredentialKind::SshKey => {
                let key = self.private_key.as_ref().ok_or("请选择文件或粘贴私钥。")?;
                if !self.passphrase.valid() {
                    return Err("私钥口令不能包含换行或空字符，且不能超过 1022 字节。");
                }
                CredentialInput::SshKey(
                    key.clone(),
                    (!self.passphrase.expose().is_empty()).then(|| self.passphrase.clone()),
                )
            }
        };
        Ok((name.to_owned(), input))
    }
}

#[derive(Debug, Clone)]
enum CredentialEdit {
    Kind(CredentialKind),
    Name(String),
    Username(String),
    Password(Secret),
    Passphrase(Secret),
}

struct Editor {
    draft: Draft,
    tab: EditorTab,
    pending_hop: Option<i64>,
    hop_results: Vec<Option<bool>>,
    tags_expanded: bool,
    startup_editor: widget::text_editor::Content,
    env_editor: widget::text_editor::Content,
    test_hover_motion: HoverMotion,
    error: Option<String>,
    test: Option<EditorTest>,
    saving: bool,
    result: Option<TestResult>,
}

struct EditorTest {
    token: u64,
    endpoint: Endpoint,
    saved: Option<(i64, i64)>,
    started: Instant,
    prompt: Option<ssh_prompt::Pending>,
    prompt_hop: Option<usize>,
    hop_password: Option<(usize, Secret)>,
    corrected_password: Option<Secret>,
    _task: task::Handle,
}

struct TestResult {
    endpoint: Endpoint,
    status: Status,
    error: Option<String>,
    finished: Instant,
}

const HOST_EDITOR_SCROLL: &str = "host-editor-scroll";
const TEST_INPUT_ID: &str = "host-test-ssh-input";
// Verified against the bundled Lottie files (30 fps, 30/40 frames).
const NEW_HOST_ANIMATION: Duration = Duration::from_secs(1);
pub(super) const TOAST_DURATION: Duration = Duration::from_secs(3);
const TEST_HOVER_ANIMATION: Duration = Duration::from_millis(1334);
const TEST_RESULT_DURATION: Duration = Duration::from_millis(1334);

#[derive(Default)]
struct HoverMotion {
    edge: Option<Instant>,
    from: Duration,
    entered: bool,
}

impl HoverMotion {
    fn position(&self, now: Instant) -> Duration {
        let delta = self
            .edge
            .map_or(Duration::ZERO, |edge| now.saturating_duration_since(edge));
        if self.entered {
            (self.from + delta).min(TEST_HOVER_ANIMATION)
        } else {
            self.from.saturating_sub(delta)
        }
    }

    fn set_entered(&mut self, entered: bool, now: Instant) {
        if self.entered != entered {
            self.from = self.position(now);
            self.edge = Some(now);
            self.entered = entered;
        }
    }

    fn running(&self, now: Instant) -> bool {
        let target = if self.entered {
            TEST_HOVER_ANIMATION
        } else {
            Duration::ZERO
        };
        self.position(now) != target
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewHostButton {
    Toolbar,
    EmptyState,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum EditorTab {
    #[default]
    Connection,
    Route,
    Advanced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    Group,
    Tag,
}

#[derive(Debug, Clone)]
struct CategoryEditor {
    kind: Category,
    name: String,
    parent: Option<i64>,
    color: u8,
    error: Option<String>,
    manager: Option<CategoryManager>,
}

#[derive(Debug, Clone)]
struct CategoryManager {
    kind: Category,
    search: String,
    group: Option<Group>,
    tag: Option<String>,
    tag_name: String,
    confirming_tag_delete: bool,
    confirming_group_delete: bool,
    delete_error: Option<String>,
    group_color_error: Option<String>,
    edit_error: Option<String>,
}

#[derive(Debug, Clone, Copy)]
enum Field {
    Name,
    Address,
    Port,
    User,
    Notes,
    NewTag,
    Command,
    ConnectTimeout,
    AuthTimeout,
    IdleTimeout,
    KeepaliveInterval,
    KeepaliveCount,
}

#[derive(Debug, Clone, Copy)]
enum DetailCopy {
    Address,
    Port,
    User,
    Password,
}

#[derive(Debug, Clone)]
pub(crate) struct Message(Event);

#[derive(Debug, Clone)]
enum Event {
    ChoosePrivateKey,
    ChooseHopPrivateKey(Uuid),
    HopPrivateKeySelected(u64, Uuid, Result<Option<PrivateKey>, &'static str>),
    PastePrivateKey,
    PrivateKeySelected(u64, Result<Option<PrivateKey>, &'static str>),
    Noop,
    ShowCredentials,
    OpenCredentialForm,
    EditCredential(CredentialEdit),
    SaveCredential,
    CredentialSaved(Result<SavedCredential, String>),
    SelectCollection(Collection),
    Select(Scope),
    Search(String),
    ClearFilters,
    OpenHost(Option<i64>),
    AnimateNewHost(NewHostButton),
    TestButtonHover(bool),
    SelectEditorTab(EditorTab),
    AddHop(i64),
    SelectHop(i64),
    SelectRoute(Mode),
    AddInlineHop,
    EditHop(Uuid, RouteField, String),
    SelectHopAuth(Uuid, Auth),
    SelectProxyKind(ProxyKind),
    EditProxy(RouteField, String),
    EditRoutePassword(Option<Uuid>, Secret),
    ClearProxyPassword,
    SelectEncoding(String),
    SelectBackspace(String),
    SelectTermType(String),
    ToggleKeepalive,
    ToggleX11,
    EditStartup(widget::text_editor::Action),
    EditEnv(widget::text_editor::Action),
    RemoveHop(usize),
    MoveHop(usize, bool),
    ToggleEditorTags,
    EditHostTags,
    SearchHostTags(String),
    ToggleHostTag(String),
    CreateHostTag,
    ApplyHostTags,
    ViewHostNotes(i64),
    OpenCategory(Category, Option<i64>),
    CloseDialog,
    OpenSortMenu,
    SetSortKey(HostSortKey),
    SetSortDescending(bool),
    OpenHostActions,
    ImportHosts,
    ImportSshConfig,
    ExportHosts,
    HostsImported(Result<Option<String>, String>),
    HostsExported(Result<Option<String>, String>),
    OpenSyncSettings,
    RefreshHostStatus,
    HostStatusesRefreshed(Vec<(i64, i64, Status)>),
    ProbeHostStatus(i64),
    HostStatusProbed((i64, i64, Status)),
    ContextPosition(Point, bool),
    OpenHostContext(i64),
    OpenHostDetailActions(i64),
    CopyHostAddress(i64),
    CopyHostInfo(i64),
    CopyDetailField(i64, DetailCopy),
    ToggleFavorite(i64),
    ToggleCheckedFavorites,
    OpenCategoryManager(Category),
    ApplyCategoryManager,
    SetCategoryManagerTab(Category),
    SearchCategories(String),
    ManageGroup(Group),
    ManageTag(String),
    ConfirmTagDelete(bool),
    DeleteManagedTag(String),
    ConfirmGroupDelete(bool),
    DeleteManagedGroup(i64),
    ClearGroupFilter,
    ClearTagFilter,
    ViewGroupHosts(Group),
    OpenHostDetails(i64),
    CloseHostDetails,
    EditCategory(String),
    GroupParent(Option<i64>),
    GroupColor(u8),
    ToggleGroup(i64),
    ToggleSection(Option<i64>),
    ToggleSections(Vec<Option<i64>>),
    DismissToast,
    SetDisplay(HostDisplay),
    SelectHost(i64),
    SetHostSelected(i64, bool),
    ToggleAllHosts(Vec<i64>),
    ClearHostSelection,
    SaveCategory,
    EditField(Field, String),
    SelectGroup(Group),
    SelectAuth(Auth),
    SelectHostCredential(Option<i64>),
    SaveToCredentialLibrary(bool),
    EditReusableCredentialName(String),
    ToggleTag(String),
    AddTag,
    Import,
    SaveHost,
    HostSaved(Result<Option<String>, String>),
    EditPassword(Secret),
    ClearPassword,
    Test,
    TestPrompt(u64, Option<usize>, Prompt),
    TestHopFinished(u64, usize, bool),
    EditTestPrompt(Secret),
    ConfirmTestPrompt,
    CancelTestPrompt,
    TestFinished(u64, ConnectionResult),
    Connect(i64),
    ConnectSelected,
    ConnectSplit(i64),
    OpenHostFiles(i64),
    CopyHostSshCommand(i64),
    DuplicateHost(i64),
    OpenMoveHosts(Vec<i64>),
    MoveHostsToGroup(Option<i64>),
    RequestDeleteHosts(Vec<i64>),
    ConfirmDeleteHosts,
    OpenBatchTags(Vec<i64>),
    BatchTagInput(String),
    ApplyBatchTag,
}

pub(crate) struct Request {
    pub(crate) endpoint: Endpoint,
    pub(crate) route: Route,
    pub(crate) options: HostOptions,
    pub(crate) title: String,
    pub(crate) credential: Source,
    saved: (i64, i64),
}

impl Request {
    pub(crate) fn saved_host(&self) -> i64 {
        self.saved.0
    }
    pub(crate) fn saved_connection(&self) -> (i64, i64) {
        self.saved
    }
}

pub(crate) enum Effect {
    Ui(Task<Message>),
    Connect(Box<Request>),
    ConnectSplit(Box<Request>),
    ConnectAll(Vec<Box<Request>>),
    OpenFiles(i64),
    OpenSyncSettings,
}

impl Library {
    pub(crate) fn quick_open_items(&self) -> Vec<(i64, String, String)> {
        self.inventory
            .hosts
            .iter()
            .map(|host| {
                (
                    host.id,
                    host.name.clone(),
                    format!(
                        "{}@{}:{}",
                        host.endpoint.user, host.endpoint.address, host.endpoint.port
                    ),
                )
            })
            .collect()
    }

    pub(crate) fn quick_open(&mut self, id: i64) {
        self.dialog = None;
        self.workspace_page = WorkspacePage::Hosts;
        self.collection = Collection::All;
        self.scope = Scope::All;
        self.search.clear();
        self.select_host(id);
    }

    pub(crate) fn new() -> Self {
        Self::with_store(Store::open())
    }

    fn with_store(store: Result<Store, Box<dyn std::error::Error>>) -> Self {
        let mut library = Self {
            store: None,
            inventory: Inventory::default(),
            active_session_attempts: HashSet::new(),
            error: None,
            notice: None,
            workspace_page: WorkspacePage::Hosts,
            collection: Collection::All,
            scope: Scope::All,
            search: String::new(),
            dialog: None,
            next_test: 0,
            next_key_input: 0,
            pending_key_input: None,
            refreshing_host_status: false,
            probing_hosts: HashSet::new(),
            collapsed: HashSet::new(),
            group_expansion: HashMap::new(),
            collapsed_sections: HashSet::new(),
            section_expansion: HashMap::new(),
            toast_shown_at: None,
            display: HostDisplay::default(),
            selected_host: None,
            checked_hosts: HashSet::new(),
            details_host: None,
            details_visibility: sidebar_animation(),
            batch_bar_entry: Animation::new(false),
            animation_frame: Instant::now(),
            new_host_animation: None,
            context_position: Point::ORIGIN,
            sort: config::host_preferences(),
        };
        match store {
            Ok(store) => {
                library.store = Some(store);
                library.reload();
            }
            Err(error) => {
                use crate::system::logging::{self, Event};
                logging::record(Event::HostStoreFailed);
                library.error = Some(format!("无法打开主机库。{error}"));
                library.toast_shown_at = Some(library.animation_frame);
            }
        }
        library
    }

    pub(crate) fn update(&mut self, Message(event): Message) -> Effect {
        let previous = (self.error.clone(), self.notice.clone());
        let effect = self.update_event(event);
        self.sync_toast(&previous);
        effect
    }

    fn update_event(&mut self, event: Event) -> Effect {
        let ignore_while_saving = match &self.dialog {
            Some(Dialog::Host(editor)) => editor.saving && !matches!(event, Event::HostSaved(_)),
            Some(Dialog::Credential(draft)) => {
                draft.saving && !matches!(event, Event::CredentialSaved(_))
            }
            _ => false,
        };
        if ignore_while_saving
            && !matches!(
                event,
                Event::HostStatusesRefreshed(_) | Event::HostStatusProbed(_)
            )
        {
            return Effect::Ui(Task::none());
        }
        // Discard a pending picker result if its form was closed or its key source changed.
        if matches!(
            event,
            Event::SelectAuth(..)
                | Event::SelectHostCredential(..)
                | Event::SelectHopAuth(..)
                | Event::ShowCredentials
                | Event::CloseDialog
                | Event::EditCredential(CredentialEdit::Kind(_))
                | Event::Import
        ) {
            self.pending_key_input = None;
        }
        match event {
            Event::ChoosePrivateKey | Event::PastePrivateKey => {
                let allowed = match &self.dialog {
                    Some(Dialog::Credential(form)) => {
                        form.kind == CredentialKind::SshKey && !form.saving
                    }
                    Some(Dialog::Host(editor)) => {
                        editor.draft.auth == Auth::IdentityFile
                            && editor.draft.library_credential_id.is_none()
                            && editor.test.is_none()
                    }
                    _ => false,
                };
                if !allowed {
                    return Effect::Ui(Task::none());
                }
                self.next_key_input = self.next_key_input.wrapping_add(1);
                let token = self.next_key_input;
                self.pending_key_input = Some(token);
                let task = if matches!(event, Event::PastePrivateKey) {
                    iced::clipboard::read().map(move |data| {
                        Message(Event::PrivateKeySelected(
                            token,
                            data.ok_or("剪贴板没有可用的文本。")
                                .and_then(PrivateKey::parse)
                                .map(Some),
                        ))
                    })
                } else {
                    Task::perform(
                        async {
                            tokio::task::spawn_blocking(identity::choose)
                                .await
                                .map_err(|_| "无法打开私钥选择器。")?
                        },
                        move |result| Message(Event::PrivateKeySelected(token, result)),
                    )
                };
                return Effect::Ui(task);
            }
            Event::ChooseHopPrivateKey(id) => {
                if let Some(Dialog::Host(editor)) = &mut self.dialog
                    && editor.test.is_none()
                    && editor
                        .draft
                        .route
                        .inline_mut(id)
                        .is_some_and(|hop| hop.auth == Auth::IdentityFile)
                {
                    self.next_key_input = self.next_key_input.wrapping_add(1);
                    let token = self.next_key_input;
                    self.pending_key_input = Some(token);
                    return Effect::Ui(Task::perform(
                        async {
                            tokio::task::spawn_blocking(identity::choose)
                                .await
                                .map_err(|_| "无法打开私钥选择器。")?
                        },
                        move |result| Message(Event::HopPrivateKeySelected(token, id, result)),
                    ));
                }
            }
            Event::HopPrivateKeySelected(token, id, result) => {
                if self.pending_key_input == Some(token) {
                    self.pending_key_input = None;
                    if let Some(Dialog::Host(editor)) = &mut self.dialog
                        && editor.test.is_none()
                        && let Some(hop) = editor.draft.route.inline_mut(id)
                        && hop.auth == Auth::IdentityFile
                    {
                        match result {
                            Ok(Some(key)) => {
                                hop.private_key = Some(key);
                                hop.key_path.clear();
                                editor.error = None;
                                editor.reset_test();
                            }
                            Err(error) => editor.error = Some(error.into()),
                            Ok(None) => {}
                        }
                    }
                }
            }
            Event::PrivateKeySelected(token, result) => {
                if self.pending_key_input != Some(token) {
                    return Effect::Ui(Task::none());
                }
                self.pending_key_input = None;
                match &mut self.dialog {
                    Some(Dialog::Credential(form))
                        if form.kind == CredentialKind::SshKey && !form.saving =>
                    {
                        match result {
                            Ok(Some(key)) => {
                                form.private_key = Some(key);
                                form.error = None;
                            }
                            Err(error) => {
                                form.error = Some(error.into());
                            }
                            _ => {}
                        }
                    }
                    Some(Dialog::Host(editor))
                        if editor.draft.auth == Auth::IdentityFile
                            && editor.draft.library_credential_id.is_none()
                            && editor.test.is_none() =>
                    {
                        match result {
                            Ok(Some(key)) => {
                                editor.draft.private_key = Some(key);
                                editor.draft.key_path.clear();
                                editor.error = None;
                                editor.reset_test();
                            }
                            Err(error) => {
                                editor.error = Some(error.into());
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            Event::Noop => {}
            Event::ShowCredentials => {
                self.cancel_new_host_animation();
                self.dialog = None;
                self.workspace_page = WorkspacePage::Credentials;
            }
            Event::OpenCredentialForm => {
                if self.workspace_page == WorkspacePage::Credentials && self.dialog.is_none() {
                    self.dialog = Some(Dialog::Credential(CredentialDraft::default()));
                    return Effect::Ui(widget::operation::focus(widget::Id::new(
                        "credential-name",
                    )));
                }
            }
            Event::EditCredential(edit) => {
                if let Some(Dialog::Credential(draft)) = &mut self.dialog {
                    draft.error = None;
                    match edit {
                        CredentialEdit::Kind(kind) => draft.kind = kind,
                        CredentialEdit::Name(name) => draft.name = name,
                        CredentialEdit::Username(username) => draft.username = username,
                        CredentialEdit::Password(password) => draft.password = password,
                        CredentialEdit::Passphrase(passphrase) => draft.passphrase = passphrase,
                    }
                }
            }
            Event::SaveCredential => return Effect::Ui(self.save_credential()),
            Event::CredentialSaved(result) => {
                if let Some(Dialog::Credential(draft)) = &mut self.dialog
                    && draft.saving
                {
                    match result {
                        Ok(credential) => {
                            self.dialog = None;
                            self.inventory.credentials.insert(0, credential);
                            self.reload();
                        }
                        Err(error) => {
                            draft.saving = false;
                            draft.error = Some(error);
                        }
                    }
                }
            }
            Event::SelectCollection(collection) => {
                self.workspace_page = WorkspacePage::Hosts;
                if self.collection != collection || self.scope != Scope::All {
                    self.collection = collection;
                    self.scope = Scope::All;
                    self.clear_host_selection();
                }
            }
            Event::Select(scope) => {
                self.workspace_page = WorkspacePage::Hosts;
                let scope = self.scope.select(scope);
                if self.scope != scope {
                    self.clear_host_selection();
                    self.scope = scope;
                }
            }
            Event::ClearGroupFilter => {
                self.scope = self
                    .scope
                    .tag()
                    .map_or(Scope::All, |tag| Scope::Tag(tag.to_owned()));
                self.clear_host_selection();
            }
            Event::ClearTagFilter => {
                self.scope = self
                    .scope
                    .group()
                    .map_or(Scope::All, |group| Scope::Group(group.clone()));
                self.clear_host_selection();
            }
            Event::Search(query) => {
                self.clear_host_selection();
                self.search = query;
            }
            Event::ClearFilters => {
                self.scope = Scope::All;
                self.search.clear();
                self.clear_host_selection();
            }
            Event::AnimateNewHost(button) => {
                if self.new_host_animation.is_none()
                    && self.workspace_page == WorkspacePage::Hosts
                    && self.dialog.is_none()
                    && self.store.is_some()
                {
                    self.animation_frame = Instant::now();
                    self.new_host_animation = Some((button, self.animation_frame));
                    return Effect::Ui(self.open_host_editor(None, "host-command"));
                }
            }
            Event::TestButtonHover(hovered) => {
                if let Some(Dialog::Host(editor)) = &mut self.dialog {
                    if editor.test.is_none() && editor.current_test_result().is_none() {
                        self.animation_frame = Instant::now();
                        editor
                            .test_hover_motion
                            .set_entered(hovered, self.animation_frame);
                    }
                }
            }
            Event::OpenHost(id) => {
                self.cancel_new_host_animation();
                let focus = if id.is_some() {
                    "host-name"
                } else {
                    "host-command"
                };
                return Effect::Ui(self.open_host_editor(id, focus));
            }
            Event::SelectEditorTab(tab) => {
                if let Some(Dialog::Host(editor)) = &mut self.dialog
                    && editor.tab != tab
                {
                    editor.tab = tab;
                    return Effect::Ui(widget::operation::snap_to(
                        HOST_EDITOR_SCROLL,
                        widget::operation::RelativeOffset::START,
                    ));
                }
            }
            Event::EditHostTags => {
                if let Some(Dialog::HostDetailActions(id, anchor)) = self.dialog
                    && let Some(host) = self.host(id)
                {
                    let initial: HashSet<_> = host.tags.iter().cloned().collect();
                    self.dialog = Some(Dialog::HostTags(TagEditor {
                        host_id: id,
                        anchor,
                        query: String::new(),
                        selected: initial.clone(),
                        initial,
                        error: None,
                    }));
                    return Effect::Ui(widget::operation::focus(widget::Id::new(
                        "host-tag-search",
                    )));
                }
            }
            Event::SearchHostTags(query) => {
                if let Some(Dialog::HostTags(editor)) = &mut self.dialog {
                    editor.query = query;
                }
            }
            Event::ToggleHostTag(tag) => {
                if let Some(Dialog::HostTags(editor)) = &mut self.dialog {
                    if !editor.selected.remove(&tag) {
                        editor.selected.insert(tag);
                    }
                    editor.error = None;
                }
            }
            Event::CreateHostTag => {
                if let Some(Dialog::HostTags(editor)) = &mut self.dialog
                    && let Some(name) = editor.new_tag(&self.inventory.tags)
                {
                    editor.selected.insert(name.to_owned());
                    editor.error = None;
                }
            }
            Event::ApplyHostTags => self.apply_host_tags(),
            Event::ViewHostNotes(id) => self.dialog = Some(Dialog::HostNotes(id)),
            Event::CloseDialog => self.dismiss(),
            Event::OpenSortMenu => {
                self.dialog = if matches!(self.dialog, Some(Dialog::HostSort)) {
                    None
                } else {
                    Some(Dialog::HostSort)
                };
            }
            Event::SetSortKey(key) => self.set_sort(HostPreferences {
                sort: key,
                ..self.sort
            }),
            Event::SetSortDescending(descending) => self.set_sort(HostPreferences {
                descending,
                ..self.sort
            }),
            Event::OpenHostActions => return self.show_popup(Dialog::HostActions),
            Event::ImportHosts => {
                self.cancel_new_host_animation();
                self.dialog = None;
                self.error = None;
                self.notice = None;
                if self.store.is_none() {
                    self.error = Some("主机库不可用，无法导入。".into());
                    return Effect::Ui(Task::none());
                }
                return Effect::Ui(Task::perform(
                    async {
                        tokio::task::spawn_blocking(import_hosts_from_file)
                            .await
                            .unwrap_or_else(|_| Err("主机导入任务异常退出。".to_owned()))
                    },
                    |result| Message(Event::HostsImported(result)),
                ));
            }
            Event::ImportSshConfig => {
                self.cancel_new_host_animation();
                self.dialog = None;
                self.error = None;
                self.notice = None;
                if self.store.is_none() {
                    self.error = Some("主机库不可用，无法导入。".into());
                    return Effect::Ui(Task::none());
                }
                return Effect::Ui(Task::perform(
                    async {
                        tokio::task::spawn_blocking(import_ssh_config)
                            .await
                            .unwrap_or_else(|_| Err("SSH 配置导入任务异常退出。".to_owned()))
                    },
                    |result| Message(Event::HostsImported(result)),
                ));
            }
            Event::HostsImported(result) => match result {
                Ok(Some(message)) => self.notice = Some(message),
                Ok(None) => {}
                Err(error) => self.error = Some(error),
            },
            Event::ExportHosts => {
                self.dialog = None;
                self.error = None;
                self.notice = None;
                let hosts = self.filtered_hosts();
                if hosts.is_empty() {
                    self.error = Some("当前筛选结果中没有可导出的主机。".into());
                    return Effect::Ui(Task::none());
                }
                let ids = hosts.iter().map(|host| host.id).collect::<Vec<_>>();
                let json =
                    match crate::system::storage::hosts::archive::export_json(&self.inventory, ids)
                    {
                        Ok(json) => json,
                        Err(error) => {
                            self.error = Some(error);
                            return Effect::Ui(Task::none());
                        }
                    };
                return Effect::Ui(Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || export_hosts_to_file(&json))
                            .await
                            .unwrap_or_else(|_| Err("主机导出任务异常退出。".to_owned()))
                    },
                    |result| Message(Event::HostsExported(result)),
                ));
            }
            Event::HostsExported(result) => match result {
                Ok(Some(message)) => self.notice = Some(message),
                Ok(None) => {}
                Err(error) => self.error = Some(error),
            },
            Event::OpenSyncSettings => {
                self.dialog = None;
                return Effect::OpenSyncSettings;
            }
            Event::RefreshHostStatus => return Effect::Ui(self.refresh_host_status()),
            Event::ProbeHostStatus(id) => return Effect::Ui(self.probe_saved_host(id)),
            Event::HostStatusProbed((id, attempt, status)) => {
                self.probing_hosts.remove(&id);
                self.record_host_status(id, attempt, status);
            }
            Event::HostStatusesRefreshed(results) => {
                self.refreshing_host_status = false;
                if let Some(store) = &mut self.store {
                    match store.record_status_refresh(results) {
                        Ok(()) => self.reload(),
                        Err(error) => self.error = Some(format!("无法保存主机状态。{error}")),
                    }
                }
            }
            Event::ContextPosition(position, right_click) => {
                self.context_position = position;
                if right_click && matches!(self.dialog, Some(Dialog::HostContext(..))) {
                    self.dialog = None;
                }
            }
            Event::OpenHostContext(id) => {
                return self.show_popup(Dialog::HostContext(id, self.context_position));
            }
            Event::OpenHostDetailActions(id) => {
                return self.show_popup(Dialog::HostDetailActions(id, self.context_position));
            }
            Event::CopyHostAddress(id) | Event::CopyHostInfo(id) => {
                self.dialog = None;
                if let Some(host) = self.host(id).cloned() {
                    if matches!(event, Event::CopyHostInfo(_)) {
                        match copy_host_info(&host, &self.inventory) {
                            Ok(content) => return Effect::Ui(iced::clipboard::write(content)),
                            Err(error) => {
                                self.error = Some(error);
                                return Effect::Ui(Task::none());
                            }
                        }
                    }
                    return Effect::Ui(iced::clipboard::write(host_address(&host, true)));
                }
            }
            Event::CopyDetailField(id, field) => {
                if let Some(host) = self.host(id) {
                    match copy_detail_field(host, &self.inventory, field) {
                        Ok(value) => {
                            self.notice = Some("已复制".into());
                            return Effect::Ui(iced::clipboard::write(value));
                        }
                        Err(error) => {
                            self.error = Some(error);
                            return Effect::Ui(Task::none());
                        }
                    }
                }
            }
            Event::OpenHostDetails(id) => {
                if self.host(id).is_some() {
                    self.dialog = None;
                    self.select_host(id);
                }
            }
            Event::CloseHostDetails => self.set_details_open(false),
            Event::OpenCategoryManager(kind) => {
                let group = match self.scope.group() {
                    Some(group) if group.id.is_some() => Some(group.clone()),
                    _ => self
                        .inventory
                        .group_tree()
                        .first()
                        .map(|(group, _)| (*group).clone()),
                };
                let tag = self
                    .scope
                    .tag()
                    .map(str::to_owned)
                    .or_else(|| self.inventory.tags.first().cloned());
                return self.show_popup(Dialog::CategoryManager(CategoryManager {
                    kind,
                    search: String::new(),
                    group,
                    tag_name: tag.clone().unwrap_or_default(),
                    tag,
                    confirming_tag_delete: false,
                    confirming_group_delete: false,
                    delete_error: None,
                    group_color_error: None,
                    edit_error: None,
                }));
            }
            Event::ApplyCategoryManager => {
                if self.apply_managed_category() {
                    self.dialog = None;
                }
            }
            Event::SetCategoryManagerTab(kind) => {
                if !self.apply_managed_category() {
                    return Effect::Ui(Task::none());
                }
                if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog
                    && manager.kind != kind
                {
                    manager.kind = kind;
                    manager.search.clear();
                    manager.confirming_tag_delete = false;
                    manager.delete_error = None;
                }
            }
            Event::SearchCategories(search) => {
                if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
                    manager.search = search;
                }
            }
            Event::ManageGroup(group) => {
                if !self.apply_managed_category() {
                    return Effect::Ui(Task::none());
                }
                let group = self
                    .inventory
                    .groups
                    .iter()
                    .find(|g| g.id == group.id)
                    .cloned()
                    .unwrap_or(group);
                if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
                    manager.group = Some(group);
                    manager.group_color_error = None;
                    manager.confirming_group_delete = false;
                    manager.delete_error = None;
                }
            }
            Event::ManageTag(tag) => {
                let current = matches!(&self.dialog, Some(Dialog::CategoryManager(manager)) if manager.tag.as_ref()==Some(&tag));
                if !self.apply_managed_category() {
                    return Effect::Ui(Task::none());
                }
                let tag = if current {
                    match &self.dialog {
                        Some(Dialog::CategoryManager(manager)) => {
                            manager.tag.clone().unwrap_or(tag)
                        }
                        _ => tag,
                    }
                } else {
                    tag
                };
                if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
                    manager.tag_name = tag.clone();
                    manager.tag = Some(tag);
                    manager.confirming_tag_delete = false;
                    manager.delete_error = None;
                }
            }
            Event::ConfirmTagDelete(confirming) => {
                if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog
                    && manager.kind == Category::Tag
                    && manager.tag.is_some()
                {
                    manager.confirming_tag_delete = confirming;
                    manager.delete_error = None;
                }
            }
            Event::ConfirmGroupDelete(confirming) => {
                if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog
                    && manager.kind == Category::Group
                    && manager.group.is_some()
                {
                    manager.confirming_group_delete = confirming;
                    manager.delete_error = None;
                }
            }
            Event::DeleteManagedGroup(id) => {
                let armed = matches!(&self.dialog, Some(Dialog::CategoryManager(manager))
                    if manager.kind == Category::Group
                        && manager.confirming_group_delete
                        && manager.group.as_ref().and_then(|group| group.id) == Some(id));
                if armed {
                    let Some(store) = &mut self.store else {
                        return Effect::Ui(Task::none());
                    };
                    let was_selected = self.scope.group().is_some_and(|group| group.id == Some(id));
                    match store.delete_group(id) {
                        Ok(true) => {
                            if was_selected {
                                self.scope = self
                                    .scope
                                    .tag()
                                    .map_or(Scope::All, |tag| Scope::Tag(tag.to_owned()));
                            }
                            self.reload();
                            if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
                                manager.group = self
                                    .inventory
                                    .group_tree()
                                    .first()
                                    .map(|(group, _)| (*group).clone());
                                manager.confirming_group_delete = false;
                                manager.delete_error = None;
                            }
                        }
                        Ok(false) => {
                            if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
                                manager.confirming_group_delete = false;
                                manager.delete_error = Some("只能删除空分组。".into());
                            }
                        }
                        Err(_) => {
                            if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
                                manager.confirming_group_delete = false;
                                manager.delete_error = Some("无法删除分组，请重试。".into());
                            }
                        }
                    }
                }
            }
            Event::DeleteManagedTag(tag) => {
                let armed = matches!(&self.dialog, Some(Dialog::CategoryManager(manager))
                    if manager.kind == Category::Tag && manager.confirming_tag_delete && manager.tag.as_ref() == Some(&tag));
                if armed && let Some(store) = &self.store {
                    match store.delete_tag(&tag) {
                        Ok(()) => {
                            if self.scope.tag() == Some(tag.as_str()) {
                                self.scope = self
                                    .scope
                                    .group()
                                    .map_or(Scope::All, |group| Scope::Group(group.clone()));
                                self.clear_host_selection();
                            }
                            self.reload();
                            if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
                                manager.tag = self.inventory.tags.first().cloned();
                                manager.tag_name = manager.tag.clone().unwrap_or_default();
                                manager.confirming_tag_delete = false;
                                manager.delete_error = None;
                            }
                        }
                        Err(_) => {
                            if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
                                manager.delete_error = Some("无法删除标签，请重试。".into());
                            }
                        }
                    }
                }
            }
            Event::ViewGroupHosts(group) => {
                if !self.apply_managed_category() {
                    return Effect::Ui(Task::none());
                }
                let group = self
                    .inventory
                    .groups
                    .iter()
                    .find(|g| g.id == group.id)
                    .cloned()
                    .unwrap_or(group);
                self.dialog = None;
                self.workspace_page = WorkspacePage::Hosts;
                self.collection = Collection::All;
                self.scope = Scope::Group(group);
                self.search.clear();
                self.clear_host_selection();
            }
            Event::OpenCategory(kind, parent) => {
                if !self.apply_managed_category() {
                    return Effect::Ui(Task::none());
                }
                let manager = match self.dialog.take() {
                    Some(Dialog::CategoryManager(manager)) => Some(manager),
                    _ => None,
                };
                self.dialog = Some(Dialog::Category(CategoryEditor {
                    kind,
                    name: String::new(),
                    parent,
                    color: 0,
                    error: None,
                    manager,
                }));
                return Effect::Ui(widget::operation::focus(widget::Id::new("category-name")));
            }
            Event::EditCategory(name) => match &mut self.dialog {
                Some(Dialog::Category(editor)) => {
                    editor.name = name;
                    editor.error = None;
                }
                Some(Dialog::CategoryManager(manager)) => {
                    manager.edit_error = None;
                    match manager.kind {
                        Category::Group => {
                            if let Some(group) = &mut manager.group {
                                group.name = name;
                            }
                        }
                        Category::Tag => manager.tag_name = name,
                    }
                }
                _ => {}
            },
            Event::GroupParent(parent) => match &mut self.dialog {
                Some(Dialog::Category(editor)) => {
                    editor.parent = parent;
                    editor.error = None;
                }
                Some(Dialog::CategoryManager(manager)) => {
                    if let Some(group) = &mut manager.group {
                        group.parent_id = parent;
                        manager.edit_error = None;
                    }
                }
                _ => {}
            },
            Event::GroupColor(color) => {
                if let Some(Dialog::Category(editor)) = &mut self.dialog {
                    editor.color = color;
                } else {
                    self.set_managed_group_color(color);
                }
            }
            Event::ToggleGroup(id) => {
                let was_collapsed = self.collapsed.contains(&id);
                let expanded = if was_collapsed {
                    self.collapsed.remove(&id);
                    true
                } else {
                    self.collapsed.insert(id);
                    false
                };
                self.animation_frame = Instant::now();
                let animation = self.group_expansion.entry(id).or_insert_with(|| {
                    Animation::new(!was_collapsed)
                        .duration(Duration::from_millis(200))
                        .easing(Easing::EaseOutCubic)
                });
                animation.go_mut(expanded, self.animation_frame);
            }
            Event::ToggleSection(id) => {
                let was_collapsed = self.collapsed_sections.contains(&id);
                let expanded = if was_collapsed {
                    self.collapsed_sections.remove(&id);
                    true
                } else {
                    self.collapsed_sections.insert(id);
                    false
                };
                self.animation_frame = Instant::now();
                let animation = self.section_expansion.entry(id).or_insert_with(|| {
                    Animation::new(!was_collapsed)
                        .duration(Duration::from_millis(200))
                        .easing(Easing::EaseOutCubic)
                });
                animation.go_mut(expanded, self.animation_frame);
            }
            Event::ToggleSections(ids) => {
                let expand_all = ids.iter().all(|id| self.collapsed_sections.contains(id));
                self.animation_frame = Instant::now();
                for id in ids {
                    let was_collapsed = self.collapsed_sections.contains(&id);
                    if expand_all {
                        self.collapsed_sections.remove(&id);
                    } else {
                        self.collapsed_sections.insert(id);
                    }
                    if was_collapsed == expand_all {
                        let animation = self.section_expansion.entry(id).or_insert_with(|| {
                            Animation::new(!was_collapsed)
                                .duration(Duration::from_millis(200))
                                .easing(Easing::EaseOutCubic)
                        });
                        animation.go_mut(expand_all, self.animation_frame);
                    }
                }
            }
            Event::DismissToast => {
                self.error = None;
                self.notice = None;
                self.toast_shown_at = None;
            }
            Event::SetDisplay(display) => {
                if self.display != display {
                    self.clear_host_selection();
                    self.display = display;
                }
            }
            Event::SelectHost(id) => self.select_host(id),
            Event::SetHostSelected(id, selected) => {
                self.selected_host = None;
                if selected {
                    self.check_hosts([id]);
                } else {
                    self.checked_hosts.remove(&id);
                }
                self.set_details_open(false);
            }
            Event::ToggleAllHosts(ids) => {
                if ids.iter().all(|id| self.checked_hosts.contains(id)) {
                    self.clear_host_selection();
                } else {
                    self.selected_host = None;
                    self.check_hosts(ids);
                    self.set_details_open(false);
                }
            }
            Event::ToggleFavorite(id) => {
                self.dialog = None;
                if let Some(host) = self.host(id) {
                    self.set_favorite(&[id], !host.favorite);
                }
            }
            Event::ToggleCheckedFavorites => {
                let ids = self.checked_hosts.iter().copied().collect::<Vec<_>>();
                let favorite = !ids
                    .iter()
                    .all(|id| self.host(*id).is_some_and(|host| host.favorite));
                self.set_favorite(&ids, favorite);
            }
            Event::ClearHostSelection => self.clear_host_selection(),
            Event::SaveCategory => self.save_category(),
            Event::SaveHost => return Effect::Ui(self.save_host()),
            Event::HostSaved(result) => match result {
                Ok(warning) => {
                    self.dialog = None;
                    self.clear_host_selection();
                    self.search.clear();
                    self.reload();
                    if warning.is_some() {
                        self.error = warning;
                    }
                }
                Err(error) => {
                    if let Some(Dialog::Host(editor)) = &mut self.dialog {
                        editor.saving = false;
                        editor.error = Some(error);
                    }
                }
            },
            Event::SelectHostCredential(id) => {
                let choice =
                    id.and_then(|id| self.inventory.credentials.iter().find(|c| c.id == id));
                if let Some(Dialog::Host(editor)) = &mut self.dialog
                    && editor.test.is_none()
                    && !editor.saving
                    && (id.is_none() || choice.is_some())
                {
                    editor.draft.select_credential(choice);
                    editor.result = None;
                    editor.error = None;
                }
            }
            Event::Connect(id) => {
                if matches!(self.dialog, Some(Dialog::HostContext(..))) {
                    self.dialog = None;
                }
                if let Some(request) = self.mcp_connect(id) {
                    return Effect::Connect(request);
                }
            }
            Event::ConnectSplit(id) => {
                self.dialog = None;
                if let Some(request) = self.mcp_connect(id) {
                    return Effect::ConnectSplit(request);
                }
            }
            Event::ConnectSelected => {
                self.dialog = None;
                let mut ids = self.checked_hosts.iter().copied().collect::<Vec<_>>();
                ids.sort_unstable();
                let requests = ids
                    .into_iter()
                    .filter_map(|id| self.mcp_connect(id))
                    .collect::<Vec<_>>();
                if requests.is_empty() {
                    self.error = Some("所选主机都无法打开连接。".into());
                } else {
                    return Effect::ConnectAll(requests);
                }
            }
            Event::OpenHostFiles(id) => {
                self.dialog = None;
                return Effect::OpenFiles(id);
            }
            Event::DuplicateHost(id) => {
                if let Some(host) = self.host(id).cloned() {
                    let mut draft = Draft::edit(&host);
                    draft.id = None;
                    draft.name = crate::i18n::localize(&format!("{} 副本", host.name));
                    draft.credential_name = None;
                    draft.copy_credential_id = host
                        .credential_id
                        .clone()
                        .filter(|_| host.library_credential_id.is_none());
                    draft.clear_password = false;
                    self.cancel_new_host_animation();
                    let startup_editor =
                        widget::text_editor::Content::with_text(&draft.startup_command);
                    let env_editor = widget::text_editor::Content::with_text(&draft.env_vars);
                    self.dialog = Some(Dialog::Host(Box::new(Editor {
                        draft,
                        tab: EditorTab::default(),
                        pending_hop: None,
                        hop_results: Vec::new(),
                        tags_expanded: false,
                        startup_editor,
                        env_editor,
                        test_hover_motion: HoverMotion::default(),
                        error: None,
                        test: None,
                        saving: false,
                        result: None,
                    })));
                    return Effect::Ui(widget::operation::focus(widget::Id::new("host-name")));
                }
            }
            Event::CopyHostSshCommand(id) => {
                self.dialog = None;
                if let Some(host) = self.host(id) {
                    if let Some(command) = ssh_command(host, &self.inventory) {
                        return Effect::Ui(iced::clipboard::write(command));
                    }
                    self.error = Some("此连接链路需要通过 oShell 打开。".into());
                }
            }
            Event::OpenMoveHosts(ids) => {
                if !ids.is_empty() {
                    self.dialog = Some(Dialog::MoveHosts { ids, error: None });
                }
            }
            Event::MoveHostsToGroup(group_id) => {
                let Some(Dialog::MoveHosts { ids, .. }) = &self.dialog else {
                    return Effect::Ui(Task::none());
                };
                let ids = ids.clone();
                let Some(store) = &mut self.store else {
                    return Effect::Ui(Task::none());
                };
                match store.move_hosts_to_group(&ids, group_id) {
                    Ok(()) => {
                        self.dialog = None;
                        self.clear_host_selection();
                        self.reload();
                    }
                    Err(_) => {
                        if let Some(Dialog::MoveHosts { error, .. }) = &mut self.dialog {
                            *error = Some("无法移动主机，请重试。".into());
                        }
                    }
                }
            }
            Event::RequestDeleteHosts(ids) => {
                if !ids.is_empty() {
                    self.dialog = Some(Dialog::DeleteHosts { ids, error: None });
                }
            }
            Event::ConfirmDeleteHosts => {
                let Some(Dialog::DeleteHosts { ids, .. }) = &self.dialog else {
                    return Effect::Ui(Task::none());
                };
                let ids = ids.clone();
                let Some(store) = &mut self.store else {
                    return Effect::Ui(Task::none());
                };
                match store.delete_hosts(&ids) {
                    Ok(_) => {
                        self.dialog = None;
                        self.clear_host_selection();
                        self.reload();
                    }
                    Err(error) => {
                        if let Some(Dialog::DeleteHosts { error: slot, .. }) = &mut self.dialog {
                            *slot = Some(error);
                        }
                    }
                }
            }
            Event::OpenBatchTags(ids) => {
                if !ids.is_empty() {
                    self.dialog = Some(Dialog::BatchTags {
                        ids,
                        tag: String::new(),
                        error: None,
                    });
                    return Effect::Ui(widget::operation::focus(widget::Id::new("batch-tag")));
                }
            }
            Event::BatchTagInput(tag) => {
                if let Some(Dialog::BatchTags {
                    tag: current,
                    error,
                    ..
                }) = &mut self.dialog
                {
                    *current = tag;
                    *error = None;
                }
            }
            Event::ApplyBatchTag => {
                let Some(Dialog::BatchTags { ids, tag, .. }) = &self.dialog else {
                    return Effect::Ui(Task::none());
                };
                let ids = ids.clone();
                let name = tag.trim().to_owned();
                if name.is_empty() {
                    if let Some(Dialog::BatchTags { error, .. }) = &mut self.dialog {
                        *error = Some("请输入标签名称。".into());
                    }
                    return Effect::Ui(Task::none());
                }
                let Some(store) = &mut self.store else {
                    return Effect::Ui(Task::none());
                };
                match store.add_hosts_tag(&ids, &name) {
                    Ok(()) => {
                        self.dialog = None;
                        self.reload();
                    }
                    Err(_) => {
                        if let Some(Dialog::BatchTags { error, .. }) = &mut self.dialog {
                            *error = Some("无法添加标签，请重试。".into());
                        }
                    }
                }
            }
            Event::Test => return Effect::Ui(self.start_test()),
            Event::TestHopFinished(token, index, success) => {
                if let Some(Dialog::Host(editor)) = &mut self.dialog
                    && let Some(test) = &mut editor.test
                    && test.token == token
                    && let Some(result) = editor.hop_results.get_mut(index)
                {
                    *result = Some(success);
                    if success
                        && let Some((_, password)) =
                            test.hop_password.take_if(|(hop, _)| *hop == index)
                        && let Some(Jump::Inline(hop)) = editor.draft.route.jumps.get_mut(index)
                    {
                        hop.password = password;
                    }
                }
            }
            Event::TestPrompt(token, index, prompt) => {
                if let Some(test) = self.editor_test()
                    && test.token == token
                {
                    let prompt = ssh_prompt::Pending::new(prompt);
                    let requires_input = prompt.requires_input();
                    test.prompt = Some(prompt);
                    test.prompt_hop = index;
                    if requires_input {
                        return Effect::Ui(widget::operation::focus(widget::Id::new(
                            TEST_INPUT_ID,
                        )));
                    }
                }
            }
            Event::EditTestPrompt(input) => {
                if let Some(prompt) = self.editor_test().and_then(|test| test.prompt.as_mut()) {
                    prompt.edit(input);
                }
            }
            Event::ConfirmTestPrompt => {
                if let Some(Dialog::Host(editor)) = &mut self.dialog
                    && let Some(test) = &mut editor.test
                    && test
                        .prompt
                        .as_ref()
                        .is_some_and(ssh_prompt::Pending::can_confirm)
                    && let Some(prompt) = test.prompt.take()
                {
                    let password = prompt.password().cloned();
                    if prompt.confirm()
                        && let Some(password) = password
                    {
                        if let Some(index) = test.prompt_hop.take() {
                            test.hop_password = Some((index, password));
                        } else if test.endpoint.auth == Auth::Password
                            && !editor.draft.password.expose().is_empty()
                        {
                            test.corrected_password = Some(password);
                        }
                    }
                }
            }
            Event::CancelTestPrompt => {
                self.cancel_test_prompt();
            }
            Event::TestFinished(token, result) => self.finish_test(token, result),
            event => {
                if let Some(Dialog::Host(editor)) = &mut self.dialog
                    && editor.test.is_none()
                {
                    editor.update(event);
                }
            }
        }
        Effect::Ui(Task::none())
    }

    pub(crate) fn dismiss(&mut self) {
        self.pending_key_input = None;
        self.cancel_new_host_animation();
        if self.cancel_test_prompt() {
            return;
        }
        match &self.dialog {
            Some(Dialog::Host(editor)) if editor.saving => {}
            Some(Dialog::Credential(draft)) if draft.saving => {}
            Some(Dialog::Category(_)) => {
                if let Some(Dialog::Category(editor)) = self.dialog.take() {
                    self.dialog = editor.manager.map(Dialog::CategoryManager);
                }
            }
            Some(Dialog::CategoryManager(_)) => {
                if self.apply_managed_category() {
                    self.dialog = None;
                }
            }
            Some(_) => self.dialog = None,
            None if self.workspace_page == WorkspacePage::Credentials => {}
            None if self.details_open() => self.set_details_open(false),
            None => self.clear_host_selection(),
        }
    }

    fn select_host(&mut self, id: i64) {
        self.checked_hosts.clear();
        self.selected_host = Some(id);
        self.set_details_open(true);
    }

    fn check_hosts(&mut self, ids: impl IntoIterator<Item = i64>) {
        let was_empty = self.checked_hosts.is_empty();
        self.checked_hosts.extend(ids);
        if was_empty && !self.checked_hosts.is_empty() {
            self.animation_frame = Instant::now();
            self.batch_bar_entry = Animation::new(false)
                .duration(Duration::from_millis(280))
                .easing(Easing::EaseOutCubic)
                .go(true, self.animation_frame);
        }
    }

    fn clear_host_selection(&mut self) {
        self.selected_host = None;
        self.checked_hosts.clear();
        self.set_details_open(false);
    }

    fn set_sort(&mut self, preferences: HostPreferences) {
        if self.sort == preferences {
            return;
        }
        self.sort = preferences;
        if let Err(error) = config::save_host_preferences(preferences) {
            self.error = Some(format!("无法保存主机排序设置。{error}"));
        }
    }

    fn order_hosts<'a>(&self, hosts: &mut Vec<&'a Host>) {
        let key = match self.sort.sort {
            HostSortKey::Default if self.collection == Collection::Recent => HostSortKey::Recent,
            HostSortKey::Default => HostSortKey::Name,
            key => key,
        };
        let descending = self.sort.descending;
        let name = |host: &Host| host.name.to_lowercase();
        let name_order = |a: &Host, b: &Host| name(a).cmp(&name(b)).then_with(|| a.id.cmp(&b.id));
        hosts.sort_by(|a, b| {
            if key == HostSortKey::Recent {
                let order = a
                    .last_used_order
                    .is_none()
                    .cmp(&b.last_used_order.is_none())
                    .then_with(|| {
                        let order = a.last_used_order.cmp(&b.last_used_order);
                        if descending { order.reverse() } else { order }
                    });
                return order.then_with(|| name_order(a, b));
            }
            let order = match key {
                HostSortKey::Name | HostSortKey::Default | HostSortKey::Recent => name_order(a, b),
                HostSortKey::Address => a
                    .endpoint
                    .address
                    .to_lowercase()
                    .cmp(&b.endpoint.address.to_lowercase())
                    .then_with(|| a.endpoint.port.cmp(&b.endpoint.port))
                    .then_with(|| a.endpoint.user.cmp(&b.endpoint.user))
                    .then_with(|| a.id.cmp(&b.id)),
                HostSortKey::Status => {
                    fn rank(status: Status) -> u8 {
                        match status {
                            Status::Online => 0,
                            Status::Unknown => 1,
                            Status::Offline => 2,
                        }
                    }
                    rank(a.status)
                        .cmp(&rank(b.status))
                        .then_with(|| name_order(a, b))
                }
            };
            if descending { order.reverse() } else { order }
        });
    }

    fn filtered_hosts(&self) -> Vec<&Host> {
        let filter = self.search.trim().to_lowercase();
        let mut hosts = self
            .inventory
            .hosts
            .iter()
            .filter(|host| self.collection.includes(host))
            .filter(|host| self.scope.matches(&self.inventory, host))
            .filter(|host| {
                filter.is_empty()
                    || [&host.name, &host.endpoint.address, &host.endpoint.user]
                        .into_iter()
                        .chain(host.tags.iter())
                        .any(|value| value.to_lowercase().contains(&filter))
            })
            .collect::<Vec<_>>();
        self.order_hosts(&mut hosts);
        hosts
    }

    fn set_details_open(&mut self, open: bool) {
        if open {
            self.details_host = self.selected_host;
        }
        if self.details_open() != open {
            self.animation_frame = Instant::now();
            self.details_visibility.go_mut(open, self.animation_frame);
        }
    }

    pub(crate) fn details_open(&self) -> bool {
        self.details_visibility.value()
    }

    pub(crate) fn cancel_new_host_animation(&mut self) {
        self.new_host_animation = None;
    }

    fn new_host_elapsed(&self, button: NewHostButton) -> Option<Duration> {
        self.new_host_animation
            .filter(|(pending, _)| *pending == button)
            .map(|(_, started)| self.animation_frame.saturating_duration_since(started))
    }

    pub(super) fn group_expand_progress(&self, id: i64) -> f32 {
        if let Some(animation) = self.group_expansion.get(&id) {
            animation.interpolate(0.0, 1.0, self.animation_frame)
        } else if self.collapsed.contains(&id) {
            0.0
        } else {
            1.0
        }
    }

    pub(super) fn section_expand_progress(&self, id: Option<i64>) -> f32 {
        if let Some(animation) = self.section_expansion.get(&id) {
            animation.interpolate(0.0, 1.0, self.animation_frame)
        } else if self.collapsed_sections.contains(&id) {
            0.0
        } else {
            1.0
        }
    }

    pub(super) fn toast_elapsed(&self) -> Option<Duration> {
        (self.error.is_some() || self.notice.is_some())
            .then_some(self.toast_shown_at)
            .flatten()
            .map(|started| self.animation_frame.saturating_duration_since(started))
    }

    fn sync_toast(&mut self, previous: &(Option<String>, Option<String>)) {
        let changed = self.error != previous.0 || self.notice != previous.1;
        if self.error.is_none() && self.notice.is_none() {
            self.toast_shown_at = None;
        } else if changed || self.toast_shown_at.is_none() {
            self.animation_frame = Instant::now();
            self.toast_shown_at = Some(self.animation_frame);
        }
    }

    pub(crate) fn animations_running(&self) -> bool {
        self.new_host_animation.is_some()
            || self.details_visibility.is_animating(self.animation_frame)
            || self
                .group_expansion
                .values()
                .any(|animation| animation.is_animating(self.animation_frame))
            || self
                .section_expansion
                .values()
                .any(|animation| animation.is_animating(self.animation_frame))
            || (self.toast_shown_at.is_some() && (self.error.is_some() || self.notice.is_some()))
            || (!self.checked_hosts.is_empty()
                && self.batch_bar_entry.is_animating(self.animation_frame))
            || matches!(&self.dialog, Some(Dialog::Host(editor)) if
                editor.test.is_some()
                || (editor.current_test_result().is_none() && editor.test_hover_motion.running(self.animation_frame))
                || editor.current_test_result().is_some_and(|result|
                    self.animation_frame < result.finished + TEST_RESULT_DURATION))
    }

    pub(crate) fn advance_animations(&mut self, at: Instant) {
        self.animation_frame = self.animation_frame.max(at);
        self.group_expansion
            .retain(|_, animation| animation.is_animating(self.animation_frame));
        self.section_expansion
            .retain(|_, animation| animation.is_animating(self.animation_frame));
        if self.toast_shown_at.is_some_and(|started| {
            self.animation_frame.saturating_duration_since(started) >= TOAST_DURATION
        }) {
            self.error = None;
            self.notice = None;
            self.toast_shown_at = None;
        }
        if self.new_host_animation.is_some_and(|(_, start)| {
            self.animation_frame.saturating_duration_since(start) >= NEW_HOST_ANIMATION
        }) {
            self.cancel_new_host_animation();
        }
    }

    fn show_popup(&mut self, dialog: Dialog) -> Effect {
        use iced::advanced::widget::{operate, operation::focusable::unfocus};

        self.dialog = Some(dialog);
        Effect::Ui(operate(unfocus()))
    }

    pub(crate) fn record(&mut self, request: &Request, result: ConnectionResult) {
        let previous = (self.error.clone(), self.notice.clone());
        // A superseded, deleted or edited endpoint must not be attributed to
        // a different host. Concurrent sessions to the same endpoint remain distinct.
        if matches!(result, ConnectionResult::Connected) {
            if self
                .host(request.saved_host())
                .is_none_or(|h| h.endpoint != request.endpoint)
            {
                return;
            }
            self.active_session_attempts
                .insert(request.saved_connection());
        }
        self.record_connection(Some(request.saved), result, true);
        self.sync_toast(&previous);
    }

    pub(crate) fn record_session_end(&mut self, request: &Request) {
        let (id, attempt) = request.saved_connection();
        if self.active_session_attempts.remove(&(id, attempt)) {
            if let Some(store) = &self.store {
                let _ = store.record_ssh_end(id, attempt);
            }
            self.reload();
        }
    }
    pub(crate) fn host_system(&self, id: i64) -> HostSystem {
        self.host(id)
            .map_or(HostSystem::Unknown, |h| h.options.system)
    }

    pub(crate) fn remember_host_hardware(
        &mut self,
        saved: (i64, i64),
        system: HostSystem,
        hardware: HostHardware,
    ) {
        if self.store.as_ref().is_some_and(|store| {
            store
                .remember_host_hardware(saved.0, saved.1, system, hardware)
                .unwrap_or(false)
        }) {
            self.reload();
        }
    }

    fn record_connection(
        &mut self,
        saved: Option<(i64, i64)>,
        result: ConnectionResult,
        record_recent: bool,
    ) -> Option<(Status, Option<String>)> {
        let (status, error) = match result {
            ConnectionResult::Connected => (Status::Online, None),
            ConnectionResult::Failed(error) => (Status::Offline, Some(error)),
            ConnectionResult::Cancelled => return None,
        };
        if let Some((id, attempt)) = saved {
            if status == Status::Online && record_recent {
                if let Some(store) = &self.store {
                    match store.record_ssh_login(id, attempt) {
                        Ok(()) => self.reload(),
                        Err(error) => self.error = Some(format!("无法保存最近使用记录。{error}")),
                    }
                }
            } else {
                self.record_host_status(id, attempt, status);
            }
        }
        Some((status, error))
    }

    fn host(&self, id: i64) -> Option<&Host> {
        self.inventory.hosts.iter().find(|host| host.id == id)
    }

    pub(crate) fn host_name(&self, id: i64) -> Option<String> {
        self.host(id).map(|host| host.name.clone())
    }

    fn set_favorite(&mut self, ids: &[i64], favorite: bool) {
        let Some(store) = self.store.as_mut().filter(|_| !ids.is_empty()) else {
            return;
        };
        match store.set_favorite(ids, favorite) {
            Ok(()) => self.reload(),
            Err(error) => self.error = Some(format!("无法保存主机收藏。{error}")),
        }
    }

    fn apply_host_tags(&mut self) {
        let (Some(Dialog::HostTags(editor)), Some(store)) = (&mut self.dialog, &mut self.store)
        else {
            return;
        };
        if editor.selected == editor.initial {
            return;
        }
        let added = editor
            .selected
            .difference(&editor.initial)
            .map(String::as_str);
        let removed = editor
            .initial
            .difference(&editor.selected)
            .map(String::as_str);
        match store.update_host_tags(editor.host_id, added, removed) {
            Ok(()) => {
                self.dialog = None;
                self.reload();
            }
            Err(error) => editor.error = Some(format!("无法保存标签。{error}")),
        }
    }

    fn open_host_editor(&mut self, id: Option<i64>, focus: &'static str) -> Task<Message> {
        let draft = match id {
            Some(id) => {
                let Some(host) = self.host(id) else {
                    return Task::none();
                };
                Draft::edit(host)
            }
            None => {
                let group = self.scope.group().cloned().unwrap_or_else(Group::ungrouped);
                let tag = self.scope.tag();
                Draft::new(group, tag)
            }
        };
        let startup_editor = widget::text_editor::Content::with_text(&draft.startup_command);
        let env_editor = widget::text_editor::Content::with_text(&draft.env_vars);
        self.dialog = Some(Dialog::Host(Box::new(Editor {
            draft,
            tab: EditorTab::default(),
            pending_hop: None,
            hop_results: Vec::new(),
            tags_expanded: false,
            startup_editor,
            env_editor,
            test_hover_motion: HoverMotion::default(),
            error: None,
            test: None,
            saving: false,
            result: None,
        })));
        widget::operation::focus(widget::Id::new(focus))
    }

    fn record_host_status(&mut self, id: i64, attempt: i64, status: Status) {
        if let Some(store) = &self.store {
            match store.record_attempt(id, attempt, status) {
                Ok(()) => self.reload(),
                Err(error) => self.error = Some(format!("无法保存主机状态。{error}")),
            }
        }
    }

    fn probe_saved_host(&mut self, id: i64) -> Task<Message> {
        self.dialog = None;
        if self.probing_hosts.contains(&id) {
            return Task::none();
        }
        let Some(host) = self.host(id) else {
            return Task::none();
        };
        if host.has_route() {
            self.error = Some("请通过连接测试检查使用 SSH 跳板或代理的主机。".into());
            return Task::none();
        }
        let endpoint = host.endpoint.clone();
        let credential = host.credential_id.clone();
        let Some((_, attempt)) = self.start_attempt(id, &endpoint, credential.as_deref()) else {
            return Task::none();
        };
        self.probing_hosts.insert(id);
        Task::perform(
            probe_host_status(StatusProbe {
                id,
                attempt,
                address: endpoint.address,
                port: endpoint.port,
            }),
            |result| Message(Event::HostStatusProbed(result)),
        )
    }

    fn refresh_host_status(&mut self) -> Task<Message> {
        self.dialog = None;
        let Some(store) = self.store.as_ref().filter(|_| !self.refreshing_host_status) else {
            return Task::none();
        };
        let probes = match store.start_status_refresh() {
            Ok(probes) if probes.is_empty() => return Task::none(),
            Ok(probes) => probes,
            Err(error) => {
                self.error = Some(format!("无法刷新主机状态。{error}"));
                return Task::none();
            }
        };
        self.refreshing_host_status = true;
        Task::perform(probe_host_statuses(probes), |results| {
            Message(Event::HostStatusesRefreshed(results))
        })
    }

    pub(crate) fn reload(&mut self) {
        if let Some(store) = &self.store {
            match store.read() {
                Ok(inventory) => {
                    self.inventory = inventory;
                    self.error = None;
                    if self.workspace_page == WorkspacePage::Hosts {
                        self.checked_hosts.retain(|id| {
                            self.inventory
                                .hosts
                                .iter()
                                .any(|host| host.id == *id && self.collection.includes(host))
                        });
                        if self.selected_host.is_some_and(|id| {
                            !self
                                .host(id)
                                .is_some_and(|host| self.collection.includes(host))
                        }) {
                            self.selected_host = None;
                            self.set_details_open(false);
                        }
                    }
                }
                Err(error) => self.error = Some(format!("无法读取主机库。{error}")),
            }
        }
    }

    fn start_attempt(
        &mut self,
        id: i64,
        endpoint: &Endpoint,
        credential: Option<&str>,
    ) -> Option<(i64, i64)> {
        match self.store.as_ref()?.start_attempt(id, endpoint, credential) {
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

    fn editor_test(&mut self) -> Option<&mut EditorTest> {
        match &mut self.dialog {
            Some(Dialog::Host(editor)) => editor.test.as_mut(),
            _ => None,
        }
    }

    fn cancel_test_prompt(&mut self) -> bool {
        if let Some(Dialog::Host(editor)) = &mut self.dialog
            && editor
                .test
                .as_ref()
                .is_some_and(|test| test.prompt.is_some())
        {
            editor.test = None;
            return true;
        }
        false
    }

    fn finish_test(&mut self, token: u64, result: ConnectionResult) {
        let Some(Dialog::Host(editor)) = &mut self.dialog else {
            return;
        };
        let Some(test) = editor.test.take_if(|test| test.token == token) else {
            return;
        };
        let finished = Instant::now();
        let outcome = self.record_connection(test.saved, result, false);
        if let Some(Dialog::Host(editor)) = &mut self.dialog {
            if matches!(outcome, Some((Status::Online, _)))
                && let Some(password) = test.corrected_password
            {
                // A corrected password belongs to this form, not every host
                // that references the shared library entry.
                editor.draft.select_credential(None);
                editor.draft.password = password;
            }
            editor.result = outcome.map(|(status, error)| TestResult {
                endpoint: test.endpoint,
                status,
                error,
                finished,
            });
        }
        self.animation_frame = finished;
    }

    fn library_secret(&self, id: Option<i64>) -> Option<String> {
        self.inventory
            .credentials
            .iter()
            .find(|record| Some(record.id) == id)?
            .secret_id
            .clone()
    }

    fn start_test(&mut self) -> Task<Message> {
        let Some(Dialog::Host(editor)) = &mut self.dialog else {
            return Task::none();
        };
        if editor.test.is_some() {
            return Task::none();
        }
        editor.reset_test();
        editor.test_hover_motion = HoverMotion::default();
        let options = match editor.draft.options() {
            Ok(options) => options,
            Err(reason) => {
                editor.error = Some(reason.to_owned());
                return Task::none();
            }
        };
        let Some(endpoint) = editor.endpoint() else {
            return Task::none();
        };
        let prepared = match editor.draft.route.prepare(options) {
            Ok(prepared) => prepared,
            Err(reason) => {
                editor.error = Some(reason.into());
                return Task::none();
            }
        };
        let route = match resolve_route(
            &self.inventory,
            editor.draft.id,
            &endpoint,
            &prepared.ids,
            &prepared.options,
        ) {
            Ok(route) => route,
            Err(reason) => {
                editor.error = Some(reason.into());
                return Task::none();
            }
        };
        let hop_count = route.hops.len();
        let uses_draft_route_secrets = prepared
            .secrets
            .hops
            .iter()
            .flatten()
            .any(|(password, key)| !password.expose().is_empty() || key.is_some())
            || !prepared.secrets.proxy.expose().is_empty();
        self.next_test += 1;
        let token = self.next_test;
        let id = editor.draft.id;
        let library_id = editor.draft.library_credential_id;
        let supplied = (matches!(endpoint.auth, Auth::Password | Auth::IdentityFile)
            && !editor.draft.password.expose().is_empty())
        .then(|| editor.draft.password.clone());
        let reuse = supplied.is_none() && (!editor.draft.clear_password || library_id.is_some());
        let draft_key = editor.draft.private_key.clone();
        let copied_credential =
            if library_id.is_none() && supplied.is_none() && !editor.draft.clear_password {
                editor.draft.copy_credential_id.clone()
            } else {
                None
            };
        let library_secret = self.library_secret(library_id);
        let matching = id.and_then(|id| self.host(id)).filter(|host| {
            host.endpoint == endpoint && reuse && host.library_credential_id == library_id
        });
        let saved_credential = matching.and_then(|host| host.credential_id.clone());
        let saved = matching
            .filter(|host| {
                !uses_draft_route_secrets
                    && host.jump_ids == prepared.ids
                    && host.options.inline_hops == prepared.options.inline_hops
                    && host.options.proxy == prepared.options.proxy
            })
            .map(|host| host.id)
            .and_then(|id| self.start_attempt(id, &endpoint, saved_credential.as_deref()));
        let credential = if let Some(password) = supplied {
            Source::Supplied(password)
        } else {
            library_secret
                .or(saved_credential)
                .or(copied_credential)
                .map_or(Source::Prompt, Source::Saved)
        };
        let tested = endpoint.clone();
        let (task, handle) = Task::run(
            iced::stream::channel(1, async move |mut updates| {
                let result = match ConnectionTest::open(
                    &endpoint,
                    &route,
                    credential,
                    draft_key.as_ref(),
                    &prepared.secrets,
                    &prepared.options,
                ) {
                    Ok(mut test) => loop {
                        match test.next().await {
                            TestUpdate::Prompt(index, prompt) => {
                                if updates
                                    .send(Event::TestPrompt(token, index, prompt))
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            TestUpdate::Hop(index, success) => {
                                if updates
                                    .send(Event::TestHopFinished(token, index, success))
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            TestUpdate::Finished(result) => break result,
                        }
                    },
                    Err(error) => {
                        ConnectionResult::Failed(format!("无法启动系统 OpenSSH。{error}"))
                    }
                };
                let _ = updates.send(Event::TestFinished(token, result)).await;
            }),
            Message,
        )
        .abortable();
        self.animation_frame = Instant::now();
        let mut reveal_route = false;
        if let Some(Dialog::Host(editor)) = &mut self.dialog {
            editor.hop_results = vec![None; hop_count];
            reveal_route = hop_count != 0 && editor.tab != EditorTab::Route;
            if reveal_route {
                editor.tab = EditorTab::Route;
            }
            editor.test = Some(EditorTest {
                token,
                endpoint: tested,
                saved,
                started: self.animation_frame,
                prompt: None,
                prompt_hop: None,
                hop_password: None,
                corrected_password: None,
                _task: handle.abort_on_drop(),
            });
        }
        if reveal_route {
            Task::batch([
                widget::operation::snap_to(
                    HOST_EDITOR_SCROLL,
                    widget::operation::RelativeOffset::START,
                ),
                task,
            ])
        } else {
            task
        }
    }

    pub(crate) fn remember_host_system(&mut self, saved: (i64, i64), system: HostSystem) {
        let (id, attempt) = saved;
        if system == HostSystem::Unknown {
            return;
        }
        if self.store.as_ref().is_some_and(|store| {
            store
                .remember_host_system(id, attempt, system)
                .unwrap_or(false)
        }) {
            self.reload();
        }
    }

    fn apply_managed_category(&mut self) -> bool {
        let Some(Dialog::CategoryManager(manager)) = &self.dialog else {
            return true;
        };
        let mut result = Ok(());
        let mut new_scope = None;
        let mut new_group = None;
        let mut new_tag = None;
        if let Some(store) = &self.store {
            match manager.kind {
                Category::Group => {
                    if let Some(draft) = &manager.group
                        && let Some(id) = draft.id
                        && let Some(old) = self.inventory.groups.iter().find(|g| g.id == Some(id))
                    {
                        let name = draft.name.trim();
                        if !valid_name(name) || name == Group::ungrouped().name {
                            result = Err("请输入有效的分组名称（1–40 个字符）。");
                        } else if self
                            .inventory
                            .groups
                            .iter()
                            .any(|g| g.id != Some(id) && g.name.eq_ignore_ascii_case(name))
                        {
                            result = Err("该分组名称已存在。");
                        } else if name != old.name || draft.parent_id != old.parent_id {
                            if store
                                .update_group(id, name, draft.parent_id)
                                .unwrap_or(false)
                            {
                                let mut saved = draft.clone();
                                saved.name = name.to_owned();
                                if self.scope.group().is_some_and(|g| g.id == Some(id)) {
                                    new_scope =
                                        Some(self.scope.select(Scope::Group(saved.clone())));
                                }
                                new_group = Some(saved);
                            } else {
                                result = Err("无法保存分组：请检查上级分组及名称。");
                            }
                        }
                    }
                }
                Category::Tag => {
                    if let Some(old) = &manager.tag {
                        let name = manager.tag_name.trim();
                        if !valid_name(name) {
                            result = Err("请输入有效的标签名称（1–40 个字符）。");
                        } else if self
                            .inventory
                            .tags
                            .iter()
                            .any(|tag| tag != old && tag.eq_ignore_ascii_case(name))
                        {
                            result = Err("该标签名称已存在。");
                        } else if name != old {
                            if store.rename_tag(old, name).unwrap_or(false) {
                                if self.scope.tag() == Some(old.as_str()) {
                                    new_scope =
                                        Some(self.scope.select(Scope::Tag(name.to_owned())));
                                }
                                new_tag = Some(name.to_owned());
                            } else {
                                result = Err("无法保存标签名称，请重试。");
                            }
                        }
                    }
                }
            }
        }
        if let Some(Dialog::CategoryManager(manager)) = &mut self.dialog {
            manager.edit_error = result.err().map(str::to_owned);
            if let Some(group) = new_group.as_ref() {
                manager.group = Some(group.clone());
            }
            if let Some(tag) = new_tag.as_ref() {
                manager.tag = Some(tag.clone());
                manager.tag_name = tag.clone();
            }
        }
        if let Some(scope) = new_scope {
            self.scope = scope;
        }
        if new_group.is_some() || new_tag.is_some() {
            self.reload();
        }
        result.is_ok()
    }

    fn set_managed_group_color(&mut self, color: u8) {
        let Some(Dialog::CategoryManager(manager)) = &mut self.dialog else {
            return;
        };
        if manager.kind != Category::Group {
            return;
        }
        let Some(group) = manager.group.as_mut() else {
            return;
        };
        let Some(id) = group.id else {
            return;
        };
        if group.color == color {
            return;
        }
        match self
            .store
            .as_ref()
            .map(|store| store.set_group_color(id, color))
        {
            Some(Ok(true)) => {
                group.color = color;
                manager.group_color_error = None;
                if self.scope.group().is_some_and(|g| g.id == Some(id)) {
                    if let Some(mut current) = self.scope.group().cloned() {
                        current.color = color;
                        self.scope = self.scope.select(Scope::Group(current));
                    }
                }
                self.reload();
            }
            _ => manager.group_color_error = Some("无法保存分组颜色，请重试。".into()),
        }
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
            Category::Group => store
                .create_group(name, editor.parent, editor.color)
                .map(Scope::Group),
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
                if let Scope::Group(group) = &scope {
                    for id in self.inventory.ancestors(group).filter_map(|entry| entry.id) {
                        self.collapsed.remove(&id);
                        self.group_expansion.remove(&id);
                    }
                }
                let manager = editor.manager.take();
                if let Some(mut manager) = manager {
                    manager.search.clear();
                    manager.edit_error = None;
                    manager.delete_error = None;
                    manager.group_color_error = None;
                    manager.confirming_group_delete = false;
                    manager.confirming_tag_delete = false;
                    match scope {
                        Scope::Group(group) => {
                            manager.kind = Category::Group;
                            manager.group = Some(group);
                        }
                        Scope::Tag(tag) => {
                            manager.kind = Category::Tag;
                            manager.tag_name = tag.clone();
                            manager.tag = Some(tag);
                        }
                        _ => {}
                    }
                    self.dialog = Some(Dialog::CategoryManager(manager));
                } else {
                    self.dialog = None;
                    self.scope = self.scope.select(scope);
                    self.clear_host_selection();
                    self.search.clear();
                }
                self.reload();
            }
            Err(error) => editor.error = Some(format!("保存失败。{error}")),
        }
    }

    fn save_credential(&mut self) -> Task<Message> {
        let Some(Dialog::Credential(draft)) = &mut self.dialog else {
            return Task::none();
        };
        if self.store.is_none() {
            draft.error = self.error.clone();
            return Task::none();
        }
        let (name, input) = match draft.validated_input() {
            Ok(input) => input,
            Err(error) => {
                draft.error = Some(error.to_owned());
                return Task::none();
            }
        };
        let username = draft.username.trim().to_owned();
        draft.saving = true;
        draft.error = None;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let store =
                        Store::open().map_err(|error| format!("无法打开主机库。{error}"))?;
                    commit_credential(&store, &name, &username, input)
                })
                .await
                .unwrap_or_else(|_| Err("凭证保存任务异常退出。".to_owned()))
            },
            |result| Message(Event::CredentialSaved(result)),
        )
    }

    fn save_host(&mut self) -> Task<Message> {
        let (Some(_), Some(Dialog::Host(editor))) = (&self.store, &mut self.dialog) else {
            return Task::none();
        };
        if editor.test.is_some() || (!editor.draft.new_tag.trim().is_empty() && !editor.add_tag()) {
            return Task::none();
        }
        let prepared = match editor
            .draft
            .options()
            .and_then(|options| editor.draft.route.prepare(options))
        {
            Ok(prepared) => prepared,
            Err(reason) => {
                editor.error = Some(reason.to_owned());
                return Task::none();
            }
        };
        let Some(endpoint) = editor.endpoint() else {
            return Task::none();
        };
        if let Err(reason) = resolve_route(
            &self.inventory,
            editor.draft.id,
            &endpoint,
            &prepared.ids,
            &prepared.options,
        ) {
            editor.error = Some(reason.into());
            return Task::none();
        }
        if let Err(reason) = editor.draft.reusable_name() {
            editor.error = Some(reason.to_owned());
            return Task::none();
        }
        if endpoint.auth == Auth::Password {
            let saved_on_host = editor
                .draft
                .id
                .and_then(|id| self.inventory.hosts.iter().find(|host| host.id == id))
                .is_some_and(|host| {
                    host.library_credential_id.is_none()
                        && host.credential_id.is_some()
                        && host.endpoint == endpoint
                });
            let has_password = editor.draft.library_credential_id.is_some()
                || !editor.draft.password.expose().is_empty()
                || (!editor.draft.clear_password
                    && (saved_on_host || editor.draft.copy_credential_id.is_some()));
            if !has_password {
                editor.error = Some("请输入密码；无密码可选择直连。".to_owned());
                return Task::none();
            }
        }
        let status = editor.current_test_result().map(|result| result.status);
        let draft = editor.draft.clone();
        editor.saving = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || commit_host(draft, endpoint, status))
                    .await
                    .unwrap_or_else(|_| Err("主机保存任务异常退出。".to_owned()))
            },
            |result| Message(Event::HostSaved(result)),
        )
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

    pub(crate) fn mcp_hosts(&self) -> Vec<super::mcp::Host> {
        self.inventory
            .hosts
            .iter()
            .map(|host| super::mcp::Host {
                id: host.id,
                name: host.name.chars().take(128).collect(),
                review: self.mcp_review(host.id),
                connected: false,
            })
            .collect()
    }

    pub(crate) fn mcp_target(&self, id: i64) -> Option<(&Endpoint, Route)> {
        let host = self.host(id)?;
        let route = resolve_route(
            &self.inventory,
            Some(id),
            &host.endpoint,
            &host.jump_ids,
            &host.options,
        )
        .ok()?;
        Some((&host.endpoint, route))
    }

    pub(crate) fn mcp_review(&self, id: i64) -> Option<String> {
        let host = self.host(id)?;
        let route = resolve_route(
            &self.inventory,
            Some(id),
            &host.endpoint,
            &host.jump_ids,
            &host.options,
        )
        .ok()?;
        let mut path: Vec<String> = route
            .hops
            .iter()
            .map(|hop| {
                format!(
                    "{}@[{}]:{}",
                    hop.endpoint.user, hop.endpoint.address, hop.endpoint.port
                )
            })
            .collect();
        if let Some(proxy) = route.proxy {
            path.push(format!("{} [{}]:{}", proxy.kind, proxy.address, proxy.port));
        }
        path.push(format!(
            "{}@[{}]:{}",
            host.endpoint.user, host.endpoint.address, host.endpoint.port
        ));
        Some(format!("{} · {}", host.name, path.join(" → ")))
    }

    pub(crate) fn mcp_connect(&mut self, id: i64) -> Option<Box<Request>> {
        let host = self.host(id)?.clone();
        let route = match resolve_route(
            &self.inventory,
            Some(id),
            &host.endpoint,
            &host.jump_ids,
            &host.options,
        ) {
            Ok(hops) => hops,
            Err(reason) => {
                self.error = Some(reason.into());
                return None;
            }
        };
        let saved = self.start_attempt(id, &host.endpoint, host.credential_id.as_deref())?;
        Some(Box::new(Request {
            endpoint: host.endpoint,
            route,
            options: host.options,
            title: host.name,
            credential: host.credential_id.map_or(Source::Prompt, Source::Saved),
            saved,
        }))
    }

    pub(crate) fn sftp_details(&self, id: i64) -> Option<(Endpoint, Route, Source, String)> {
        let host = self.host(id)?;
        let route = resolve_route(
            &self.inventory,
            Some(id),
            &host.endpoint,
            &host.jump_ids,
            &host.options,
        )
        .ok()?;
        let credential = host
            .credential_id
            .clone()
            .map_or(Source::Prompt, Source::Saved);
        Some((host.endpoint.clone(), route, credential, host.name.clone()))
    }

    pub(crate) fn note_host_id(&self, id: i64) -> Option<&str> {
        self.host(id).map(|host| host.stable_id.as_str())
    }

    pub(crate) fn note_hosts(&self) -> impl Iterator<Item = (&str, &str)> {
        self.inventory
            .hosts
            .iter()
            .map(|host| (host.stable_id.as_str(), host.name.as_str()))
    }

    pub(crate) fn file_hosts(&self) -> impl Iterator<Item = (i64, &str)> {
        self.inventory
            .hosts
            .iter()
            .map(|host| (host.id, host.name.as_str()))
    }

    pub(crate) fn view(&self, status_elapsed: f32) -> Element<'_, Message> {
        self.page(status_elapsed)
    }
}

async fn probe_host_statuses(probes: Vec<StatusProbe>) -> Vec<(i64, i64, Status)> {
    stream::iter(probes)
        .map(probe_host_status)
        .buffer_unordered(16)
        .collect()
        .await
}

async fn probe_host_status(probe: StatusProbe) -> (i64, i64, Status) {
    let connect = tokio::net::TcpStream::connect((probe.address.as_str(), probe.port));
    let status = match tokio::time::timeout(Duration::from_secs(3), connect).await {
        Ok(Ok(_)) => Status::Online,
        _ => Status::Offline,
    };
    (probe.id, probe.attempt, status)
}

fn import_hosts_from_file() -> Result<Option<String>, String> {
    let Some(path) = crate::system::file_dialog::choose_import_file()? else {
        return Ok(None);
    };
    let metadata = std::fs::metadata(&path).map_err(|_| "无法读取所选主机文件。".to_owned())?;
    if !metadata.is_file() {
        return Err("请选择普通 JSON 文件。".into());
    }
    if metadata.len() > 8 * 1024 * 1024 {
        return Err("主机导入文件超过 8 MB 限制。".into());
    }
    let data = std::fs::read(&path).map_err(|_| "无法读取所选主机文件。".to_owned())?;
    let mut store = Store::open().map_err(|error| format!("无法打开主机库。{error}"))?;
    let (added, skipped) = crate::system::storage::hosts::archive::import_json(&mut store, &data)?;
    Ok(Some(format!(
        "已导入 {added} 台主机，跳过 {skipped} 台已存在主机。"
    )))
}

fn import_ssh_config() -> Result<Option<String>, String> {
    let mut store = Store::open().map_err(|error| format!("无法打开主机库。{error}"))?;
    let (added, skipped) = crate::system::storage::hosts::ssh_config::import_default(&mut store)?;
    Ok(Some(format!(
        "已从 SSH 配置导入 {added} 台主机，跳过 {skipped} 台已存在主机。"
    )))
}

fn export_hosts_to_file(json: &str) -> Result<Option<String>, String> {
    let Some(path) = crate::system::file_dialog::choose_export_file()? else {
        return Ok(None);
    };
    std::fs::write(&path, format!("{json}\n"))
        .map_err(|error| format!("无法写入主机导出文件。{error}"))?;
    Ok(Some(format!("已导出到 {}", path.display())))
}

fn save_keyring_secret(secret: &Secret) -> Result<String, String> {
    let id = Uuid::new_v4().to_string();
    credentials::save(&id, secret)
        .map_err(|_| "无法保存到系统凭据库，请检查系统凭据服务。".to_owned())?;
    Ok(id)
}

fn copy_detail_field(
    host: &Host,
    inventory: &Inventory,
    field: DetailCopy,
) -> Result<String, String> {
    match field {
        DetailCopy::Address => Ok(host.endpoint.address.clone()),
        DetailCopy::Port => Ok(host.endpoint.port.to_string()),
        DetailCopy::User => {
            if host.endpoint.user.is_empty() {
                Err("该主机未设置用户名，使用系统默认用户。".into())
            } else {
                Ok(host.endpoint.user.clone())
            }
        }
        DetailCopy::Password => {
            if host.endpoint.auth != Auth::Password {
                return Err("该主机不使用密码认证。".into());
            }
            let credential_id = host.credential_id.clone().or_else(|| {
                host.library_credential_id.and_then(|id| {
                    inventory
                        .credentials
                        .iter()
                        .find(|c| c.id == id)
                        .and_then(|c| c.secret_id.clone())
                })
            });
            let Some(id) = credential_id else {
                return Err("该主机未保存密码。".into());
            };
            match credentials::saved(&id) {
                Ok(Some(secret)) if !secret.expose().is_empty() => Ok(secret.expose().to_owned()),
                Ok(_) => Err("该主机未保存密码。".into()),
                Err(_) => Err("无法读取保存的主机密码。".into()),
            }
        }
    }
}

fn copy_host_info(host: &Host, inventory: &Inventory) -> Result<String, String> {
    let credential_id = host.credential_id.clone().or_else(|| {
        host.library_credential_id.and_then(|credential_id| {
            inventory
                .credentials
                .iter()
                .find(|credential| credential.id == credential_id)
                .and_then(|credential| credential.secret_id.clone())
        })
    });
    let password = match credential_id {
        Some(id) => Source::Saved(id)
            .resolve()
            .map_err(|_| "无法读取保存的主机密码。".to_owned())?
            .map(|secret| secret.expose().to_owned())
            .unwrap_or_default(),
        None => String::new(),
    };
    Ok(host_info(host, &password))
}

fn clean_new_keyring_secret(id: Option<&str>, mut message: String) -> String {
    if id.is_some_and(|id| credentials::remove(id).is_err()) {
        message.push_str(" 无法清理新写入的系统凭据。");
    }
    message
}

fn commit_credential(
    store: &Store,
    name: &str,
    username: &str,
    input: CredentialInput,
) -> Result<SavedCredential, String> {
    let mut pending = None;
    let (secret_id, key_path) = match input {
        CredentialInput::Password(password) => (Some(save_keyring_secret(&password)?), None),
        CredentialInput::SshKey(key, passphrase) => {
            let identity = identity::save(&key)
                .map_err(|_| "无法安全保存私钥，请检查系统凭据库。".to_owned())?;
            let path = identity.marker();
            pending = Some(identity);
            (
                passphrase.as_ref().map(save_keyring_secret).transpose()?,
                Some(path),
            )
        }
    };
    let id = store
        .create_credential(CredentialRecord {
            name,
            username,
            key_path: key_path.as_deref(),
            secret_id: secret_id.as_deref(),
        })
        .map_err(|_| clean_new_keyring_secret(secret_id.as_deref(), "保存凭证失败。".to_owned()))?;
    if let Some(pending) = pending {
        pending.retain();
    }
    Ok(SavedCredential {
        id,
        name: name.to_owned(),
        username: username.to_owned(),
        key_path,
        secret_id,
    })
}

fn commit_host(
    draft: Draft,
    endpoint: Endpoint,
    status: Option<Status>,
) -> Result<Option<String>, String> {
    let mut store = Store::open().map_err(|error| format!("无法打开主机库。{error}"))?;
    commit_host_to(&mut store, draft, endpoint, status)
}

fn commit_host_to(
    store: &mut Store,
    draft: Draft,
    endpoint: Endpoint,
    status: Option<Status>,
) -> Result<Option<String>, String> {
    let library_name = draft.reusable_name().map_err(str::to_owned)?;
    let mut prepared = draft
        .route
        .prepare(draft.options()?)
        .map_err(str::to_owned)?;
    let route_credentials = prepared.persist()?;
    let mut endpoint = endpoint;
    let pending = draft
        .private_key
        .as_ref()
        .filter(|_| endpoint.auth == Auth::IdentityFile && draft.library_credential_id.is_none())
        .map(identity::save)
        .transpose()
        .map_err(|_| "无法安全保存私钥，请检查系统凭据库。".to_owned())?;
    if let Some(key) = &pending {
        endpoint.key_path = key.marker();
    }
    let secret_id = (draft.library_credential_id.is_none()
        && matches!(endpoint.auth, Auth::Password | Auth::IdentityFile)
        && !draft.password.expose().is_empty())
    .then(|| save_keyring_secret(&draft.password))
    .transpose()?;
    let copied_secret = (draft.library_credential_id.is_none()
        && draft.password.expose().is_empty()
        && !draft.clear_password
        && matches!(endpoint.auth, Auth::Password | Auth::IdentityFile))
    .then(|| draft.copy_credential_id.clone())
    .flatten();
    let credential = secret_id.as_deref().or(copied_secret.as_deref());
    let mut update = draft.storage_update();
    update.jump_ids = &prepared.ids;
    update.options = prepared.options;
    update.new_library_credential = library_name.map(|name| CredentialRecord {
        name,
        username: &endpoint.user,
        key_path: (endpoint.auth == Auth::IdentityFile).then_some(endpoint.key_path.as_str()),
        secret_id: credential,
    });
    match store.save(update, &endpoint, status, credential) {
        Ok(removed) => {
            route_credentials.retain();
            if let Some(pending) = pending {
                pending.retain();
            }
            Ok(removed
                .filter(|id| credentials::remove(id).is_err())
                .map(|_| "主机已保存，旧系统凭据清理失败。".to_owned()))
        }
        Err(_) => Err(clean_new_keyring_secret(
            secret_id.as_deref(),
            "保存主机失败，请检查主机信息及所选凭证。".to_owned(),
        )),
    }
}

fn resolve_route(
    inventory: &Inventory,
    target_id: Option<i64>,
    target: &Endpoint,
    ids: &[i64],
    options: &HostOptions,
) -> Result<Route, &'static str> {
    if !options.valid_route(ids.len()) {
        return Err("连接链路配置无效。");
    }
    if (!ids.is_empty() || !options.inline_hops.is_empty() || options.proxy.is_some())
        && !validate_jump_destination(target)
    {
        return Err("跳板链路目标需使用不带区域后缀的 IP 或域名，以及普通 SSH 用户名。");
    }
    let socket = |ep: &Endpoint| {
        (
            ep.address
                .parse::<std::net::IpAddr>()
                .map(|ip| ip.to_string())
                .unwrap_or_else(|_| ep.address.trim_end_matches('.').to_ascii_lowercase()),
            ep.port,
        )
    };
    let mut seen = HashSet::from([socket(target)]);
    let mut hops = Vec::new();
    for id in ids {
        let hop = inventory
            .hosts
            .iter()
            .find(|host| host.id == *id)
            .ok_or("保存的跳板已不可用，请重新配置。")?;
        if Some(*id) == target_id {
            return Err("连接链路不能重复使用目标或同一跳板。");
        }
        if hop.has_route() || hop.endpoint.auth == Auth::Password || !validate_hop(&hop.endpoint) {
            return Err("请使用未配置跳板的主机作为中转，且采用默认密钥、私钥文件或 SSH Agent。");
        }
        hops.push(Hop {
            endpoint: hop.endpoint.clone(),
            inline: false,
            secret_id: None,
        });
    }
    for entry in &options.inline_hops {
        hops.insert(entry.position, entry.hop.clone());
    }
    if hops.iter().any(|hop| !seen.insert(socket(&hop.endpoint))) {
        return Err("连接链路不能重复使用目标或同一跳板。");
    }
    Ok(Route {
        hops,
        proxy: options.proxy.clone(),
    })
}

impl Editor {
    fn reset_test(&mut self) {
        self.result = None;
        self.hop_results.clear();
    }

    fn current_test_result(&self) -> Option<&TestResult> {
        self.result.as_ref().filter(|result| {
            self.draft
                .endpoint()
                .is_ok_and(|endpoint| endpoint == result.endpoint)
        })
    }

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
            Event::SelectRoute(mode) if self.draft.route.mode != mode => {
                self.draft.route.mode = mode;
                if mode == Mode::Ssh && self.draft.route.jumps.is_empty() {
                    self.draft.route.jumps.push(Jump::Inline(Box::default()));
                }
                self.reset_test();
            }
            Event::AddInlineHop if self.draft.route.jumps.len() < MAX_HOPS => {
                self.draft.route.jumps.push(Jump::Inline(Box::default()));
                self.reset_test();
            }
            Event::AddHop(id)
                if self.draft.route.jumps.len() < MAX_HOPS
                    && self.draft.id != Some(id)
                    && !self
                        .draft
                        .route
                        .jumps
                        .iter()
                        .any(|jump| matches!(jump, Jump::Saved(saved) if *saved == id)) =>
            {
                self.draft.route.jumps.push(Jump::Saved(id));
                self.pending_hop = None;
                self.reset_test();
            }
            Event::SelectHop(id) => self.pending_hop = Some(id),
            Event::EditHop(id, field, value) => {
                if let Some(hop) = self.draft.route.inline_mut(id) {
                    hop.edit(field, value);
                    self.reset_test();
                }
            }
            Event::SelectHopAuth(id, auth) => {
                if let Some(hop) = self.draft.route.inline_mut(id) {
                    hop.set_auth(auth);
                    self.reset_test();
                }
            }
            Event::SelectProxyKind(kind) => {
                self.draft.route.proxy.set_kind(kind);
                self.reset_test();
            }
            Event::EditProxy(field, value) => {
                self.draft.route.proxy.edit(field, value);
                self.reset_test();
            }
            Event::EditRoutePassword(id, password) => {
                if let Some(id) = id {
                    if let Some(hop) = self.draft.route.inline_mut(id) {
                        hop.password = password;
                    }
                } else {
                    self.draft.route.proxy.password = password;
                }
                self.reset_test();
            }
            Event::ClearProxyPassword => {
                self.draft.route.proxy.secret_id = None;
                self.draft.route.proxy.password = Secret::default();
                self.reset_test();
            }
            Event::RemoveHop(index) if index < self.draft.route.jumps.len() => {
                self.draft.route.jumps.remove(index);
                self.reset_test();
            }
            Event::MoveHop(index, down) if index < self.draft.route.jumps.len() => {
                let other = if down {
                    index.checked_add(1)
                } else {
                    index.checked_sub(1)
                };
                if let Some(other) = other.filter(|n| *n < self.draft.route.jumps.len()) {
                    self.draft.route.jumps.swap(index, other);
                    self.reset_test();
                }
            }
            Event::SelectEncoding(value) => {
                self.draft.encoding = value;
                self.reset_test();
            }
            Event::SelectBackspace(value) => {
                self.draft.backspace = value;
                self.reset_test();
            }
            Event::SelectTermType(value) => {
                self.draft.term_type = value;
                self.reset_test();
            }
            Event::ToggleKeepalive => {
                self.draft.keepalive = !self.draft.keepalive;
                self.reset_test();
            }
            Event::ToggleX11 => {
                self.draft.x11_forward = !self.draft.x11_forward;
                self.reset_test();
            }
            Event::EditStartup(action) => {
                self.startup_editor.perform(action);
                self.draft.startup_command = self.startup_editor.text();
                self.reset_test();
            }
            Event::EditEnv(action) => {
                self.env_editor.perform(action);
                self.draft.env_vars = self.env_editor.text();
                self.reset_test();
            }
            Event::EditField(field, value) => match field {
                Field::Name => self.draft.name = value,
                Field::Address => {
                    self.draft.address = value;
                    self.reset_test();
                }
                Field::Port => {
                    self.draft.port = value;
                    self.reset_test();
                }
                Field::User => {
                    self.draft.user = value;
                    self.reset_test();
                }
                Field::Notes => self.draft.notes = value,
                Field::NewTag => self.draft.new_tag = value,
                Field::Command => self.draft.command = value,
                Field::ConnectTimeout => {
                    self.draft.connect_timeout = value;
                    self.reset_test();
                }
                Field::AuthTimeout => {
                    self.draft.auth_timeout = value;
                    self.reset_test();
                }
                Field::IdleTimeout => {
                    self.draft.idle_timeout = value;
                    self.reset_test();
                }
                Field::KeepaliveInterval => {
                    self.draft.keepalive_interval = value;
                    self.reset_test();
                }
                Field::KeepaliveCount => {
                    self.draft.keepalive_count = value;
                    self.reset_test();
                }
            },
            Event::EditPassword(password) => {
                if !password.expose().is_empty() {
                    self.draft.clear_password = false;
                    self.draft.copy_credential_id = None;
                }
                self.draft.password = password;
                self.reset_test();
            }
            Event::ClearPassword => {
                self.draft.clear_password = !self.draft.clear_password;
                self.draft.password = Secret::default();
                self.reset_test();
            }
            Event::SelectGroup(group) => self.draft.group = group,
            Event::SelectAuth(auth) if self.draft.auth != auth => {
                self.draft.select_credential(None);
                self.draft.auth = auth;
                self.reset_test();
            }
            Event::SaveToCredentialLibrary(save) => {
                self.draft.credential_name = save.then(|| self.draft.name.clone());
            }
            Event::EditReusableCredentialName(name) => {
                if let Some(current) = &mut self.draft.credential_name {
                    *current = name;
                }
            }
            Event::ToggleEditorTags => self.tags_expanded = !self.tags_expanded,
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
                } else {
                    self.reset_test();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod store_tests;

#[cfg(test)]
mod tests {
    use super::{
        Auth, CredentialInput, CredentialRecord, Draft, PrivateKey, SavedCredential, Source,
        commit_host_to, credentials,
    };
    use super::{
        Category, Collection, ConnectionResult, CredentialEdit, CredentialKind, Dialog, Effect,
        Event, Field, Group, Library, Message, Scope, Secret, Status, Store, WorkspacePage,
        commit_credential,
    };

    #[test]
    fn choosing_group_color_updates_inventory_and_saves_only_color() -> rusqlite::Result<()> {
        let store = Store::in_memory()?;
        let root = store.create_group("Parent", None, 1)?;
        let child = store.create_group("Child", root.id, 0)?;
        let mut library = Library::with_store(Ok(store));
        library.scope = Scope::Group(child.clone()).select(Scope::Tag("work".into()));
        library.update(Message(Event::OpenCategoryManager(Category::Group)));
        library.update(Message(Event::EditCategory("Unsaved name".into())));
        library.update(Message(Event::GroupParent(None)));
        library.update(Message(Event::GroupColor(6)));
        let inventory = library.store.as_ref().unwrap().read()?;
        let saved = inventory
            .groups
            .iter()
            .find(|group| group.id == child.id)
            .unwrap();
        assert_eq!(saved.color, 6);
        assert_eq!(saved.name, "Child");
        assert_eq!(saved.parent_id, root.id);
        assert_eq!(
            library
                .inventory
                .groups
                .iter()
                .find(|g| g.id == child.id)
                .unwrap()
                .color,
            6
        );
        assert_eq!(library.scope.tag(), Some("work"));
        let Dialog::CategoryManager(manager) = library.dialog.as_ref().unwrap() else {
            panic!("manager closed")
        };
        assert_eq!(manager.group.as_ref().unwrap().color, 6);
        assert!(manager.group_color_error.is_none());
        Ok(())
    }

    #[test]
    fn detail_copy_is_individual_and_never_reads_non_password_credentials() -> rusqlite::Result<()>
    {
        use crate::system::ssh::{Auth, Endpoint};
        let mut store = Store::in_memory()?;
        let endpoint = Endpoint {
            address: "127.0.0.1".into(),
            port: 2222,
            user: "qa-copy".into(),
            auth: Auth::Agent,
            key_path: String::new(),
        };
        store.save(
            crate::system::storage::hosts::HostUpdate {
                id: None,
                name: "qa",
                group_id: None,
                notes: "",
                jump_ids: &[],
                tags: &[],
                clear_password: false,
                library_credential_id: None,
                new_library_credential: None,
                options: Default::default(),
            },
            &endpoint,
            None,
            None,
        )?;
        let inv = store.read()?;
        let host = &inv.hosts[0];
        use super::{DetailCopy, copy_detail_field};
        assert_eq!(
            copy_detail_field(host, &inv, DetailCopy::Address).unwrap(),
            "127.0.0.1"
        );
        assert_eq!(
            copy_detail_field(host, &inv, DetailCopy::Port).unwrap(),
            "2222"
        );
        assert_eq!(
            copy_detail_field(host, &inv, DetailCopy::User).unwrap(),
            "qa-copy"
        );
        assert!(copy_detail_field(host, &inv, DetailCopy::Password).is_err());
        let mut password_host = host.clone();
        password_host.endpoint.auth = Auth::Password;
        assert_eq!(
            copy_detail_field(&password_host, &inv, DetailCopy::Password).unwrap_err(),
            "该主机未保存密码。"
        );
        Ok(())
    }

    #[test]
    fn category_manager_applies_names_and_parent_and_keeps_scope() -> rusqlite::Result<()> {
        let store = Store::in_memory()?;
        let root = store.create_group("root", None, 1)?;
        let child = store.create_group("child", root.id, 0)?;
        store.create_tag("old")?;
        let mut library = Library::with_store(Ok(store));
        library.scope = Scope::Group(child.clone()).select(Scope::Tag("old".into()));
        library.update(Message(Event::OpenCategoryManager(Category::Group)));
        library.update(Message(Event::EditCategory("Renamed".into())));
        library.update(Message(Event::GroupParent(None)));
        library.update(Message(Event::SetCategoryManagerTab(Category::Tag)));
        assert_eq!(library.scope.group().unwrap().name, "Renamed");
        assert_eq!(library.scope.group().unwrap().parent_id, None);
        library.update(Message(Event::EditCategory("new tag".into())));
        library.update(Message(Event::ApplyCategoryManager));
        assert!(library.dialog.is_none());
        assert_eq!(library.scope.tag(), Some("new tag"));
        let inv = library.store.as_ref().unwrap().read()?;
        assert!(inv.tags.contains(&"new tag".into()));
        assert!(!inv.tags.contains(&"old".into()));
        assert!(
            inv.groups
                .iter()
                .any(|g| g.id == child.id && g.parent_id.is_none() && g.name == "Renamed")
        );
        Ok(())
    }

    #[test]
    fn category_manager_child_create_and_cancel_restore_parent_dialog() -> rusqlite::Result<()> {
        let store = Store::in_memory()?;
        let root = store.create_group("root", None, 1)?;
        let mut library = Library::with_store(Ok(store));
        library.update(Message(Event::OpenCategoryManager(Category::Group)));
        library.update(Message(Event::SearchCategories("root".into())));
        library.update(Message(Event::OpenCategory(Category::Group, root.id)));
        assert!(
            matches!(&library.dialog, Some(Dialog::Category(editor)) if editor.manager.is_some())
        );
        library.update(Message(Event::CloseDialog));
        assert!(
            matches!(&library.dialog, Some(Dialog::CategoryManager(manager)) if manager.search == "root")
        );
        library.update(Message(Event::OpenCategory(Category::Group, root.id)));
        library.update(Message(Event::EditCategory("child".into())));
        library.update(Message(Event::SaveCategory));
        assert!(
            matches!(&library.dialog, Some(Dialog::CategoryManager(manager)) if manager.group.as_ref().is_some_and(|g| g.name=="child" && g.parent_id==root.id))
        );
        library.update(Message(Event::SetCategoryManagerTab(Category::Tag)));
        library.update(Message(Event::OpenCategory(Category::Tag, None)));
        library.update(Message(Event::EditCategory("new tag".into())));
        library.update(Message(Event::SaveCategory));
        assert!(
            matches!(&library.dialog, Some(Dialog::CategoryManager(manager)) if manager.tag.as_deref()==Some("new tag"))
        );
        Ok(())
    }

    #[test]
    fn category_manager_rejects_cycles_and_duplicate_names() -> rusqlite::Result<()> {
        let store = Store::in_memory()?;
        let root = store.create_group("root", None, 0)?;
        let child = store.create_group("child", root.id, 0)?;
        let mut library = Library::with_store(Ok(store));
        library.scope = Scope::Group(root.clone());
        library.update(Message(Event::OpenCategoryManager(Category::Group)));
        library.update(Message(Event::GroupParent(child.id)));
        library.update(Message(Event::ApplyCategoryManager));
        assert!(
            matches!(&library.dialog, Some(Dialog::CategoryManager(manager)) if manager.edit_error.is_some())
        );
        library.update(Message(Event::GroupParent(None)));
        library.update(Message(Event::EditCategory("child".into())));
        library.update(Message(Event::ApplyCategoryManager));
        assert!(
            matches!(&library.dialog, Some(Dialog::CategoryManager(manager)) if manager.edit_error.is_some())
        );
        let inv = library.store.as_ref().unwrap().read()?;
        assert!(inv.groups.contains(&root));
        assert!(inv.groups.contains(&child));
        Ok(())
    }

    #[test]
    fn new_host_opens_immediately_and_only_clicked_button_animates() -> rusqlite::Result<()> {
        use super::{NEW_HOST_ANIMATION, NewHostButton};
        let mut library = Library::with_store(Ok(Store::in_memory()?));
        library.update(Message(Event::AnimateNewHost(NewHostButton::Toolbar)));
        let start = library.animation_frame;
        assert!(matches!(library.dialog, Some(Dialog::Host(_))));
        library.update(Message(Event::AnimateNewHost(NewHostButton::EmptyState)));
        assert!(library.new_host_elapsed(NewHostButton::Toolbar).is_some());
        assert!(
            library
                .new_host_elapsed(NewHostButton::EmptyState)
                .is_none()
        );
        library.advance_animations(start + NEW_HOST_ANIMATION);
        assert!(!library.animations_running());
        assert!(matches!(library.dialog, Some(Dialog::Host(_))));
        library.dismiss();
        assert!(library.dialog.is_none());
        Ok(())
    }

    #[test]
    fn test_button_hover_reverses_from_the_current_position() {
        use super::{HoverMotion, TEST_HOVER_ANIMATION};
        let start = std::time::Instant::now();
        let mut motion = HoverMotion::default();
        let quarter = TEST_HOVER_ANIMATION / 4;
        motion.set_entered(true, start);
        motion.set_entered(false, start + quarter * 2);
        assert_eq!(motion.position(start + quarter * 2), quarter * 2);
        assert_eq!(motion.position(start + quarter * 3), quarter);
        motion.set_entered(true, start + quarter * 3);
        assert_eq!(motion.position(start + quarter * 4), quarter * 2);
        assert!(!motion.running(start + quarter * 7));
        motion.set_entered(false, start + quarter * 7);
        assert!(motion.running(start + quarter * 8));
        assert!(!motion.running(start + quarter * 12));
    }

    #[test]
    fn connection_test_stays_in_the_editor_and_ignores_a_cancelled_attempt() -> rusqlite::Result<()>
    {
        let mut library = Library::with_store(Ok(Store::in_memory()?));
        let start_test = |library: &mut Library| {
            library.update(Message(Event::OpenHost(None)));
            library.update(Message(Event::EditField(
                Field::Address,
                "127.0.0.1".into(),
            )));
            assert!(matches!(
                library.update(Message(Event::Test)),
                Effect::Ui(_)
            ));
            library.editor_test().expect("running test").token
        };
        let cancelled = start_test(&mut library);
        library.dismiss();
        let current = start_test(&mut library);

        library.update(Message(Event::TestFinished(
            cancelled,
            ConnectionResult::Connected,
        )));
        assert_eq!(library.editor_test().expect("current test").token, current);
        library.update(Message(Event::TestFinished(
            current,
            ConnectionResult::Connected,
        )));
        let Some(Dialog::Host(editor)) = &library.dialog else {
            panic!("test should leave the host editor open");
        };
        assert!(editor.test.is_none());
        assert_eq!(
            editor.current_test_result().map(|result| result.status),
            Some(Status::Online)
        );
        assert!(library.animations_running());

        let current = start_test(&mut library);
        library.update(Message(Event::TestFinished(
            current,
            ConnectionResult::Failed("Connection refused".into()),
        )));
        let Some(Dialog::Host(editor)) = &library.dialog else {
            panic!("failed tests should also leave the host editor open");
        };
        let result = editor.current_test_result().expect("failed test result");
        assert_eq!(result.status, Status::Offline);
        assert_eq!(result.error.as_deref(), Some("Connection refused"));
        let animation_end = result.finished + super::TEST_RESULT_DURATION;
        assert!(library.animations_running());
        library.advance_animations(animation_end);
        assert!(!library.animations_running());
        Ok(())
    }

    #[test]
    fn jump_test_results_follow_the_active_attempt_and_clear_on_route_edit() -> rusqlite::Result<()>
    {
        use super::{Mode, RouteField};

        let mut library = Library::with_store(Ok(Store::in_memory()?));
        library.update(Message(Event::OpenHost(None)));
        library.update(Message(Event::EditField(
            Field::Address,
            "target.example".into(),
        )));
        library.update(Message(Event::SelectRoute(Mode::Ssh)));
        library.update(Message(Event::AddInlineHop));
        library.update(Message(Event::AddInlineHop));
        let Some(Dialog::Host(editor)) = &library.dialog else {
            panic!("host editor must be open");
        };
        let ids: Vec<_> = editor
            .draft
            .route
            .jumps
            .iter()
            .map(|jump| match jump {
                super::Jump::Inline(hop) => hop.id,
                _ => panic!("expected an inline jump host"),
            })
            .collect();
        for (index, id) in ids.iter().enumerate() {
            library.update(Message(Event::EditHop(
                *id,
                RouteField::Address,
                format!("hop-{index}.example"),
            )));
            library.update(Message(Event::EditHop(
                *id,
                RouteField::User,
                "test".into(),
            )));
        }
        library.update(Message(Event::Test));
        let token = library.editor_test().expect("running test").token;
        library.update(Message(Event::TestHopFinished(token, 0, true)));
        library.update(Message(Event::TestHopFinished(token, 1, false)));
        library.update(Message(Event::TestHopFinished(token + 1, 2, true)));
        library.update(Message(Event::TestFinished(
            token,
            ConnectionResult::Failed("Denied".into()),
        )));
        let Some(Dialog::Host(editor)) = &library.dialog else {
            panic!("host editor must be open");
        };
        assert_eq!(editor.hop_results, [Some(true), Some(false), None]);
        library.update(Message(Event::EditHop(
            ids[1],
            RouteField::Port,
            "2222".into(),
        )));
        let Some(Dialog::Host(editor)) = &library.dialog else {
            panic!("host editor must be open");
        };
        assert!(editor.hop_results.is_empty());
        Ok(())
    }

    #[test]
    fn successful_password_retry_updates_the_draft_before_saving() -> rusqlite::Result<()> {
        use crate::system::ssh::{Prompt, PromptKind};
        use std::sync::mpsc;

        let mut library = Library::with_store(Ok(Store::in_memory()?));
        library.update(Message(Event::OpenHost(None)));
        library.update(Message(Event::EditField(
            Field::Address,
            "127.0.0.1".into(),
        )));
        library.update(Message(Event::EditPassword(Secret::new("initial".into()))));

        for (result, expected) in [
            (ConnectionResult::Failed("Denied".into()), "initial"),
            (ConnectionResult::Connected, "corrected"),
        ] {
            library.update(Message(Event::Test));
            let token = library.editor_test().expect("running test").token;
            let (reply, received) = mpsc::channel();
            library.update(Message(Event::TestPrompt(
                token,
                None,
                Prompt {
                    kind: PromptKind::Input {
                        text: String::new(),
                        password: true,
                    },
                    reply,
                },
            )));
            library.update(Message(Event::EditTestPrompt(Secret::new(
                "corrected".into(),
            ))));
            library.update(Message(Event::ConfirmTestPrompt));
            assert_eq!(received.try_recv().unwrap().expose(), "corrected");
            library.update(Message(Event::TestFinished(token, result)));
            let Some(Dialog::Host(editor)) = &library.dialog else {
                panic!("the test should leave the host editor open");
            };
            assert_eq!(editor.draft.password.expose(), expected);
        }
        Ok(())
    }

    #[test]
    fn current_sidebar_selection_returns_from_credentials_to_hosts() -> rusqlite::Result<()> {
        let mut library = Library::with_store(Ok(Store::in_memory()?));
        library.update(Message(Event::ShowCredentials));
        assert_eq!(library.workspace_page, WorkspacePage::Credentials);

        library.update(Message(Event::SelectCollection(Collection::All)));
        assert_eq!(library.workspace_page, WorkspacePage::Hosts);

        for scope in [Scope::Group(Group::ungrouped()), Scope::Tag("测试".into())] {
            library.update(Message(Event::ClearFilters));
            library.update(Message(Event::Select(scope.clone())));
            library.update(Message(Event::ShowCredentials));
            assert_eq!(library.scope, scope);

            library.update(Message(Event::Select(scope)));
            assert_eq!(library.workspace_page, WorkspacePage::Hosts);
        }
        Ok(())
    }

    #[test]
    fn combines_parent_group_and_tag_and_only_deletes_the_confirmed_tag() -> rusqlite::Result<()> {
        let mut store = Store::in_memory()?;
        let group = store.create_group("工作", None, 0)?;
        let child = store.create_group("子组", group.id, 0)?;
        let other = store.create_group("其他", None, 0)?;
        for (where_, tagged, address) in [
            (child.clone(), true, "127.0.0.1"),
            (other, true, "127.0.0.2"),
            (child, false, "127.0.0.3"),
        ] {
            let mut draft = Draft::new(where_, tagged.then_some("生产"));
            draft.tags.push("保留".into());
            draft.address = address.into();
            store.save(
                draft.storage_update(),
                &draft.endpoint().unwrap(),
                None,
                None,
            )?;
        }
        let mut library = Library::with_store(Ok(store));
        let group_action = Event::Select(Scope::Group(group.clone()));
        let tag_action = Event::Select(Scope::Tag("生产".into()));
        library.update(Message(group_action.clone()));
        library.update(Message(tag_action.clone()));
        assert_eq!(
            library
                .inventory
                .hosts
                .iter()
                .filter(|host| library.scope.matches(&library.inventory, host))
                .count(),
            1
        );
        library.update(Message(Event::ClearGroupFilter));
        assert_eq!(library.scope, Scope::Tag("生产".into()));
        library.update(Message(group_action));
        assert_eq!(library.scope, Scope::GroupTag(group.clone(), "生产".into()));

        library.update(Message(Event::OpenCategoryManager(Category::Tag)));
        library.update(Message(Event::ConfirmTagDelete(true)));
        library.update(Message(Event::ConfirmTagDelete(false)));
        library.update(Message(Event::DeleteManagedTag("生产".into())));
        assert!(library.inventory.tags.contains(&"生产".into()));
        library.update(Message(Event::ConfirmTagDelete(true)));
        library.update(Message(Event::DeleteManagedTag("保留".into())));
        assert!(library.inventory.tags.contains(&"保留".into()));
        library.update(Message(Event::DeleteManagedTag("生产".into())));
        assert_eq!(library.scope, Scope::Group(group));
        assert_eq!(library.inventory.hosts.len(), 3);
        assert_eq!(library.inventory.tags, ["保留"]);
        assert!(
            library
                .inventory
                .hosts
                .iter()
                .all(|host| host.tags == ["保留"])
        );
        Ok(())
    }

    #[test]
    fn cancelling_credential_form_discards_both_types_of_input() -> rusqlite::Result<()> {
        let mut library = Library::with_store(Ok(Store::in_memory()?));
        library.update(Message(Event::ShowCredentials));
        library.update(Message(Event::OpenCredentialForm));
        library.update(Message(Event::EditCredential(CredentialEdit::Password(
            Secret::new("example".into()),
        ))));
        library.update(Message(Event::EditCredential(CredentialEdit::Kind(
            CredentialKind::SshKey,
        ))));
        let _ = library.update(Message(Event::PastePrivateKey));
        let token = library.pending_key_input.unwrap();
        let key = PrivateKey::parse(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nYQ==\n-----END OPENSSH PRIVATE KEY-----\n".into(),
        )
        .unwrap();
        library.update(Message(Event::PrivateKeySelected(
            token,
            Ok(Some(key.clone())),
        )));
        let Some(Dialog::Credential(draft)) = &library.dialog else {
            panic!("expected an open credential form");
        };
        assert_eq!(draft.kind, CredentialKind::SshKey);
        assert!(!draft.password.expose().is_empty());
        assert!(draft.private_key.is_some());

        library.update(Message(Event::CloseDialog));
        assert!(library.dialog.is_none());
        assert_eq!(library.workspace_page, WorkspacePage::Credentials);

        library.update(Message(Event::OpenCredentialForm));
        library.update(Message(Event::EditCredential(CredentialEdit::Kind(
            CredentialKind::SshKey,
        ))));
        library.update(Message(Event::PrivateKeySelected(token, Ok(Some(key)))));
        library.update(Message(Event::EditCredential(CredentialEdit::Kind(
            CredentialKind::Password,
        ))));
        let Some(Dialog::Credential(draft)) = &library.dialog else {
            panic!("expected a new credential form");
        };
        assert_eq!(draft.kind, CredentialKind::Password);
        assert!(draft.password.expose().is_empty());
        assert!(draft.private_key.is_none());
        Ok(())
    }

    #[test]
    fn saving_credentials_refreshes_the_list_and_preserves_input_on_error() -> rusqlite::Result<()>
    {
        let mut library = Library::with_store(Ok(Store::in_memory()?));
        library.update(Message(Event::ShowCredentials));
        for (kind, name) in [
            (CredentialKind::Password, "登录密码"),
            (CredentialKind::SshKey, "工作密钥"),
        ] {
            library.update(Message(Event::OpenCredentialForm));
            library.update(Message(Event::EditCredential(CredentialEdit::Kind(kind))));
            library.update(Message(Event::EditCredential(CredentialEdit::Name(
                name.to_owned(),
            ))));
            library.update(Message(Event::SaveCredential));
            let Some(Dialog::Credential(draft)) = &library.dialog else {
                panic!("missing input should keep the form open");
            };
            assert!(!draft.saving);
            assert!(draft.error.is_some());

            let edit = match kind {
                CredentialKind::Password => {
                    CredentialEdit::Password(Secret::new("test".to_owned()))
                }
                CredentialKind::SshKey => {
                    let Some(Dialog::Credential(form)) = &mut library.dialog else {
                        panic!()
                    };
                    form.private_key = Some(PrivateKey::parse("-----BEGIN OPENSSH PRIVATE KEY-----\nYQ==\n-----END OPENSSH PRIVATE KEY-----\n".into()).unwrap());
                    CredentialEdit::Name(name.to_owned())
                }
            };
            library.update(Message(Event::EditCredential(edit)));
            library.update(Message(Event::SaveCredential));
            library.update(Message(Event::CredentialSaved(Err("保存失败".to_owned()))));
            let Some(Dialog::Credential(draft)) = &library.dialog else {
                panic!("save error should keep the form open");
            };
            assert_eq!(draft.name, name);
            assert_eq!(draft.error.as_deref(), Some("保存失败"));
            let (name, input) = draft.validated_input().unwrap();

            library.update(Message(Event::SaveCredential));
            keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
            let store = library.store.as_ref().unwrap();
            let result = match input {
                CredentialInput::SshKey(_, _) => {
                    let key_path = Some("oshell-managed:123e4567-e89b-12d3-a456-426614174000");
                    let id = store.create_credential(CredentialRecord {
                        name: &name,
                        username: "",
                        key_path,
                        secret_id: None,
                    })?;
                    Ok(SavedCredential {
                        id,
                        name: name.clone(),
                        username: String::new(),
                        key_path: key_path.map(str::to_owned),
                        secret_id: None,
                    })
                }
                password => commit_credential(store, &name, "", password),
            };
            keyring::set_default_credential_builder(keyring::default::default_credential_builder());
            assert!(result.is_ok(), "{result:?}");
            library.update(Message(Event::CredentialSaved(result)));
            assert!(library.dialog.is_none());
            assert_eq!(library.inventory.credentials[0].name, name);
        }
        let credentials = &library.inventory.credentials;
        assert_eq!(credentials.len(), 2);
        assert_eq!(
            credentials[0].key_path.as_deref(),
            Some("oshell-managed:123e4567-e89b-12d3-a456-426614174000")
        );
        assert!(credentials[1].key_path.is_none());
        Ok(())
    }
    #[test]
    fn reusable_credential_choice_applies_identity_and_does_not_copy_secret() -> rusqlite::Result<()>
    {
        let store = Store::in_memory()?;
        let id = store.create_credential(CredentialRecord {
            name: "First",
            username: "operator",
            key_path: Some("~/keys/demo"),
            secret_id: Some("fake-reference"),
        })?;
        let mut library = Library::with_store(Ok(store));
        library.update(Message(Event::OpenHost(None)));
        library.update(Message(Event::EditField(
            Field::Address,
            "example.invalid".into(),
        )));
        library.update(Message(Event::EditPassword(Secret::new(
            "discard".to_owned(),
        ))));
        library.update(Message(Event::SelectHostCredential(Some(id))));
        {
            let Some(Dialog::Host(editor)) = &library.dialog else {
                panic!("missing host editor");
            };
            assert_eq!(editor.draft.user, "operator");
            assert_eq!(editor.draft.auth, Auth::IdentityFile);
            assert_eq!(editor.draft.key_path, "~/keys/demo");
            assert!(editor.draft.password.expose().is_empty());
        }
        assert_eq!(
            library.library_secret(Some(id)).as_deref(),
            Some("fake-reference")
        );
        library.update(Message(Event::EditField(Field::User, "different".into())));
        let Some(Dialog::Host(editor)) = &library.dialog else {
            panic!("missing host editor");
        };
        assert_eq!(editor.draft.user, "different");
        assert_eq!(editor.draft.library_credential_id, Some(id));
        assert!(editor.draft.password.expose().is_empty());
        assert_eq!(
            library
                .library_secret(editor.draft.library_credential_id)
                .as_deref(),
            Some("fake-reference"),
        );
        Ok(())
    }

    #[test]
    fn duplicated_host_keeps_its_direct_credential_reference() -> rusqlite::Result<()> {
        let mut store = Store::in_memory()?;
        let mut draft = Draft::new(Group::ungrouped(), None);
        draft.name = "Original".into();
        draft.address = "example.invalid".into();
        draft.user = "ops".into();
        store.save(
            draft.storage_update(),
            &draft.endpoint().unwrap(),
            None,
            Some("fake-reference"),
        )?;
        let id = store.read()?.hosts[0].id;
        let mut library = Library::with_store(Ok(store));
        library.update(Message(Event::DuplicateHost(id)));
        let Some(Dialog::Host(editor)) = &library.dialog else {
            panic!("missing duplicated host editor");
        };
        assert_eq!(
            editor.draft.copy_credential_id.as_deref(),
            Some("fake-reference")
        );
        assert!(editor.draft.credential_name.is_none());
        assert!(editor.draft.password.expose().is_empty());
        let copied = editor.draft.clone();
        let mut store = library.store.take().unwrap();
        commit_host_to(&mut store, copied.clone(), copied.endpoint().unwrap(), None).unwrap();
        let inventory = store.read()?;
        assert_eq!(inventory.hosts.len(), 2);
        let duplicate = inventory.hosts.iter().find(|host| host.id != id).unwrap();
        assert_eq!(duplicate.credential_id.as_deref(), Some("fake-reference"));
        assert!(duplicate.library_credential_id.is_none());
        Ok(())
    }

    #[test]
    fn password_auth_requires_a_password_or_direct_auth() -> rusqlite::Result<()> {
        let mut library = Library::with_store(Ok(Store::in_memory()?));
        library.update(Message(Event::OpenHost(None)));
        library.update(Message(Event::EditField(
            Field::Address,
            "127.0.0.1".into(),
        )));
        library.update(Message(Event::SaveHost));
        let Some(Dialog::Host(editor)) = &library.dialog else {
            panic!("empty password should keep the host editor open");
        };
        assert!(!editor.saving);
        assert_eq!(
            editor.error.as_deref(),
            Some("请输入密码；无密码可选择直连。")
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run only with a fresh, isolated system keyring"]
    fn credential_lifecycle_with_disposable_keyring() -> rusqlite::Result<()> {
        let mut store = Store::in_memory()?;
        for (auth, path, first, second) in [(
            Auth::Password,
            "",
            "pw-one.example.invalid",
            "pw-two.example.invalid",
        )] {
            let mut draft = Draft::new(Group::ungrouped(), None);
            draft.address = first.to_owned();
            draft.user = "ops".to_owned();
            draft.auth = auth;
            draft.key_path = path.to_owned();
            draft.password = Secret::new("synthetic-not-a-real-secret".to_owned());
            draft.credential_name = Some(first.to_owned());
            commit_host_to(&mut store, draft.clone(), draft.endpoint().unwrap(), None).unwrap();
            let inventory = store.read()?;
            let stored = &inventory.credentials[0];
            let reference = stored.secret_id.clone().unwrap();
            assert_eq!(stored.username, "ops");
            assert_eq!(
                stored.key_path.as_deref(),
                (!path.is_empty()).then_some(path)
            );
            assert!(!format!("{inventory:?}").contains("synthetic-not-a-real-secret"));

            let mut reuse = Draft::new(Group::ungrouped(), None);
            reuse.address = second.to_owned();
            reuse.select_credential(Some(stored));
            reuse.user = "host-override".to_owned();
            commit_host_to(&mut store, reuse.clone(), reuse.endpoint().unwrap(), None).unwrap();
            let inventory = store.read()?;
            let previous = inventory
                .hosts
                .iter()
                .find(|host| host.endpoint.address == first)
                .unwrap();
            assert_eq!(previous.library_credential_id, Some(stored.id));

            let mut detach = Draft::edit(previous);
            detach.select_credential(None);
            commit_host_to(&mut store, detach.clone(), detach.endpoint().unwrap(), None).unwrap();
            let inventory = store.read()?;
            let other = inventory
                .hosts
                .iter()
                .find(|host| host.endpoint.address == second)
                .unwrap();
            assert_eq!(other.credential_id.as_deref(), Some(reference.as_str()));
            assert_eq!(
                Source::Saved(reference.clone())
                    .resolve()
                    .unwrap()
                    .unwrap()
                    .expose(),
                "synthetic-not-a-real-secret"
            );
            credentials::remove(&reference).unwrap();
        }
        Ok(())
    }
}
