//! SQLite storage owned by the Rust core. The WebView never sees SQL.

pub mod legacy;
pub mod migrations;
pub mod paths;
pub mod profiles;
pub mod settings;
pub mod usage;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;

use self::paths::StoragePaths;

pub const DATABASE_FILE_NAME: &str = "local-ai.sqlite3";

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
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
    #[error("База данных закрыта для установки обновления; перезапустите приложение")]
    Closed,
    #[error("Не удалось создать папку резервных копий {path}: {source}")]
    BackupFolder {
        path: PathBuf,
        source: std::io::Error,
    },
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
    /// `None` once closed before an update is installed.
    conn: Mutex<Option<Connection>>,
}

impl Storage {
    /// Test helper: creates `data_dir` and opens the database in it.
    #[cfg(test)]
    pub fn open_in(data_dir: &Path) -> Result<Self, StorageError> {
        std::fs::create_dir_all(data_dir).expect("create data dir");
        Self::open(
            &data_dir.join(DATABASE_FILE_NAME),
            &data_dir.join("backups"),
        )
    }

    /// Opens the database at its `StoragePaths` location.
    pub fn open_at(paths: &StoragePaths) -> Result<Self, StorageError> {
        Self::open(&paths.database(), &paths.backups())
    }

    /// Opens (or creates) the database at `path` and applies migrations; a
    /// copy taken before a schema migration goes to `backups`. The folder of
    /// `path` must already exist (see `StoragePaths::prepare`).
    ///
    /// An unreadable, corrupted or newer-schema database is reported as an
    /// error and left untouched on disk: it is never deleted or recreated.
    pub fn open(path: &Path, backups: &Path) -> Result<Self, StorageError> {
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
            backup_before_migration(&conn, backups, found)?;
        }
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let schema_version = migrations::apply(&mut conn)?;
        Ok(Self {
            path: path.to_path_buf(),
            schema_version,
            conn: Mutex::new(Some(conn)),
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
        f(conn.as_ref().ok_or(StorageError::Closed)?)
    }

    /// Writes the WAL back into the database file and closes the connection,
    /// so the installer replaces program files while no database file is in
    /// use. Later calls get [`StorageError::Closed`]; only a restart reopens.
    /// If the connection refuses to close it is kept open and the error is
    /// returned, so the caller can stay in a working state.
    pub fn close(&self) -> Result<(), StorageError> {
        let mut slot = self.conn.lock().map_err(|_| StorageError::Poisoned)?;
        let Some(conn) = slot.take() else {
            return Ok(());
        };
        let result = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(StorageError::from)
            .and_then(|busy| {
                if busy == 0 {
                    Ok(())
                } else {
                    Err(StorageError::Sqlite(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                        Some("checkpoint was blocked".into()),
                    )))
                }
            });
        if let Err(error) = result {
            *slot = Some(conn);
            return Err(error);
        }
        conn.close().map_err(|(conn, error)| {
            *slot = Some(conn);
            StorageError::from(error)
        })
    }
}

/// Writes a consistent copy of an existing database before it is migrated
/// into `backups` (`local-ai.sqlite3.v{N}.bak`, or with a timestamp if that
/// name is taken).
/// If the copy cannot be made, the migration does not run and the original
/// file is left as it was.
fn backup_before_migration(
    conn: &Connection,
    backups: &Path,
    version: u32,
) -> Result<PathBuf, StorageError> {
    std::fs::create_dir_all(backups).map_err(|source| StorageError::BackupFolder {
        path: backups.to_path_buf(),
        source,
    })?;
    let file_name = DATABASE_FILE_NAME;
    let mut target = backups.join(format!("{file_name}.v{version}.bak"));
    if target.exists() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        target = backups.join(format!("{file_name}.v{version}.{stamp}.bak"));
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
    use crate::storage::settings;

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
                .with_conn(|c| settings::save_sidebar_collapsed(c, true))
                .expect("save");
        }
        let storage = Storage::open_in(dir.path()).expect("reopen");
        assert_eq!(storage.schema_version(), migrations::LATEST_VERSION);
        let loaded = storage.with_conn(settings::load).expect("load");
        assert!(loaded.sidebar_collapsed);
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
        let error = Storage::open(&path, &dir.path().join("backups")).expect_err("must fail");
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
        let error = Storage::open(&path, &dir.path().join("backups")).expect_err("must fail");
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
        settings::set_value(&conn, settings::LEGACY_THEME_KEY, "light").expect("theme");
    }

    #[test]
    fn upgrade_from_v1_backs_up_then_migrates_and_keeps_settings() {
        let dir = temp_dir();
        let path = dir.path().join(DATABASE_FILE_NAME);
        version_one_database(&path);
        let storage = Storage::open(&path, &dir.path().join("backups")).expect("open");
        assert_eq!(storage.schema_version(), migrations::LATEST_VERSION);
        storage.with_conn(settings::load).expect("load");
        let theme = storage
            .with_conn(|c| settings::get_value(c, settings::LEGACY_THEME_KEY))
            .expect("get");
        assert_eq!(
            theme.as_deref(),
            Some("light"),
            "user data is carried over as is"
        );

        let backup = dir
            .path()
            .join("backups")
            .join(format!("{DATABASE_FILE_NAME}.v1.bak"));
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
        let first = dir
            .path()
            .join("backups")
            .join(format!("{DATABASE_FILE_NAME}.v1.bak"));
        std::fs::create_dir_all(dir.path().join("backups")).expect("backups");
        std::fs::write(&first, b"older backup").expect("write");
        Storage::open(&path, &dir.path().join("backups")).expect("open");
        assert_eq!(std::fs::read(&first).expect("read"), b"older backup");
        let backups = std::fs::read_dir(dir.path().join("backups"))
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
        // A file where the backups folder should be: the copy cannot be made.
        let blocked = dir.path().join("backups");
        std::fs::write(&blocked, b"file").expect("blocker");
        let error = backup_before_migration(&conn, &blocked, 1).expect_err("must fail");
        assert!(
            matches!(error, StorageError::BackupFolder { .. }),
            "{error:?}"
        );
        assert!(
            !dir.path()
                .join(format!("{DATABASE_FILE_NAME}.v1.bak"))
                .exists()
        );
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

    #[test]
    fn close_checkpoints_and_refuses_further_use() {
        let dir = tempfile::tempdir().expect("temp dir");
        let storage = Storage::open_in(dir.path()).expect("open");
        storage
            .with_conn(|conn| settings::save_sidebar_collapsed(conn, true))
            .expect("write");
        storage.close().expect("close");
        storage.close().expect("second close is a no-op");
        assert!(matches!(
            storage.with_conn(|_| Ok(())),
            Err(StorageError::Closed)
        ));
        let wal = dir.path().join(format!("{DATABASE_FILE_NAME}-wal"));
        assert!(!wal.exists() || std::fs::metadata(&wal).expect("wal").len() == 0);
        let reopened = Storage::open_in(dir.path()).expect("reopen");
        let loaded = reopened.with_conn(settings::load).expect("load");
        assert!(loaded.sidebar_collapsed);
    }
}
