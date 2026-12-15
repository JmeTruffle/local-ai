mod app_info;
mod commands;
mod error;
pub mod runtime;
mod runtime_service;
mod settings_service;
mod state;
mod storage;
mod window_theme;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{Emitter, Manager, RunEvent};

use crate::commands::SupervisorState;
use crate::runtime::supervisor::{EmitFn, Supervisor, SupervisorConfig};
use crate::state::{AppState, StorageState};
use crate::storage::{DATABASE_FILE_NAME, Storage};

pub(crate) const MAIN_WINDOW: &str = "main";
/// Event carrying every runtime state change to the main window.
const RUNTIME_EVENT: &str = "runtime-state";
/// Upper bound for stopping the owned runtime when the app exits; the
/// supervisor itself waits up to 10 s for confirmed termination.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(15);

static SHUTDOWN_STARTED: AtomicBool = AtomicBool::new(false);
static EXIT_ALLOWED: AtomicBool = AtomicBool::new(false);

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
                    reason: format!("Не удалось определить папку данных приложения: {error}"),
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
    let app = tauri::Builder::default()
        // Must be the first plugin: a second launch focuses this window and
        // exits before it can touch the runtime.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        // Used from Rust only; no dialog permission is granted to the WebView.
        .plugin(tauri_plugin_dialog::init())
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
            let handle = app.handle().clone();
            let emit: EmitFn = Arc::new(move |snapshot| {
                if let Err(error) = handle.emit_to(MAIN_WINDOW, RUNTIME_EVENT, snapshot) {
                    tracing::warn!(%error, "cannot deliver runtime state event");
                }
            });
            let supervisor = Supervisor::spawn(SupervisorConfig::default(), emit);
            if let (Ok(supervisor), Some(request)) =
                (&supervisor, runtime_service::autostart_request(&state))
            {
                let supervisor = supervisor.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(error) = supervisor.start(request).await {
                        tracing::warn!(%error, "auto-start was not performed");
                    }
                });
            }
            app.manage(SupervisorState(supervisor));
            app.manage(Arc::new(state));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_settings,
            commands::set_theme,
            commands::runtime_overview,
            commands::runtime_select_install,
            commands::runtime_set_profile,
            commands::runtime_set_autostart,
            commands::runtime_select_logs_dir,
            commands::runtime_reset_logs_dir,
            commands::runtime_start,
            commands::runtime_stop,
            commands::runtime_connect_external,
            commands::runtime_disconnect,
            commands::runtime_log_tail
        ])
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(%error, "application failed to start");
            std::process::exit(1);
        }
    };
    app.run(|handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            on_exit_requested(handle, &api);
        }
    });
}

/// Delays exit until the owned runtime is stopped (bounded). If the app is
/// killed instead, the OS closes the Job Object and terminates the tree.
fn on_exit_requested(handle: &tauri::AppHandle, api: &tauri::ExitRequestApi) {
    if EXIT_ALLOWED.load(Ordering::SeqCst) {
        return;
    }
    api.prevent_exit();
    if SHUTDOWN_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        let supervisor = handle
            .try_state::<SupervisorState>()
            .and_then(|state| state.0.as_ref().ok().cloned());
        if let Some(supervisor) = supervisor
            && !supervisor.shutdown(SHUTDOWN_TIMEOUT).await
        {
            tracing::warn!(
                "runtime termination not confirmed before exit; the Job Object closes with the app"
            );
        }
        EXIT_ALLOWED.store(true, Ordering::SeqCst);
        handle.exit(0);
    });
}
