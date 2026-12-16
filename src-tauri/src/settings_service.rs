//! Application service for settings: input validation and storage access,
//! independent of Tauri so it can be tested directly.

use crate::error::{ErrorCode, IpcError};
use crate::state::AppState;
use crate::storage::StorageError;
use crate::storage::settings::{self, Settings, Theme};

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

/// Validates and persists the theme. Returns the theme actually stored.
pub fn set_theme(state: &AppState, raw: &str) -> Result<Theme, IpcError> {
    let theme = Theme::parse(raw).ok_or_else(|| {
        // Echo at most a short prefix: the value comes from the untrusted WebView.
        let shown: String = raw.chars().take(32).collect();
        IpcError::new(
            ErrorCode::InvalidArgument,
            format!("Неподдерживаемая тема {shown:?}"),
        )
    })?;
    let storage = state.storage().ok_or_else(unavailable)?;
    storage
        .with_conn(|conn| settings::save_theme(conn, theme))
        .map_err(storage_error)?;
    Ok(theme)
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
    fn set_theme_validates_input_before_touching_storage() {
        let dir = tempfile::tempdir().expect("temp dir");
        let state = ready_state(dir.path());
        let error = set_theme(&state, "purple").expect_err("must fail");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        let long = "x".repeat(10_000);
        let error = set_theme(&state, &long).expect_err("must fail");
        assert!(error.message.chars().count() < 64, "{}", error.message);
        assert_eq!(get(&state).expect("get").theme, Theme::System);
    }

    #[test]
    fn set_theme_persists_across_reopen() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(
            set_theme(&ready_state(dir.path()), "light").expect("set"),
            Theme::Light
        );
        assert_eq!(
            get(&ready_state(dir.path())).expect("get").theme,
            Theme::Light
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
            set_theme(&state, "dark").expect_err("set").code,
            ErrorCode::StorageUnavailable
        );
    }
}
