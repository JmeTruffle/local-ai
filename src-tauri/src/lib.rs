mod app_info;
mod commands;
mod error;
mod settings_service;
mod state;
mod storage;
mod window_theme;

use std::sync::Arc;

use tauri::Manager;

use crate::state::{AppState, StorageState};
use crate::storage::{DATABASE_FILE_NAME, Storage};

pub(crate) const MAIN_WINDOW: &str = "main";

fn init_tracing() {
    // Logs go to stderr only; nothing is sent anywhere. Chat content is never logged.
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_target(false)
        .try_init();
}

fn open_state(data_dir: Result<std::path::PathBuf, tauri::Error>) -> AppState {
    let data_dir = match data_dir {
        Ok(dir) => dir,
        Err(error) => {
            tracing::error!(%error, "cannot resolve application data directory");
            return AppState {
                data_dir: None,
                storage: StorageState::Unavailable {
                    database_path: None,
                    reason: format!("cannot resolve application data directory: {error}"),
                },
            };
        }
    };
    let storage = match Storage::open_in(&data_dir) {
        Ok(storage) => StorageState::Ready(storage),
        Err(error) => {
            tracing::error!(%error, "storage is unavailable");
            StorageState::Unavailable {
                database_path: Some(data_dir.join(DATABASE_FILE_NAME)),
                reason: error.to_string(),
            }
        }
    };
    AppState {
        data_dir: Some(data_dir),
        storage,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();
    let result = tauri::Builder::default()
        .setup(|app| {
            // Opening a small SQLite file at startup is fast; command-time IO runs off the UI thread.
            let state = open_state(app.path().app_data_dir());
            if let Some(storage) = state.storage() {
                match storage.with_conn(storage::settings::load) {
                    Ok(settings) => {
                        if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                            window_theme::apply(&window, settings.theme);
                        }
                    }
                    Err(error) => tracing::warn!(%error, "cannot read stored theme"),
                }
            }
            app.manage(Arc::new(state));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_settings,
            commands::set_theme
        ])
        .run(tauri::generate_context!());
    if let Err(error) = result {
        tracing::error!(%error, "application terminated with an error");
        std::process::exit(1);
    }
}
