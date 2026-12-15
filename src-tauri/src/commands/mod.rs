//! Thin Tauri command handlers: move work off the UI thread, delegate to
//! services and map results to IPC DTOs. No business logic here.

use std::sync::Arc;

use tauri::{AppHandle, Manager, State};

use crate::app_info::{self, AppInfo};
use crate::error::{ErrorCode, IpcError};
use crate::settings_service;
use crate::state::AppState;
use crate::storage::settings::{Settings, Theme};
use crate::window_theme;

type SharedState = Arc<AppState>;

async fn run_blocking<T, F>(state: &SharedState, f: F) -> Result<T, IpcError>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> Result<T, IpcError> + Send + 'static,
{
    let state = Arc::clone(state);
    tauri::async_runtime::spawn_blocking(move || f(&state))
        .await
        .map_err(|error| {
            tracing::error!(%error, "blocking task failed");
            IpcError::new(ErrorCode::Internal, "internal task failed")
        })?
}

#[tauri::command]
pub async fn get_app_info(
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<AppInfo, IpcError> {
    let version = app.package_info().version.to_string();
    Ok(app_info::collect(&version, &state))
}

#[tauri::command]
pub async fn get_settings(state: State<'_, SharedState>) -> Result<Settings, IpcError> {
    run_blocking(&state, settings_service::get).await
}

#[tauri::command]
pub async fn set_theme(
    app: AppHandle,
    state: State<'_, SharedState>,
    theme: String,
) -> Result<Settings, IpcError> {
    let stored: Theme =
        run_blocking(&state, move |s| settings_service::set_theme(s, &theme)).await?;
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW) {
        window_theme::apply(&window, stored);
    }
    Ok(Settings { theme: stored })
}
