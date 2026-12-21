use std::{path::Path, time::Duration};

use rusqlite::{Connection, TransactionBehavior, params};

use super::{ApiError, B64, Engine as _, MAX_CIPHERTEXT, Revision, Snapshot, Startup};

#[derive(Clone, Copy)]
pub(super) enum Slot {
    Full,
    Auto,
}

impl Slot {
    fn table(self) -> &'static str {
        match self {
            Self::Full => "snapshot",
            Self::Auto => "auto_snapshot",
        }
    }
}

pub(super) struct Store(Connection);

impl Store {
    pub(super) fn open(path: &Path) -> Startup<Self> {
        let connection = Connection::open(path).map_err(|_| "Could not open sync storage")?;
        connection
            .busy_timeout(Duration::from_secs(2))
            .map_err(|_| "Could not configure sync storage")?;
        connection
            .execute_batch(
                "
            CREATE TABLE IF NOT EXISTS snapshot (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                revision INTEGER NOT NULL CHECK (revision > 0),
                ciphertext BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS auto_snapshot (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                revision INTEGER NOT NULL CHECK (revision > 0),
                ciphertext BLOB NOT NULL
            );
        ",
            )
            .map_err(|_| "Could not initialize sync storage")?;
        Ok(Self(connection))
    }

    pub(super) fn read(&self, slot: Slot) -> Result<Snapshot, ApiError> {
        let table = slot.table();
        match self.0.query_row(
            &format!("SELECT revision, ciphertext FROM {table} WHERE singleton=1"),
            [],
            |row| Ok((row.get::<_, u64>(0)?, row.get::<_, Vec<u8>>(1)?)),
        ) {
            Ok((revision, bytes)) if !bytes.is_empty() && bytes.len() <= MAX_CIPHERTEXT => {
                Ok(Snapshot {
                    revision,
                    ciphertext: Some(B64.encode(bytes)),
                })
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(Snapshot {
                revision: 0,
                ciphertext: None,
            }),
            _ => Err(ApiError::Internal),
        }
    }

    pub(super) fn write(
        &mut self,
        slot: Slot,
        revision: u64,
        ciphertext: Vec<u8>,
    ) -> Result<Revision, ApiError> {
        let table = slot.table();
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ApiError::Internal)?;
        let current: u64 = tx
            .query_row(
                &format!("SELECT COALESCE((SELECT revision FROM {table} WHERE singleton=1), 0)"),
                [],
                |row| row.get(0),
            )
            .map_err(|_| ApiError::Internal)?;
        if current != revision {
            return Err(ApiError::Conflict(current));
        }
        let revision = current
            .checked_add(1)
            .filter(|n| *n <= i64::MAX as u64)
            .ok_or(ApiError::Internal)?;
        tx.execute(&format!("
            INSERT INTO {table}(singleton, revision, ciphertext) VALUES(1, ?1, ?2)
            ON CONFLICT(singleton) DO UPDATE SET revision=excluded.revision, ciphertext=excluded.ciphertext
        "), params![revision, ciphertext]).map_err(|_| ApiError::Internal)?;
        tx.commit().map_err(|_| ApiError::Internal)?;
        Ok(Revision { revision })
    }
}

#[cfg(test)]
mod tests {
    use rand::{RngCore, rngs::OsRng};

    use super::*;

    #[test]
    fn reopening_restores_encrypted_bytes_and_optimistic_revision() {
        let mut unique = [0_u8; 16];
        OsRng.fill_bytes(&mut unique);
        let directory =
            std::env::temp_dir().join(format!("oshell-sync-test-{}", B64.encode(unique)));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("sync.db");
        {
            let mut store = Store::open(&path).unwrap();
            assert_eq!(
                store
                    .write(Slot::Full, 0, vec![123, 202, 234])
                    .unwrap()
                    .revision,
                1
            );
        }
        {
            let mut store = Store::open(&path).unwrap();
            assert!(matches!(
                store.write(Slot::Full, 0, vec![42]),
                Err(ApiError::Conflict(1))
            ));
            let saved = store.read(Slot::Full).unwrap();
            assert_eq!(saved.revision, 1);
            assert_eq!(
                B64.decode(saved.ciphertext.unwrap()).unwrap(),
                vec![123, 202, 234]
            );
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
