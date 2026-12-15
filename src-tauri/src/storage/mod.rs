//! SQLite storage owned by the Rust core. The WebView never sees SQL.

pub mod migrations;
pub mod profiles;
pub mod settings;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;

pub const DATABASE_FILE_NAME: &str = "local-ai.sqlite3";

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("Не удалось создать папку данных {path}: {source}")]
    CreateDir {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("ошибка SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Не выполнена миграция базы данных на версию схемы {version}: {source}")]
    Migration {
        version: u32,
        source: rusqlite::Error,
    },
    #[error("Версия схемы базы данных {found} новее поддерживаемой {supported}")]
    NewerSchema { found: u32, supported: u32 },
    #[error("База данных сообщает недопустимую версию схемы {0}")]
    InvalidSchemaVersion(i64),
    #[error("Сохранённая настройка {key} имеет неподдерживаемое значение {value:?}")]
    InvalidStoredValue { key: &'static str, value: String },
    #[error("База данных заблокирована после предыдущего сбоя")]
    Poisoned,
    #[error("Не удалось создать резервную копию базы данных {path} перед миграцией: {source}")]
    Backup {
        path: PathBuf,
        source: rusqlite::Error,
    },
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
        if (1..migrations::LATEST_VERSION).contains(&found) {
            backup_before_migration(&conn, path, found)?;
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

/// Writes a consistent copy of an existing database before it is migrated
/// (`local-ai.sqlite3.v{N}.bak`, or with a timestamp if that name is taken).
/// If the copy cannot be made, the migration does not run and the original
/// file is left as it was.
fn backup_before_migration(
    conn: &Connection,
    path: &Path,
    version: u32,
) -> Result<PathBuf, StorageError> {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| DATABASE_FILE_NAME.to_owned());
    let mut target = path.with_file_name(format!("{file_name}.v{version}.bak"));
    if target.exists() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        target = path.with_file_name(format!("{file_name}.v{version}.{stamp}.bak"));
    }
    let target_text = target.to_string_lossy().into_owned();
    conn.execute("VACUUM INTO ?1", [&target_text])
        .map_err(|source| StorageError::Backup {
            path: target.clone(),
            source,
        })?;
    tracing::info!(backup = %target.display(), version, "database backed up before migration");
    Ok(target)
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

    /// Creates a database exactly as v0.1.0 left it: schema 1 with a theme.
    fn version_one_database(path: &Path) {
        let conn = Connection::open(path).expect("create");
        conn.execute_batch(include_str!("../../migrations/0001_init.sql"))
            .expect("schema 1");
        conn.pragma_update(None, "user_version", 1)
            .expect("version");
        conn.pragma_update(None, "journal_mode", "WAL")
            .expect("wal");
        settings::save_theme(&conn, Theme::Light).expect("theme");
    }

    #[test]
    fn upgrade_from_v1_backs_up_then_migrates_and_keeps_settings() {
        let dir = temp_dir();
        let path = dir.path().join(DATABASE_FILE_NAME);
        version_one_database(&path);
        let storage = Storage::open(&path).expect("open");
        assert_eq!(storage.schema_version(), migrations::LATEST_VERSION);
        let loaded = storage.with_conn(settings::load).expect("load");
        assert_eq!(loaded.theme, Theme::Light);

        let backup = dir.path().join(format!("{DATABASE_FILE_NAME}.v1.bak"));
        let copy = Connection::open(&backup).expect("open backup");
        assert_eq!(migrations::current_version(&copy).expect("version"), 1);
        let theme: String = copy
            .query_row("SELECT value FROM settings WHERE key = 'theme'", [], |r| {
                r.get(0)
            })
            .expect("theme in backup");
        assert_eq!(theme, "light");
    }

    #[test]
    fn existing_backup_is_not_overwritten() {
        let dir = temp_dir();
        let path = dir.path().join(DATABASE_FILE_NAME);
        version_one_database(&path);
        let first = dir.path().join(format!("{DATABASE_FILE_NAME}.v1.bak"));
        std::fs::write(&first, b"older backup").expect("write");
        Storage::open(&path).expect("open");
        assert_eq!(std::fs::read(&first).expect("read"), b"older backup");
        let backups = std::fs::read_dir(dir.path())
            .expect("dir")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".bak"))
            .count();
        assert_eq!(backups, 2);
    }

    #[test]
    fn backup_failure_is_reported_without_touching_the_database() {
        let dir = temp_dir();
        let path = dir.path().join(DATABASE_FILE_NAME);
        version_one_database(&path);
        let before = std::fs::read(&path).expect("read");
        let conn = Connection::open(&path).expect("open");
        // The parent folder of the target does not exist, so VACUUM INTO fails.
        let target = dir.path().join("missing").join(DATABASE_FILE_NAME);
        let error = backup_before_migration(&conn, &target, 1).expect_err("must fail");
        assert!(matches!(error, StorageError::Backup { .. }), "{error:?}");
        drop(conn);
        assert_eq!(std::fs::read(&path).expect("read"), before);
        assert_eq!(
            migrations::current_version(&Connection::open(&path).expect("open")).expect("v"),
            1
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
