use rusqlite::{Connection, TransactionBehavior};

use super::StorageError;

/// Ordered schema migrations. The index + 1 is the schema version stored in
/// `PRAGMA user_version`. Existing entries must never be edited once released.
const MIGRATIONS: &[&str] = &[
    include_str!("../../migrations/0001_init.sql"),
    include_str!("../../migrations/0002_runtime.sql"),
    include_str!("../../migrations/0003_chat.sql"),
    include_str!("../../migrations/0004_metrics.sql"),
];

/// Schema version this build of the application expects.
pub const LATEST_VERSION: u32 = MIGRATIONS.len() as u32;

pub fn current_version(conn: &Connection) -> Result<u32, StorageError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    u32::try_from(version).map_err(|_| StorageError::InvalidSchemaVersion(version))
}

/// Applies pending migrations, each in its own immediate transaction together
/// with the version bump, so a failure leaves the database at the last
/// fully applied version. Never deletes or recreates the database.
pub fn apply(conn: &mut Connection) -> Result<u32, StorageError> {
    let mut version = current_version(conn)?;
    if version > LATEST_VERSION {
        return Err(StorageError::NewerSchema {
            found: version,
            supported: LATEST_VERSION,
        });
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        let target =
            u32::try_from(index + 1).map_err(|_| StorageError::InvalidSchemaVersion(-1))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(sql)
            .map_err(|source| StorageError::Migration {
                version: target,
                source,
            })?;
        // PRAGMA does not accept bound parameters; `target` is a trusted integer.
        tx.pragma_update(None, "user_version", target)?;
        tx.commit()?;
        version = target;
    }
    Ok(version)
}
