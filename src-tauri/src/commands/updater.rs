//! IPC for updates. The WebView never gets the updater plugin's own
//! permissions; it can only call these commands, and the token goes one way.

use std::sync::Arc;

use tauri::{AppHandle, State};

use crate::error::{ErrorCode, IpcError};
use crate::runtime::supervisor::Supervisor;
use crate::updater::install::PluginInstaller;
use crate::updater::service::{UpdateService, UpdateStatus};

pub type AppUpdater = UpdateService<Supervisor, PluginInstaller>;

/// The update service, or why it could not be created.
pub struct UpdaterState(pub Result<Arc<AppUpdater>, String>);

impl UpdaterState {
    fn get(&self) -> Result<&Arc<AppUpdater>, IpcError> {
        self.0
            .as_ref()
            .map_err(|reason| IpcError::new(ErrorCode::UpdaterUnavailable, reason.clone()))
    }
}

#[tauri::command]
pub async fn updater_status(updater: State<'_, UpdaterState>) -> Result<UpdateStatus, IpcError> {
    Ok(updater.get()?.status())
}

#[tauri::command]
pub async fn updater_check(updater: State<'_, UpdaterState>) -> Result<UpdateStatus, IpcError> {
    Ok(updater.get()?.check(true).await)
}

#[tauri::command]
pub async fn updater_download(updater: State<'_, UpdaterState>) -> Result<UpdateStatus, IpcError> {
    Ok(updater.get()?.download())
}

#[tauri::command]
pub async fn updater_cancel_download(
    updater: State<'_, UpdaterState>,
) -> Result<UpdateStatus, IpcError> {
    Ok(updater.get()?.cancel_download())
}

#[tauri::command]
pub async fn updater_install(updater: State<'_, UpdaterState>) -> Result<UpdateStatus, IpcError> {
    Ok(updater.get()?.install().await)
}

#[tauri::command]
pub async fn updater_set_auto_check(
    updater: State<'_, UpdaterState>,
    enabled: bool,
) -> Result<UpdateStatus, IpcError> {
    updater.get()?.set_auto_check(enabled).await
}

#[tauri::command]
pub async fn updater_set_auto_install(
    updater: State<'_, UpdaterState>,
    enabled: bool,
) -> Result<UpdateStatus, IpcError> {
    updater.get()?.set_auto_install(enabled).await
}

#[tauri::command]
pub async fn updater_set_token(
    updater: State<'_, UpdaterState>,
    token: String,
) -> Result<UpdateStatus, IpcError> {
    updater.get()?.set_token(token).await
}

#[tauri::command]
pub async fn updater_clear_token(
    updater: State<'_, UpdaterState>,
) -> Result<UpdateStatus, IpcError> {
    updater.get()?.clear_token().await
}

/// Only after a failed installation closed the runtime and database.
#[tauri::command]
pub async fn app_restart(app: AppHandle, updater: State<'_, UpdaterState>) -> Result<(), IpcError> {
    if !updater.get()?.status().restart_required {
        return Err(IpcError::new(
            ErrorCode::InvalidArgument,
            "Перезапуск нужен только после неудачной установки обновления",
        ));
    }
    app.request_restart();
    Ok(())
}
