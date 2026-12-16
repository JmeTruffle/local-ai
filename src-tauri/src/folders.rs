//! "Открыть папку" for the data and logs folders. The WebView names only which
//! folder; the path always comes from `StoragePaths` or the stored settings,
//! and only Windows Explorer from the Windows folder is started, with the path
//! as its single argument (no shell).

use std::path::PathBuf;

use crate::error::{ErrorCode, IpcError};
use crate::runtime_service;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Data,
    Logs,
}

impl Folder {
    pub fn parse(raw: &str) -> Result<Self, IpcError> {
        match raw {
            "data" => Ok(Self::Data),
            "logs" => Ok(Self::Logs),
            _ => {
                let shown: String = raw.chars().take(32).collect();
                Err(IpcError::new(
                    ErrorCode::InvalidArgument,
                    format!("Неизвестная папка {shown:?}"),
                ))
            }
        }
    }
}

fn unavailable(message: impl Into<String>) -> IpcError {
    IpcError::new(ErrorCode::FolderUnavailable, message)
}

/// The existing folder to open.
pub fn resolve(state: &AppState, folder: Folder) -> Result<PathBuf, IpcError> {
    let path = match folder {
        Folder::Data => state
            .paths
            .as_ref()
            .map(|paths| paths.root().to_path_buf())
            .ok_or_else(|| unavailable("Папка данных не определена"))?,
        Folder::Logs => runtime_service::load(state)?
            .logs_dir
            .map(PathBuf::from)
            .ok_or_else(|| unavailable("Папка журналов не определена"))?,
    };
    if !path.is_dir() {
        return Err(unavailable(format!(
            "Папка {} ещё не создана: она появится при первой записи",
            path.display()
        )));
    }
    Ok(path)
}

#[cfg(windows)]
pub fn open(path: &std::path::Path) -> Result<(), IpcError> {
    let windows = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or_else(|| unavailable("Не найдена папка Windows"))?;
    // Explorer's exit code says nothing about success, so only the start is checked.
    std::process::Command::new(windows.join("explorer.exe"))
        .arg(path)
        .spawn()
        .map(drop)
        .map_err(|error| unavailable(format!("Не удалось открыть Проводник: {error}")))
}

#[cfg(not(windows))]
pub fn open(_path: &std::path::Path) -> Result<(), IpcError> {
    Err(unavailable(
        "Открытие папки поддерживается только в Windows",
    ))
}

/// Accepts only absolute `http`/`https` links without credentials; the
/// canonical form returned is what is opened.
pub fn validate_url(raw: &str) -> Result<String, IpcError> {
    let invalid = || IpcError::new(ErrorCode::InvalidArgument, "Ссылка не поддерживается");
    if raw.len() > 4096 {
        return Err(invalid());
    }
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    Ok(url.into())
}

/// Opens a validated link in the default browser through Explorer (a single
/// argument, no shell).
#[cfg(windows)]
pub fn open_url(url: &str) -> Result<(), IpcError> {
    let windows = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or_else(|| unavailable("Не найдена папка Windows"))?;
    std::process::Command::new(windows.join("explorer.exe"))
        .arg(url)
        .spawn()
        .map(drop)
        .map_err(|error| unavailable(format!("Не удалось открыть ссылку: {error}")))
}

#[cfg(not(windows))]
pub fn open_url(_url: &str) -> Result<(), IpcError> {
    Err(unavailable(
        "Открытие ссылок поддерживается только в Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::StorageState;
    use crate::storage::Storage;
    use crate::storage::paths::StoragePaths;

    #[test]
    fn only_plain_web_links_can_be_opened() {
        assert_eq!(
            validate_url(" https://example.test/a b?q=1 ").expect("ok"),
            "https://example.test/a%20b?q=1"
        );
        for bad in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ms-settings:",
            "C:\\Windows",
            "\\\\server\\share",
            "https://user:pass@example.test/",
            "http://",
            "/relative",
        ] {
            assert_eq!(
                validate_url(bad).expect_err(bad).code,
                ErrorCode::InvalidArgument
            );
        }
    }

    #[test]
    fn only_known_folders_are_accepted() {
        assert_eq!(Folder::parse("data").expect("data"), Folder::Data);
        assert_eq!(Folder::parse("logs").expect("logs"), Folder::Logs);
        for raw in ["", "Data", "C:\\Windows", "../data", &"x".repeat(1000)] {
            let error = Folder::parse(raw).expect_err("refused");
            assert_eq!(error.code, ErrorCode::InvalidArgument);
            assert!(error.message.chars().count() < 64);
        }
    }

    #[test]
    fn folders_resolve_from_storage_paths_and_must_exist() {
        let dir = tempfile::tempdir().expect("temp");
        let state = AppState {
            paths: Some(StoragePaths::at_root(dir.path())),
            storage: StorageState::Ready(Storage::open_in(dir.path()).expect("open")),
        };
        assert_eq!(resolve(&state, Folder::Data).expect("data"), dir.path());
        let error = resolve(&state, Folder::Logs).expect_err("not created yet");
        assert_eq!(error.code, ErrorCode::FolderUnavailable);
        std::fs::create_dir(dir.path().join("logs")).expect("logs");
        assert_eq!(
            resolve(&state, Folder::Logs).expect("logs"),
            dir.path().join("logs")
        );
    }
}
