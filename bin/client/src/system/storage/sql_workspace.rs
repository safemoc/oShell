//! Local-only SQL profiles and execution history; never stores a connection password.
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const HISTORY_LIMIT: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Kind {
    Pg,
    MySql,
    Sqlite,
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pg => "PostgreSQL",
            Self::MySql => "MySQL",
            Self::Sqlite => "SQLite",
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Profile {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) group: String,
    pub(crate) kind: Kind,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) db: String,
    pub(crate) user: String,
    pub(crate) file: String,
    pub(crate) loopback: bool,
    pub(crate) read_only: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct History {
    pub(crate) sql: String,
    pub(crate) ok: bool,
    pub(crate) timestamp: u64,
}

fn initialize(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS sql_profile (id TEXT PRIMARY KEY, spec TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS sql_history (
            id INTEGER PRIMARY KEY, profile_id TEXT NOT NULL REFERENCES sql_profile(id) ON DELETE CASCADE,
            sql TEXT NOT NULL, ok INTEGER NOT NULL, timestamp INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS sql_history_by_profile ON sql_history(profile_id, id DESC);")
}

fn local() -> Result<Connection, String> {
    let db = super::open("sql-workspace.sqlite3").map_err(|_| "无法打开 SQL 工作区".to_owned())?;
    initialize(&db).map_err(|_| "无法初始化 SQL 工作区".to_owned())?;
    Ok(db)
}

pub(crate) fn profiles() -> Result<Vec<Profile>, String> {
    let db = local()?;
    let mut stmt = db
        .prepare("SELECT spec FROM sql_profile ORDER BY rowid DESC")
        .map_err(|_| "无法读取连接配置")?;
    let values = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| "无法读取连接配置")?;
    values
        .map(|value| {
            let spec = value.map_err(|_| "连接配置不可读".to_owned())?;
            serde_json::from_str(&spec).map_err(|_| "连接配置格式无效".to_owned())
        })
        .collect()
}

pub(crate) fn save(profile: &Profile) -> Result<(), String> {
    let db = local()?;
    let spec = serde_json::to_string(profile).map_err(|_| "连接配置格式无效".to_owned())?;
    db.execute("INSERT INTO sql_profile(id,spec) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET spec=excluded.spec",
        params![profile.id,spec]).map_err(|_| "保存连接配置失败".to_owned())?;
    Ok(())
}

pub(crate) fn history(profile: &str) -> Result<Vec<History>, String> {
    read_history(&local()?, profile).map_err(|_| "无法读取 SQL 历史".into())
}

fn read_history(db: &Connection, profile: &str) -> rusqlite::Result<Vec<History>> {
    let mut s = db.prepare(
        "SELECT sql,ok,timestamp FROM sql_history WHERE profile_id=?1 ORDER BY id DESC LIMIT ?2",
    )?;
    s.query_map(params![profile, HISTORY_LIMIT], |r| {
        Ok(History {
            sql: r.get(0)?,
            ok: r.get(1)?,
            timestamp: r.get(2)?,
        })
    })?
    .collect()
}

pub(crate) fn append(profile: &str, sql: &str, ok: bool) -> Result<Vec<History>, String> {
    let mut db = local()?;
    append_to(&mut db, profile, sql, ok).map_err(|_| "SQL 已运行，但写入本地历史失败".into())
}

fn append_to(
    db: &mut Connection,
    profile: &str,
    sql: &str,
    ok: bool,
) -> rusqlite::Result<Vec<History>> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |n| n.as_secs());
    let tx = db.transaction()?;
    let exists = tx
        .query_row("SELECT 1 FROM sql_profile WHERE id=?1", [profile], |row| {
            row.get::<_, u8>(0)
        })
        .optional()?;
    if exists.is_some() {
        tx.execute(
            "INSERT INTO sql_history(profile_id,sql,ok,timestamp) VALUES(?1,?2,?3,?4)",
            params![profile, sql, ok, timestamp],
        )?;
        tx.execute(
            "DELETE FROM sql_history WHERE profile_id=?1 AND id NOT IN
            (SELECT id FROM sql_history WHERE profile_id=?1 ORDER BY id DESC LIMIT ?2)",
            params![profile, HISTORY_LIMIT],
        )?;
    }
    tx.commit()?;
    read_history(db, profile)
}

pub(crate) fn clear(profile: &str) -> Result<(), String> {
    local()?
        .execute("DELETE FROM sql_history WHERE profile_id=?1", [profile])
        .map_err(|_| "无法清空本连接历史".to_owned())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_profiles_without_group_still_load() {
        let profile: Profile = serde_json::from_str(
            r#"{"id":"a","name":"Old","kind":"Pg","host":"localhost","port":5432,"db":"db","user":"u","file":"","loopback":false,"read_only":true}"#,
        )
        .unwrap();
        assert!(profile.group.is_empty());
    }

    #[test]
    fn history_is_scoped_and_bounded() {
        let mut db = Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        db.execute(
            "INSERT INTO sql_profile(id,spec) VALUES('a','{}'),('b','{}')",
            [],
        )
        .unwrap();
        for i in 0..105 {
            append_to(&mut db, "a", &format!("SELECT {i}"), i != 104).unwrap();
        }
        append_to(&mut db, "b", "SELECT 1", true).unwrap();
        let log = read_history(&db, "a").unwrap();
        assert_eq!(log.len(), 100);
        assert!(!log[0].ok);
        assert_eq!(log[0].sql, "SELECT 104");
        assert_eq!(read_history(&db, "b").unwrap().len(), 1);
    }
}
