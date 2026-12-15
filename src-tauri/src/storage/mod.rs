//! SQLite storage owned by the Rust core. The WebView never sees SQL.

pub mod migrations;
pub mod settings;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;

pub const DATABASE_FILE_NAME: &str = "local-ai.sqlite3";

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("cannot create data directory {path}: {source}")]
    CreateDir {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("migration to schema version {version} failed: {source}")]
    Migration {
        version: u32,
        source: rusqlite::Error,
    },
    #[error("database schema version {found} is newer than supported version {supported}")]
    NewerSchema { found: u32, supported: u32 },
    #[error("database reports an invalid schema version {0}")]
    InvalidSchemaVersion(i64),
    #[error("stored setting {key} has an unsupported value {value:?}")]
    InvalidStoredValue { key: &'static str, value: String },
    #[error("database lock is poisoned after an earlier failure")]
    Poisoned,
}

/// An open, fully migrated database.
#[derive(Debug)]
pub struct Storage {
    path: PathBuf,
    schema_version: u32,
    conn: Mutex<Connection>,
}

impl Storage {
    /// Opens (or creates) the database in `data_dir` and applies migrations.
    ///
    /// An unreadable, corrupted or newer-schema database is reported as an
    /// error and left untouched on disk: it is never deleted or recreated.
    pub fn open_in(data_dir: &Path) -> Result<Self, StorageError> {
        std::fs::create_dir_all(data_dir).map_err(|source| StorageError::CreateDir {
            path: data_dir.to_path_buf(),
            source,
        })?;
        Self::open(&data_dir.join(DATABASE_FILE_NAME))
    }

    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        // Reading the version first makes a non-database file fail before any write.
        let found = migrations::current_version(&conn)?;
        if found > migrations::LATEST_VERSION {
            return Err(StorageError::NewerSchema {
                found,
                supported: migrations::LATEST_VERSION,
            });
        }
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let schema_version = migrations::apply(&mut conn)?;
        Ok(Self {
            path: path.to_path_buf(),
            schema_version,
            conn: Mutex::new(conn),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    /// Runs `f` with exclusive access to the connection. Call from a blocking
    /// thread, never from the UI thread or an async worker.
    pub fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let conn = self.conn.lock().map_err(|_| StorageError::Poisoned)?;
        f(&conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::settings::{self, Theme};

    fn temp_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    #[test]
    fn creates_database_in_nested_unicode_directory_and_migrates() {
        let dir = temp_dir();
        let data_dir = dir.path().join("Данные с пробелами").join("nested");
        let storage = Storage::open_in(&data_dir).expect("open");
        assert_eq!(storage.schema_version(), migrations::LATEST_VERSION);
        assert!(data_dir.join(DATABASE_FILE_NAME).is_file());
        let fk: i64 = storage
            .with_conn(|c| Ok(c.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?))
            .expect("pragma");
        assert_eq!(fk, 1);
    }

    #[test]
    fn reopening_migrated_database_keeps_data_and_version() {
        let dir = temp_dir();
        {
            let storage = Storage::open_in(dir.path()).expect("open");
            storage
                .with_conn(|c| settings::save_theme(c, Theme::Dark))
                .expect("save");
        }
        let storage = Storage::open_in(dir.path()).expect("reopen");
        assert_eq!(storage.schema_version(), migrations::LATEST_VERSION);
        let loaded = storage.with_conn(settings::load).expect("load");
        assert_eq!(loaded.theme, Theme::Dark);
    }

    #[test]
    fn rejects_newer_schema_without_modifying_file() {
        let dir = temp_dir();
        let path = dir.path().join(DATABASE_FILE_NAME);
        {
            let conn = Connection::open(&path).expect("create");
            conn.pragma_update(None, "user_version", migrations::LATEST_VERSION + 1)
                .expect("bump");
        }
        let before = std::fs::read(&path).expect("read before");
        let error = Storage::open(&path).expect_err("must fail");
        assert!(
            matches!(error, StorageError::NewerSchema { .. }),
            "{error:?}"
        );
        assert_eq!(std::fs::read(&path).expect("read after"), before);
    }

    #[test]
    fn corrupted_file_is_reported_and_left_untouched() {
        let dir = temp_dir();
        let path = dir.path().join(DATABASE_FILE_NAME);
        let garbage = b"this is definitely not an sqlite database file".repeat(200);
        std::fs::write(&path, &garbage).expect("write garbage");
        let error = Storage::open(&path).expect_err("must fail");
        assert!(matches!(error, StorageError::Sqlite(_)), "{error:?}");
        assert_eq!(std::fs::read(&path).expect("read after"), garbage);
        assert!(
            !dir.path()
                .join(format!("{DATABASE_FILE_NAME}-wal"))
                .exists()
        );
    }

    #[test]
    fn failed_migration_rolls_back_and_keeps_previous_version() {
        let dir = temp_dir();
        let path = dir.path().join(DATABASE_FILE_NAME);
        let mut conn = Connection::open(&path).expect("create");
        // A conflicting table makes migration 1 fail half-way through its batch.
        conn.execute_batch("CREATE TABLE settings (unrelated INTEGER);")
            .expect("conflict");
        let error = migrations::apply(&mut conn).expect_err("must fail");
        assert!(
            matches!(error, StorageError::Migration { version: 1, .. }),
            "{error:?}"
        );
        assert_eq!(migrations::current_version(&conn).expect("version"), 0);
        let columns: i64 = conn
            .query_row(
                "SELECT count(*) FROM pragma_table_info('settings')",
                [],
                |r| r.get(0),
            )
            .expect("columns");
        assert_eq!(columns, 1, "existing user table must stay as it was");
    }
}
