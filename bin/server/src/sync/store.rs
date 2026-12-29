use std::{path::Path, time::Duration};

use rusqlite::{Connection, TransactionBehavior, params};

use super::{ApiError, B64, Engine as _, Revision, Snapshot, Startup, wire};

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
            CREATE TABLE IF NOT EXISTS sync_snapshot (
                sync_instance_id BLOB PRIMARY KEY CHECK (length(sync_instance_id) = 16),
                revision INTEGER NOT NULL CHECK (revision > 0),
                ciphertext BLOB NOT NULL
            );
        ",
            )
            .map_err(|_| "Could not initialize sync storage")?;
        Ok(Self(connection))
    }

    pub(super) fn read(
        &self,
        instance: [u8; wire::INSTANCE_ID_LEN],
        max_ciphertext: usize,
    ) -> Result<Snapshot, ApiError> {
        match self.0.query_row(
            "SELECT revision, ciphertext FROM sync_snapshot WHERE sync_instance_id=?1",
            params![instance.as_slice()],
            |row| Ok((row.get::<_, u64>(0)?, row.get::<_, Vec<u8>>(1)?)),
        ) {
            Ok((revision, bytes)) if !bytes.is_empty() && bytes.len() <= max_ciphertext => {
                Ok(Snapshot {
                    sync_instance_id: B64.encode(instance),
                    revision,
                    ciphertext: Some(B64.encode(bytes)),
                })
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(Snapshot {
                sync_instance_id: B64.encode(instance),
                revision: 0,
                ciphertext: None,
            }),
            _ => Err(ApiError::Internal),
        }
    }

    pub(super) fn write(
        &mut self,
        instance: [u8; wire::INSTANCE_ID_LEN],
        base_revision: u64,
        ciphertext: Vec<u8>,
    ) -> Result<Revision, ApiError> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ApiError::Internal)?;
        let current: u64 = tx
            .query_row(
                "SELECT COALESCE((SELECT revision FROM sync_snapshot WHERE sync_instance_id=?1), 0)",
                params![instance.as_slice()],
                |row| row.get(0),
            )
            .map_err(|_| ApiError::Internal)?;
        if current != base_revision {
            return Err(ApiError::Conflict(current));
        }
        let revision = current
            .checked_add(1)
            .filter(|n| *n <= i64::MAX as u64)
            .ok_or(ApiError::Internal)?;
        tx.execute(
            "
            INSERT INTO sync_snapshot(sync_instance_id, revision, ciphertext) VALUES(?1, ?2, ?3)
            ON CONFLICT(sync_instance_id) DO UPDATE SET
                revision=excluded.revision, ciphertext=excluded.ciphertext
        ",
            params![instance.as_slice(), revision, ciphertext],
        )
        .map_err(|_| ApiError::Internal)?;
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
        let instance = [7u8; 16];
        {
            let mut store = Store::open(&path).unwrap();
            assert_eq!(
                store
                    .write(instance, 0, vec![123, 202, 234])
                    .unwrap()
                    .revision,
                1
            );
            assert!(matches!(
                store.write([8u8; 16], 0, vec![1]),
                Ok(Revision { revision: 1 })
            ));
        }
        {
            let mut store = Store::open(&path).unwrap();
            assert!(matches!(
                store.write(instance, 0, vec![42]),
                Err(ApiError::Conflict(1))
            ));
            let saved = store.read(instance, wire::MAX_CIPHERTEXT).unwrap();
            assert_eq!(saved.revision, 1);
            assert_eq!(
                B64.decode(saved.ciphertext.unwrap()).unwrap(),
                vec![123, 202, 234]
            );
            let other = store.read([8u8; 16], wire::MAX_CIPHERTEXT).unwrap();
            assert_eq!(other.revision, 1);
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
