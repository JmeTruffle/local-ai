//! One-time move of the database from the AppData folder used up to v0.2.0
//! into the data folder next to the executable.
//!
//! The source is only read: it is never modified or deleted here. The copy
//! is taken with `VACUUM INTO` (a consistent snapshot that includes the WAL),
//! verified, and only then renamed into place. Because the migration runs
//! only while the new database does not exist, it cannot run twice and can
//! never overwrite data that is already in the new location.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use super::DATABASE_FILE_NAME;
use super::paths::StoragePaths;

/// Written after a successful migration; records where the old copy is so the
/// user can delete it once they have checked the new location.
pub const MIGRATION_RECORD: &str = "migrated-from-appdata.txt";
const IN_PROGRESS: &str = "local-ai.sqlite3.migrating";

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to take over (new install, or already migrated).
    NotNeeded,
    Migrated {
        from: PathBuf,
    },
}

#[derive(Debug, thiserror::Error)]
#[error(
    "Не удалось перенести данные из {source_dir}: {reason}. Исходные данные не изменены; перенос будет повторён при следующем запуске"
)]
pub struct MigrationError {
    source_dir: String,
    reason: String,
}

/// Takes over the database (and its pre-migration backups) from
/// `legacy_dir` if the new location has no database yet.
pub fn migrate(legacy_dir: &Path, paths: &StoragePaths) -> Result<Outcome, MigrationError> {
    let source = legacy_dir.join(DATABASE_FILE_NAME);
    if paths.database().exists() || !source.is_file() {
        return Ok(Outcome::NotNeeded);
    }
    let fail = |reason: String| MigrationError {
        source_dir: legacy_dir.display().to_string(),
        reason,
    };
    fs::create_dir_all(paths.temp()).map_err(|e| fail(e.to_string()))?;
    let staged = paths.temp().join(IN_PROGRESS);
    let result = copy_verified(&source, &staged)
        .and_then(|()| copy_backups(legacy_dir, &paths.backups()))
        .and_then(|()| {
            // Same folder tree, so the rename is atomic; a database that
            // appeared meanwhile is never replaced.
            if paths.database().exists() {
                return Err("в новой папке данных уже появилась база данных".to_owned());
            }
            fs::rename(&staged, paths.database()).map_err(|e| e.to_string())
        });
    for leftover in ["-wal", "-shm"] {
        let _ = fs::remove_file(paths.temp().join(format!("{IN_PROGRESS}{leftover}")));
    }
    if let Err(reason) = result {
        let _ = fs::remove_file(&staged);
        return Err(fail(reason));
    }
    let record = format!(
        "Данные перенесены из {}\nИсходная папка не изменена; её можно удалить после проверки.\n",
        legacy_dir.display()
    );
    if let Err(error) = fs::write(paths.root().join(MIGRATION_RECORD), record) {
        tracing::warn!(%error, "cannot write migration record");
    }
    tracing::info!(from = %legacy_dir.display(), "data migrated from AppData");
    Ok(Outcome::Migrated {
        from: legacy_dir.to_path_buf(),
    })
}

/// SQLite creates `-wal`/`-shm` files even for a read-only connection, so the
/// source is never opened in place: its files are copied first and the
/// copy is opened, which also replays a WAL left by an unclean exit.
fn copy_verified(source: &Path, staged: &Path) -> Result<(), String> {
    let work = staged.with_extension("source");
    let _ = fs::remove_dir_all(&work);
    let result = snapshot_files(source, &work).and_then(|copy| vacuum_verified(&copy, staged));
    let _ = fs::remove_dir_all(&work);
    result
}

fn snapshot_files(source: &Path, work: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let copy = work.join(DATABASE_FILE_NAME);
    fs::copy(source, &copy).map_err(|e| format!("не читается исходная база: {e}"))?;
    let wal = source.with_file_name(format!("{DATABASE_FILE_NAME}-wal"));
    if wal.is_file() {
        fs::copy(&wal, work.join(format!("{DATABASE_FILE_NAME}-wal")))
            .map_err(|e| format!("не читается журнал WAL: {e}"))?;
    }
    Ok(copy)
}

fn vacuum_verified(copy: &Path, staged: &Path) -> Result<(), String> {
    let _ = fs::remove_file(staged);
    let from = Connection::open(copy).map_err(|e| format!("не открывается исходная база: {e}"))?;
    check_integrity(&from).map_err(|e| format!("исходная база повреждена: {e}"))?;
    let expected = fingerprint(&from)?;
    from.execute("VACUUM INTO ?1", [staged.to_string_lossy()])
        .map_err(|e| format!("копирование не выполнено: {e}"))?;
    drop(from);

    let copy = Connection::open_with_flags(staged, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("не открывается копия: {e}"))?;
    check_integrity(&copy).map_err(|e| format!("копия повреждена: {e}"))?;
    if fingerprint(&copy)? != expected {
        return Err("копия не совпадает с исходной базой".to_owned());
    }
    Ok(())
}

fn check_integrity(conn: &Connection) -> Result<(), String> {
    let result: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if result == "ok" { Ok(()) } else { Err(result) }
}

/// Schema version plus every table with its row count.
fn fingerprint(conn: &Connection) -> Result<(i64, Vec<(String, i64)>), String> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .map_err(|e| e.to_string())?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| e.to_string())?;
    let mut tables = Vec::with_capacity(names.len());
    for name in names {
        let quoted = name.replace('"', "\"\"");
        let count: i64 = conn
            .query_row(&format!("SELECT count(*) FROM \"{quoted}\""), [], |row| {
                row.get(0)
            })
            .map_err(|e| e.to_string())?;
        tables.push((name, count));
    }
    Ok((version, tables))
}

/// Copies `local-ai.sqlite3.*.bak` files made before schema migrations.
fn copy_backups(legacy_dir: &Path, target: &Path) -> Result<(), String> {
    let prefix = format!("{DATABASE_FILE_NAME}.");
    let entries = fs::read_dir(legacy_dir).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_backup = name.starts_with(&prefix) && name.ends_with(".bak");
        if !is_backup || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        fs::create_dir_all(target).map_err(|e| e.to_string())?;
        let destination = target.join(&name);
        if !destination.exists() {
            fs::copy(entry.path(), destination).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;
    use crate::storage::settings::{self, Theme};

    struct Fixture {
        _dir: tempfile::TempDir,
        legacy: PathBuf,
        paths: StoragePaths,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("temp dir");
        let legacy = dir.path().join("AppData").join("com.jmetruffle.localai");
        let install = dir.path().join("Программы").join("Local AI");
        fs::create_dir_all(&legacy).expect("legacy");
        fs::create_dir_all(&install).expect("install");
        let paths = StoragePaths::in_install_dir(&install).expect("paths");
        paths.prepare().expect("prepare");
        Fixture {
            _dir: dir,
            legacy,
            paths,
        }
    }

    /// A v0.2.0-style database with a non-default setting, left open in WAL
    /// mode like a running app would.
    fn legacy_database(dir: &Path) -> Storage {
        let storage = Storage::open_in(dir).expect("legacy db");
        storage
            .with_conn(|conn| settings::save_theme(conn, Theme::Dark))
            .expect("theme");
        storage
    }

    /// File names with their sizes and contents hashed, so a failure does not print megabytes.
    fn snapshot(dir: &Path) -> Vec<(String, usize, u64)> {
        let mut files: Vec<_> = fs::read_dir(dir)
            .expect("list")
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| {
                use std::hash::{Hash, Hasher};
                let bytes = fs::read(e.path()).expect("read");
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                bytes.hash(&mut hasher);
                let name = e.file_name().to_string_lossy().into_owned();
                (name, bytes.len(), hasher.finish())
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn database_and_backups_move_and_the_source_is_untouched() {
        let f = fixture();
        let legacy = legacy_database(&f.legacy);
        fs::write(
            f.legacy.join("local-ai.sqlite3.v1.bak"),
            b"backup made by v0.2.0",
        )
        .expect("bak");
        drop(legacy);
        let before = snapshot(&f.legacy);

        let outcome = migrate(&f.legacy, &f.paths).expect("migrate");
        assert_eq!(
            outcome,
            Outcome::Migrated {
                from: f.legacy.clone()
            }
        );
        assert_eq!(snapshot(&f.legacy), before, "source must not change");

        let moved = Storage::open(&f.paths.database()).expect("open migrated");
        let theme = moved.with_conn(settings::load).expect("load").theme;
        assert_eq!(theme, Theme::Dark);
        assert_eq!(
            fs::read(f.paths.backups().join("local-ai.sqlite3.v1.bak")).expect("bak"),
            b"backup made by v0.2.0"
        );
        assert!(f.paths.root().join(MIGRATION_RECORD).is_file());
        assert_eq!(
            fs::read_dir(f.paths.temp()).expect("tmp").count(),
            0,
            "no leftovers in tmp"
        );
    }

    #[test]
    fn uncheckpointed_wal_data_is_included() {
        let f = fixture();
        // Still open: the change may only be in the -wal file.
        let legacy = legacy_database(&f.legacy);
        migrate(&f.legacy, &f.paths).expect("migrate");
        drop(legacy);
        let moved = Storage::open(&f.paths.database()).expect("open migrated");
        assert_eq!(
            moved.with_conn(settings::load).expect("load").theme,
            Theme::Dark
        );
    }

    #[test]
    fn second_start_does_not_migrate_again_or_overwrite() {
        let f = fixture();
        drop(legacy_database(&f.legacy));
        migrate(&f.legacy, &f.paths).expect("first");
        let current = Storage::open(&f.paths.database()).expect("open");
        current
            .with_conn(|conn| settings::save_theme(conn, Theme::Light))
            .expect("change after migration");
        drop(current);

        assert_eq!(
            migrate(&f.legacy, &f.paths).expect("second"),
            Outcome::NotNeeded
        );
        let current = Storage::open(&f.paths.database()).expect("open");
        assert_eq!(
            current.with_conn(settings::load).expect("load").theme,
            Theme::Light
        );
    }

    #[test]
    fn fresh_install_has_nothing_to_migrate() {
        let f = fixture();
        assert_eq!(
            migrate(&f.legacy, &f.paths).expect("migrate"),
            Outcome::NotNeeded
        );
        assert_eq!(
            migrate(&f.legacy.join("missing"), &f.paths).expect("migrate"),
            Outcome::NotNeeded
        );
        assert!(!f.paths.database().exists());
    }

    #[test]
    fn corrupted_source_is_reported_and_nothing_is_created() {
        let f = fixture();
        let garbage = vec![0x5a_u8; 8192];
        fs::write(f.legacy.join(DATABASE_FILE_NAME), &garbage).expect("garbage");
        let error = migrate(&f.legacy, &f.paths).expect_err("must fail");
        assert!(
            error.to_string().contains("Исходные данные не изменены"),
            "{error}"
        );
        assert!(!f.paths.database().exists());
        assert!(!f.paths.temp().join(IN_PROGRESS).exists());
        assert_eq!(
            fs::read(f.legacy.join(DATABASE_FILE_NAME)).expect("source"),
            garbage
        );
    }

    #[test]
    fn failed_copy_leaves_no_partial_database_and_is_retried() {
        let f = fixture();
        drop(legacy_database(&f.legacy));
        // A folder where the staged copy goes makes VACUUM INTO fail.
        fs::create_dir_all(f.paths.temp().join(IN_PROGRESS).join("x")).expect("blocker");
        assert!(migrate(&f.legacy, &f.paths).is_err());
        assert!(!f.paths.database().exists());

        fs::remove_dir_all(f.paths.temp().join(IN_PROGRESS)).expect("unblock");
        assert!(matches!(
            migrate(&f.legacy, &f.paths).expect("retry"),
            Outcome::Migrated { .. }
        ));
    }

    #[test]
    fn data_survives_replacing_the_program_files() {
        // What an update does to the install folder: the NSIS uninstaller
        // deletes only the files it installed, the installer writes new ones.
        let f = fixture();
        let install = f.paths.root().parent().expect("install").to_path_buf();
        fs::write(install.join("local-ai.exe"), b"v0.2.1").expect("exe");
        let storage = Storage::open(&f.paths.database()).expect("create");
        storage
            .with_conn(|conn| settings::save_theme(conn, Theme::Dark))
            .expect("theme");
        drop(storage);

        fs::remove_file(install.join("local-ai.exe")).expect("uninstall old");
        fs::write(install.join("local-ai.exe"), b"v0.2.2").expect("install new");

        let paths = StoragePaths::in_install_dir(&install).expect("paths");
        assert_eq!(paths, f.paths);
        paths.prepare().expect("prepare");
        assert_eq!(
            migrate(&f.legacy, &paths).expect("migrate"),
            Outcome::NotNeeded
        );
        let storage = Storage::open(&paths.database()).expect("reopen");
        assert_eq!(
            storage.with_conn(settings::load).expect("load").theme,
            Theme::Dark
        );
    }
}
