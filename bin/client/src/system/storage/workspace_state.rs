use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(crate) struct Store(Connection);
impl Store {
    pub(crate) fn open() -> Result<Self> {
        Self::init(super::open("workspace.sqlite3")?)
    }
    fn init(db: Connection) -> Result<Self> {
        db.execute_batch("CREATE TABLE IF NOT EXISTS workspace_state(name TEXT PRIMARY KEY, value BLOB NOT NULL)")?;
        Ok(Self(db))
    }
    pub(crate) fn load<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let data: Option<Vec<u8>> = self
            .0
            .query_row(
                "SELECT value FROM workspace_state WHERE name = ?1",
                [name],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.map(|v| serde_json::from_slice(&v)).transpose()?)
    }
    pub(crate) fn save<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        self.0.execute("INSERT INTO workspace_state(name,value) VALUES(?1,?2) ON CONFLICT(name) DO UPDATE SET value=excluded.value", params![name,serde_json::to_vec(value)?])?;
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn test_at(path: &std::path::Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }
}
