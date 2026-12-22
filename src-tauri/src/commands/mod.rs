//! Thin Tauri command handlers: move work off the UI thread, delegate to
//! services and map results to IPC DTOs. No business logic here.

pub mod chat;
pub mod updater;

use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::app_info::{self, AppInfo};
use crate::error::{ErrorCode, IpcError};
use crate::folders::{self, Folder};
use crate::runtime::supervisor::{RuntimeSnapshot, Supervisor};
use crate::runtime_service::{self, RuntimeSettings};
use crate::settings_service;
use crate::state::AppState;
use crate::storage::settings::Settings;
use crate::storage::usage::{self, StorageUsage};
use crate::telemetry::ResourcesSnapshot;
use crate::telemetry::monitor::ResourceMonitor;
use crate::updater::gate::MaintenanceGate;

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
            IpcError::new(ErrorCode::Internal, "Внутренняя ошибка выполнения команды")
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
pub async fn set_sidebar_collapsed(
    state: State<'_, SharedState>,
    collapsed: bool,
) -> Result<Settings, IpcError> {
    run_blocking(&state, move |s| {
        settings_service::set_sidebar_collapsed(s, collapsed)
    })
    .await
}

#[tauri::command]
pub async fn settings_set_default_reasoning_mode(
    state: State<'_, SharedState>,
    reasoning_mode: crate::chat::reasoning::ReasoningMode,
) -> Result<Settings, IpcError> {
    run_blocking(&state, move |s| {
        settings_service::set_default_reasoning_mode(s, reasoning_mode)
    })
    .await
}

#[tauri::command]
pub async fn set_last_conversation(
    state: State<'_, SharedState>,
    conversation_id: Option<i64>,
) -> Result<Settings, IpcError> {
    run_blocking(&state, move |s| {
        settings_service::set_last_conversation(s, conversation_id)
    })
    .await
}

/// One walk of the data folder at a time, shared by overlapping requests.
static USAGE_SCAN: usage::SingleScan = usage::SingleScan::new();

/// Size of the data folder; walks the folder on a blocking thread.
#[tauri::command]
pub async fn storage_usage(state: State<'_, SharedState>) -> Result<StorageUsage, IpcError> {
    run_blocking(&state, |s| {
        let paths = s.paths.as_ref().ok_or_else(|| {
            IpcError::new(ErrorCode::FolderUnavailable, "Папка данных не определена")
        })?;
        Ok(USAGE_SCAN.measure(paths.root()))
    })
    .await
}

/// Opens the data or logs folder in Explorer; `folder` is "data" or "logs".
#[tauri::command]
pub async fn open_folder(state: State<'_, SharedState>, folder: String) -> Result<(), IpcError> {
    let folder = Folder::parse(&folder)?;
    run_blocking(&state, move |s| {
        folders::open(&folders::resolve(s, folder)?)
    })
    .await
}

/// The runtime supervisor, or why it could not be created.
pub struct SupervisorState(pub Result<Supervisor, String>);

impl SupervisorState {
    fn get(&self) -> Result<&Supervisor, IpcError> {
        self.0
            .as_ref()
            .map_err(|reason| IpcError::new(ErrorCode::SupervisorUnavailable, reason.clone()))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeOverview {
    pub settings: RuntimeSettings,
    pub runtime: RuntimeSnapshot,
}

async fn overview(
    supervisor: &SupervisorState,
    settings: RuntimeSettings,
) -> Result<RuntimeOverview, IpcError> {
    let runtime = supervisor.get()?.snapshot().await?;
    Ok(RuntimeOverview { settings, runtime })
}

#[tauri::command]
pub async fn runtime_overview(
    state: State<'_, SharedState>,
    supervisor: State<'_, SupervisorState>,
) -> Result<RuntimeOverview, IpcError> {
    let settings = run_blocking(&state, runtime_service::load).await?;
    overview(&supervisor, settings).await
}

/// Opens the native folder picker from Rust; the WebView has no dialog or
/// file-system permissions. Returns `None` if the user cancelled.
async fn pick_folder(app: &AppHandle, title: &str) -> Result<Option<PathBuf>, IpcError> {
    let (reply, response) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW) {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_folder(move |picked| {
        let _ = reply.send(picked);
    });
    let picked = response.await.map_err(|_| {
        IpcError::new(
            ErrorCode::DialogFailed,
            "Диалог выбора папки неожиданно закрылся",
        )
    })?;
    picked
        .map(|path| {
            path.into_path()
                .map_err(|e| IpcError::new(ErrorCode::DialogFailed, e.to_string()))
        })
        .transpose()
}

#[tauri::command]
pub async fn runtime_select_install(
    app: AppHandle,
    state: State<'_, SharedState>,
    supervisor: State<'_, SupervisorState>,
) -> Result<RuntimeOverview, IpcError> {
    let settings = match pick_folder(&app, "Папка установки Bonsai").await? {
        Some(folder) => {
            run_blocking(&state, move |s| {
                runtime_service::set_install_dir(s, &folder)
            })
            .await?
        }
        None => run_blocking(&state, runtime_service::load).await?,
    };
    overview(&supervisor, settings).await
}

#[tauri::command]
pub async fn runtime_set_profile(
    state: State<'_, SharedState>,
    supervisor: State<'_, SupervisorState>,
    profile_id: String,
) -> Result<RuntimeOverview, IpcError> {
    let settings = run_blocking(&state, move |s| {
        runtime_service::set_active_profile(s, &profile_id)
    })
    .await?;
    overview(&supervisor, settings).await
}

#[tauri::command]
pub async fn runtime_set_autostart(
    state: State<'_, SharedState>,
    supervisor: State<'_, SupervisorState>,
    enabled: bool,
) -> Result<RuntimeOverview, IpcError> {
    let settings =
        run_blocking(&state, move |s| runtime_service::set_autostart(s, enabled)).await?;
    overview(&supervisor, settings).await
}

#[tauri::command]
pub async fn runtime_select_logs_dir(
    app: AppHandle,
    state: State<'_, SharedState>,
    supervisor: State<'_, SupervisorState>,
) -> Result<RuntimeOverview, IpcError> {
    let settings = match pick_folder(&app, "Папка для журналов").await? {
        Some(folder) => {
            run_blocking(&state, move |s| {
                runtime_service::set_logs_dir(s, Some(&folder))
            })
            .await?
        }
        None => run_blocking(&state, runtime_service::load).await?,
    };
    overview(&supervisor, settings).await
}

#[tauri::command]
pub async fn runtime_reset_logs_dir(
    state: State<'_, SharedState>,
    supervisor: State<'_, SupervisorState>,
) -> Result<RuntimeOverview, IpcError> {
    let settings = run_blocking(&state, |s| runtime_service::set_logs_dir(s, None)).await?;
    overview(&supervisor, settings).await
}

#[tauri::command]
pub async fn runtime_start(
    state: State<'_, SharedState>,
    supervisor: State<'_, SupervisorState>,
    gate: State<'_, Arc<MaintenanceGate>>,
    acknowledge_warnings: bool,
) -> Result<RuntimeSnapshot, IpcError> {
    let _pass = gate.begin_task()?;
    let request = run_blocking(&state, move |s| {
        runtime_service::start_request(s, acknowledge_warnings)
    })
    .await?;
    Ok(supervisor.get()?.start(request).await?)
}

#[tauri::command]
pub async fn runtime_stop(
    supervisor: State<'_, SupervisorState>,
) -> Result<RuntimeSnapshot, IpcError> {
    Ok(supervisor.get()?.stop().await?)
}

#[tauri::command]
pub async fn runtime_connect_external(
    state: State<'_, SharedState>,
    supervisor: State<'_, SupervisorState>,
    gate: State<'_, Arc<MaintenanceGate>>,
) -> Result<RuntimeSnapshot, IpcError> {
    let _pass = gate.begin_task()?;
    let port = run_blocking(&state, runtime_service::active_port).await?;
    Ok(supervisor.get()?.connect_external(port).await?)
}

#[tauri::command]
pub async fn runtime_disconnect(
    supervisor: State<'_, SupervisorState>,
) -> Result<RuntimeSnapshot, IpcError> {
    Ok(supervisor.get()?.disconnect().await?)
}

/// The latest resource sample (`None` before the first one); later samples
/// arrive as `resources` events.
#[tauri::command]
pub fn resources_snapshot(monitor: State<'_, ResourceMonitor>) -> Option<ResourcesSnapshot> {
    monitor.latest()
}

#[tauri::command]
pub async fn runtime_log_tail(
    supervisor: State<'_, SupervisorState>,
) -> Result<Vec<String>, IpcError> {
    Ok(supervisor.get()?.log_tail())
}

/// Runtime DTOs against the shared JSON contract
/// (`src/shared/ipc/contract.fixture.json`), also checked by the frontend.
#[cfg(test)]
mod contract_tests {
    use serde_json::Value;

    use super::*;
    use crate::runtime::capabilities::BuildInfo;
    use crate::runtime::install::InstallSummary;
    use crate::runtime::preflight::{Issue, IssueCode, MemoryReport, PreflightReport};
    use crate::runtime::profile::ModelProfile;
    use crate::runtime::supervisor::{FailureCode, RuntimeState, SecurityChecks};
    use crate::runtime_service::InstallStatus;

    const FIXTURE: &str = include_str!("../../../src/shared/ipc/contract.fixture.json");

    fn fixture(key: &str) -> Value {
        let all: Value = serde_json::from_str(FIXTURE).expect("fixture json");
        all.get(key).cloned().expect("fixture key")
    }

    #[test]
    fn runtime_overview_matches_contract() {
        let root = r"Z:\LocalAI\Bonsai-demo".to_owned();
        let overview = RuntimeOverview {
            settings: RuntimeSettings {
                install: Some(InstallStatus {
                    root: root.clone(),
                    summary: Some(InstallSummary {
                        root,
                        release: Some("prism-b12368-cefef7c cuda-13.3".into()),
                        model_file: "Bonsai-27B-PTQ1_0-mtp.gguf".into(),
                        model_bytes: 6_200_000_000,
                        mmproj_file: "mmproj-Q8_0.gguf".into(),
                    }),
                    error: None,
                }),
                profiles: vec![ModelProfile {
                    id: "bonsai-8k".into(),
                    name: "Bonsai 8K".into(),
                    ctx_size: 8192,
                    gpu_layers: 99,
                    parallel: 1,
                    cache_ram_mib: 0,
                    port: 8080,
                    cache_type: crate::runtime::profile::CacheType::F16,
                }],
                active_profile_id: "bonsai-8k".into(),
                autostart: false,
                logs_dir: Some(
                    r"C:\Users\Пользователь\AppData\Roaming\com.jmetruffle.localai\logs".into(),
                ),
                logs_dir_is_default: true,
            },
            runtime: RuntimeSnapshot {
                seq: 7,
                generation: 2,
                state: RuntimeState::Ready {
                    profile_id: "bonsai-8k".into(),
                    port: 8080,
                    pid: 4242,
                    checks: SecurityChecks {
                        auth_enforced: true,
                        cors_restricted: true,
                        model_path_matches: Some(true),
                        ctx_size: Some(8192),
                    },
                },
                preflight: Some(PreflightReport {
                    blockers: vec![],
                    warnings: vec![Issue {
                        code: IssueCode::LowRam,
                        message: "only 1.5 GiB of RAM available".into(),
                    }],
                    memory: MemoryReport {
                        ram_available_bytes: Some(1_610_612_736),
                        ram_total_bytes: Some(17_179_869_184),
                        vram_free_bytes: None,
                        vram_total_bytes: None,
                        vram_unavailable_reason: Some("NVML: library not found".into()),
                    },
                    external_server_port: None,
                }),
                build: Some(BuildInfo {
                    version: "0.7.0-dev (build 12368, commit cefef7c9d)".into(),
                    build: Some(12368),
                    commit: Some("cefef7c9d".into()),
                }),
            },
        };
        assert_eq!(
            serde_json::to_value(overview).expect("json"),
            fixture("runtimeOverview")
        );
    }

    #[test]
    fn failed_snapshot_and_error_match_contract() {
        let snapshot = RuntimeSnapshot {
            seq: 3,
            generation: 1,
            state: RuntimeState::Failed {
                code: FailureCode::TerminationUnconfirmed,
                message: "not confirmed".into(),
                process_alive: true,
            },
            preflight: None,
            build: None,
        };
        assert_eq!(
            serde_json::to_value(snapshot).expect("json"),
            fixture("runtimeFailed")
        );
        let error =
            IpcError::from(crate::runtime::supervisor::CommandError::PreviousProcessRunning);
        assert_eq!(
            serde_json::to_value(error).expect("json"),
            fixture("runtimeError")
        );
    }
}
