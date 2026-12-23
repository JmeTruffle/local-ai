mod app_info;
mod chat;
mod commands;
mod error;
mod folders;
pub mod runtime;
mod runtime_service;
mod settings_service;
mod state;
mod storage;
mod telemetry;
mod tls;
mod updater;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use std::path::PathBuf;

use tauri::{Emitter, Manager, RunEvent, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::chat::service::{ChatService, NoticeFn};
use crate::commands::SupervisorState;
use crate::commands::chat::ChatState;
use crate::commands::updater::{AppUpdater, UpdaterState};
use crate::runtime::supervisor::RuntimeState;
use crate::runtime::supervisor::{EmitFn, Supervisor, SupervisorConfig};
use crate::state::{AppState, StorageState};
use crate::storage::Storage;
use crate::storage::legacy;
use crate::storage::paths::{PathsError, StoragePaths};
use crate::telemetry::monitor::{MonitorConfig, ResourceMonitor, ServerProcess};
use crate::updater::gate::MaintenanceGate;

pub(crate) const MAIN_WINDOW: &str = "main";
/// Event carrying every runtime state change to the main window.
const RUNTIME_EVENT: &str = "runtime-state";
/// Event carrying every update status change to the main window.
const UPDATE_EVENT: &str = "update-state";
/// Event carrying resource samples when what the UI shows changes.
const RESOURCES_EVENT: &str = "resources";
/// Event for the start and end of a chat generation (not its tokens).
const CHAT_EVENT: &str = "chat-generation";
/// Upper bound for finishing a running chat generation (cancel + final write)
/// before the runtime is stopped on exit.
const CHAT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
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

/// Resolves the data folder next to the executable, takes over data from the
/// AppData folder used up to v0.2.0 once, and opens the database. An error in
/// the data folder itself is returned: the app must not run without it.
fn open_state(legacy_dir: Option<PathBuf>) -> Result<AppState, PathsError> {
    let paths = StoragePaths::beside_executable()?;
    paths.prepare()?;
    let migrated = match legacy_dir {
        Some(legacy) => legacy::migrate(&legacy, &paths),
        None => Ok(legacy::Outcome::NotNeeded),
    };
    let storage = match migrated
        .map_err(|e| e.to_string())
        .and_then(|_| Storage::open_at(&paths).map_err(|e| e.to_string()))
    {
        Ok(storage) => StorageState::Ready(storage),
        Err(reason) => {
            tracing::error!(%reason, "storage is unavailable");
            StorageState::Unavailable {
                database_path: Some(paths.database()),
                reason,
            }
        }
    };
    Ok(AppState {
        paths: Some(paths),
        storage,
    })
}

/// The main window is created here rather than from the config so that its
/// WebView2 profile lives in our data folder instead of %LOCALAPPDATA%.
fn create_main_window(app: &tauri::App, paths: &StoragePaths) -> tauri::Result<WebviewWindow> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == MAIN_WINDOW)
        .ok_or_else(|| tauri::Error::WindowNotFound)?;
    WebviewWindowBuilder::from_config(app.handle(), config)?
        .data_directory(paths.webview())
        .build()
}

/// Without a usable data folder nothing can start; the reason is shown in a
/// native dialog and the app exits instead of falling back to AppData.
fn fail_startup(app: &tauri::App, reason: String) {
    tracing::error!(%reason, "data folder is unavailable");
    let handle = app.handle().clone();
    app.dialog()
        .message(reason)
        .title("Local AI не может запуститься")
        .kind(MessageDialogKind::Error)
        .show(move |_| {
            EXIT_ALLOWED.store(true, Ordering::SeqCst);
            handle.exit(1);
        });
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
        // Used from Rust only (restore_update/install); the WebView gets no
        // updater permission and networking is ours (ADR 0002).
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // Opening a small SQLite file at startup is fast; command-time IO runs off the UI thread.
            // The old AppData folder is only a migration source (see storage::legacy).
            let state = match open_state(app.path().app_data_dir().ok()) {
                Ok(state) => state,
                Err(error) => {
                    fail_startup(app, error.to_string());
                    return Ok(());
                }
            };
            let Some(paths) = state.paths.as_ref() else {
                return Ok(());
            };
            create_main_window(app, paths)?;
            let handle = app.handle().clone();
            let (server_tx, server_rx) = tokio::sync::watch::channel(ServerProcess::default());
            let emit: EmitFn = Arc::new(move |snapshot| {
                server_tx.send_replace(server_process(&snapshot.state));
                if let Err(error) = handle.emit_to(MAIN_WINDOW, RUNTIME_EVENT, snapshot) {
                    tracing::warn!(%error, "cannot deliver runtime state event");
                }
            });
            let supervisor = Supervisor::spawn(SupervisorConfig::default(), emit);
            let gate = MaintenanceGate::new();
            recover_chat(&state);
            let state = Arc::new(state);
            app.manage(start_monitor(app, &state, server_rx));
            let chat_handle = app.handle().clone();
            let notice: NoticeFn = Arc::new(move |active| {
                if let Err(error) = chat_handle.emit_to(MAIN_WINDOW, CHAT_EVENT, active) {
                    tracing::warn!(%error, "cannot deliver chat generation event");
                }
            });
            let chat = ChatService::new(
                Arc::clone(&state),
                supervisor.as_ref().ok().cloned(),
                Arc::clone(&gate),
                notice,
            );
            app.manage(ChatState(chat));
            if let (Ok(supervisor), Some(request)) =
                (&supervisor, runtime_service::autostart_request(&state))
            {
                let supervisor = supervisor.clone();
                // Taken now, so an update cannot be installed while the model starts.
                match gate.begin_task() {
                    Ok(pass) => {
                        tauri::async_runtime::spawn(async move {
                            if let Err(error) = supervisor.start(request).await {
                                tracing::warn!(%error, "auto-start was not performed");
                            }
                            drop(pass);
                        });
                    }
                    Err(error) => tracing::warn!(error = %error.message, "auto-start skipped"),
                }
            }
            let updater = start_updater(app, &state, &gate, supervisor.as_ref().ok().cloned());
            app.manage(UpdaterState(updater));
            app.manage(gate);
            app.manage(SupervisorState(supervisor));
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_settings,
            commands::set_sidebar_collapsed,
            commands::set_last_conversation,
            commands::storage_usage,
            commands::open_folder,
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
            commands::runtime_log_tail,
            commands::resources_snapshot,
            commands::settings_set_default_reasoning_mode,
            commands::chat::chat_set_reasoning_mode,
            commands::updater::updater_status,
            commands::updater::updater_check,
            commands::updater::updater_download,
            commands::updater::updater_cancel_download,
            commands::updater::updater_install,
            commands::updater::updater_set_auto_check,
            commands::updater::updater_set_auto_install,
            commands::updater::updater_set_token,
            commands::updater::updater_clear_token,
            commands::updater::app_restart,
            commands::chat::chat_list,
            commands::chat::chat_search,
            commands::chat::chat_open,
            commands::chat::chat_load_earlier,
            commands::chat::chat_rename,
            commands::chat::chat_delete,
            commands::chat::chat_send,
            commands::chat::chat_edit,
            commands::chat::chat_regenerate,
            commands::chat::chat_select_version,
            commands::chat::chat_cancel,
            commands::chat::chat_active,
            commands::chat::chat_context,
            commands::chat::open_external_url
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

/// Only an owned process counts; an external server is not ours to measure.
fn server_process(state: &RuntimeState) -> ServerProcess {
    match state {
        RuntimeState::Starting { pid, .. } => ServerProcess {
            pid: *pid,
            starting: true,
        },
        RuntimeState::Ready { pid, .. } => ServerProcess {
            pid: Some(*pid),
            starting: false,
        },
        RuntimeState::Stopping { pid } => ServerProcess {
            pid: *pid,
            starting: false,
        },
        RuntimeState::Stopped | RuntimeState::Failed { .. } | RuntimeState::External { .. } => {
            ServerProcess::default()
        }
    }
}

fn start_monitor(
    app: &tauri::App,
    state: &Arc<AppState>,
    server: tokio::sync::watch::Receiver<ServerProcess>,
) -> ResourceMonitor {
    let emit_handle = app.handle().clone();
    let visible_handle = app.handle().clone();
    let disks_state = Arc::clone(state);
    ResourceMonitor::spawn(MonitorConfig {
        emit: Arc::new(move |snapshot| {
            if let Err(error) = emit_handle.emit_to(MAIN_WINDOW, RESOURCES_EVENT, snapshot) {
                tracing::warn!(%error, "cannot deliver resources event");
            }
        }),
        disks: Arc::new(move || runtime_service::disk_locations(&disks_state)),
        visible: Arc::new(move || {
            visible_handle
                .get_webview_window(MAIN_WINDOW)
                .is_some_and(|w| {
                    w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false)
                })
        }),
        server,
    })
}

/// Replies left `streaming` by a crash or kill become `interrupted`.
fn recover_chat(state: &AppState) {
    if let Some(storage) = state.storage() {
        match storage.with_conn(crate::chat::store::recover_interrupted) {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "interrupted chat replies recovered"),
            Err(error) => tracing::error!(%error, "chat recovery failed"),
        }
    }
}

/// Creates the update service (ADR 0002) and its schedule. Without a public
/// key in the configuration updates stay off; the app works as before.
fn start_updater(
    app: &tauri::App,
    state: &Arc<AppState>,
    gate: &Arc<MaintenanceGate>,
    supervisor: Option<Supervisor>,
) -> Result<Arc<AppUpdater>, String> {
    use crate::updater::http::Policy;
    use crate::updater::install::{PluginInstaller, remove_installer_leftovers};
    use crate::updater::service::{ServiceConfig, UpdateService};
    use crate::updater::token::CredentialManager;

    let handle = app.handle().clone();
    let package = handle.package_info();
    remove_installer_leftovers(&std::env::temp_dir(), &package.name);
    let current_version = semver::Version::parse(&package.version.to_string())
        .map_err(|e| format!("Версия приложения не распознана: {e}"))?;
    let pubkey = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(|key| key.as_str())
        .filter(|key| !key.trim().is_empty())
        .ok_or("В сборке нет открытого ключа обновлений")?
        .to_owned();
    let tokens = CredentialManager::open().map_err(|e| e.message)?;
    let emit_handle = handle.clone();
    let service = UpdateService::new(
        ServiceConfig {
            current_version,
            pubkey,
            policy: Policy::github(),
            stop_timeout: SHUTDOWN_TIMEOUT,
        },
        Arc::new(tokens),
        Arc::clone(gate),
        supervisor,
        PluginInstaller::new(handle),
        Arc::clone(state),
        Arc::new(move |status| {
            if let Err(error) = emit_handle.emit_to(MAIN_WINDOW, UPDATE_EVENT, status) {
                tracing::warn!(%error, "cannot deliver update state event");
            }
        }),
    )
    .map_err(|e| e.message)?;
    let loader = Arc::clone(&service);
    tauri::async_runtime::spawn(async move {
        loader.load().await;
        loader.spawn_schedule();
    });
    Ok(service)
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
        // The reply is stored before the server goes away.
        let chat = handle
            .try_state::<ChatState>()
            .and_then(|state| state.0.as_ref().ok().cloned());
        if let Some(chat) = chat
            && !chat.shutdown(CHAT_SHUTDOWN_TIMEOUT).await
        {
            tracing::warn!(
                "chat generation did not finish before exit; it is recovered as interrupted on next start"
            );
        }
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

#[cfg(test)]
mod window_config_tests {
    use serde_json::Value;

    const CONFIG: &str = include_str!("../tauri.conf.json");
    const STYLES: &str = include_str!("../../src/styles.css");

    /// The app is dark only: the title bar, WebView2 menus and the first frame
    /// before the page paints must not flash white.
    #[test]
    fn main_window_is_dark_from_the_first_frame() {
        let config: Value = serde_json::from_str(CONFIG).expect("tauri.conf.json");
        let window = config["app"]["windows"]
            .as_array()
            .expect("windows")
            .iter()
            .find(|w| w["label"] == super::MAIN_WINDOW)
            .expect("main window");
        assert_eq!(window["theme"], "Dark");
        let background = window["backgroundColor"].as_str().expect("backgroundColor");
        assert!(
            STYLES.contains(&format!("--background: {background};")),
            "window background {background} must equal the CSS --background token"
        );
    }
}
