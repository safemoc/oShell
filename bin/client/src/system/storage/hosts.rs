use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::system::ssh::{Auth, Endpoint, HostOptions};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i64)]
pub(crate) enum Status {
    #[default]
    Unknown = 0,
    Online = 1,
    Offline = 2,
}

impl Status {
    pub(crate) fn from_db(value: i64) -> Self {
        match value {
            1 => Self::Online,
            2 => Self::Offline,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Host {
    pub(crate) id: i64,
    pub(crate) stable_id: String,
    pub(crate) name: String,
    pub(crate) endpoint: Endpoint,
    pub(crate) options: HostOptions,
    pub(crate) group: Group,
    pub(crate) notes: String,
    pub(crate) jump_ids: Vec<i64>,
    pub(crate) tags: Vec<String>,
    pub(crate) status: Status,
    pub(crate) favorite: bool,
    pub(crate) last_used_order: Option<i64>,
    pub(crate) recent_sessions: Vec<RecentSession>,
    pub(crate) credential_id: Option<String>,
    pub(crate) library_credential_id: Option<i64>,
}

impl Host {
    pub(crate) fn has_route(&self) -> bool {
        !self.jump_ids.is_empty()
            || !self.options.inline_hops.is_empty()
            || self.options.proxy.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecentSession {
    pub(crate) attempt: i64,
    pub(crate) started_at: String,
    pub(crate) duration_seconds: Option<i64>,
}
const SESSION_HISTORY_LIMIT: i64 = 10;

pub(crate) struct StatusProbe {
    pub(crate) id: i64,
    pub(crate) attempt: i64,
    pub(crate) address: String,
    pub(crate) port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub(crate) id: Option<i64>,
    pub(crate) parent_id: Option<i64>,
    pub(crate) color: u8,
    pub(crate) name: String,
}

impl Group {
    pub(crate) fn ungrouped() -> Self {
        Self {
            id: None,
            parent_id: None,
            color: 0,
            name: "未分组".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Inventory {
    pub(crate) hosts: Vec<Host>,
    pub(crate) groups: Vec<Group>,
    pub(crate) tags: Vec<String>,
    pub(crate) credentials: Vec<SavedCredential>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SavedCredential {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) username: String,
    pub(crate) key_path: Option<String>,
    pub(crate) secret_id: Option<String>,
}

pub(crate) struct CredentialRecord<'a> {
    pub(crate) name: &'a str,
    pub(crate) username: &'a str,
    pub(crate) key_path: Option<&'a str>,
    pub(crate) secret_id: Option<&'a str>,
}

impl CredentialRecord<'_> {
    fn insert(&self, connection: &Connection) -> Result<i64> {
        let (password, passphrase) = if self.key_path.is_none() {
            (self.secret_id, None)
        } else {
            (None, self.secret_id)
        };
        connection.query_row(
            "INSERT INTO credentials(name,username,password_id,key_path,passphrase_id,sync_id)
             VALUES (?1,?2,?3,?4,?5,lower(hex(randomblob(16)))) RETURNING id",
            params![
                self.name,
                self.username,
                password,
                self.key_path,
                passphrase
            ],
            |row| row.get(0),
        )
    }
}

pub(crate) struct HostUpdate<'a> {
    pub(crate) id: Option<i64>,
    pub(crate) name: &'a str,
    pub(crate) group_id: Option<i64>,
    pub(crate) notes: &'a str,
    pub(crate) jump_ids: &'a [i64],
    pub(crate) tags: &'a [String],
    pub(crate) clear_password: bool,
    pub(crate) library_credential_id: Option<i64>,
    pub(crate) new_library_credential: Option<CredentialRecord<'a>>,
    pub(crate) options: HostOptions,
}

pub(crate) struct Store(Connection);
type Result<T> = rusqlite::Result<T>;
const UPDATE_STATUS: &str = "UPDATE hosts SET status=?1 WHERE id=?2 AND attempt=?3";

impl Store {
    pub(crate) fn open() -> std::result::Result<Self, Box<dyn std::error::Error>> {
        Ok(Self::initialize(super::open("hosts.sqlite3")?)?)
    }

    #[cfg(test)]
    pub(crate) fn in_memory() -> Result<Self> {
        Self::initialize(Connection::open_in_memory()?)
    }

    fn initialize(mut connection: Connection) -> Result<Self> {
        connection.pragma_update(None, "foreign_keys", true)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS host_groups (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                parent_id INTEGER REFERENCES host_groups(id),
                color INTEGER NOT NULL DEFAULT 0 CHECK(color BETWEEN 0 AND 9)
            );
            CREATE TABLE IF NOT EXISTS tags (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE COLLATE NOCASE
            );
            CREATE TABLE IF NOT EXISTS hosts (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                address TEXT NOT NULL,
                port INTEGER NOT NULL CHECK(port BETWEEN 1 AND 65535),
                username TEXT NOT NULL,
                group_id INTEGER REFERENCES host_groups(id) ON DELETE SET NULL,
                notes TEXT NOT NULL,
                auth INTEGER NOT NULL CHECK(auth BETWEEN 0 AND 3),
                key_path TEXT NOT NULL,
                status INTEGER NOT NULL DEFAULT 0 CHECK(status BETWEEN 0 AND 2),
                attempt INTEGER NOT NULL DEFAULT 0,
                credential_id TEXT,
                favorite INTEGER NOT NULL DEFAULT 0 CHECK(favorite IN (0, 1)),
                last_used_order INTEGER,
                options TEXT NOT NULL DEFAULT '{}'
            );
            CREATE TABLE IF NOT EXISTS host_recent_sessions (
                id INTEGER PRIMARY KEY,
                host_id INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
                attempt INTEGER NOT NULL,
                started_at INTEGER NOT NULL,
                ended_at INTEGER,
                UNIQUE(host_id,attempt)
            );
            CREATE INDEX IF NOT EXISTS idx_host_recent_sessions ON host_recent_sessions(host_id,id DESC);
            CREATE TABLE IF NOT EXISTS host_tags (
                host_id INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
                tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                PRIMARY KEY (host_id, tag_id)
            );
            CREATE TABLE IF NOT EXISTS host_jumps (
                host_id INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
                position INTEGER NOT NULL CHECK(position BETWEEN 0 AND 5),
                jump_id INTEGER NOT NULL REFERENCES hosts(id) ON DELETE RESTRICT,
                CHECK(host_id <> jump_id),
                PRIMARY KEY(host_id, position),
                UNIQUE(host_id, jump_id)
            );
            CREATE TABLE IF NOT EXISTS credentials (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                password_id TEXT UNIQUE,
                key_path TEXT,
                sync_id TEXT,
                CHECK ((password_id IS NULL) <> (key_path IS NULL))
            );
            CREATE TABLE IF NOT EXISTS managed_identity_sync (
                cloud_id TEXT PRIMARY KEY,
                credential_id INTEGER NOT NULL UNIQUE REFERENCES credentials(id) ON DELETE CASCADE
            );",
        )?;
        for (table, column, migration) in [
            (
                "host_groups",
                "parent_id",
                "ALTER TABLE host_groups ADD COLUMN parent_id INTEGER REFERENCES host_groups(id)",
            ),
            (
                "host_groups",
                "color",
                "ALTER TABLE host_groups ADD COLUMN color INTEGER NOT NULL DEFAULT 0 CHECK(color BETWEEN 0 AND 9)",
            ),
            (
                "hosts",
                "credential_id",
                "ALTER TABLE hosts ADD COLUMN credential_id TEXT",
            ),
            (
                "credentials",
                "username",
                "ALTER TABLE credentials ADD COLUMN username TEXT NOT NULL DEFAULT ''",
            ),
            (
                "credentials",
                "passphrase_id",
                "ALTER TABLE credentials ADD COLUMN passphrase_id TEXT",
            ),
            (
                "hosts",
                "library_credential_id",
                "ALTER TABLE hosts ADD COLUMN library_credential_id INTEGER REFERENCES credentials(id) ON DELETE RESTRICT",
            ),
            (
                "hosts",
                "favorite",
                "ALTER TABLE hosts ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0 CHECK(favorite IN (0, 1))",
            ),
            (
                "hosts",
                "last_used_order",
                "ALTER TABLE hosts ADD COLUMN last_used_order INTEGER",
            ),
            (
                "credentials",
                "sync_id",
                "ALTER TABLE credentials ADD COLUMN sync_id TEXT",
            ),
            (
                "hosts",
                "options",
                "ALTER TABLE hosts ADD COLUMN options TEXT NOT NULL DEFAULT '{}'",
            ),
        ] {
            let exists: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
                [table, column],
                |row| row.get(0),
            )?;
            if !exists {
                transaction.execute_batch(migration)?;
            }
        }
        if !transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('hosts') WHERE name='stable_id')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            transaction
                .execute_batch("ALTER TABLE hosts ADD COLUMN stable_id TEXT NOT NULL DEFAULT ''")?;
        }
        transaction.execute_batch(
            "UPDATE hosts SET stable_id=lower(hex(randomblob(16))) WHERE stable_id='';
             CREATE UNIQUE INDEX IF NOT EXISTS hosts_stable_id ON hosts(stable_id) WHERE stable_id <> '';
             CREATE TRIGGER IF NOT EXISTS hosts_new_stable_id AFTER INSERT ON hosts
             WHEN NEW.stable_id = '' BEGIN
                 UPDATE hosts SET stable_id=lower(hex(randomblob(16))) WHERE id=NEW.id;
             END;"
        )?;
        transaction.execute_batch(
            "UPDATE credentials SET sync_id=(SELECT cloud_id FROM managed_identity_sync s WHERE s.credential_id=credentials.id)
             WHERE (sync_id IS NULL OR sync_id='') AND EXISTS(SELECT 1 FROM managed_identity_sync s WHERE s.credential_id=credentials.id);
             UPDATE credentials SET sync_id=lower(hex(randomblob(16))) WHERE sync_id IS NULL OR sync_id='';
             CREATE UNIQUE INDEX IF NOT EXISTS credentials_sync_id ON credentials(sync_id);",
        )?;
        transaction.commit()?;
        Ok(Self(connection))
    }

    pub(crate) fn read(&self) -> Result<Inventory> {
        let tx = self.0.unchecked_transaction()?;
        let groups = tx
            .prepare("SELECT id, name, parent_id, color FROM host_groups ORDER BY name")?
            .query_map([], |row| {
                Ok(Group {
                    id: Some(row.get(0)?),
                    name: row.get(1)?,
                    parent_id: row.get(2)?,
                    color: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let tags = tx
            .prepare("SELECT name FROM tags ORDER BY name")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>>>()?;
        let credentials = tx
            .prepare("SELECT id, name, username, key_path, COALESCE(password_id, passphrase_id) FROM credentials ORDER BY id DESC")?
            .query_map([], |row| {
                Ok(SavedCredential {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    username: row.get(2)?,
                    key_path: row.get(3)?,
                    secret_id: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let mut hosts: Vec<Host> = tx
            .prepare(
                "SELECT h.id, h.name, h.address, h.port, h.username, g.id, g.name, h.notes, h.auth,
                    h.key_path, h.status, h.credential_id, g.parent_id, g.color, h.library_credential_id,
                    h.favorite, h.last_used_order, h.stable_id, h.options
             FROM hosts h LEFT JOIN host_groups g ON h.group_id = g.id
             ORDER BY h.name COLLATE NOCASE, h.id",
            )?
            .query_map([], |row| {
                let group = match row.get::<_, Option<i64>>(5)? {
                    Some(id) => Group {
                        id: Some(id),
                        name: row.get(6)?,
                        parent_id: row.get(12)?,
                        color: row.get(13)?,
                    },
                    None => Group::ungrouped(),
                };
                let options = serde_json::from_str(&row.get::<_, String>(18)?).unwrap_or_default();
                Ok(Host {
                    id: row.get(0)?,
                    stable_id: row.get(17)?,
                    name: row.get(1)?,
                    options,
                    group,
                    notes: row.get(7)?,
                    tags: Vec::new(),
                    jump_ids: Vec::new(),
                    endpoint: Endpoint {
                        address: row.get(2)?,
                        port: row.get(3)?,
                        user: row.get(4)?,
                        auth: Auth::from_db(row.get(8)?),
                        key_path: row.get(9)?,
                    },
                    status: Status::from_db(row.get(10)?),
                    credential_id: row.get(11)?,
                    library_credential_id: row.get(14)?,
                    favorite: row.get(15)?,
                    last_used_order: row.get(16)?,
                    recent_sessions: Vec::new(),
                })
            })?
            .collect::<Result<_>>()?;
        let mut tags_by_host = std::collections::HashMap::<i64, Vec<String>>::new();
        {
            let mut query = tx.prepare(
                "SELECT ht.host_id, t.name FROM host_tags ht JOIN tags t ON ht.tag_id = t.id ORDER BY t.name",
            )?;
            for entry in query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
                let (host_id, tag) = entry?;
                tags_by_host.entry(host_id).or_default().push(tag);
            }
        }
        let mut jumps_by_host: std::collections::HashMap<i64, Vec<i64>> = Default::default();
        {
            let mut query =
                tx.prepare("SELECT host_id, jump_id FROM host_jumps ORDER BY host_id, position")?;
            for entry in query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
                let (host, hop) = entry?;
                jumps_by_host.entry(host).or_default().push(hop);
            }
        }
        let mut sessions_by_host = std::collections::HashMap::<i64, Vec<RecentSession>>::new();
        {
            let mut query=tx.prepare("SELECT host_id,attempt,strftime('%Y-%m-%d %H:%M:%S',started_at,'unixepoch','localtime'),
                 CASE WHEN ended_at IS NULL THEN NULL ELSE max(0,ended_at-started_at) END
                 FROM host_recent_sessions ORDER BY host_id,id DESC")?;
            for entry in query.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    RecentSession {
                        attempt: r.get(1)?,
                        started_at: r.get(2)?,
                        duration_seconds: r.get(3)?,
                    },
                ))
            })? {
                let (id, session) = entry?;
                sessions_by_host.entry(id).or_default().push(session);
            }
        }
        for host in &mut hosts {
            host.recent_sessions = sessions_by_host.remove(&host.id).unwrap_or_default();
            host.jump_ids = jumps_by_host.remove(&host.id).unwrap_or_default();
            host.tags = tags_by_host.remove(&host.id).unwrap_or_default();
        }
        tx.commit()?;
        Ok(Inventory {
            hosts,
            groups,
            tags,
            credentials,
        })
    }

    pub(crate) fn create_credential(&self, record: CredentialRecord<'_>) -> Result<i64> {
        record.insert(&self.0)
    }

    pub(crate) fn create_group(
        &self,
        name: &str,
        parent_id: Option<i64>,
        color: u8,
    ) -> Result<Group> {
        self.0.query_row(
            "INSERT INTO host_groups(name,parent_id,color) VALUES (?1,?2,?3) RETURNING id",
            params![name, parent_id, color],
            |row| {
                Ok(Group {
                    id: Some(row.get(0)?),
                    name: name.to_owned(),
                    parent_id,
                    color,
                })
            },
        )
    }

    /// Reparent and rename atomically; the recursive check rejects self/descendant
    /// parents even if stale UI state or a concurrent sync bypassed the picker.
    pub(crate) fn update_group(&self, id: i64, name: &str, parent: Option<i64>) -> Result<bool> {
        Ok(self.0.execute(
            "WITH RECURSIVE descendants(id) AS (
                SELECT ?1 UNION SELECT g.id FROM host_groups g JOIN descendants d ON g.parent_id=d.id
             ) UPDATE host_groups SET name=?2,parent_id=?3
             WHERE id=?1 AND (?3 IS NULL OR
                (EXISTS(SELECT 1 FROM host_groups WHERE id=?3)
                 AND NOT EXISTS(SELECT 1 FROM descendants WHERE id=?3)))",
            params![id, name, parent],
        )? == 1)
    }

    pub(crate) fn rename_tag(&self, old: &str, new: &str) -> Result<bool> {
        // Keep the same tag id, preserving all host_tags foreign-key links.
        Ok(self
            .0
            .execute("UPDATE tags SET name=?2 WHERE name=?1", params![old, new])?
            == 1)
    }

    pub(crate) fn remember_host_system(
        &self,
        id: i64,
        attempt: i64,
        system: crate::system::ssh::HostSystem,
    ) -> Result<bool> {
        use crate::system::ssh::HostSystem;
        if system == HostSystem::Unknown {
            return Ok(false);
        }
        let label = system.storage_id();
        // Always replace a previous known value after an actual reconnect,
        // but never allow a stale attempt to overwrite a newer connection or
        // an unsuccessful probe to erase the last known identity.
        Ok(self.0.execute(
            "UPDATE hosts SET options=json_set(options,'$.system',?3,'$.hardware',json('{}'))
             WHERE id=?1 AND attempt=?2 AND json_valid(options)
               AND COALESCE(json_extract(options,'$.system'),'unknown')<>?3",
            params![id, attempt, label],
        )? == 1)
    }

    pub(crate) fn remember_host_hardware(
        &self,
        id: i64,
        attempt: i64,
        system: crate::system::ssh::HostSystem,
        hardware: crate::system::ssh::HostHardware,
    ) -> Result<bool> {
        let current = self
            .0
            .query_row(
                "SELECT options FROM hosts WHERE id=?1 AND attempt=?2",
                params![id, attempt],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        let Some(current) = current else {
            return Ok(false);
        };
        let Ok(mut options) = serde_json::from_str::<HostOptions>(&current) else {
            return Ok(false);
        };
        if options.system != system {
            return Ok(false);
        };
        let before = options.hardware.clone();
        options.hardware.merge(hardware);
        if before == options.hardware {
            return Ok(false);
        };
        let encoded = serde_json::to_string(&options.hardware)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        Ok(self.0.execute("UPDATE hosts SET options=json_set(options,'$.hardware',json(?3)) WHERE id=?1 AND attempt=?2",
            params![id,attempt,encoded])?==1)
    }

    pub(crate) fn set_group_color(&self, id: i64, color: u8) -> Result<bool> {
        Ok(self.0.execute(
            "UPDATE host_groups SET color=?1 WHERE id=?2",
            params![color, id],
        )? == 1)
    }

    pub(crate) fn create_tag(&self, name: &str) -> Result<()> {
        self.0
            .execute("INSERT INTO tags(name) VALUES (?1)", [name])?;
        Ok(())
    }

    pub(crate) fn delete_tag(&self, name: &str) -> Result<()> {
        self.0.execute("DELETE FROM tags WHERE name=?1", [name])?;
        Ok(())
    }

    pub(crate) fn update_host_tags<'a>(
        &mut self,
        id: i64,
        added: impl IntoIterator<Item = &'a str>,
        removed: impl IntoIterator<Item = &'a str>,
    ) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for tag in removed {
            tx.execute(
                "DELETE FROM host_tags WHERE host_id=?1 AND tag_id=(SELECT id FROM tags WHERE name=?2)",
                params![id, tag],
            )?;
        }
        for tag in added {
            attach_host_tag(&tx, id, tag)?;
        }
        tx.commit()
    }

    pub(crate) fn set_favorite(&mut self, ids: &[i64], favorite: bool) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut update = tx.prepare("UPDATE hosts SET favorite=?1 WHERE id=?2")?;
            for id in ids {
                if update.execute(params![favorite, id])? == 0 {
                    return Err(rusqlite::Error::QueryReturnedNoRows);
                }
            }
        }
        tx.commit()
    }

    pub(crate) fn move_hosts_to_group(&mut self, ids: &[i64], group_id: Option<i64>) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(group_id) = group_id {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM host_groups WHERE id=?1)",
                [group_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
        }
        for id in ids {
            tx.execute(
                "UPDATE hosts SET group_id=?1 WHERE id=?2",
                params![group_id, id],
            )?;
        }
        tx.commit()
    }

    pub(crate) fn add_hosts_tag(&mut self, ids: &[i64], tag: &str) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT OR IGNORE INTO tags(name) VALUES(?1)", [tag])?;
        for id in ids {
            attach_host_tag(&tx, *id, tag)?;
        }
        tx.commit()
    }

    pub(crate) fn delete_hosts(&mut self, ids: &[i64]) -> std::result::Result<usize, String> {
        if ids.is_empty() {
            return Ok(0);
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "无法开始删除主机。".to_owned())?;
        let selected = ids
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        let names = {
            let mut query = tx
                .prepare("SELECT id,name FROM hosts")
                .map_err(|_| "无法读取主机。".to_owned())?;
            query
                .query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|_| "无法读取主机。".to_owned())?
                .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()
                .map_err(|_| "无法读取主机。".to_owned())?
        };
        let references = {
            let mut query = tx
                .prepare("SELECT host_id,jump_id FROM host_jumps")
                .map_err(|_| "无法检查跳板依赖。".to_owned())?;
            query
                .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
                .map_err(|_| "无法检查跳板依赖。".to_owned())?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|_| "无法检查跳板依赖。".to_owned())?
        };
        for (host, jump) in references {
            if selected.contains(&jump) && !selected.contains(&host) {
                return Err(format!(
                    "无法删除主机「{}」：仍被「{}」引用为跳板。",
                    names
                        .get(&jump)
                        .map_or(crate::i18n::localize("未知主机"), |name| name.clone()),
                    names
                        .get(&host)
                        .map_or(crate::i18n::localize("未知主机"), |name| name.clone()),
                ));
            }
        }
        for id in ids {
            tx.execute(
                "DELETE FROM host_jumps WHERE host_id=?1 OR jump_id=?1",
                [id],
            )
            .map_err(|_| "无法删除主机的跳板关系。".to_owned())?;
            tx.execute("DELETE FROM hosts WHERE id=?1", [id])
                .map_err(|_| "无法删除主机。".to_owned())?;
        }
        tx.commit().map_err(|_| "无法完成主机删除。".to_owned())?;
        Ok(ids.len())
    }

    pub(crate) fn delete_group(&mut self, id: i64) -> Result<bool> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let occupied: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM hosts WHERE group_id=?1)
             OR EXISTS(SELECT 1 FROM host_groups WHERE parent_id=?1)",
            [id],
            |row| row.get(0),
        )?;
        if occupied {
            return Ok(false);
        }
        let deleted = tx.execute("DELETE FROM host_groups WHERE id=?1", [id])?;
        tx.commit()?;
        Ok(deleted == 1)
    }

    pub(crate) fn save(
        &mut self,
        draft: HostUpdate<'_>,
        endpoint: &Endpoint,
        tested: Option<Status>,
        new_credential: Option<&str>,
    ) -> Result<Option<String>> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let library_id = match draft.new_library_credential {
            Some(ref record) => Some(record.insert(&tx)?),
            None => draft.library_credential_id,
        };
        let (old_credential, old_library_id, same_endpoint, old_options) = match draft.id {
            Some(id) => tx.query_row(
                "SELECT credential_id, library_credential_id, address=?2 AND port=?3 AND username=?4 AND auth=?5 AND key_path=?6, options FROM hosts WHERE id=?1",
                params![id, endpoint.address, endpoint.port, endpoint.user, endpoint.auth as i64, endpoint.key_path],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, bool>(2)?,
                        serde_json::from_str::<HostOptions>(&row.get::<_, String>(3)?).unwrap_or_default(),
                    ))
                },
            )?,
            None => (None, None, false, HostOptions::default()),
        };
        let shared_secret: Option<String> = match library_id {
            Some(id) => tx.query_row(
                "SELECT COALESCE(password_id, passphrase_id) FROM credentials
                 WHERE id=?1
                   AND ((?2=1 AND key_path IS NULL) OR (?2=3 AND key_path=?3))",
                params![id, endpoint.auth as i64, endpoint.key_path],
                |row| row.get(0),
            )?,
            None => None,
        };
        let credential = if library_id.is_some() {
            shared_secret.as_deref()
        } else {
            new_credential.or_else(|| {
                (same_endpoint
                    && old_library_id.is_none()
                    && !draft.clear_password
                    && matches!(endpoint.auth, Auth::Password | Auth::IdentityFile))
                .then_some(old_credential.as_deref())
                .flatten()
            })
        };
        let name = if draft.name.trim().is_empty() {
            &endpoint.address
        } else {
            draft.name.trim()
        };
        let status = tested.unwrap_or_default() as i64;
        let mut saved_options = draft.options.clone();
        let same_route = old_options.inline_hops == draft.options.inline_hops
            && old_options.proxy == draft.options.proxy;
        saved_options.system = if same_endpoint && same_route {
            old_options.system
        } else {
            crate::system::ssh::HostSystem::Unknown
        };
        saved_options.hardware = if same_endpoint && same_route {
            old_options.hardware.clone()
        } else {
            Default::default()
        };
        let options = serde_json::to_string(&saved_options).unwrap_or_else(|_| "{}".into());
        let fields = params![
            name,
            endpoint.address,
            endpoint.port,
            endpoint.user,
            draft.group_id,
            draft.notes.trim(),
            endpoint.auth as i64,
            endpoint.key_path,
            status,
            credential,
            library_id,
            options
        ];
        let id: i64 = match draft.id {
            Some(id) => {
                let saved = tx.query_row(
                    "UPDATE hosts SET name=?1, address=?2, port=?3, username=?4, group_id=?5,
                         notes=?6, auth=?7, key_path=?8, options=?13, credential_id=?10, library_credential_id=?12,
                         status=CASE WHEN address=?2 AND port=?3 AND username=?4 AND auth=?7 AND key_path=?8 AND options=?13 AND credential_id IS ?10 AND library_credential_id IS ?12
                                     THEN status ELSE ?9 END,
                         last_used_order=CASE WHEN address=?2 AND port=?3 AND username=?4 AND auth=?7 AND key_path=?8 AND options=?13 AND credential_id IS ?10 AND library_credential_id IS ?12
                                              THEN last_used_order ELSE NULL END,
                         attempt=CASE WHEN address=?2 AND port=?3 AND username=?4 AND auth=?7 AND key_path=?8 AND options=?13 AND credential_id IS ?10 AND library_credential_id IS ?12
                                      THEN attempt ELSE attempt+1 END
                     WHERE id=?11 RETURNING id",
                    params![name, endpoint.address, endpoint.port, endpoint.user, draft.group_id,
                        draft.notes.trim(), endpoint.auth as i64, endpoint.key_path, status, credential, id, library_id, options],
                    |row| row.get(0),
                )?;
                tx.execute("DELETE FROM host_tags WHERE host_id=?1", [id])?;
                saved
            }
            None => tx.query_row(
                "INSERT INTO hosts(name,address,port,username,group_id,notes,auth,key_path,status,credential_id,library_credential_id,options)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) RETURNING id",
                fields,
                |row| row.get(0),
            )?,
        };
        let old_jumps: Vec<i64> = tx
            .prepare("SELECT jump_id FROM host_jumps WHERE host_id=?1 ORDER BY position")?
            .query_map([id], |r| r.get(0))?
            .collect::<Result<_>>()?;
        if old_jumps != draft.jump_ids {
            tx.execute("DELETE FROM host_jumps WHERE host_id=?1", [id])?;
            for (index, hop) in draft.jump_ids.iter().enumerate() {
                tx.execute(
                    "INSERT INTO host_jumps(host_id,position,jump_id) VALUES(?1,?2,?3)",
                    params![id, index, hop],
                )?;
            }
            tx.execute(
                "UPDATE hosts SET status=?1, last_used_order=NULL, attempt=attempt+1,
                   options=json_set(options,'$.system','unknown','$.hardware',json('{}')) WHERE id=?2",
                params![status, id],
            )?;
        }
        if !same_endpoint
            || old_jumps != draft.jump_ids
            || old_options.inline_hops != draft.options.inline_hops
            || old_options.proxy != draft.options.proxy
        {
            tx.execute("UPDATE hosts SET status=0, last_used_order=NULL, attempt=attempt+1 WHERE id IN (SELECT host_id FROM host_jumps WHERE jump_id=?1)", [id])?;
        }
        for tag in draft.tags {
            attach_host_tag(&tx, id, tag)?;
        }
        let removed = (old_library_id.is_none() && old_credential.as_deref() != credential)
            .then_some(old_credential)
            .flatten();
        tx.commit()?;
        Ok(removed)
    }

    pub(crate) fn start_attempt(
        &self,
        id: i64,
        endpoint: &Endpoint,
        credential: Option<&str>,
    ) -> Result<Option<i64>> {
        self.0
            .query_row(
                "UPDATE hosts SET attempt=attempt+1 WHERE id=?1 AND address=?2 AND port=?3
                 AND username=?4 AND auth=?5 AND key_path=?6 AND credential_id IS ?7 RETURNING attempt",
                params![
                    id,
                    endpoint.address,
                    endpoint.port,
                    endpoint.user,
                    endpoint.auth as i64,
                    endpoint.key_path,
                    credential
                ],
                |row| row.get(0),
            )
            .optional()
    }

    pub(crate) fn record_ssh_login(&self, id: i64, attempt: i64) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        // Real successful SSH sessions only; repeated messages are idempotent,
        // old concurrent sessions can be recorded without overriding online state.
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO host_recent_sessions(host_id,attempt,started_at)
              SELECT id,?2,unixepoch() FROM hosts WHERE id=?1 AND attempt>=?2",
            params![id, attempt],
        )?;
        if inserted > 0 {
            tx.execute("UPDATE hosts SET status=?1,last_used_order=(SELECT COALESCE(MAX(last_used_order),0)+1 FROM hosts)
                         WHERE id=?2 AND attempt=?3",params![Status::Online as i64,id,attempt])?;
            tx.execute(
                "DELETE FROM host_recent_sessions WHERE host_id=?1 AND id NOT IN
               (SELECT id FROM host_recent_sessions WHERE host_id=?1 ORDER BY id DESC LIMIT ?2)",
                params![id, SESSION_HISTORY_LIMIT],
            )?;
        }
        tx.commit()
    }

    pub(crate) fn record_ssh_end(&self, id: i64, attempt: i64) -> Result<()> {
        self.0.execute("UPDATE host_recent_sessions SET ended_at=unixepoch() WHERE host_id=?1 AND attempt=?2 AND ended_at IS NULL",params![id,attempt])?;
        Ok(())
    }

    pub(crate) fn record_attempt(&self, id: i64, attempt: i64, status: Status) -> Result<()> {
        self.0
            .execute(UPDATE_STATUS, params![status as i64, id, attempt])?;
        Ok(())
    }

    pub(crate) fn start_status_refresh(&self) -> Result<Vec<StatusProbe>> {
        self.0
            .prepare("UPDATE hosts SET attempt=attempt+1 WHERE NOT EXISTS (SELECT 1 FROM host_jumps WHERE host_id=hosts.id)
                AND CASE WHEN json_valid(options) THEN coalesce(json_array_length(options, '$.inline_hops'), 0) = 0
                  AND coalesce(json_type(options, '$.proxy'), 'null') = 'null' ELSE 1 END
                RETURNING id, attempt, address, port")?
            .query_map([], |row| {
                Ok(StatusProbe {
                    id: row.get(0)?,
                    attempt: row.get(1)?,
                    address: row.get(2)?,
                    port: row.get(3)?,
                })
            })?
            .collect()
    }

    pub(crate) fn record_status_refresh(&mut self, results: Vec<(i64, i64, Status)>) -> Result<()> {
        let tx = self.0.transaction()?;
        {
            let mut update = tx.prepare(UPDATE_STATUS)?;
            for (id, attempt, status) in results {
                update.execute(params![status as i64, id, attempt])?;
            }
        }
        tx.commit()
    }
}

fn attach_host_tag(connection: &Connection, id: i64, tag: &str) -> Result<()> {
    connection.execute(
        "INSERT INTO tags(name) VALUES (?1) ON CONFLICT(name) DO NOTHING",
        [tag],
    )?;
    connection.execute(
        "INSERT INTO host_tags(host_id,tag_id) SELECT ?1,id FROM tags WHERE name=?2
         ON CONFLICT(host_id,tag_id) DO NOTHING",
        params![id, tag],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn stable_host_id_survives_edits_and_is_not_reused() {
        let store = super::Store::in_memory().unwrap();
        let sql = "INSERT INTO hosts(name,address,port,username,notes,auth,key_path) VALUES('fixture','example.invalid',22,'user','',0,'')";
        store.0.execute(sql, []).unwrap();
        let first = store.read().unwrap().hosts.remove(0);
        assert_eq!(first.stable_id.len(), 32);
        store
            .0
            .execute("UPDATE hosts SET name='updated' WHERE id=?1", [first.id])
            .unwrap();
        assert_eq!(store.read().unwrap().hosts[0].stable_id, first.stable_id);
        store
            .0
            .execute("DELETE FROM hosts WHERE id=?1", [first.id])
            .unwrap();
        store.0.execute(sql, []).unwrap();
        let second = store.read().unwrap().hosts.remove(0);
        assert_eq!(second.id, first.id);
        assert_ne!(second.stable_id, first.stable_id);
    }

    use super::{Connection, CredentialRecord, SavedCredential, Store};

    #[test]
    fn ordered_routes_persist_and_never_enter_direct_probes() -> rusqlite::Result<()> {
        use super::{Auth, Endpoint, HostUpdate};
        let mut store = Store::in_memory()?;
        let endpoint = |port| Endpoint {
            address: "127.0.0.1".into(),
            port,
            user: "tester".into(),
            auth: Auth::Agent,
            key_path: String::new(),
        };
        let update = |name, jumps| HostUpdate {
            id: None,
            name,
            group_id: None,
            notes: "",
            jump_ids: jumps,
            tags: &[],
            clear_password: false,
            library_credential_id: None,
            new_library_credential: None,
            options: Default::default(),
        };
        store.save(update("first", &[]), &endpoint(2222), None, None)?;
        store.save(update("second", &[]), &endpoint(2223), None, None)?;
        let first = store.read()?.hosts[0].id;
        let second = store.read()?.hosts[1].id;
        store.save(
            update("target", &[second, first]),
            &endpoint(2224),
            None,
            None,
        )?;
        let target_id = store
            .read()?
            .hosts
            .iter()
            .find(|h| h.name == "target")
            .unwrap()
            .id;
        assert_eq!(
            store
                .read()?
                .hosts
                .iter()
                .find(|h| h.id == target_id)
                .unwrap()
                .jump_ids,
            [second, first]
        );
        let probes = store.start_status_refresh()?;
        assert!(!probes.iter().any(|probe| probe.id == target_id));
        assert!(
            store
                .0
                .execute("DELETE FROM hosts WHERE id=?1", [first])
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn host_collections_migrate_and_persist_in_a_legacy_database() -> rusqlite::Result<()> {
        use super::{Auth, Endpoint, HostUpdate, Status};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hosts.sqlite3");
        let mut legacy = Store::initialize(Connection::open(&path)?)?;
        let endpoint = Endpoint {
            address: "127.0.0.1".into(),
            port: 22,
            user: "tester".into(),
            auth: Auth::Default,
            key_path: String::new(),
        };
        legacy.save(
            HostUpdate {
                id: None,
                name: "旧服务器",
                group_id: None,
                notes: "旧备注",
                jump_ids: &[],
                tags: &[],
                clear_password: false,
                library_credential_id: None,
                new_library_credential: None,
                options: Default::default(),
            },
            &endpoint,
            Some(Status::Offline),
            None,
        )?;
        legacy.0.execute_batch(
            "ALTER TABLE hosts DROP COLUMN favorite;
             ALTER TABLE hosts DROP COLUMN last_used_order;",
        )?;
        drop(legacy);

        let mut store = Store::initialize(Connection::open(&path)?)?;
        let host = store.read()?.hosts.remove(0);
        assert_eq!(host.notes, "旧备注");
        assert_eq!(host.status, Status::Offline);
        assert!(!host.favorite);
        assert_eq!(host.last_used_order, None);
        assert!(store.set_favorite(&[host.id, -1], true).is_err());
        assert!(!store.read()?.hosts[0].favorite);
        store.set_favorite(&[host.id], true)?;
        let attempt = store.start_attempt(host.id, &host.endpoint, None)?.unwrap();
        store.record_ssh_login(host.id, attempt)?;
        drop(store);

        let mut store = Store::initialize(Connection::open(&path)?)?;
        let persisted = store.read()?.hosts.remove(0);
        assert!(persisted.favorite);
        assert_eq!(persisted.last_used_order, Some(1));
        assert_eq!(persisted.status, Status::Online);
        store.set_favorite(&[host.id], false)?;
        assert!(!store.read()?.hosts[0].favorite);
        assert_eq!(store.read()?.hosts[0].last_used_order, Some(1));
        Ok(())
    }

    #[test]
    fn credentials_survive_reopening_an_upgraded_database() -> rusqlite::Result<()> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hosts.sqlite3");
        let legacy = Store::initialize(Connection::open(&path)?)?;
        legacy.create_tag("旧标签")?;
        legacy.0.execute("DROP TABLE credentials", [])?;
        drop(legacy);

        let store = Store::initialize(Connection::open(&path)?)?;
        store.create_credential(CredentialRecord {
            name: "服务器",
            username: "",
            secret_id: Some("keyring-reference"),
            key_path: None,
        })?;
        store.create_credential(CredentialRecord {
            name: "工作密钥",
            username: "",
            secret_id: None,
            key_path: Some("~/.ssh/work key"),
        })?;
        assert!(
            store
                .create_credential(CredentialRecord {
                    name: "缺少引用",
                    username: "",
                    secret_id: None,
                    key_path: None
                })
                .is_err()
        );
        drop(store);

        let store = Store::initialize(Connection::open(&path)?)?;
        let inventory = store.read()?;
        assert_eq!(inventory.tags, ["旧标签"]);
        assert_eq!(
            inventory.credentials,
            [
                SavedCredential {
                    id: 2,
                    username: String::new(),
                    secret_id: None,
                    name: "工作密钥".to_owned(),
                    key_path: Some("~/.ssh/work key".to_owned()),
                },
                SavedCredential {
                    id: 1,
                    username: String::new(),
                    secret_id: Some("keyring-reference".into()),
                    name: "服务器".to_owned(),
                    key_path: None,
                },
            ]
        );
        Ok(())
    }
    #[test]
    fn library_refs_are_shared_and_insert_rolls_back_when_host_save_fails() -> rusqlite::Result<()>
    {
        use super::HostUpdate;
        use crate::system::ssh::{Auth, Endpoint};
        let mut store = Store::in_memory()?;
        let endpoint = |host: &str| Endpoint {
            address: host.into(),
            port: 22,
            user: "ops".into(),
            auth: Auth::IdentityFile,
            key_path: "/tmp/example.key".into(),
        };
        let update = |name| HostUpdate {
            id: None,
            name,
            group_id: None,
            notes: "",
            jump_ids: &[],
            tags: &[],
            clear_password: false,
            library_credential_id: None,
            new_library_credential: None,
            options: Default::default(),
        };
        let record = || CredentialRecord {
            name: "Demo key",
            username: "ops",
            key_path: Some("/tmp/example.key"),
            secret_id: Some("fake-only-keyring-id"),
        };
        assert!(
            store
                .save(
                    HostUpdate {
                        id: Some(i64::MAX),
                        new_library_credential: Some(record()),
                        options: Default::default(),
                        ..update("missing")
                    },
                    &endpoint("example.invalid"),
                    None,
                    None
                )
                .is_err()
        );
        assert!(store.read()?.credentials.is_empty());
        store.save(
            HostUpdate {
                new_library_credential: Some(record()),
                options: Default::default(),
                ..update("first")
            },
            &endpoint("first.example.invalid"),
            None,
            None,
        )?;
        let inventory = store.read()?;
        let library_id = inventory.credentials[0].id;
        store.save(
            HostUpdate {
                library_credential_id: Some(library_id),
                ..update("second")
            },
            &endpoint("second.example.invalid"),
            None,
            None,
        )?;
        let host = &inventory.hosts[0];
        let removed = store.save(
            HostUpdate {
                id: Some(host.id),
                ..update("first")
            },
            &endpoint("first.example.invalid"),
            None,
            None,
        )?;
        assert!(
            removed.is_none(),
            "a shared keyring reference is not orphaned"
        );
        let inventory = store.read()?;
        assert!(inventory.hosts[0].library_credential_id.is_none());
        assert!(inventory.hosts[0].credential_id.is_none());
        assert_eq!(inventory.hosts[1].library_credential_id, Some(library_id));
        assert_eq!(
            inventory.hosts[1].credential_id.as_deref(),
            Some("fake-only-keyring-id")
        );
        Ok(())
    }

    #[test]
    fn recent_sessions_record_each_login_only_once_and_track_actual_end() -> rusqlite::Result<()> {
        use crate::system::ssh::{Auth, Endpoint};
        let mut store = Store::in_memory()?;
        let endpoint = Endpoint {
            address: "127.0.0.1".into(),
            port: 22,
            user: "qa".into(),
            auth: Auth::Default,
            key_path: String::new(),
        };
        store.save(
            super::HostUpdate {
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
        let id = store.read()?.hosts[0].id;
        let first = store.start_attempt(id, &endpoint, None)?.unwrap();
        let second = store.start_attempt(id, &endpoint, None)?.unwrap();
        store.record_ssh_login(id, first)?;
        store.record_ssh_login(id, second)?;
        store.record_ssh_login(id, second)?;
        store.record_ssh_end(id, first)?;
        let inv = store.read()?;
        let recent = &inv.hosts[0].recent_sessions;
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].attempt, second);
        assert_eq!(recent[0].duration_seconds, None);
        assert_eq!(recent[1].attempt, first);
        assert!(recent[1].duration_seconds.is_some());
        assert!(!recent[0].started_at.is_empty());
        for _ in 0..12 {
            let attempt = store.start_attempt(id, &endpoint, None)?.unwrap();
            store.record_ssh_login(id, attempt)?;
            store.record_ssh_end(id, attempt)?;
        }
        assert_eq!(
            store.read()?.hosts[0].recent_sessions.len(),
            super::SESSION_HISTORY_LIMIT as usize
        );
        Ok(())
    }

    #[test]
    fn hardware_cache_is_merged_and_scoped_to_current_connection() -> rusqlite::Result<()> {
        use crate::system::ssh::{Auth, Endpoint, HostHardware, HostSystem};
        let mut store = Store::in_memory()?;
        let endpoint = Endpoint {
            address: "127.0.0.1".into(),
            port: 22,
            user: "qa".into(),
            auth: Auth::Default,
            key_path: String::new(),
        };
        store.save(
            super::HostUpdate {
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
        let id = store.read()?.hosts[0].id;
        let first = store.start_attempt(id, &endpoint, None)?.unwrap();
        store.remember_host_system(id, first, HostSystem::Ubuntu)?;
        assert!(store.remember_host_hardware(
            id,
            first,
            HostSystem::Ubuntu,
            HostHardware {
                kernel: Some("Linux 6.8".into()),
                logical_cores: Some(8),
                memory_bytes: Some(8 * 1024 * 1024 * 1024),
                disk_bytes: Some(64 * 1024 * 1024 * 1024)
            }
        )?);
        let second = store.start_attempt(id, &endpoint, None)?.unwrap();
        assert!(!store.remember_host_hardware(
            id,
            first,
            HostSystem::Ubuntu,
            HostHardware {
                logical_cores: Some(99),
                ..Default::default()
            }
        )?);
        assert!(store.remember_host_hardware(
            id,
            second,
            HostSystem::Ubuntu,
            HostHardware {
                logical_cores: Some(16),
                ..Default::default()
            }
        )?);
        let hw = store.read()?.hosts[0].options.hardware.clone();
        assert_eq!(hw.logical_cores, Some(16));
        assert_eq!(hw.kernel.as_deref(), Some("Linux 6.8"));
        assert!(hw.memory_bytes.is_some() && hw.disk_bytes.is_some());
        store.remember_host_system(id, second, HostSystem::Debian)?;
        assert_eq!(
            store.read()?.hosts[0].options.hardware,
            HostHardware::default()
        );
        Ok(())
    }

    #[test]
    fn host_system_detection_updates_on_each_connection_and_preserves_options()
    -> rusqlite::Result<()> {
        use crate::system::ssh::{Auth, Endpoint, HostOptions, HostSystem};
        assert_eq!(HostSystem::from_kernel("Linux"), HostSystem::Linux);
        assert_eq!(
            HostSystem::from_os_release("NAME=Ubuntu\nID=ubuntu"),
            HostSystem::Ubuntu
        );
        assert_eq!(
            HostSystem::from_os_release("ID=\"debian\""),
            HostSystem::Debian
        );
        assert_eq!(HostSystem::from_login_marker("Darwin:"), HostSystem::Macos);
        assert_eq!(HostSystem::from_kernel("unrecognized"), HostSystem::Unknown);
        let mut store = Store::in_memory()?;
        let endpoint = Endpoint {
            address: "example.invalid".into(),
            port: 22,
            user: "tester".into(),
            auth: Auth::Agent,
            key_path: String::new(),
        };
        let save = |id| super::HostUpdate {
            id,
            name: "detected",
            group_id: None,
            notes: "",
            jump_ids: &[],
            tags: &[],
            clear_password: false,
            library_credential_id: None,
            new_library_credential: None,
            options: HostOptions {
                connect_timeout: 33,
                ..Default::default()
            },
        };
        store.save(save(None), &endpoint, None, None)?;
        let id = store.read()?.hosts[0].id;
        let first = store.start_attempt(id, &endpoint, None)?.unwrap();
        assert!(store.remember_host_system(id, first, HostSystem::Ubuntu)?);
        assert_eq!(store.read()?.hosts[0].options.system, HostSystem::Ubuntu);
        store.save(save(Some(id)), &endpoint, None, None)?;
        assert_eq!(store.read()?.hosts[0].options.system, HostSystem::Ubuntu);
        let second = store.start_attempt(id, &endpoint, None)?.unwrap();
        assert!(!store.remember_host_system(id, first, HostSystem::Windows)?);
        assert!(!store.remember_host_system(id, second, HostSystem::Unknown)?);
        assert!(store.remember_host_system(id, second, HostSystem::Debian)?);
        assert_eq!(store.read()?.hosts[0].options.system, HostSystem::Debian);
        let changed = Endpoint {
            address: "other.invalid".into(),
            ..endpoint
        };
        store.save(save(Some(id)), &changed, None, None)?;
        assert_eq!(store.read()?.hosts[0].options.system, HostSystem::Unknown);
        assert_eq!(store.read()?.hosts[0].options.connect_timeout, 33);
        assert!(!store.remember_host_system(id, second, HostSystem::Macos)?);
        assert_eq!(
            serde_json::from_str::<HostOptions>("{}").unwrap().system,
            HostSystem::Unknown
        );
        Ok(())
    }

    #[test]
    fn category_rename_keeps_tag_links_and_prevents_group_cycles() -> rusqlite::Result<()> {
        let store = Store::in_memory()?;
        let root = store.create_group("root", None, 0)?;
        let child = store.create_group("child", root.id, 0)?;
        assert!(!store.update_group(root.id.unwrap(), "root", child.id)?);
        assert!(!store.update_group(root.id.unwrap(), "root", root.id)?);
        assert!(store.update_group(child.id.unwrap(), "renamed", None)?);
        store.create_tag("before")?;
        let tag_id: i64 =
            store
                .0
                .query_row("SELECT id FROM tags WHERE name='before'", [], |r| r.get(0))?;
        assert!(store.rename_tag("before", "after")?);
        let new_id: i64 = store
            .0
            .query_row("SELECT id FROM tags WHERE name='after'", [], |r| r.get(0))?;
        assert_eq!(tag_id, new_id);
        Ok(())
    }

    #[test]
    fn batch_actions_only_delete_empty_groups_and_block_outside_jump_dependents()
    -> rusqlite::Result<()> {
        use super::{Auth, Endpoint, HostUpdate};

        let mut store = Store::in_memory()?;
        let endpoint = Endpoint {
            address: "example.invalid".into(),
            port: 22,
            user: "tester".into(),
            auth: Auth::Agent,
            key_path: String::new(),
        };
        let empty = |name| HostUpdate {
            id: None,
            name,
            group_id: None,
            notes: "",
            jump_ids: &[],
            tags: &[],
            clear_password: false,
            library_credential_id: None,
            new_library_credential: None,
            options: Default::default(),
        };
        for name in ["alpha", "beta", "jump-owner"] {
            store.save(empty(name), &endpoint, None, None)?;
        }
        let inventory = store.read()?;
        let alpha = inventory.hosts[0].id;
        let beta = inventory.hosts[1].id;
        let owner = inventory.hosts[2].id;
        let group = store.create_group("production", None, 3)?;
        store.move_hosts_to_group(&[alpha, beta], group.id)?;
        let moved = store.read()?;
        assert!(
            moved
                .hosts
                .iter()
                .filter(|host| host.id == alpha || host.id == beta)
                .all(|host| host.group.id == group.id)
        );
        store.add_hosts_tag(&[alpha, beta], "web")?;
        let tagged = store.read()?;
        assert!(
            tagged
                .hosts
                .iter()
                .filter(|host| host.id == alpha || host.id == beta)
                .all(|host| host.tags.iter().any(|tag| tag == "web"))
        );
        store.0.execute(
            "INSERT INTO host_jumps(host_id,jump_id,position) VALUES(?1,?2,0)",
            [owner, alpha],
        )?;
        let error = store.delete_hosts(&[alpha]).unwrap_err();
        assert!(error.contains("alpha") && error.contains("jump-owner"));
        assert_eq!(store.delete_hosts(&[alpha, owner]).unwrap(), 2);
        assert!(!store.delete_group(group.id.unwrap())?);
        assert_eq!(store.delete_hosts(&[beta]).unwrap(), 1);
        assert!(store.delete_group(group.id.unwrap())?);
        Ok(())
    }

    #[test]
    fn inline_and_proxy_routes_survive_storage_and_skip_direct_probes() -> rusqlite::Result<()> {
        use super::{Auth, Endpoint, HostOptions, HostUpdate};
        use crate::system::ssh::{Hop, InlineHop, Proxy, ProxyKind};

        let mut store = Store::in_memory()?;
        let target = Endpoint {
            address: "target.example".into(),
            port: 22,
            user: "test".into(),
            auth: Auth::Agent,
            key_path: String::new(),
        };
        let credentials = Some("local-route-reference".to_owned());
        let routes = [
            (
                "inline",
                HostOptions {
                    inline_hops: vec![InlineHop {
                        position: 0,
                        hop: Hop {
                            endpoint: Endpoint {
                                address: "jump.example".into(),
                                auth: Auth::Password,
                                ..target.clone()
                            },
                            secret_id: credentials.clone(),
                            inline: true,
                        },
                    }],
                    ..HostOptions::default()
                },
            ),
            (
                "proxy",
                HostOptions {
                    proxy: Some(Proxy {
                        kind: ProxyKind::Socks5,
                        address: "proxy.example".into(),
                        port: 1080,
                        user: "test".into(),
                        secret_id: credentials,
                    }),
                    ..HostOptions::default()
                },
            ),
        ];
        for (name, options) in routes {
            store.save(
                HostUpdate {
                    id: None,
                    name,
                    group_id: None,
                    notes: "",
                    jump_ids: &[],
                    tags: &[],
                    clear_password: false,
                    library_credential_id: None,
                    new_library_credential: None,
                    options: options.clone(),
                },
                &target,
                None,
                None,
            )?;
            let saved = store
                .read()?
                .hosts
                .into_iter()
                .find(|host| host.name == name)
                .unwrap();
            assert_eq!(saved.options, options);
            assert!(
                !serde_json::to_string(&options.portable())
                    .unwrap()
                    .contains("local-route-reference")
            );
        }
        assert!(store.start_status_refresh()?.is_empty());
        Ok(())
    }

    #[test]
    fn advanced_options_are_saved_and_loaded() -> rusqlite::Result<()> {
        use super::{Auth, Endpoint, HostOptions, HostUpdate};

        let mut store = Store::in_memory()?;
        let endpoint = Endpoint {
            address: "example.invalid".into(),
            port: 22,
            user: "tester".into(),
            auth: Auth::Agent,
            key_path: String::new(),
        };
        let options = HostOptions {
            connect_timeout: 9,
            keepalive: false,
            encoding: "GBK".into(),
            x11_forward: true,
            startup_command: "tmux attach".into(),
            env: "LANG=C\nTZ=Asia/Shanghai".into(),
            ..Default::default()
        };
        store.save(
            HostUpdate {
                id: None,
                name: "options",
                group_id: None,
                notes: "",
                jump_ids: &[],
                tags: &[],
                clear_password: false,
                library_credential_id: None,
                new_library_credential: None,
                options: options.clone(),
            },
            &endpoint,
            None,
            None,
        )?;
        assert_eq!(store.read()?.hosts[0].options, options);
        Ok(())
    }
}

#[path = "host_sync.rs"]
pub(crate) mod sync;

#[path = "host_archive.rs"]
pub(crate) mod archive;

#[path = "hosts/ssh_config.rs"]
pub(crate) mod ssh_config;
