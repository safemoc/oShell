use std::{env, fs, io, path::PathBuf, time::Duration};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::model::{Auth, Draft, Endpoint, Group, Host, Inventory, Status};

pub(super) struct Store(Connection);
type Result<T> = rusqlite::Result<T>;

impl Store {
    pub(super) fn open() -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let base = if cfg!(windows) {
            env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            env::home_dir().map(|home| home.join("Library/Application Support"))
        } else {
            env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .or_else(|| env::home_dir().map(|home| home.join(".local/share")))
        };
        let directory = base
            .ok_or_else(|| io::Error::other("找不到应用数据目录"))?
            .join("oShell");
        fs::create_dir_all(&directory)?;
        let connection = Connection::open(directory.join("hosts.sqlite3"))?;
        connection.busy_timeout(Duration::from_millis(250))?;
        Ok(Self::initialize(connection)?)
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
                credential_id TEXT
            );
            CREATE TABLE IF NOT EXISTS host_tags (
                host_id INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
                tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                PRIMARY KEY (host_id, tag_id)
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
        transaction.commit()?;
        Ok(Self(connection))
    }

    pub(super) fn read(&self) -> Result<Inventory> {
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
        let mut hosts: Vec<Host> = tx
            .prepare(
                "SELECT h.id, h.name, h.address, h.port, h.username, g.id, g.name, h.notes, h.auth,
                    h.key_path, h.status, h.credential_id, g.parent_id, g.color FROM hosts h LEFT JOIN host_groups g ON h.group_id = g.id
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
                Ok(Host {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    group,
                    notes: row.get(7)?,
                    tags: Vec::new(),
                    endpoint: Endpoint {
                        address: row.get(2)?,
                        port: row.get(3)?,
                        user: row.get(4)?,
                        auth: Auth::from_db(row.get(8)?),
                        key_path: row.get(9)?,
                    },
                    status: Status::from_db(row.get(10)?),
                    credential_id: row.get(11)?,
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
        for host in &mut hosts {
            host.tags = tags_by_host.remove(&host.id).unwrap_or_default();
        }
        tx.commit()?;
        Ok(Inventory {
            hosts,
            groups,
            tags,
        })
    }

    pub(super) fn create_group(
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

    pub(super) fn create_tag(&self, name: &str) -> Result<()> {
        self.0
            .execute("INSERT INTO tags(name) VALUES (?1)", [name])?;
        Ok(())
    }

    pub(super) fn save(
        &mut self,
        draft: &Draft,
        endpoint: &Endpoint,
        tested: Option<Status>,
        new_credential: Option<&str>,
    ) -> Result<Option<String>> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (old_credential, same_endpoint) = match draft.id {
            Some(id) => tx.query_row(
                "SELECT credential_id, address=?2 AND port=?3 AND username=?4 AND auth=?5 AND key_path=?6 FROM hosts WHERE id=?1",
                params![id, endpoint.address, endpoint.port, endpoint.user, endpoint.auth as i64, endpoint.key_path],
                |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, bool>(1)?)),
            )?,
            None => (None, false),
        };
        let credential = new_credential.or_else(|| {
            (same_endpoint && !draft.clear_password && endpoint.auth == Auth::Password)
                .then_some(old_credential.as_deref())
                .flatten()
        });
        let name = if draft.name.trim().is_empty() {
            &endpoint.address
        } else {
            draft.name.trim()
        };
        let status = tested.unwrap_or_default() as i64;
        let fields = params![
            name,
            endpoint.address,
            endpoint.port,
            endpoint.user,
            draft.group.id,
            draft.notes.trim(),
            endpoint.auth as i64,
            endpoint.key_path,
            status,
            credential
        ];
        let id: i64 = match draft.id {
            Some(id) => {
                let saved = tx.query_row(
                    "UPDATE hosts SET name=?1, address=?2, port=?3, username=?4, group_id=?5,
                         notes=?6, auth=?7, key_path=?8, credential_id=?10,
                         status=CASE WHEN address=?2 AND port=?3 AND username=?4 AND auth=?7 AND key_path=?8 AND credential_id IS ?10
                                     THEN status ELSE ?9 END,
                         attempt=CASE WHEN address=?2 AND port=?3 AND username=?4 AND auth=?7 AND key_path=?8 AND credential_id IS ?10
                                      THEN attempt ELSE attempt+1 END
                     WHERE id=?11 RETURNING id",
                    params![name, endpoint.address, endpoint.port, endpoint.user, draft.group.id,
                        draft.notes.trim(), endpoint.auth as i64, endpoint.key_path, status, credential, id],
                    |row| row.get(0),
                )?;
                tx.execute("DELETE FROM host_tags WHERE host_id=?1", [id])?;
                saved
            }
            None => tx.query_row(
                "INSERT INTO hosts(name,address,port,username,group_id,notes,auth,key_path,status,credential_id)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) RETURNING id",
                fields,
                |row| row.get(0),
            )?,
        };
        for tag in &draft.tags {
            tx.execute(
                "INSERT INTO tags(name) VALUES (?1) ON CONFLICT(name) DO NOTHING",
                [tag],
            )?;
            tx.execute(
                "INSERT INTO host_tags(host_id,tag_id) SELECT ?1,id FROM tags WHERE name=?2",
                params![id, tag],
            )?;
        }
        let removed = (old_credential.as_deref() != credential)
            .then_some(old_credential)
            .flatten();
        tx.commit()?;
        Ok(removed)
    }

    pub(super) fn start_attempt(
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

    pub(super) fn record_attempt(&self, id: i64, attempt: i64, status: Status) -> Result<()> {
        self.0.execute(
            "UPDATE hosts SET status=?1 WHERE id=?2 AND attempt=?3",
            params![status as i64, id, attempt],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_subgroups_and_detaches_credentials_when_host_identity_changes() -> Result<()> {
        let mut store = Store::initialize(Connection::open_in_memory()?)?;
        let parent = store.create_group("工作", None, 0)?;
        let child = store.create_group("内网", parent.id, 6)?;
        let mut draft = Draft::new(child.clone(), None);
        draft.address = "127.0.0.1".into();
        let endpoint = draft.endpoint().unwrap();
        store.save(&draft, &endpoint, None, Some("first-reference"))?;

        let inventory = store.read()?;
        let host = &inventory.hosts[0];
        assert_eq!(inventory.path(&host.group), "工作 › 内网");
        assert!(inventory.in_group(host, &parent));
        assert_eq!(host.group.color, 6);
        let mut draft = Draft::edit(host);
        draft.notes = "备注".into();
        assert_eq!(store.save(&draft, &endpoint, None, None)?, None);
        assert_eq!(
            store.read()?.hosts[0].credential_id.as_deref(),
            Some("first-reference")
        );
        draft.port = "2222".into();
        assert_eq!(
            store
                .save(&draft, &draft.endpoint().unwrap(), None, None)?
                .as_deref(),
            Some("first-reference")
        );
        assert!(store.read()?.hosts[0].credential_id.is_none());
        Ok(())
    }

    #[test]
    fn latest_connection_result_survives_metadata_edits() -> Result<()> {
        let mut store = Store::initialize(Connection::open_in_memory()?)?;
        let group = store.create_group("研发", None, 0)?;
        let mut draft = Draft::new(group, Some("测试"));
        draft.address = "127.0.0.1".into();
        let endpoint = draft.endpoint().unwrap();
        store.save(&draft, &endpoint, None, None)?;
        let host = store.read()?.hosts.remove(0);
        assert_eq!(host.status, Status::Unknown);

        let first = store.start_attempt(host.id, &endpoint, None)?.unwrap();
        let second = store.start_attempt(host.id, &endpoint, None)?.unwrap();
        store.record_attempt(host.id, second, Status::Online)?;
        store.record_attempt(host.id, first, Status::Offline)?;

        let mut draft = Draft::edit(&host);
        draft.notes = "新备注".into();
        draft.tags.push("本地".into());
        store.save(&draft, &endpoint, None, None)?;
        let host = store.read()?.hosts.remove(0);
        assert_eq!(host.status, Status::Online);
        assert_eq!(host.tags, ["本地", "测试"]);

        let last = store.start_attempt(host.id, &endpoint, None)?.unwrap();
        store.record_attempt(host.id, last, Status::Offline)?;
        assert_eq!(store.read()?.hosts[0].status, Status::Offline);

        draft.port = "2222".into();
        store.save(&draft, &draft.endpoint().unwrap(), None, None)?;
        store.record_attempt(host.id, last, Status::Online)?;
        assert_eq!(store.read()?.hosts[0].status, Status::Unknown);
        Ok(())
    }
}
