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
#[serde(deny_unknown_fields)]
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
    db.execute_batch(
        "PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS sql_profile (id TEXT PRIMARY KEY, spec TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS sql_history (
            id INTEGER PRIMARY KEY, profile_id TEXT NOT NULL,
            sql TEXT NOT NULL, ok INTEGER NOT NULL, timestamp INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS sql_history_by_profile ON sql_history(profile_id, id DESC);",
    )?;
    let old = db
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='sql_history'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_default();
    if old.to_ascii_lowercase().contains("on delete cascade") {
        db.execute_batch(
            "PRAGMA foreign_keys=OFF;
             BEGIN IMMEDIATE;
             DROP TABLE IF EXISTS sql_history_migrating;
             CREATE TABLE sql_history_migrating (
                 id INTEGER PRIMARY KEY, profile_id TEXT NOT NULL,
                 sql TEXT NOT NULL, ok INTEGER NOT NULL, timestamp INTEGER NOT NULL
             );
             INSERT INTO sql_history_migrating(id,profile_id,sql,ok,timestamp)
                 SELECT id,profile_id,sql,ok,timestamp FROM sql_history;
             DROP TABLE sql_history;
             ALTER TABLE sql_history_migrating RENAME TO sql_history;
             CREATE INDEX IF NOT EXISTS sql_history_by_profile ON sql_history(profile_id, id DESC);
             COMMIT;
             PRAGMA foreign_keys=ON;",
        )?;
    }
    Ok(())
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
    validate_profile(profile)?;
    let db = local()?;
    let spec = serde_json::to_string(profile).map_err(|_| "连接配置格式无效".to_owned())?;
    db.execute("INSERT INTO sql_profile(id,spec) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET spec=excluded.spec",
        params![profile.id,spec]).map_err(|_| "保存连接配置失败".to_owned())?;
    Ok(())
}

fn validate_profile(profile: &Profile) -> Result<(), String> {
    let clean = |value: &str, max: usize, required: bool| {
        (required || value.is_empty()) && value.len() <= max && !value.chars().any(char::is_control)
    };
    let valid = profile.id.len() <= 128
        && profile
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        && !profile.id.is_empty()
        && !profile.name.trim().is_empty()
        && clean(&profile.name, 160, true)
        && clean(&profile.group, 64, false)
        && match profile.kind {
            Kind::Sqlite => {
                clean(&profile.file, 4096, true)
                    && std::path::Path::new(&profile.file).is_absolute()
                    && profile.host.is_empty()
                    && profile.db.is_empty()
                    && profile.user.is_empty()
                    && !profile.loopback
            }
            Kind::Pg | Kind::MySql => {
                clean(&profile.host, 512, true)
                    && clean(&profile.db, 256, true)
                    && clean(&profile.user, 256, true)
                    && profile.file.is_empty()
                    && profile.port > 0
                    && (!profile.loopback
                        || ["127.0.0.1", "::1", "localhost"].contains(&profile.host.as_str()))
            }
        };
    if valid {
        Ok(())
    } else {
        Err("无效的 SQL 连接配置快照。".into())
    }
}

pub(crate) fn sync_profiles() -> Result<Vec<Profile>, String> {
    let mut list = profiles()?;
    list.sort_by(|left, right| left.id.cmp(&right.id));
    for profile in &list {
        validate_profile(profile)?;
    }
    Ok(list)
}

pub(crate) fn validate_profiles(items: &[Profile]) -> Result<(), String> {
    if items.len() > 1024 {
        return Err("SQL 连接配置数量超过限制。".into());
    }
    let mut ids = std::collections::HashSet::new();
    for profile in items {
        validate_profile(profile)?;
        if !ids.insert(profile.id.as_str()) {
            return Err("SQL 连接配置 ID 重复。".into());
        }
    }
    Ok(())
}

pub(crate) fn replace_profiles(items: &[Profile]) -> Result<(), String> {
    validate_profiles(items)?;
    let mut db = local()?;
    let tx = db
        .transaction()
        .map_err(|_| "无法开始保存 SQL 连接配置".to_owned())?;
    let existing = {
        let mut statement = tx
            .prepare("SELECT id FROM sql_profile")
            .map_err(|_| "无法读取 SQL 连接配置".to_owned())?;
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|_| "无法读取 SQL 连接配置".to_owned())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| "无法读取 SQL 连接配置".to_owned())?
    };
    let wanted = items
        .iter()
        .map(|profile| profile.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    for id in existing {
        if !wanted.contains(id.as_str()) {
            tx.execute("DELETE FROM sql_profile WHERE id=?1", [id])
                .map_err(|_| "无法更新 SQL 连接配置".to_owned())?;
        }
    }
    for profile in items {
        let spec = serde_json::to_string(profile).map_err(|_| "连接配置格式无效".to_owned())?;
        tx.execute(
            "INSERT INTO sql_profile(id,spec) VALUES(?1,?2)
             ON CONFLICT(id) DO UPDATE SET spec=excluded.spec",
            params![profile.id, spec],
        )
        .map_err(|_| "无法更新 SQL 连接配置".to_owned())?;
    }
    tx.commit().map_err(|_| "无法保存 SQL 连接配置".to_owned())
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
