//! One-time move of the data kept in the AppData folder up to v0.2.0 into
//! the data folder next to the executable.
//!
//! Guarantees:
//! - **No concurrent writer.** v0.2.0 and later share the identifier-based
//!   single-instance mutex, so this code never runs while an older version
//!   is open in the same session. On top of that the source files are read
//!   twice and must be byte-identical, otherwise nothing is taken over.
//! - **Source untouched.** Database files are copied before SQLite opens
//!   them (even a read-only open creates `-wal`/`-shm` next to the file).
//!   The only file ever added to the old folder is [`MOVED_MARKER`].
//! - **Verified copy.** `integrity_check`, schema version and the row count
//!   of every table are compared before the copy is renamed into place.
//! - **Runs once.** Not when the new database exists, and not after the
//!   marker was written, so deleting the new data on purpose never brings
//!   back the stale copy from AppData.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use super::DATABASE_FILE_NAME;
use super::paths::StoragePaths;

/// Written to the new data folder after a successful migration; records
/// where the old copy is so the user can delete it after checking.
pub const MIGRATION_RECORD: &str = "migrated-from-appdata.txt";
/// First line of the migration record, followed by the source folder
/// (read back by `usage` for the settings page).
pub const MIGRATED_FROM_PREFIX: &str = "Данные перенесены из ";
/// Written to the old folder after a successful migration.
pub const MOVED_MARKER: &str = "local-ai-data-moved.txt";
const IN_PROGRESS: &str = "local-ai.sqlite3.migrating";
const LOG_PREFIX: &str = "llama-server";
/// Rotated logs are at most 5 MiB each; anything far larger is not ours.
const MAX_LOG_BYTES: u64 = 16 * 1024 * 1024;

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

/// Takes over the database, its pre-migration backups and the default
/// server logs from `legacy_dir`, unless that already happened.
pub fn migrate(legacy_dir: &Path, paths: &StoragePaths) -> Result<Outcome, MigrationError> {
    let source = legacy_dir.join(DATABASE_FILE_NAME);
    if paths.database().exists() || legacy_dir.join(MOVED_MARKER).exists() || !source.is_file() {
        return Ok(Outcome::NotNeeded);
    }
    let fail = |reason: String| MigrationError {
        source_dir: legacy_dir.display().to_string(),
        reason,
    };
    fs::create_dir_all(paths.temp()).map_err(|e| fail(e.to_string()))?;
    let staged = paths.temp().join(IN_PROGRESS);
    let result = copy_verified(&source, &staged)
        .and_then(|()| copy_files(legacy_dir, &paths.backups(), is_db_backup))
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

    // Logs are diagnostics only: a failure is reported, not fatal.
    let logs_note = match copy_files(
        &legacy_dir.join("logs"),
        &paths.legacy_logs(),
        is_server_log,
    ) {
        Ok(()) => String::new(),
        Err(reason) => {
            tracing::warn!(%reason, "old server logs were not copied");
            format!("Журналы сервера скопировать не удалось: {reason}\n")
        }
    };
    let new_root = paths.root().display();
    if let Err(error) = fs::write(
        legacy_dir.join(MOVED_MARKER),
        format!(
            "Данные Local AI перенесены в {new_root}.\nЭта папка больше не используется; её можно удалить после проверки.\n"
        ),
    ) {
        tracing::warn!(%error, "cannot mark the old data folder as moved");
    }
    let record = format!(
        "{MIGRATED_FROM_PREFIX}{}\nИсходная папка не изменена (добавлен только файл {MOVED_MARKER}); её можно удалить после проверки.\n{logs_note}",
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

/// Copies the database and its WAL, then reads the source again: if any
/// byte changed in between, something is still writing and nothing is
/// taken over.
fn snapshot_files(source: &Path, work: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let wal = source.with_file_name(format!("{DATABASE_FILE_NAME}-wal"));
    let files = [
        (source.to_path_buf(), work.join(DATABASE_FILE_NAME)),
        (wal, work.join(format!("{DATABASE_FILE_NAME}-wal"))),
    ];
    for (from, to) in &files {
        if from.is_file() {
            fs::copy(from, to).map_err(|e| format!("не читается {}: {e}", from.display()))?;
        }
    }
    ensure_unchanged(&files)?;
    Ok(work.join(DATABASE_FILE_NAME))
}

fn ensure_unchanged(files: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    for (from, to) in files {
        if fs::read(from).ok() != fs::read(to).ok() {
            return Err(
                "исходная база изменялась во время копирования; закройте все копии Local AI и запустите приложение снова"
                    .to_owned(),
            );
        }
    }
    Ok(())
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

fn is_db_backup(name: &str) -> bool {
    name.starts_with(&format!("{DATABASE_FILE_NAME}.")) && name.ends_with(".bak")
}

fn is_server_log(name: &str) -> bool {
    name.starts_with(LOG_PREFIX) && name.ends_with(".log")
}

/// Copies regular files whose names pass `wanted` (never links, never more
/// than [`MAX_LOG_BYTES`] for logs) without replacing anything in `target`.
/// A missing source folder is not an error.
fn copy_files(from: &Path, target: &Path, wanted: fn(&str) -> bool) -> Result<(), String> {
    let entries = match fs::read_dir(from) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // `DirEntry::metadata` does not follow links, so a link is never a file here.
        let Ok(meta) = entry.metadata() else { continue };
        if !wanted(&name) || !meta.is_file() {
            continue;
        }
        if is_server_log(&name) && meta.len() > MAX_LOG_BYTES {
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
    use crate::storage::settings;

    /// A settings row from the old installation proves the database was carried over.
    fn stored_theme(storage: &Storage) -> Option<String> {
        storage
            .with_conn(|c| settings::get_value(c, settings::LEGACY_THEME_KEY))
            .expect("read")
    }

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
            .with_conn(|conn| settings::set_value(conn, settings::LEGACY_THEME_KEY, "dark"))
            .expect("theme");
        storage
    }

    /// File names with their sizes and contents hashed, so a failure does not print megabytes.
    fn snapshot(dir: &Path) -> Vec<(String, usize, u64)> {
        let mut files: Vec<_> = fs::read_dir(dir)
            .expect("list")
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter(|e| e.file_name() != MOVED_MARKER)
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

        let moved = Storage::open_at(&f.paths).expect("open migrated");
        let theme = stored_theme(&moved);
        assert_eq!(theme, Some("dark".to_owned()));
        assert_eq!(
            fs::read(f.paths.backups().join("local-ai.sqlite3.v1.bak")).expect("bak"),
            b"backup made by v0.2.0"
        );
        assert!(f.paths.root().join(MIGRATION_RECORD).is_file());
        assert!(f.legacy.join(MOVED_MARKER).is_file());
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
        let moved = Storage::open_at(&f.paths).expect("open migrated");
        assert_eq!(stored_theme(&moved), Some("dark".to_owned()));
    }

    #[test]
    fn second_start_does_not_migrate_again_or_overwrite() {
        let f = fixture();
        drop(legacy_database(&f.legacy));
        migrate(&f.legacy, &f.paths).expect("first");
        let current = Storage::open_at(&f.paths).expect("open");
        current
            .with_conn(|conn| settings::set_value(conn, settings::LEGACY_THEME_KEY, "light"))
            .expect("change after migration");
        drop(current);

        assert_eq!(
            migrate(&f.legacy, &f.paths).expect("second"),
            Outcome::NotNeeded
        );
        let current = Storage::open_at(&f.paths).expect("open");
        assert_eq!(stored_theme(&current), Some("light".to_owned()));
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
    fn deleting_the_new_data_does_not_bring_back_the_old_copy() {
        let f = fixture();
        drop(legacy_database(&f.legacy));
        migrate(&f.legacy, &f.paths).expect("migrate");
        // The user deletes data\ on purpose (or reinstalls elsewhere).
        fs::remove_dir_all(f.paths.root()).expect("delete data");
        f.paths.prepare().expect("prepare");
        assert_eq!(
            migrate(&f.legacy, &f.paths).expect("again"),
            Outcome::NotNeeded
        );
        assert!(!f.paths.database().exists());
        assert!(
            f.legacy.join(DATABASE_FILE_NAME).is_file(),
            "old data is not deleted"
        );
    }

    #[test]
    fn user_chosen_external_folders_are_kept() {
        let f = fixture();
        let legacy = legacy_database(&f.legacy);
        legacy
            .with_conn(|conn| {
                settings::set_value(conn, settings::INSTALL_DIR_KEY, r"Z:\LocalAI\Bonsai-demo")?;
                settings::set_value(conn, settings::LOGS_DIR_KEY, r"Z:\Журналы сервера")
            })
            .expect("settings");
        drop(legacy);
        migrate(&f.legacy, &f.paths).expect("migrate");
        let moved = Storage::open_at(&f.paths).expect("open");
        let read = |key| {
            moved
                .with_conn(|conn| settings::get_value(conn, key))
                .expect("read")
        };
        assert_eq!(
            read(settings::INSTALL_DIR_KEY).as_deref(),
            Some(r"Z:\LocalAI\Bonsai-demo")
        );
        assert_eq!(
            read(settings::LOGS_DIR_KEY).as_deref(),
            Some(r"Z:\Журналы сервера")
        );
    }

    #[test]
    fn old_server_logs_are_copied_not_moved() {
        let f = fixture();
        drop(legacy_database(&f.legacy));
        let logs = f.legacy.join("logs");
        fs::create_dir_all(&logs).expect("logs");
        fs::write(logs.join("llama-server.log"), b"current").expect("log");
        fs::write(logs.join("llama-server.1.log"), b"older").expect("log");
        fs::write(logs.join("notes.txt"), b"not a server log").expect("other");
        let huge = fs::File::create(logs.join("llama-server.2.log")).expect("huge");
        huge.set_len(MAX_LOG_BYTES + 1).expect("size");
        let before = snapshot(&logs);

        migrate(&f.legacy, &f.paths).expect("migrate");
        let copied = f.paths.legacy_logs();
        assert_eq!(
            fs::read(copied.join("llama-server.log")).expect("copy"),
            b"current"
        );
        assert_eq!(
            fs::read(copied.join("llama-server.1.log")).expect("copy"),
            b"older"
        );
        assert!(!copied.join("notes.txt").exists());
        assert!(!copied.join("llama-server.2.log").exists());
        assert_eq!(snapshot(&logs), before, "old logs stay where they were");
    }

    #[test]
    fn a_source_that_changes_during_copy_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source = dir.path().join("source.sqlite3");
        let copy = dir.path().join("copy.sqlite3");
        fs::write(&source, b"page 1").expect("source");
        fs::copy(&source, &copy).expect("copy");
        let files = [(source.clone(), copy)];
        ensure_unchanged(&files).expect("stable");
        fs::write(&source, b"page 1 + a write from a running app").expect("write");
        let error = ensure_unchanged(&files).expect_err("must refuse");
        assert!(error.contains("закройте"), "{error}");
    }

    #[test]
    fn data_survives_replacing_the_program_files() {
        // What an update does to the install folder: the NSIS uninstaller
        // deletes only the files it installed, the installer writes new ones.
        let f = fixture();
        let install = f.paths.root().parent().expect("install").to_path_buf();
        fs::write(install.join("local-ai.exe"), b"v0.2.1").expect("exe");
        let storage = Storage::open_at(&f.paths).expect("create");
        storage
            .with_conn(|conn| settings::set_value(conn, settings::LEGACY_THEME_KEY, "dark"))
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
        let storage = Storage::open_at(&paths).expect("reopen");
        assert_eq!(stored_theme(&storage), Some("dark".to_owned()));
    }
}
