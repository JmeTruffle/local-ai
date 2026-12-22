use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use super::StorageError;
use crate::chat::reasoning::ReasoningMode;

/// The theme choice of v0.1.0–v0.2.1 ("system" | "light" | "dark"). Since
/// v0.2.2 the app is dark only: the stored row is no longer read or written
/// and is left as it is, so an update touches no user data.
#[cfg(test)]
pub const LEGACY_THEME_KEY: &str = "theme";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Sidebar collapsed by the user (button or Ctrl+B); restored on start.
    pub sidebar_collapsed: bool,
    /// Conversation open when the app was closed; reopened on start.
    pub last_conversation_id: Option<i64>,
    /// Mode of a new chat (owner decision 2026-12-22: «Обычный»).
    pub default_reasoning_mode: ReasoningMode,
}

pub fn load(conn: &Connection) -> Result<Settings, StorageError> {
    let sidebar_collapsed = get_flag(conn, SIDEBAR_COLLAPSED_KEY, false)?;
    // A damaged value only loses the convenience, never blocks settings.
    let last_conversation_id = get_value(conn, LAST_CONVERSATION_KEY)?
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id > 0);
    let default_reasoning_mode = get_value(conn, DEFAULT_REASONING_MODE_KEY)?
        .and_then(|v| ReasoningMode::parse(&v))
        .unwrap_or(ReasoningMode::DEFAULT);
    Ok(Settings {
        sidebar_collapsed,
        last_conversation_id,
        default_reasoning_mode,
    })
}

pub fn save_default_reasoning_mode(
    conn: &Connection,
    mode: ReasoningMode,
) -> Result<(), StorageError> {
    set_value(conn, DEFAULT_REASONING_MODE_KEY, mode.as_str())
}

pub fn save_last_conversation(conn: &Connection, id: Option<i64>) -> Result<(), StorageError> {
    match id {
        Some(id) => set_value(conn, LAST_CONVERSATION_KEY, &id.to_string()),
        None => delete_value(conn, LAST_CONVERSATION_KEY),
    }
}

pub fn save_sidebar_collapsed(conn: &Connection, collapsed: bool) -> Result<(), StorageError> {
    set_value(
        conn,
        SIDEBAR_COLLAPSED_KEY,
        if collapsed { "true" } else { "false" },
    )
}

pub const INSTALL_DIR_KEY: &str = "runtime.install_dir";
pub const ACTIVE_PROFILE_KEY: &str = "runtime.active_profile";
pub const AUTOSTART_KEY: &str = "runtime.autostart";
pub const LOGS_DIR_KEY: &str = "storage.logs_dir";
pub const UPDATER_AUTO_CHECK_KEY: &str = "updater.auto_check";
pub const UPDATER_AUTO_INSTALL_KEY: &str = "updater.auto_install";
pub const SIDEBAR_COLLAPSED_KEY: &str = "ui.sidebar_collapsed";
pub const UPDATER_LAST_CHECK_KEY: &str = "updater.last_check_at";
pub const LAST_CONVERSATION_KEY: &str = "ui.last_conversation_id";
pub const DEFAULT_REASONING_MODE_KEY: &str = "chat.default_reasoning_mode";

pub fn get_value(conn: &Connection, key: &str) -> Result<Option<String>, StorageError> {
    Ok(conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn set_value(conn: &Connection, key: &str, value: &str) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET
             value = excluded.value,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
        params![key, value],
    )?;
    Ok(())
}

pub fn delete_value(conn: &Connection, key: &str) -> Result<(), StorageError> {
    conn.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
    Ok(())
}

/// Auto-start is off unless explicitly stored as "true".
pub fn autostart(conn: &Connection) -> Result<bool, StorageError> {
    get_flag(conn, AUTOSTART_KEY, false)
}

/// A boolean stored as "true"/"false"; `default` when absent.
pub fn get_flag(conn: &Connection, key: &'static str, default: bool) -> Result<bool, StorageError> {
    match get_value(conn, key)?.as_deref() {
        None => Ok(default),
        Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(other) => Err(StorageError::InvalidStoredValue {
            key,
            value: other.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::migrations;

    #[test]
    fn autostart_defaults_to_off_and_rejects_garbage() {
        let conn = memory_db();
        assert!(!autostart(&conn).expect("default"));
        set_value(&conn, AUTOSTART_KEY, "true").expect("set");
        assert!(autostart(&conn).expect("on"));
        set_value(&conn, AUTOSTART_KEY, "yes").expect("set");
        assert!(autostart(&conn).is_err());
    }

    #[test]
    fn values_round_trip_and_delete() {
        let conn = memory_db();
        set_value(&conn, INSTALL_DIR_KEY, r"Z:\LocalAI\Bonsai-demo").expect("set");
        assert_eq!(
            get_value(&conn, INSTALL_DIR_KEY).expect("get").as_deref(),
            Some(r"Z:\LocalAI\Bonsai-demo")
        );
        delete_value(&conn, INSTALL_DIR_KEY).expect("delete");
        assert_eq!(get_value(&conn, INSTALL_DIR_KEY).expect("get"), None);
    }

    fn memory_db() -> Connection {
        let mut conn = Connection::open_in_memory().expect("memory db");
        migrations::apply(&mut conn).expect("migrate");
        conn
    }

    #[test]
    fn theme_left_by_older_versions_is_ignored_and_kept() {
        for stored in ["light", "system", "dark", "purple"] {
            let conn = memory_db();
            set_value(&conn, LEGACY_THEME_KEY, stored).expect("insert");
            set_value(&conn, SIDEBAR_COLLAPSED_KEY, "true").expect("insert");
            let loaded = load(&conn).expect("an old or broken theme must not block settings");
            assert!(loaded.sidebar_collapsed, "{stored}");
            save_sidebar_collapsed(&conn, false).expect("save");
            assert_eq!(
                get_value(&conn, LEGACY_THEME_KEY).expect("get").as_deref(),
                Some(stored),
                "the old row is not rewritten or deleted"
            );
        }
    }

    #[test]
    fn last_conversation_round_trips_and_ignores_garbage() {
        let conn = memory_db();
        assert_eq!(load(&conn).expect("default").last_conversation_id, None);
        save_last_conversation(&conn, Some(42)).expect("save");
        assert_eq!(load(&conn).expect("load").last_conversation_id, Some(42));
        set_value(&conn, LAST_CONVERSATION_KEY, "x").expect("damage");
        assert_eq!(load(&conn).expect("load").last_conversation_id, None);
        save_last_conversation(&conn, None).expect("clear");
        assert_eq!(get_value(&conn, LAST_CONVERSATION_KEY).expect("get"), None);
    }

    #[test]
    fn sidebar_starts_expanded_and_keeps_the_choice() {
        let conn = memory_db();
        assert!(!load(&conn).expect("default").sidebar_collapsed);
        save_sidebar_collapsed(&conn, true).expect("save");
        assert!(load(&conn).expect("load").sidebar_collapsed);
        save_sidebar_collapsed(&conn, false).expect("save");
        assert!(!load(&conn).expect("load").sidebar_collapsed);
        set_value(&conn, SIDEBAR_COLLAPSED_KEY, "1").expect("set");
        assert!(load(&conn).is_err(), "garbage is reported, not ignored");
    }
}
