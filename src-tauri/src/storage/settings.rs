use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::StorageError;

const THEME_KEY: &str = "theme";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: Theme,
    /// Sidebar collapsed by the user (button or Ctrl+B); restored on start.
    pub sidebar_collapsed: bool,
}

pub fn load(conn: &Connection) -> Result<Settings, StorageError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![THEME_KEY],
            |row| row.get(0),
        )
        .optional()?;
    let theme = match stored {
        None => Theme::default(),
        Some(value) => Theme::parse(&value).ok_or_else(|| StorageError::InvalidStoredValue {
            key: THEME_KEY,
            value,
        })?,
    };
    let sidebar_collapsed = get_flag(conn, SIDEBAR_COLLAPSED_KEY, false)?;
    Ok(Settings {
        theme,
        sidebar_collapsed,
    })
}

pub fn save_theme(conn: &Connection, theme: Theme) -> Result<(), StorageError> {
    set_value(conn, THEME_KEY, theme.as_str())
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
    fn defaults_to_system_theme_when_nothing_stored() {
        let conn = memory_db();
        assert_eq!(load(&conn).expect("load").theme, Theme::System);
    }

    #[test]
    fn theme_round_trips_and_overwrites() {
        let conn = memory_db();
        for theme in [Theme::Dark, Theme::Light, Theme::System] {
            save_theme(&conn, theme).expect("save");
            assert_eq!(load(&conn).expect("load").theme, theme);
        }
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM settings", [], |r| r.get(0))
            .expect("count");
        assert_eq!(rows, 1);
    }

    #[test]
    fn unsupported_stored_value_is_an_error_not_a_silent_default() {
        let conn = memory_db();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('theme', 'purple')",
            [],
        )
        .expect("insert");
        let error = load(&conn).expect_err("must fail");
        assert!(
            matches!(error, StorageError::InvalidStoredValue { key: "theme", ref value } if value == "purple"),
            "{error:?}"
        );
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

    #[test]
    fn parse_accepts_only_known_lowercase_values() {
        assert_eq!(Theme::parse("dark"), Some(Theme::Dark));
        for invalid in ["", "Dark", "DARK", " dark", "auto"] {
            assert_eq!(Theme::parse(invalid), None, "{invalid:?}");
        }
    }
}
