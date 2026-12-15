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
    Ok(Settings { theme })
}

pub fn save_theme(conn: &Connection, theme: Theme) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET
             value = excluded.value,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
        params![THEME_KEY, theme.as_str()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::migrations;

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
    fn parse_accepts_only_known_lowercase_values() {
        assert_eq!(Theme::parse("dark"), Some(Theme::Dark));
        for invalid in ["", "Dark", "DARK", " dark", "auto"] {
            assert_eq!(Theme::parse(invalid), None, "{invalid:?}");
        }
    }
}
