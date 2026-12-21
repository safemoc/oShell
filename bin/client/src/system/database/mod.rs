use crate::system::credentials::Secret;
use futures_util::TryStreamExt;
use sqlx_core::{
    Either,
    column::Column,
    connection::{ConnectOptions, Connection as _},
    error::Error as SqlxError,
    executor::Executor,
    row::Row,
    statement::Statement,
    type_info::TypeInfo,
    value::ValueRef,
};
use sqlx_mysql::{MySqlConnectOptions, MySqlConnection, MySqlRow, MySqlSslMode};
use sqlx_postgres::{PgConnectOptions, PgConnection, PgRow, PgSslMode};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;

const ROWS: usize = 500;
const COLUMNS: usize = 128;
const CELL: usize = 1024;
const BUDGET: usize = 2 * 1024 * 1024;
const QUERY_TIMEOUT: Duration = Duration::from_secs(25);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Engine {
    #[default]
    Postgres,
    MySql,
    Sqlite,
}
impl std::fmt::Display for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Postgres => "PostgreSQL",
            Self::MySql => "MySQL",
            Self::Sqlite => "SQLite",
        })
    }
}
#[derive(Debug, Clone)]
pub(crate) struct Options {
    pub(crate) engine: Engine,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) database: String,
    pub(crate) user: String,
    pub(crate) password: Secret,
    pub(crate) sqlite_path: PathBuf,
    pub(crate) allow_insecure_loopback: bool,
    pub(crate) read_only: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            engine: Engine::Postgres,
            host: "localhost".into(),
            port: 5432,
            database: String::new(),
            user: String::new(),
            password: Secret::default(),
            sqlite_path: PathBuf::new(),
            allow_insecure_loopback: false,
            read_only: true,
        }
    }
}
#[derive(Debug, Clone, Default)]
pub(crate) struct QueryResult {
    pub(crate) columns: Vec<String>,
    pub(crate) rows: Vec<Vec<String>>,
    pub(crate) affected: u64,
    pub(crate) truncated: bool,
}
#[derive(Debug, Clone, Default)]
pub(crate) struct Schema {
    pub(crate) namespaces: Vec<SchemaNamespace>,
    pub(crate) truncated: bool,
}
#[derive(Debug, Clone, Default)]
pub(crate) struct SchemaNamespace {
    pub(crate) name: String,
    pub(crate) tables: Vec<SchemaTable>,
}
#[derive(Debug, Clone, Default)]
pub(crate) struct SchemaTable {
    pub(crate) name: String,
    pub(crate) columns: Vec<String>,
}
#[derive(Clone)]
pub(crate) struct Session {
    inner: Kind,
    read_only: bool,
}
#[derive(Clone)]
enum Kind {
    Pg(Arc<AsyncMutex<Option<PgConnection>>>),
    My(Arc<AsyncMutex<Option<MySqlConnection>>>),
    Sqlite(Arc<Mutex<rusqlite::Connection>>),
}
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DatabaseSession(..)")
    }
}
fn loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}
fn connection_error(e: SqlxError) -> String {
    match &e {
        SqlxError::Database(e) => format!(
            "数据库拒绝连接（{}）：{}",
            e.code()
                .as_deref()
                .map_or(crate::i18n::localize("未知错误"), str::to_owned),
            scrub(e.message())
        ),
        SqlxError::Io(e) => format!("无法连接数据库：{}", e.kind()),
        SqlxError::Tls(_) => "TLS 校验失败：请核对证书及主机名".into(),
        _ => "数据库连接失败，请核对地址、认证和数据库名".into(),
    }
}
fn scrub(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(360)
        .collect()
}
pub(crate) async fn connect(o: Options) -> Result<Session, String> {
    let ro = o.read_only;
    if o.engine != Engine::Sqlite
        && (o.host.trim().is_empty()
            || o.port == 0
            || o.database.trim().is_empty()
            || o.user.trim().is_empty()
            || o.host.starts_with('/')
            || o.host.chars().any(char::is_control))
    {
        return Err("请输入有效的主机、端口、数据库和用户名".into());
    }
    if o.engine != Engine::Sqlite && o.allow_insecure_loopback && !loopback(&o.host) {
        return Err("只可对本机回环连接禁用 TLS".into());
    }
    match o.engine {
        Engine::Postgres => {
            let settings = PgConnectOptions::new_without_pgpass()
                .host(&o.host)
                .port(o.port)
                .username(&o.user)
                .database(&o.database)
                .password(o.password.expose())
                .ssl_mode(if o.allow_insecure_loopback {
                    PgSslMode::Disable
                } else {
                    PgSslMode::VerifyFull
                })
                .disable_statement_logging();
            let c = tokio::time::timeout(CONNECT_TIMEOUT, PgConnection::connect_with(&settings))
                .await
                .map_err(|_| "连接 PostgreSQL 超时")?
                .map_err(|e| redact_password(connection_error(e), o.password.expose()))?;
            Ok(Session {
                inner: Kind::Pg(Arc::new(AsyncMutex::new(Some(c)))),
                read_only: ro,
            })
        }
        Engine::MySql => {
            let settings = MySqlConnectOptions::new()
                .host(&o.host)
                .port(o.port)
                .username(&o.user)
                .database(&o.database)
                .password(o.password.expose())
                .ssl_mode(if o.allow_insecure_loopback {
                    MySqlSslMode::Disabled
                } else {
                    MySqlSslMode::VerifyIdentity
                })
                .disable_statement_logging();
            let c = tokio::time::timeout(CONNECT_TIMEOUT, MySqlConnection::connect_with(&settings))
                .await
                .map_err(|_| "连接 MySQL 超时")?
                .map_err(|e| redact_password(connection_error(e), o.password.expose()))?;
            Ok(Session {
                inner: Kind::My(Arc::new(AsyncMutex::new(Some(c)))),
                read_only: ro,
            })
        }
        Engine::Sqlite => {
            let c = tokio::task::spawn_blocking(move || open_sqlite(o.sqlite_path, ro))
                .await
                .map_err(|_| "SQLite 连接任务异常")??;
            Ok(Session {
                inner: Kind::Sqlite(Arc::new(Mutex::new(c))),
                read_only: ro,
            })
        }
    }
}
fn redact_password(message: String, password: &str) -> String {
    if password.is_empty() {
        message
    } else {
        message.replace(password, "[已隐藏]")
    }
}
fn open_sqlite(path: PathBuf, ro: bool) -> Result<rusqlite::Connection, String> {
    use rusqlite::{
        OpenFlags,
        hooks::{AuthAction, Authorization},
    };
    if !path.is_absolute() || !path.is_file() {
        return Err("请选择真实存在的 SQLite 文件（绝对路径）".into());
    }
    let c = rusqlite::Connection::open_with_flags(
        path,
        if ro {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        },
    )
    .map_err(|e| scrub(&e.to_string()))?;
    c.busy_timeout(Duration::from_secs(3))
        .map_err(|e| scrub(&e.to_string()))?;
    c.authorizer(Some(|ctx: rusqlite::hooks::AuthContext<'_>| {
        match ctx.action {
            AuthAction::Attach { .. } | AuthAction::Detach { .. } => Authorization::Deny,
            _ => Authorization::Allow,
        }
    }));
    c.query_row("PRAGMA schema_version", [], |r| r.get::<_, i64>(0))
        .map_err(|e| scrub(&e.to_string()))?;
    Ok(c)
}
impl Session {
    pub(crate) async fn execute(&self, sql: String) -> Result<QueryResult, String> {
        let sql = sql.trim();
        if sql.is_empty() || sql.len() > 256 * 1024 || sql.contains('\0') {
            return Err("请输入有效 SQL（最多 256 KiB）".into());
        }
        match &self.inner {
            Kind::Pg(inner) => {
                let mut guard = inner.lock().await;
                let c = guard.as_mut().ok_or("连接已断开，请重新连接")?;
                match tokio::time::timeout(QUERY_TIMEOUT, run_pg(c, sql, self.read_only)).await {
                    Ok(result) => result.map_err(|e| scrub(&e.to_string())),
                    Err(_) => {
                        *guard = None;
                        Err("SQL 执行超时，连接已断开；执行结果未知".into())
                    }
                }
            }
            Kind::My(inner) => {
                let mut guard = inner.lock().await;
                let c = guard.as_mut().ok_or("连接已断开，请重新连接")?;
                match tokio::time::timeout(QUERY_TIMEOUT, run_my(c, sql, self.read_only)).await {
                    Ok(result) => result.map_err(|e| scrub(&e.to_string())),
                    Err(_) => {
                        *guard = None;
                        Err("SQL 执行超时，连接已断开；执行结果未知".into())
                    }
                }
            }
            Kind::Sqlite(inner) => {
                let inner = inner.clone();
                let sql = sql.to_owned();
                tokio::task::spawn_blocking(move || {
                    let conn = inner.lock().map_err(|_| "SQLite 连接已失效")?;
                    let deadline = Instant::now() + QUERY_TIMEOUT;
                    conn.progress_handler(2048, Some(move || Instant::now() > deadline));
                    let result = run_sqlite(&conn, &sql);
                    conn.progress_handler(0, None::<fn() -> bool>);
                    result
                })
                .await
                .map_err(|_| "SQLite 查询任务异常")?
            }
        }
    }

    /// Reads the visible schema on demand through the existing authenticated
    /// session. No statement is generated from user input here.
    pub(crate) async fn schema(&self) -> Result<Schema, String> {
        match &self.inner {
            Kind::Pg(inner) => {
                let mut guard = inner.lock().await;
                let c = guard.as_mut().ok_or("连接已断开，请重新连接")?;
                let result = tokio::time::timeout(
                    QUERY_TIMEOUT,
                    run_pg(
                        c,
                        "SELECT table_schema, table_name, column_name \
                         FROM information_schema.columns \
                         WHERE table_schema NOT IN ('pg_catalog', 'information_schema') \
                         AND table_schema NOT LIKE 'pg_toast%' \
                         ORDER BY table_schema, table_name, ordinal_position LIMIT 2000",
                        true,
                    ),
                )
                .await
                .map_err(|_| "读取结构超时".to_owned())?
                .map_err(|e| scrub(&e.to_string()))?;
                Ok(schema_from_result(result))
            }
            Kind::My(inner) => {
                let mut guard = inner.lock().await;
                let c = guard.as_mut().ok_or("连接已断开，请重新连接")?;
                let result = tokio::time::timeout(
                    QUERY_TIMEOUT,
                    run_my(
                        c,
                        "SELECT table_schema, table_name, column_name \
                         FROM information_schema.columns \
                         WHERE table_schema NOT IN \
                         ('mysql', 'information_schema', 'performance_schema', 'sys') \
                         ORDER BY table_schema, table_name, ordinal_position LIMIT 2000",
                        true,
                    ),
                )
                .await
                .map_err(|_| "读取结构超时".to_owned())?
                .map_err(|e| scrub(&e.to_string()))?;
                Ok(schema_from_result(result))
            }
            Kind::Sqlite(inner) => {
                let inner = inner.clone();
                tokio::task::spawn_blocking(move || {
                    let conn = inner.lock().map_err(|_| "SQLite 连接已失效")?;
                    sqlite_schema(&conn)
                })
                .await
                .map_err(|_| "SQLite 结构读取任务异常")?
            }
        }
    }
}

fn schema_from_result(result: QueryResult) -> Schema {
    let mut schema = Schema {
        truncated: result.truncated,
        ..Schema::default()
    };
    for mut row in result.rows {
        if row.len() < 3 {
            continue;
        }
        let column = row.pop().unwrap_or_default();
        let table = row.pop().unwrap_or_default();
        let namespace = row.pop().unwrap_or_default();
        if table.is_empty() {
            continue;
        }
        let ns = match schema.namespaces.last_mut() {
            Some(ns) if ns.name == namespace => ns,
            _ => {
                schema.namespaces.push(SchemaNamespace {
                    name: namespace,
                    tables: Vec::new(),
                });
                schema.namespaces.last_mut().expect("just pushed")
            }
        };
        let entry = match ns.tables.last_mut() {
            Some(entry) if entry.name == table => entry,
            _ => {
                ns.tables.push(SchemaTable {
                    name: table,
                    columns: Vec::new(),
                });
                ns.tables.last_mut().expect("just pushed")
            }
        };
        if !column.is_empty() {
            entry.columns.push(column);
        }
    }
    schema
}

fn sqlite_schema(conn: &rusqlite::Connection) -> Result<Schema, String> {
    let err = |e: rusqlite::Error| scrub(&e.to_string());
    let mut tables = conn
        .prepare(
            "SELECT name FROM sqlite_master \
             WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' \
             ORDER BY name LIMIT 201",
        )
        .map_err(err)?;
    let names = tables
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    let mut schema = Schema {
        namespaces: vec![SchemaNamespace {
            name: "main".into(),
            tables: Vec::new(),
        }],
        truncated: false,
    };
    for (index, name) in names.into_iter().enumerate() {
        if index == 200 {
            schema.truncated = true;
            break;
        }
        let mut stmt = conn
            .prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid")
            .map_err(err)?;
        let columns = stmt
            .query_map([name.clone()], |row| row.get::<_, String>(0))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        schema.namespaces[0]
            .tables
            .push(SchemaTable { name, columns });
    }
    Ok(schema)
}
fn run_sqlite(conn: &rusqlite::Connection, sql: &str) -> Result<QueryResult, String> {
    use rusqlite::{Batch, fallible_iterator::FallibleIterator, types::ValueRef};
    let err = |e: rusqlite::Error| scrub(&e.to_string());
    let mut batch = Batch::new(conn, sql);
    let mut stmt = batch.next().map_err(err)?.ok_or("请输入一条 SQL 语句")?;
    if batch.next().map_err(err)?.is_some() {
        return Err("每次只执行一条 SQL 语句".into());
    }
    let names = stmt.column_names();
    let mut out = result_columns(names.iter().copied());
    let count = out.columns.len();
    let mut budget = BUDGET;
    if names.is_empty() {
        out.affected = stmt.execute([]).map_err(err)? as u64;
        return Ok(out);
    }
    let readonly = stmt.readonly();
    let mut rows = stmt.query([]).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        if out.rows.len() == ROWS || budget == 0 {
            out.truncated = true;
            continue;
        }
        let mut values = vec![];
        for i in 0..count {
            values.push(match row.get_ref(i).map_err(err)? {
                ValueRef::Null => "NULL".into(),
                ValueRef::Integer(v) => v.to_string(),
                ValueRef::Real(v) => v.to_string(),
                ValueRef::Text(v) => bounded(
                    &String::from_utf8_lossy(&v[..v.len().min(CELL + 4)]),
                    &mut out.truncated,
                ),
                ValueRef::Blob(v) => format!("[二进制 · {} 字节]", v.len()),
            });
        }
        retain_row(&mut out, values, &mut budget);
    }
    if !readonly {
        out.affected = conn.changes();
    }
    Ok(out)
}
fn result_columns<'a>(names: impl Iterator<Item = &'a str>) -> QueryResult {
    let mut out = QueryResult::default();
    for name in names {
        if out.columns.len() == COLUMNS {
            out.truncated = true;
            break;
        }
        out.columns.push(bounded(name, &mut out.truncated));
    }
    out
}
fn bounded(s: &str, truncated: &mut bool) -> String {
    let mut n = s.len().min(CELL);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    if n < s.len() {
        *truncated = true;
    }
    s[..n].into()
}
fn retain_row(out: &mut QueryResult, row: Vec<String>, budget: &mut usize) {
    let storage = row
        .iter()
        .map(|s| s.len() + std::mem::size_of::<String>())
        .sum::<usize>();
    if storage > *budget {
        out.truncated = true;
        *budget = 0;
    } else {
        *budget -= storage;
        out.rows.push(row);
    }
}
macro_rules! run_network {
    ($name:ident,$run:ident,$conn:ty,$decode:ident,$tx:literal) => {
        #[allow(deprecated)]
        async fn $name(
            c: &mut $conn,
            sql: &str,
            read_only: bool,
        ) -> Result<QueryResult, SqlxError> {
            if read_only {
                let mut tx = c.begin_with($tx).await?;
                let result = $run(&mut tx, sql).await;
                let release = tx.rollback().await;
                return result.and_then(|value| release.map(|()| value));
            }
            $run(c, sql).await
        }
        #[allow(deprecated)]
        async fn $run(conn: &mut $conn, sql: &str) -> Result<QueryResult, SqlxError> {
            let stmt = conn.prepare(sql).await?;
            let mut out = result_columns(stmt.columns().iter().map(|col| col.name()));
            let mut budget = BUDGET;
            let mut rows = stmt.query().fetch_many(conn);
            while let Some(next) = rows.try_next().await? {
                match next {
                    Either::Left(done) => {
                        out.affected = out.affected.saturating_add(done.rows_affected())
                    }
                    Either::Right(row) => {
                        if out.rows.len() == ROWS || budget == 0 {
                            out.truncated = true;
                            continue;
                        }
                        let values = (0..out.columns.len())
                            .map(|i| bounded(&$decode(&row, i), &mut out.truncated))
                            .collect();
                        retain_row(&mut out, values, &mut budget);
                    }
                }
            }
            drop(rows);
            Ok(out)
        }
    };
}
run_network!(
    run_pg,
    run_prepared_pg,
    PgConnection,
    pg_value,
    "BEGIN READ ONLY"
);
run_network!(
    run_my,
    run_prepared_my,
    MySqlConnection,
    my_value,
    "START TRANSACTION READ ONLY"
);
macro_rules! value {
    ($row:expr,$i:expr,$ty:ty) => {
        $row.try_get_unchecked::<$ty, _>($i)
            .ok()
            .map(|x| x.to_string())
    };
}
fn pg_value(row: &PgRow, i: usize) -> String {
    if row.try_get_raw(i).is_ok_and(|v| v.is_null()) {
        return "NULL".into();
    }
    let kind = row.columns()[i].type_info().name();
    let result = match kind {
        "BOOL" => value!(row, i, bool),
        "INT2" => value!(row, i, i16),
        "INT4" => value!(row, i, i32),
        "INT8" => value!(row, i, i64),
        "FLOAT4" => value!(row, i, f32),
        "FLOAT8" => value!(row, i, f64),
        "UUID" => value!(row, i, uuid::Uuid),
        "JSON" | "JSONB" => value!(row, i, serde_json::Value),
        "BYTEA" => row
            .try_get_unchecked::<&[u8], _>(i)
            .ok()
            .map(|v| format!("[二进制 · {} 字节]", v.len())),
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "UNKNOWN" => value!(row, i, &str),
        _ => None,
    };
    result.unwrap_or_else(|| format!("[{kind}；可转换为 TEXT 查看]"))
}
fn my_value(row: &MySqlRow, i: usize) -> String {
    if row.try_get_raw(i).is_ok_and(|v| v.is_null()) {
        return "NULL".into();
    }
    let info = row.columns()[i].type_info();
    let kind = info.name();
    if kind.contains("INT") || kind == "YEAR" {
        if kind.contains("UNSIGNED") {
            if let Some(v) = value!(row, i, u64) {
                return v;
            }
        }
        if let Some(v) = value!(row, i, i64) {
            return v;
        }
    }
    let result = match kind {
        "FLOAT" => value!(row, i, f32),
        "DOUBLE" => value!(row, i, f64),
        "DECIMAL" | "CHAR" | "VARCHAR" | "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT"
        | "ENUM" | "SET" | "JSON" => value!(row, i, &str),
        "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" | "BINARY" | "VARBINARY" => row
            .try_get_unchecked::<&[u8], _>(i)
            .ok()
            .map(|v| format!("[二进制 · {} 字节]", v.len())),
        _ => None,
    };
    result.unwrap_or_else(|| format!("[{kind}；可转换为 CHAR 查看]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn sqlite_roundtrip_and_statement_boundary() {
        runtime().block_on(async {
            let file = tempfile::NamedTempFile::new().unwrap();
            let base = Options {
                engine: Engine::Sqlite,
                sqlite_path: file.path().to_path_buf(),
                ..Options::default()
            };
            let rw = connect(Options {
                read_only: false,
                ..base.clone()
            })
            .await
            .unwrap();
            rw.execute("CREATE TABLE t(val TEXT)".into()).await.unwrap();
            assert_eq!(
                rw.execute("INSERT INTO t VALUES ('hello')".into())
                    .await
                    .unwrap()
                    .affected,
                1
            );
            let result = rw
                .execute("SELECT val, NULL AS missing FROM t".into())
                .await
                .unwrap();
            assert_eq!(result.columns, ["val", "missing"]);
            assert_eq!(result.rows, [["hello", "NULL"]]);
            assert!(rw.execute("DELETE FROM t; SELECT 1".into()).await.is_err());
            let ro = connect(base).await.unwrap();
            assert_eq!(
                ro.execute("SELECT val FROM t".into()).await.unwrap().rows,
                [["hello"]]
            );
            assert!(ro.execute("DELETE FROM t".into()).await.is_err());
            assert!(
                ro.execute("ATTACH DATABASE ':memory:' AS injected".into())
                    .await
                    .is_err()
            );
        })
    }

    #[test]
    fn sqlite_caps_result_rows() {
        runtime().block_on(async {
            let file=tempfile::NamedTempFile::new().unwrap();
            let session=connect(Options { engine:Engine::Sqlite,sqlite_path:file.path().into(),..Options::default() }).await.unwrap();
            let sql="WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM r WHERE n<520) SELECT n FROM r";
            let result=session.execute(sql.into()).await.unwrap();
            assert_eq!(result.rows.len(),ROWS);
            assert!(result.truncated);
        });
    }

    #[test]
    fn sqlite_schema_is_read_on_demand() {
        runtime().block_on(async {
            let file = tempfile::NamedTempFile::new().unwrap();
            let session = connect(Options {
                engine: Engine::Sqlite,
                read_only: false,
                sqlite_path: file.path().into(),
                ..Options::default()
            })
            .await
            .unwrap();
            session
                .execute("CREATE TABLE example (id INTEGER, title TEXT)".into())
                .await
                .unwrap();
            session
                .execute("CREATE VIEW titles AS SELECT title FROM example".into())
                .await
                .unwrap();
            let schema = session.schema().await.unwrap();
            assert_eq!(schema.namespaces.len(), 1);
            assert_eq!(schema.namespaces[0].name, "main");
            let tables = &schema.namespaces[0].tables;
            let example = tables.iter().find(|t| t.name == "example").unwrap();
            assert_eq!(example.columns, ["id", "title"]);
            let view = tables.iter().find(|t| t.name == "titles").unwrap();
            assert_eq!(view.columns, ["title"]);
            assert!(!schema.truncated);
        });
    }

    #[test]
    fn refuses_nonloopback_plaintext() {
        let response = runtime().block_on(connect(Options {
            host: "example.test".into(),
            user: "fixture".into(),
            database: "fixture".into(),
            allow_insecure_loopback: true,
            ..Options::default()
        }));
        assert!(response.unwrap_err().contains("回环"));
    }

    #[test]
    #[ignore = "requires disposable PostgreSQL and MySQL fixtures bound to 127.0.0.1"]
    fn live_databases() {
        runtime().block_on(async {
            for (engine, port_env) in [
                (Engine::Postgres, "OSHELL_TEST_PG_PORT"),
                (Engine::MySql, "OSHELL_TEST_MYSQL_PORT"),
            ] {
                let options = Options {
                    engine,
                    host: "127.0.0.1".into(),
                    port: std::env::var(port_env).unwrap().parse().unwrap(),
                    user: "fixture".into(),
                    database: "fixture".into(),
                    password: Secret::new(std::env::var("OSHELL_TEST_DB_PASSWORD").unwrap()),
                    allow_insecure_loopback: true,
                    read_only: false,
                    ..Options::default()
                };
                let session = connect(options.clone()).await.unwrap();
                session
                    .execute("CREATE TABLE t(val VARCHAR(20))".into())
                    .await
                    .unwrap();
                assert_eq!(
                    session
                        .execute("INSERT INTO t VALUES ('hello')".into())
                        .await
                        .unwrap()
                        .affected,
                    1
                );
                assert_eq!(
                    session
                        .execute("SELECT val FROM t".into())
                        .await
                        .unwrap()
                        .rows,
                    [["hello"]]
                );
                assert!(
                    session
                        .execute("DELETE FROM t; SELECT 1".into())
                        .await
                        .is_err()
                );
                let ro = connect(Options {
                    read_only: true,
                    ..options
                })
                .await
                .unwrap();
                assert_eq!(
                    ro.execute("SELECT val FROM t".into()).await.unwrap().rows,
                    [["hello"]]
                );
                assert!(ro.execute("DELETE FROM t".into()).await.is_err());
                assert_eq!(
                    ro.execute("SELECT val FROM t".into()).await.unwrap().rows,
                    [["hello"]]
                );
            }
        });
    }
}
