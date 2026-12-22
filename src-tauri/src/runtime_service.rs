//! Application service for the runtime screen: settings, install selection,
//! profiles and building start requests. Independent of Tauri so it can be
//! tested directly; runs on blocking threads.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{ErrorCode, IpcError};
use crate::runtime::install::{self, InstallSummary};
use crate::runtime::profile::{ModelProfile, ServerDirs};
use crate::runtime::supervisor::StartRequest;
use crate::state::AppState;
use crate::storage::paths::StoragePaths;
use crate::storage::settings::{
    self, ACTIVE_PROFILE_KEY, AUTOSTART_KEY, INSTALL_DIR_KEY, LOGS_DIR_KEY,
};
use crate::storage::{Storage, StorageError, profiles};
use crate::telemetry::DiskRole;

const DEFAULT_PROFILE_ID: &str = "bonsai-8k";
const WRITE_PROBE_FILE: &str = ".local-ai-write-test";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallStatus {
    pub root: String,
    pub summary: Option<InstallSummary>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSettings {
    pub install: Option<InstallStatus>,
    pub profiles: Vec<ModelProfile>,
    pub active_profile_id: String,
    pub autostart: bool,
    pub logs_dir: Option<String>,
    pub logs_dir_is_default: bool,
}

fn storage_error(error: StorageError) -> IpcError {
    tracing::error!(%error, "runtime settings storage operation failed");
    IpcError::new(ErrorCode::StorageFailure, error.to_string())
}

fn storage(state: &AppState) -> Result<&Storage, IpcError> {
    state.storage().ok_or_else(|| {
        IpcError::new(
            ErrorCode::StorageUnavailable,
            "Хранилище настроек недоступно",
        )
    })
}

/// Folders whose disks the resource monitor reports: the data folder and the
/// selected model install. Errors simply leave a disk out.
pub fn disk_locations(state: &AppState) -> Vec<(DiskRole, PathBuf)> {
    let mut locations = Vec::new();
    if let Some(paths) = state.paths.as_ref() {
        locations.push((DiskRole::Data, paths.root().to_path_buf()));
    }
    if let Some(storage) = state.storage()
        && let Ok(Some(root)) = storage.with_conn(|conn| settings::get_value(conn, INSTALL_DIR_KEY))
    {
        locations.push((DiskRole::Model, PathBuf::from(root)));
    }
    locations
}

fn default_logs_dir(state: &AppState) -> Option<PathBuf> {
    state.paths.as_ref().map(StoragePaths::logs)
}

pub fn load(state: &AppState) -> Result<RuntimeSettings, IpcError> {
    let storage = storage(state)?;
    let (install_dir, profiles, active, autostart, logs_dir) = storage
        .with_conn(|conn| {
            Ok((
                settings::get_value(conn, INSTALL_DIR_KEY)?,
                profiles::list(conn)?,
                settings::get_value(conn, ACTIVE_PROFILE_KEY)?,
                settings::autostart(conn)?,
                settings::get_value(conn, LOGS_DIR_KEY)?,
            ))
        })
        .map_err(storage_error)?;
    let install = install_dir.map(|root| match install::validate(Path::new(&root)) {
        Ok(found) => InstallStatus {
            root,
            summary: Some(found.summary()),
            error: None,
        },
        Err(error) => InstallStatus {
            root,
            summary: None,
            error: Some(error.to_string()),
        },
    });
    let active_profile_id = active
        .filter(|id| profiles.iter().any(|p| &p.id == id))
        .unwrap_or_else(|| DEFAULT_PROFILE_ID.to_owned());
    let logs_dir_is_default = logs_dir.is_none();
    let logs_dir = logs_dir.or_else(|| default_logs_dir(state).map(|d| install::display(&d)));
    Ok(RuntimeSettings {
        install,
        profiles,
        active_profile_id,
        autostart,
        logs_dir,
        logs_dir_is_default,
    })
}

/// Stores a folder as the Bonsai install only if it validates.
pub fn set_install_dir(state: &AppState, folder: &Path) -> Result<RuntimeSettings, IpcError> {
    let found = install::validate(folder)
        .map_err(|error| IpcError::new(ErrorCode::InstallInvalid, error.to_string()))?;
    let root = install::display(&found.root);
    storage(state)?
        .with_conn(|conn| settings::set_value(conn, INSTALL_DIR_KEY, &root))
        .map_err(storage_error)?;
    load(state)
}

pub fn set_active_profile(state: &AppState, raw_id: &str) -> Result<RuntimeSettings, IpcError> {
    let storage = storage(state)?;
    let exists = storage
        .with_conn(|conn| profiles::get(conn, raw_id))
        .map_err(storage_error)?
        .is_some();
    if !exists {
        let shown: String = raw_id.chars().take(32).collect();
        return Err(IpcError::new(
            ErrorCode::InvalidArgument,
            format!("Неизвестный профиль {shown:?}"),
        ));
    }
    storage
        .with_conn(|conn| settings::set_value(conn, ACTIVE_PROFILE_KEY, raw_id))
        .map_err(storage_error)?;
    load(state)
}

pub fn set_autostart(state: &AppState, enabled: bool) -> Result<RuntimeSettings, IpcError> {
    storage(state)?
        .with_conn(|conn| {
            settings::set_value(conn, AUTOSTART_KEY, if enabled { "true" } else { "false" })
        })
        .map_err(storage_error)?;
    load(state)
}

/// Sets the folder for runtime logs (`None` = default inside app data). The
/// folder must be writable and must not be inside the Bonsai install.
pub fn set_logs_dir(state: &AppState, folder: Option<&Path>) -> Result<RuntimeSettings, IpcError> {
    let storage = storage(state)?;
    let Some(folder) = folder else {
        storage
            .with_conn(|conn| settings::delete_value(conn, LOGS_DIR_KEY))
            .map_err(storage_error)?;
        return load(state);
    };
    let invalid = |message: String| IpcError::new(ErrorCode::InvalidArgument, message);
    let folder = install::canonical(folder).map_err(|e| invalid(e.to_string()))?;
    if !folder.is_dir() {
        return Err(invalid(format!("{} — не папка", folder.display())));
    }
    let install_root = storage
        .with_conn(|conn| settings::get_value(conn, INSTALL_DIR_KEY))
        .map_err(storage_error)?
        .and_then(|root| install::canonical(Path::new(&root)).ok());
    if install_root.is_some_and(|root| folder.starts_with(root)) {
        return Err(invalid(
            "Папка журналов не может находиться внутри установки Bonsai".to_owned(),
        ));
    }
    let probe = folder.join(WRITE_PROBE_FILE);
    std::fs::write(&probe, b"")
        .and_then(|()| std::fs::remove_file(&probe))
        .map_err(|e| invalid(format!("Нет права записи в {}: {e}", folder.display())))?;
    let text = install::display(&folder);
    storage
        .with_conn(|conn| settings::set_value(conn, LOGS_DIR_KEY, &text))
        .map_err(storage_error)?;
    load(state)
}

/// Everything the supervisor needs for one start, read from storage.
pub fn start_request(
    state: &AppState,
    acknowledge_warnings: bool,
) -> Result<StartRequest, IpcError> {
    let storage = storage(state)?;
    let paths = state.paths.as_ref().ok_or_else(|| {
        IpcError::new(
            ErrorCode::StorageUnavailable,
            "Папка данных приложения не определена",
        )
    })?;
    let dirs = ServerDirs {
        work: paths.root().to_path_buf(),
        temp: paths.temp(),
        gpu_cache: paths.gpu_cache(),
    };
    let (install_dir, active, logs_dir) = storage
        .with_conn(|conn| {
            Ok((
                settings::get_value(conn, INSTALL_DIR_KEY)?,
                settings::get_value(conn, ACTIVE_PROFILE_KEY)?,
                settings::get_value(conn, LOGS_DIR_KEY)?,
            ))
        })
        .map_err(storage_error)?;
    let install_root = install_dir.ok_or_else(|| {
        IpcError::new(
            ErrorCode::InstallNotSelected,
            "Не выбрана папка установки Bonsai",
        )
    })?;
    let id = active.unwrap_or_else(|| DEFAULT_PROFILE_ID.to_owned());
    let profile = storage
        .with_conn(|conn| profiles::get(conn, &id))
        .map_err(storage_error)?
        .ok_or_else(|| {
            IpcError::new(
                ErrorCode::InvalidArgument,
                format!("Неизвестный профиль {id:?}"),
            )
        })?;
    let logs_dir = logs_dir
        .map(PathBuf::from)
        .or_else(|| default_logs_dir(state));
    Ok(StartRequest {
        install_root: PathBuf::from(install_root),
        profile,
        dirs,
        logs_dir,
        acknowledge_warnings,
    })
}

pub fn autostart_request(state: &AppState) -> Option<StartRequest> {
    let enabled = state.storage()?.with_conn(settings::autostart).ok()?;
    if !enabled {
        return None;
    }
    start_request(state, false).ok()
}

pub fn active_port(state: &AppState) -> Result<u16, IpcError> {
    start_request(state, false)
        .map(|request| request.profile.port)
        .or_else(|_| {
            storage(state)?
                .with_conn(|conn| profiles::get(conn, DEFAULT_PROFILE_ID))
                .map_err(storage_error)?
                .map(|p| p.port)
                .ok_or_else(|| IpcError::new(ErrorCode::Internal, "В базе нет профилей модели"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::StorageState;

    fn ready_state(dir: &Path) -> AppState {
        AppState {
            paths: Some(StoragePaths::at_root(dir)),
            storage: StorageState::Ready(Storage::open_in(dir).expect("open")),
        }
    }

    #[test]
    fn defaults_without_install() {
        let dir = tempfile::tempdir().expect("tmp");
        let state = ready_state(dir.path());
        let loaded = load(&state).expect("load");
        assert_eq!(loaded.install, None);
        assert_eq!(loaded.active_profile_id, "bonsai-8k");
        assert!(!loaded.autostart);
        assert!(loaded.logs_dir_is_default);
        assert_eq!(loaded.profiles.len(), 2);
        let error = start_request(&state, false).expect_err("no install");
        assert_eq!(error.code, ErrorCode::InstallNotSelected);
        assert!(autostart_request(&state).is_none());
    }

    #[test]
    fn invalid_install_is_not_stored() {
        let dir = tempfile::tempdir().expect("tmp");
        let state = ready_state(dir.path());
        let error = set_install_dir(&state, &dir.path().join("absent")).expect_err("invalid");
        assert_eq!(error.code, ErrorCode::InstallInvalid);
        assert_eq!(load(&state).expect("load").install, None);
    }

    #[test]
    fn valid_install_and_profile_build_a_start_request() {
        let dir = tempfile::tempdir().expect("tmp");
        let state = ready_state(&dir.path().join("data"));
        let bonsai = dir.path().join("Bonsai-demo");
        install::tests::fake_install(&bonsai);
        let loaded = set_install_dir(&state, &bonsai).expect("set");
        let status = loaded.install.expect("install");
        assert!(status.error.is_none());
        set_active_profile(&state, "bonsai-16k").expect("profile");
        let request = start_request(&state, true).expect("request");
        assert_eq!(request.profile.ctx_size, 16384);
        assert!(request.acknowledge_warnings);
        assert_eq!(request.logs_dir, Some(dir.path().join("data").join("logs")));
        assert!(set_active_profile(&state, "bonsai-64k").is_err());
    }

    #[test]
    fn autostart_needs_explicit_opt_in() {
        let dir = tempfile::tempdir().expect("tmp");
        let state = ready_state(&dir.path().join("data"));
        let bonsai = dir.path().join("Bonsai-demo");
        install::tests::fake_install(&bonsai);
        set_install_dir(&state, &bonsai).expect("set");
        assert!(autostart_request(&state).is_none());
        set_autostart(&state, true).expect("on");
        assert!(autostart_request(&state).is_some());
    }

    #[test]
    fn logs_dir_rules() {
        let dir = tempfile::tempdir().expect("tmp");
        let state = ready_state(&dir.path().join("data"));
        let bonsai = dir.path().join("Bonsai-demo");
        install::tests::fake_install(&bonsai);
        set_install_dir(&state, &bonsai).expect("set");
        let inside = bonsai.join("bin");
        assert!(set_logs_dir(&state, Some(&inside)).is_err());
        let logs = dir.path().join("Журналы");
        std::fs::create_dir(&logs).expect("mkdir");
        let loaded = set_logs_dir(&state, Some(&logs)).expect("set logs");
        assert!(!loaded.logs_dir_is_default);
        assert!(!logs.join(WRITE_PROBE_FILE).exists());
        let reset = set_logs_dir(&state, None).expect("reset");
        assert!(reset.logs_dir_is_default);
    }
}
