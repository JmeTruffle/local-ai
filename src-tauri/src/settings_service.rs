//! Application service for settings: input validation and storage access,
//! independent of Tauri so it can be tested directly.

use crate::chat::reasoning::ReasoningMode;
use crate::error::{ErrorCode, IpcError};
use crate::state::AppState;
use crate::storage::StorageError;
use crate::storage::settings::{self, Settings};

fn storage_error(error: StorageError) -> IpcError {
    tracing::error!(%error, "settings storage operation failed");
    IpcError::new(ErrorCode::StorageFailure, error.to_string())
}

fn unavailable() -> IpcError {
    IpcError::new(
        ErrorCode::StorageUnavailable,
        "Хранилище настроек недоступно",
    )
}

pub fn get(state: &AppState) -> Result<Settings, IpcError> {
    let storage = state.storage().ok_or_else(unavailable)?;
    storage.with_conn(settings::load).map_err(storage_error)
}

/// Persists the sidebar choice and returns the settings as stored.
pub fn set_sidebar_collapsed(state: &AppState, collapsed: bool) -> Result<Settings, IpcError> {
    let storage = state.storage().ok_or_else(unavailable)?;
    storage
        .with_conn(|conn| {
            settings::save_sidebar_collapsed(conn, collapsed)?;
            settings::load(conn)
        })
        .map_err(storage_error)
}

pub fn set_default_reasoning_mode(
    state: &AppState,
    mode: ReasoningMode,
) -> Result<Settings, IpcError> {
    let storage = state.storage().ok_or_else(unavailable)?;
    storage
        .with_conn(|conn| {
            settings::save_default_reasoning_mode(conn, mode)?;
            settings::load(conn)
        })
        .map_err(storage_error)
}

/// Remembers the open conversation (`None`: a new, unsaved chat).
pub fn set_last_conversation(state: &AppState, id: Option<i64>) -> Result<Settings, IpcError> {
    if id.is_some_and(|id| id <= 0) {
        return Err(IpcError::new(
            ErrorCode::InvalidArgument,
            "Недопустимый идентификатор",
        ));
    }
    let storage = state.storage().ok_or_else(unavailable)?;
    storage
        .with_conn(|conn| {
            settings::save_last_conversation(conn, id)?;
            settings::load(conn)
        })
        .map_err(storage_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::StorageState;
    use crate::storage::Storage;

    fn ready_state(dir: &std::path::Path) -> AppState {
        AppState {
            paths: Some(crate::storage::paths::StoragePaths::at_root(dir)),
            storage: StorageState::Ready(Storage::open_in(dir).expect("open")),
        }
    }

    #[test]
    fn sidebar_choice_persists_across_reopen() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(
            !get(&ready_state(dir.path()))
                .expect("get")
                .sidebar_collapsed
        );
        let stored = set_sidebar_collapsed(&ready_state(dir.path()), true).expect("set");
        assert!(stored.sidebar_collapsed);
        assert!(
            get(&ready_state(dir.path()))
                .expect("get")
                .sidebar_collapsed
        );
    }

    #[test]
    fn unavailable_storage_is_reported_with_its_own_code() {
        let state = AppState {
            paths: None,
            storage: StorageState::Unavailable {
                database_path: None,
                reason: "test".into(),
            },
        };
        assert_eq!(
            get(&state).expect_err("get").code,
            ErrorCode::StorageUnavailable
        );
        assert_eq!(
            set_sidebar_collapsed(&state, true).expect_err("set").code,
            ErrorCode::StorageUnavailable
        );
    }
}
