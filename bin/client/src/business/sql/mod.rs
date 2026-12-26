//! Native SQL workspace. Connections and statement results are owned by the database layer.
mod view;

use crate::system::{
    credentials::Secret,
    database::{self, Engine, Options, QueryResult, Schema, Session},
    storage::sql_workspace::{self as storage, History, Kind, Profile},
};
use iced::{Element, Task, widget::text_editor};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy)]
pub(crate) enum Field {
    Name,
    Group,
    Host,
    Port,
    Database,
    User,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    Csv,
    Json,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Load,
    Profiles(Result<Vec<Profile>, String>),
    HistoryLoaded(String, Result<Vec<History>, String>),
    New,
    EditProfile,
    Cancel,
    Pick(String),
    Kind(Kind),
    EditField(Field, String),
    ReadOnly(bool),
    Loopback(bool),
    Save,
    Saved(Profile, Result<(), String>),
    Password(Secret),
    Connect,
    Connected(String, Result<Session, String>),
    Disconnect,
    Sql(text_editor::Action),
    Execute,
    Format,
    Executed(
        String,
        Result<QueryResult, String>,
        Result<Vec<History>, String>,
    ),
    ShowHistory(bool),
    Restore(usize),
    RequestClear,
    Clear,
    Cleared(String, Result<(), String>),
    ShowSchema(bool),
    LoadSchema,
    SchemaLoaded(String, Result<Schema, String>),
    Export(ExportFormat),
    Exported(Result<Option<PathBuf>, String>),
}

#[derive(Clone)]
struct Edit {
    profile: Profile,
    port: String,
}

impl Edit {
    fn new() -> Self {
        Self {
            profile: Profile {
                id: uuid::Uuid::new_v4().to_string(),
                name: String::new(),
                group: String::new(),
                kind: Kind::Pg,
                host: "localhost".into(),
                port: 5432,
                db: String::new(),
                user: String::new(),
                file: String::new(),
                loopback: false,
                read_only: true,
            },
            port: "5432".into(),
        }
    }

    fn normalized(&self) -> Result<Profile, &'static str> {
        let mut item = self.profile.clone();
        item.name = item.name.trim().to_owned();
        if item.name.is_empty() {
            return Err("请填写连接名称。");
        }
        item.group = item.group.trim().to_owned();
        if item.group.chars().count() > 64 || item.group.chars().any(char::is_control) {
            return Err("分组名称最多 64 个字符，且不能包含控制字符。");
        }
        match item.kind {
            Kind::Sqlite => {
                item.file = item.file.trim().to_owned();
                if item.file.is_empty() {
                    return Err("请输入现有 SQLite 文件的完整路径。");
                }
                if !std::path::Path::new(&item.file).is_absolute() {
                    return Err("SQLite 请使用完整路径，例如 /home/user/data.sqlite。");
                }
                item.host.clear();
                item.db.clear();
                item.user.clear();
                item.loopback = false;
            }
            _ => {
                item.host = item.host.trim().to_owned();
                item.db = item.db.trim().to_owned();
                item.user = item.user.trim().to_owned();
                item.port = self
                    .port
                    .trim()
                    .parse()
                    .ok()
                    .filter(|port| *port > 0)
                    .ok_or("端口必须是 1–65535。")?;
                if item.host.is_empty() || item.db.is_empty() || item.user.is_empty() {
                    return Err("请填写主机、数据库和用户名。");
                }
                if item.loopback
                    && !(["127.0.0.1", "::1", "localhost"].contains(&item.host.as_str()))
                {
                    return Err("只有本机回环地址才能关闭 TLS。");
                }
                item.file.clear();
            }
        }
        Ok(item)
    }
}

#[derive(Default)]
pub(crate) struct Workspace {
    profiles: Vec<Profile>,
    selected: Option<String>,
    edit: Option<Edit>,
    session: Option<Session>,
    assistant_connection_scope: Option<String>,
    assistant_query_scope: Option<String>,
    password: Secret,
    editor: text_editor::Content,
    result: Option<QueryResult>,
    log: Vec<History>,
    show_history: bool,
    show_schema: bool,
    schema: Option<Schema>,
    confirm_clear: bool,
    busy: Option<&'static str>,
    status: Option<String>,
    warning: bool,
    loaded: bool,
}

impl Workspace {
    pub(crate) fn enter(&mut self) -> Task<Message> {
        self.update(Message::Load)
    }

    pub(crate) fn reload(&mut self) -> Task<Message> {
        self.edit = None;
        self.session = None;
        self.assistant_connection_scope = None;
        self.assistant_query_scope = None;
        self.result = None;
        self.log.clear();
        self.show_schema = false;
        self.schema = None;
        self.confirm_clear = false;
        self.selected = None;
        self.loaded = false;
        self.update(Message::Load)
    }

    pub(crate) fn dismiss(&mut self) {
        if self.busy.is_none() {
            self.edit = None;
            self.confirm_clear = false;
        }
    }

    /// The currently authenticated connection, with no credentials or endpoint disclosure.
    pub(crate) fn assistant_target(&self) -> Option<(String, String, bool)> {
        self.session.as_ref()?;
        let profile = self.current()?;
        Some((
            self.assistant_connection_scope.clone()?,
            profile.name.clone(),
            profile.read_only,
        ))
    }

    /// Execute the exact statement the user approved, against the connection
    /// identified in that approval, using the SQL page's ordinary history/result path.
    /// No auto-connect or permission elevation.
    pub(crate) fn assistant_execute(
        &mut self,
        expected_id: &str,
        query: &str,
    ) -> Result<Task<Message>, String> {
        if self.busy.is_some() || self.edit.is_some() {
            return Err("数据库工作台正忙，请先完成当前操作".into());
        }
        if self.assistant_target().as_ref().map(|t| t.0.as_str()) != Some(expected_id) {
            return Err("已连接的数据库发生变化，请重新确认连接和 SQL".into());
        }
        if query.trim().is_empty() || query.len() > 128 * 1024 || query.contains('\0') {
            return Err("请输入有效 SQL（最多 128 KB）".into());
        }
        self.editor = text_editor::Content::with_text(query);
        let task = self.update(Message::Execute);
        self.assistant_query_scope = Some(expected_id.to_owned());
        Ok(task)
    }

    /// Bounded result preview in the originating connection. This content
    /// remains local; any model upload requires a separate explicit decision.
    pub(crate) fn assistant_result(&self, expected_id: &str) -> Result<String, String> {
        if self.assistant_connection_scope.as_deref() != Some(expected_id)
            || self.assistant_query_scope.as_deref() != Some(expected_id)
            || self.busy.is_some()
        {
            return Err("数据库连接已变化或查询尚未完成".into());
        }
        if let Some(result) = &self.result {
            let mut out = format!(
                "SQL 执行完成：返回行数 {}，受影响行数 {}，结果{}截断。\n",
                result.rows.len(),
                result.affected,
                if result.truncated { "已" } else { "未" }
            );
            out.push_str("列名：");
            for (i, c) in result.columns.iter().take(32).enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.extend(c.chars().filter(|c| !c.is_control()).take(128));
            }
            // Keep a bounded preview of actual returned values, for local review;
            // the user must explicitly attach and send the editable evidence.
            out.push_str("\n返回值预览（可能含业务信息，发送前请核对）：\n");
            for (i, row) in result.rows.iter().take(12).enumerate() {
                out.push_str(&format!("{}: ", i + 1));
                for (j, value) in row.iter().take(12).enumerate() {
                    if j > 0 {
                        out.push_str(" | ");
                    }
                    let clean: String =
                        value.chars().filter(|c| !c.is_control()).take(96).collect();
                    if out.len() + clean.len() > 8 * 1024 {
                        out.push_str("\n[预览已截断]");
                        return Ok(out);
                    }
                    out.push_str(&clean);
                }
                out.push('\n');
            }
            if result.rows.len() > 12 || result.columns.len() > 12 {
                out.push_str("[仅显示前 12 行、12 列]");
            }
            return Ok(out);
        }
        Err(self
            .status
            .clone()
            .unwrap_or_else(|| "没有可用的查询结果".into()))
    }

    fn current(&self) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|p| self.selected.as_deref() == Some(&p.id))
    }

    fn select(&mut self, id: String) -> Task<Message> {
        if self.selected.as_ref() != Some(&id) {
            self.session = None;
            self.assistant_connection_scope = None;
            self.assistant_query_scope = None;
            self.password = Secret::default();
            self.result = None;
            self.log.clear();
            self.schema = None;
            self.show_history = false;
            self.show_schema = false;
            self.confirm_clear = false;
            self.editor = text_editor::Content::new();
            self.selected = Some(id.clone());
        }
        Task::perform(
            async move {
                let query_id = id.clone();
                let history = local(move || storage::history(&query_id)).await;
                (id, history)
            },
            |(id, result)| Message::HistoryLoaded(id, result),
        )
    }

    fn err(&mut self, error: impl Into<String>) {
        self.warning = true;
        self.status = Some(error.into());
    }
    fn info(&mut self, message: impl Into<String>) {
        self.warning = false;
        self.status = Some(message.into());
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Load if !self.loaded && self.busy.is_none() => {
                self.busy = Some("加载连接");
                return Task::perform(local(storage::profiles), Message::Profiles);
            }
            Message::Profiles(result) => {
                self.busy = None;
                self.loaded = true;
                match result {
                    Ok(list) => {
                        self.profiles = list;
                        if let Some(profile) = self.profiles.first() {
                            return self.select(profile.id.clone());
                        }
                    }
                    Err(error) => self.err(error),
                }
            }
            Message::HistoryLoaded(id, result) if self.selected.as_ref() == Some(&id) => {
                match result {
                    Ok(items) => self.log = items,
                    Err(error) => self.err(error),
                }
            }
            Message::New if self.busy.is_none() => {
                self.edit = Some(Edit::new());
                self.status = None;
            }
            Message::EditProfile if self.busy.is_none() => {
                self.edit = self.current().map(|p| Edit {
                    profile: p.clone(),
                    port: p.port.to_string(),
                });
                self.status = None;
            }
            Message::Cancel => {
                self.dismiss();
                self.status = None;
            }
            Message::Pick(id)
                if self.busy.is_none() && self.profiles.iter().any(|p| p.id == id) =>
            {
                self.edit = None;
                self.status = None;
                return self.select(id);
            }
            Message::Kind(kind) => {
                if let Some(edit) = &mut self.edit {
                    if edit.profile.kind != kind {
                        edit.profile.kind = kind;
                        edit.port = match kind {
                            Kind::Pg => "5432",
                            Kind::MySql => "3306",
                            Kind::Sqlite => "",
                        }
                        .into();
                    }
                }
            }
            Message::EditField(field, value) if value.len() <= 4096 => {
                if let Some(edit) = &mut self.edit {
                    match field {
                        Field::Name => edit.profile.name = value,
                        Field::Group => edit.profile.group = value,
                        Field::Host => edit.profile.host = value,
                        Field::Port => edit.port = value,
                        Field::Database => edit.profile.db = value,
                        Field::User => edit.profile.user = value,
                        Field::File => edit.profile.file = value,
                    }
                }
            }
            Message::ReadOnly(value) => {
                if let Some(edit) = &mut self.edit {
                    edit.profile.read_only = value;
                }
            }
            Message::Loopback(value) => {
                if let Some(edit) = &mut self.edit {
                    edit.profile.loopback = value;
                }
            }
            Message::Save if self.busy.is_none() => {
                if let Some(edit) = &self.edit {
                    match edit.normalized() {
                        Ok(profile) => {
                            self.busy = Some("保存配置");
                            return Task::perform(
                                async move {
                                    let saving = profile.clone();
                                    let result = local(move || storage::save(&saving)).await;
                                    (profile, result)
                                },
                                |(profile, result)| Message::Saved(profile, result),
                            );
                        }
                        Err(reason) => self.err(reason),
                    }
                }
            }
            Message::Saved(profile, result) => {
                self.busy = None;
                match result {
                    Ok(()) => {
                        self.edit = None;
                        self.session = None;
                        self.assistant_connection_scope = None;
                        self.assistant_query_scope = None;
                        self.password = Secret::default();
                        self.result = None;
                        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == profile.id) {
                            *p = profile.clone();
                        } else {
                            self.profiles.insert(0, profile.clone());
                        }
                        self.info("连接配置已保存，尚未连接。");
                        return self.select(profile.id);
                    }
                    Err(reason) => self.err(reason),
                }
            }
            Message::Password(secret) if self.busy.is_none() && self.session.is_none() => {
                self.password = secret
            }
            Message::Connect if self.busy.is_none() && self.session.is_none() => {
                if let Some(profile) = self.current().cloned() {
                    let options = Options {
                        engine: match profile.kind {
                            Kind::Pg => Engine::Postgres,
                            Kind::MySql => Engine::MySql,
                            Kind::Sqlite => Engine::Sqlite,
                        },
                        host: profile.host,
                        port: profile.port,
                        database: profile.db,
                        user: profile.user,
                        password: std::mem::take(&mut self.password),
                        sqlite_path: PathBuf::from(profile.file),
                        allow_insecure_loopback: profile.loopback,
                        read_only: profile.read_only,
                    };
                    self.busy = Some("连接数据库");
                    self.status = None;
                    self.result = None;
                    return Task::perform(
                        async move { (profile.id, database::connect(options).await) },
                        |(id, result)| Message::Connected(id, result),
                    );
                }
            }
            Message::Connected(id, result) if self.selected.as_ref() == Some(&id) => {
                use crate::system::logging::{self, Event};
                logging::record(if result.is_ok() {
                    Event::DbConnected
                } else {
                    Event::DbConnectFailed
                });
                self.busy = None;
                match result {
                    Ok(session) => {
                        self.session = Some(session);
                        self.assistant_connection_scope = Some(uuid::Uuid::new_v4().to_string());
                        self.assistant_query_scope = None;
                        self.info("已连接数据库。");
                    }
                    Err(reason) => self.err(reason),
                }
            }
            Message::Disconnect if self.busy.is_none() => {
                self.session = None;
                self.assistant_connection_scope = None;
                self.assistant_query_scope = None;
                self.password = Secret::default();
                self.schema = None;
                self.info("已断开连接。");
            }
            Message::Sql(action) => self.editor.perform(action),
            Message::Format if self.busy.is_none() => {
                let query = self.editor.text();
                if query.trim().is_empty() {
                    self.err("没有可格式化的 SQL。");
                    return Task::none();
                }
                let formatted = sqlformat::format(
                    &query,
                    &sqlformat::QueryParams::None,
                    &sqlformat::FormatOptions {
                        uppercase: Some(true),
                        ..sqlformat::FormatOptions::default()
                    },
                );
                if formatted == query {
                    self.info("SQL 无需格式化。");
                    return Task::none();
                }
                self.editor = text_editor::Content::with_text(&formatted);
                self.editor
                    .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                self.info("已格式化 SQL；未执行，内容未发送给 AI。");
            }
            Message::Execute if self.busy.is_none() => {
                self.assistant_query_scope = None;
                let query = self.editor.text().trim().to_owned();
                if query.is_empty() {
                    self.err("请输入一条 SQL。");
                    return Task::none();
                }
                if query.len() > 128 * 1024 {
                    self.err("SQL 超出 128 KB 上限。");
                    return Task::none();
                }
                if let (Some(session), Some(id)) = (self.session.clone(), self.selected.clone()) {
                    self.busy = Some("执行 SQL");
                    self.status = None;
                    self.result = None;
                    self.show_history = false;
                    self.show_schema = false;
                    return Task::perform(
                        async move {
                            let result = session.execute(query.clone()).await;
                            let profile = id.clone();
                            let ok = result.is_ok();
                            let history =
                                local(move || storage::append(&profile, &query, ok)).await;
                            (id, result, history)
                        },
                        |(id, result, history)| Message::Executed(id, result, history),
                    );
                }
            }
            Message::Executed(id, result, history) if self.selected.as_ref() == Some(&id) => {
                use crate::system::logging::{self, Event};
                logging::record(if result.is_ok() {
                    Event::DbQuerySucceeded
                } else {
                    Event::DbQueryFailed
                });
                self.busy = None;
                match result {
                    Ok(result) => {
                        self.result = Some(result);
                        self.info("SQL 执行完成。");
                    }
                    Err(reason) => {
                        if reason.contains("连接已断开") {
                            self.session = None;
                        }
                        self.err(reason);
                    }
                }
                match history {
                    Ok(items) => self.log = items,
                    Err(reason) => {
                        let previous = self.status.take().unwrap_or_default();
                        self.err(format!(
                            "{} {}",
                            crate::i18n::localize(&previous),
                            crate::i18n::localize(&reason)
                        ));
                    }
                }
            }
            Message::ShowHistory(v) => {
                self.show_history = v;
                if v {
                    self.show_schema = false;
                }
                self.confirm_clear = false;
            }
            Message::ShowSchema(show) => {
                self.show_schema = show;
                if show {
                    self.show_history = false;
                }
                self.confirm_clear = false;
                if show && self.schema.is_none() {
                    return self.load_schema();
                }
            }
            Message::LoadSchema => return self.load_schema(),
            Message::SchemaLoaded(id, result) if self.selected.as_ref() == Some(&id) => {
                self.busy = None;
                match result {
                    Ok(schema) => self.schema = Some(schema),
                    Err(reason) => self.err(reason),
                }
            }
            Message::Restore(index) => {
                if let Some(entry) = self.log.get(index) {
                    self.editor = text_editor::Content::with_text(&entry.sql);
                    self.info("已加载到编辑器，未执行。");
                }
            }
            Message::RequestClear => self.confirm_clear = true,
            Message::Clear if self.confirm_clear && self.busy.is_none() => {
                self.confirm_clear = false;
                if let Some(id) = self.selected.clone() {
                    self.busy = Some("清空历史");
                    return Task::perform(
                        async move {
                            let profile = id.clone();
                            (id, local(move || storage::clear(&profile)).await)
                        },
                        |(id, result)| Message::Cleared(id, result),
                    );
                }
            }
            Message::Cleared(id, result) if self.selected.as_ref() == Some(&id) => {
                self.busy = None;
                match result {
                    Ok(()) => {
                        self.log.clear();
                        self.info("当前连接的 SQL 历史已清空。");
                    }
                    Err(reason) => self.err(reason),
                }
            }
            Message::Export(format) if self.busy.is_none() => {
                let Some(result) = self.result.clone() else {
                    self.err("当前没有可导出的查询结果。");
                    return Task::none();
                };
                if result.columns.is_empty() {
                    self.err("当前结果没有可导出的列。");
                    return Task::none();
                }
                self.busy = Some("导出查询结果");
                self.status = None;
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || export_result(&result, format))
                            .await
                            .unwrap_or_else(|_| Err("导出任务异常退出。".to_owned()))
                    },
                    Message::Exported,
                );
            }
            Message::Exported(result) => {
                self.busy = None;
                match result {
                    Ok(Some(path)) => self.info(format!("已导出到 {}", path.display())),
                    Ok(None) => self.info("已取消导出。"),
                    Err(reason) => self.err(reason),
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn load_schema(&mut self) -> Task<Message> {
        if self.busy.is_some() {
            return Task::none();
        }
        let (Some(session), Some(id)) = (self.session.clone(), self.selected.clone()) else {
            self.err("请先连接数据库，再查看结构。");
            return Task::none();
        };
        self.busy = Some("读取数据库结构");
        Task::perform(
            async move { (id, session.schema().await) },
            |(id, result)| Message::SchemaLoaded(id, result),
        )
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        view::render(self)
    }
}

async fn local<T: Send + 'static>(
    action: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(action)
        .await
        .unwrap_or_else(|_| Err("本地工作区操作未完成".into()))
}

fn age(time: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let delta = now.saturating_sub(time);
    if delta < 60 {
        "刚刚".into()
    } else if delta < 3600 {
        format!("{} 分钟前", delta / 60)
    } else if delta < 86400 {
        format!("{} 小时前", delta / 3600)
    } else {
        format!("{} 天前", delta / 86400)
    }
}

fn export_result(result: &QueryResult, format: ExportFormat) -> Result<Option<PathBuf>, String> {
    let (filter, default_name) = match format {
        ExportFormat::Csv => ("CSV files | *.csv", "oshell-result.csv"),
        ExportFormat::Json => ("JSON files | *.json", "oshell-result.json"),
    };
    let Some(path) =
        crate::system::file_dialog::choose_save_file("导出 SQL 结果", filter, default_name)?
    else {
        return Ok(None);
    };
    let contents = match format {
        ExportFormat::Csv => export_csv(result),
        ExportFormat::Json => export_json(result),
    };
    std::fs::write(&path, contents).map_err(|error| format!("无法写入导出文件：{error}"))?;
    Ok(Some(path))
}

fn export_csv(result: &QueryResult) -> String {
    let mut text = String::new();
    let mut push_row = |cells: &[String]| {
        for (index, cell) in cells.iter().enumerate() {
            if index > 0 {
                text.push(',');
            }
            text.push_str(&csv_cell(cell));
        }
        text.push('\n');
    };
    push_row(&result.columns);
    for row in &result.rows {
        push_row(row);
    }
    text
}

fn csv_cell(value: &str) -> String {
    let mut safe = String::with_capacity(value.len() + 1);
    if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        safe.push('\'');
    }
    safe.push_str(value);
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

fn export_json(result: &QueryResult) -> String {
    let mut keys = Vec::with_capacity(result.columns.len());
    let mut used = std::collections::HashSet::new();
    for (index, name) in result.columns.iter().enumerate() {
        let mut key = if name.is_empty() {
            format!("column_{}", index + 1)
        } else {
            name.clone()
        };
        let base = key.clone();
        let mut suffix = 2;
        while !used.insert(key.clone()) {
            key = format!("{base}_{suffix}");
            suffix += 1;
        }
        keys.push(key);
    }
    let rows = result
        .rows
        .iter()
        .map(|row| {
            keys.iter()
                .enumerate()
                .map(|(index, key)| {
                    (
                        key.clone(),
                        serde_json::Value::String(row.get(index).cloned().unwrap_or_default()),
                    )
                })
                .collect::<serde_json::Map<_, _>>()
        })
        .collect::<Vec<_>>();
    serde_json::to_string_pretty(&rows).expect("string map serializes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assistant_cannot_run_a_query_without_matching_live_connection() {
        let mut ws = Workspace::default();
        assert!(ws.assistant_target().is_none());
        assert!(ws.assistant_execute("missing", "SELECT 1").is_err());
        assert!(ws.assistant_result("missing").is_err());
        assert!(ws.editor.text().trim().is_empty());
        assert!(ws.busy.is_none());
    }

    #[test]
    fn profile_requires_complete_network_settings() {
        let mut edit = Edit::new();
        assert!(edit.profile.read_only);
        assert!(edit.normalized().is_err());
        edit.profile.name = " 测试 PG ".into();
        edit.profile.db = "sandbox".into();
        edit.profile.user = "tester".into();
        assert_eq!(edit.normalized().unwrap().name, "测试 PG");
        edit.port = "0".into();
        assert!(edit.normalized().is_err());
        edit.port = "5432".into();
        edit.profile.loopback = true;
        edit.profile.host = "example.invalid".into();
        assert!(edit.normalized().is_err());
    }

    #[test]
    fn restoring_history_never_executes_it() {
        let mut ws = Workspace::default();
        ws.log.push(History {
            sql: "SELECT 42".into(),
            ok: true,
            timestamp: 0,
        });
        drop(ws.update(Message::Restore(0)));
        assert_eq!(ws.editor.text().trim(), "SELECT 42");
        assert!(ws.busy.is_none() && ws.result.is_none());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod desktop_flow {
    use super::*;
    use futures_util::StreamExt;
    use iced_runtime::{Action, task};

    async fn settle(workspace: &mut Workspace, first: Task<Message>) {
        let mut tasks = std::collections::VecDeque::from([first]);
        while let Some(task) = tasks.pop_front() {
            if let Some(mut stream) = task::into_stream(task) {
                while let Some(action) = stream.next().await {
                    if let Action::Output(msg) = action {
                        tasks.push_back(workspace.update(msg));
                    }
                }
            }
        }
    }

    #[test]
    fn format_preserves_sql_and_is_idempotent() {
        let mut workspace = Workspace::default();
        workspace.editor = text_editor::Content::with_text(
            "select a,b from example where a='x' and b -- keep this note\n= 2",
        );
        let _ = workspace.update(Message::Format);
        let formatted = workspace.editor.text();
        assert!(formatted.contains("SELECT"));
        assert!(formatted.contains("'x'"));
        assert!(formatted.contains("-- keep this note"));
        assert!(formatted.contains("= 2"));
        assert!(!workspace.warning, "{:?}", workspace.status);
        let _ = workspace.update(Message::Format);
        assert_eq!(workspace.editor.text(), formatted);
    }

    #[test]
    fn format_rejects_empty_sql_without_changing_editor() {
        let mut workspace = Workspace::default();
        workspace.editor = text_editor::Content::with_text("   ");
        let _ = workspace.update(Message::Format);
        assert!(workspace.warning);
        assert_eq!(workspace.editor.text(), "   ");
        assert!(
            workspace
                .status
                .as_deref()
                .unwrap()
                .contains("没有可格式化")
        );
    }

    #[test]
    #[ignore = "requires explicitly isolated XDG_DATA_HOME; run only with the documented fixture"]
    fn create_connect_execute_and_reopen_history() {
        let home = std::env::var_os("OSHELL_SQL_UI_TEST_ROOT").expect("isolated test root");
        let root = std::path::PathBuf::from(home);
        assert_eq!(
            std::env::var_os("XDG_DATA_HOME").unwrap(),
            root.join("data").into_os_string()
        );
        assert!(root.is_absolute() && root.starts_with("/tmp"));
        let file = root.join("fixture.sqlite");
        let db = rusqlite::Connection::open(&file).unwrap();
        db.execute_batch(
            "CREATE TABLE example(value TEXT); INSERT INTO example VALUES('verified');",
        )
        .unwrap();
        drop(db);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let mut workspace = Workspace::default();
            for message in [
                Message::New,
                Message::Kind(Kind::Sqlite),
                Message::EditField(Field::Name, "Temporary SQLite".into()),
                Message::EditField(Field::File, file.to_string_lossy().into_owned()),
                Message::Save,
                Message::Connect,
            ] {
                let task = workspace.update(message);
                settle(&mut workspace, task).await;
            }
            assert!(workspace.session.is_some(), "{:?}", workspace.status);
            workspace.editor = text_editor::Content::with_text("SELECT value FROM example");
            let task = workspace.update(Message::Execute);
            settle(&mut workspace, task).await;
            assert_eq!(
                workspace.result.as_ref().unwrap().rows,
                vec![vec!["verified"]]
            );
            assert_eq!(workspace.log.len(), 1);
            let mut reopened = Workspace::default();
            let task = reopened.enter();
            settle(&mut reopened, task).await;
            assert!(reopened.session.is_none());
            assert_eq!(reopened.log[0].sql, "SELECT value FROM example");
            assert!(reopened.log[0].ok);
        });
    }
}
