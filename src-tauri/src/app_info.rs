use std::path::Path;

use serde::Serialize;

use crate::state::{AppState, StorageState};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StorageStatus {
    Ready {
        database_path: String,
        schema_version: u32,
    },
    Unavailable {
        database_path: Option<String>,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub app_version: String,
    pub os: &'static str,
    pub arch: &'static str,
    pub data_dir: Option<String>,
    pub sqlite_version: &'static str,
    pub storage: StorageStatus,
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

pub fn collect(app_version: &str, state: &AppState) -> AppInfo {
    let storage = match &state.storage {
        StorageState::Ready(storage) => StorageStatus::Ready {
            database_path: display(storage.path()),
            schema_version: storage.schema_version(),
        },
        StorageState::Unavailable {
            database_path,
            reason,
        } => StorageStatus::Unavailable {
            database_path: database_path.as_deref().map(display),
            reason: reason.clone(),
        },
    };
    AppInfo {
        app_version: app_version.to_owned(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        data_dir: state.paths.as_ref().map(|p| display(p.root())),
        sqlite_version: rusqlite::version(),
        storage,
    }
}

/// The JSON contract shared with the frontend validators
/// (`src/shared/ipc/contract.fixture.json`). Both sides test against the same file,
/// so a renamed or retyped field fails a test on whichever side drifted.
#[cfg(test)]
mod contract_tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::error::{ErrorCode, IpcError};
    use crate::storage::settings::Settings;

    const FIXTURE: &str = include_str!("../../src/shared/ipc/contract.fixture.json");

    fn fixture(key: &str) -> Value {
        let all: Value = serde_json::from_str(FIXTURE).expect("fixture json");
        all.get(key).cloned().expect("fixture key")
    }

    const DATA_DIR: &str = r"C:\Users\Пользователь\AppData\Roaming\com.jmetruffle.localai";
    const DB_PATH: &str =
        r"C:\Users\Пользователь\AppData\Roaming\com.jmetruffle.localai\local-ai.sqlite3";

    fn info(data_dir: Option<&str>, storage: StorageStatus) -> AppInfo {
        AppInfo {
            app_version: "0.1.0".into(),
            os: "windows",
            arch: "x86_64",
            data_dir: data_dir.map(str::to_owned),
            sqlite_version: "3.51.0",
            storage,
        }
    }

    #[test]
    fn app_info_ready_matches_contract() {
        let value = serde_json::to_value(info(
            Some(DATA_DIR),
            StorageStatus::Ready {
                database_path: DB_PATH.into(),
                schema_version: 1,
            },
        ))
        .expect("serialize");
        assert_eq!(value, fixture("appInfoReady"));
    }

    #[test]
    fn app_info_unavailable_matches_contract() {
        let value = serde_json::to_value(info(
            None,
            StorageStatus::Unavailable {
                database_path: None,
                reason: "cannot resolve application data directory".into(),
            },
        ))
        .expect("serialize");
        assert_eq!(value, fixture("appInfoUnavailable"));
    }

    #[test]
    fn storage_usage_matches_contract() {
        let usage = crate::storage::usage::StorageUsage {
            data_dir: r"Z:\LocalAI\App\Local AI\data".into(),
            bytes: 52_428_800,
            files: 120,
            incomplete: false,
            computed_at_ms: 1_797_415_200_000,
            migrated_from: Some(r"C:\Users\Владелец\AppData\Roaming\com.jmetruffle.localai".into()),
        };
        assert_eq!(
            serde_json::to_value(usage).expect("usage"),
            fixture("storageUsage")
        );
        assert_eq!(
            serde_json::to_value(ErrorCode::FolderUnavailable).expect("code"),
            json!("FOLDER_UNAVAILABLE")
        );
    }

    #[test]
    fn settings_and_error_match_contract() {
        let settings = serde_json::to_value(Settings {
            sidebar_collapsed: true,
            last_conversation_id: Some(7),
            default_reasoning_mode: crate::chat::reasoning::ReasoningMode::Deep,
        })
        .expect("settings");
        assert_eq!(settings, fixture("settings"));
        let error = serde_json::to_value(IpcError::new(
            ErrorCode::InvalidArgument,
            "Неизвестная папка \"temp\"",
        ))
        .expect("error");
        assert_eq!(error, fixture("error"));
        assert_eq!(
            serde_json::to_value(ErrorCode::StorageUnavailable).expect("code"),
            json!("STORAGE_UNAVAILABLE")
        );
    }
}
