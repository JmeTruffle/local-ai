//! The single place that decides where application-managed data lives.
//!
//! Everything the app owns is kept in `data\` next to the executable, inside
//! the folder chosen in the installer, so nothing grows on the system drive
//! unless the user installed the app there. The root comes from the
//! executable path, never from the working directory or a drive letter.

use std::fs;
use std::path::{Path, PathBuf};

use super::DATABASE_FILE_NAME;

/// Folder next to the executable that holds all application data. The NSIS
/// uninstaller removes only the files it installed, so this folder survives
/// updates and (unless the user ticks "delete app data") uninstalling.
pub const DATA_DIR_NAME: &str = "data";
const WRITE_PROBE: &str = ".write-test";

#[derive(Debug, thiserror::Error)]
pub enum PathsError {
    #[error("Не удалось определить расположение программы: {0}")]
    Executable(String),
    #[error(
        "Папка данных {0} находится на сетевом или нестандартном пути. Установите Local AI в папку на локальном диске"
    )]
    Unsupported(String),
    #[error(
        "Нет права записи в папку данных {path}: {reason}. Установите Local AI в папку, доступную для записи текущему пользователю (не в Program Files), или выдайте права на эту папку"
    )]
    NotWritable { path: String, reason: String },
}

/// All application-managed locations. Subfolders are created on first use by
/// the code that writes there, except the root, which [`StoragePaths::prepare`]
/// creates and checks once at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoragePaths {
    root: PathBuf,
}

impl StoragePaths {
    /// `data\` next to the running executable.
    pub fn beside_executable() -> Result<Self, PathsError> {
        let exe = std::env::current_exe().map_err(|e| PathsError::Executable(e.to_string()))?;
        let exe = fs::canonicalize(&exe).map_err(|e| PathsError::Executable(e.to_string()))?;
        let dir = exe
            .parent()
            .ok_or_else(|| PathsError::Executable(exe.display().to_string()))?;
        Self::in_install_dir(dir)
    }

    /// `data\` inside an already canonical install folder.
    pub fn in_install_dir(install_dir: &Path) -> Result<Self, PathsError> {
        let root = strip_verbatim(install_dir.join(DATA_DIR_NAME));
        reject_unsupported(&root)?;
        Ok(Self { root })
    }

    /// Uses `root` itself as the data folder (tests only).
    #[cfg(test)]
    pub fn at_root(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database(&self) -> PathBuf {
        self.root.join(DATABASE_FILE_NAME)
    }

    /// Default folder for runtime logs (the user may choose another one).
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// Server logs copied from the AppData folder of v0.2.0.
    pub fn legacy_logs(&self) -> PathBuf {
        self.logs().join("appdata-v0.2.0")
    }

    /// Working copies of external engines' caches (e.g. the CUDA JIT cache
    /// of the managed `llama-server`), redirected here from the user profile.
    pub fn gpu_cache(&self) -> PathBuf {
        self.root.join("cache").join("cuda")
    }

    /// WebView2 user data folder (Local Storage, cache, crash dumps).
    pub fn webview(&self) -> PathBuf {
        self.root.join("webview")
    }

    /// Short-lived files of the app itself, e.g. a migration in progress.
    pub fn temp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// Copies of databases taken over from older versions.
    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }

    /// Creates the root and proves that the current user can write there.
    /// There is deliberately no fallback to AppData: the error is shown.
    pub fn prepare(&self) -> Result<(), PathsError> {
        let not_writable = |e: std::io::Error| PathsError::NotWritable {
            path: self.root.display().to_string(),
            reason: e.to_string(),
        };
        fs::create_dir_all(&self.root).map_err(not_writable)?;
        let probe = self.root.join(WRITE_PROBE);
        fs::write(&probe, b"").map_err(not_writable)?;
        fs::remove_file(&probe).map_err(not_writable)?;
        Ok(())
    }
}

#[cfg(windows)]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

#[cfg(not(windows))]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    path
}

/// SQLite WAL and the WebView2 user data folder are not supported on network
/// shares, so only local drive paths are accepted.
fn reject_unsupported(root: &Path) -> Result<(), PathsError> {
    if root.to_string_lossy().starts_with(r"\\") {
        return Err(PathsError::Unsupported(root.display().to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_lives_under_data_next_to_the_executable() {
        let dir = tempfile::tempdir().expect("temp dir");
        let install = dir.path().join("Мои программы").join("Local AI");
        let paths = StoragePaths::in_install_dir(&install).expect("paths");
        assert_eq!(paths.root(), install.join("data"));
        for path in [
            paths.database(),
            paths.logs(),
            paths.webview(),
            paths.temp(),
            paths.backups(),
            paths.legacy_logs(),
            paths.gpu_cache(),
        ] {
            assert!(path.starts_with(paths.root()), "{}", path.display());
        }
    }

    #[test]
    fn root_follows_the_executable_not_the_working_directory() {
        let paths = StoragePaths::beside_executable().expect("paths");
        let exe = fs::canonicalize(std::env::current_exe().expect("exe")).expect("canonical");
        let exe_dir = strip_verbatim(exe.parent().expect("parent").to_path_buf());
        assert_eq!(paths.root(), exe_dir.join(DATA_DIR_NAME));
        let cwd = std::env::current_dir().expect("cwd");
        assert_ne!(paths.root(), cwd.join(DATA_DIR_NAME));
    }

    #[test]
    fn prepare_creates_the_root_and_leaves_no_probe() {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = StoragePaths::in_install_dir(dir.path()).expect("paths");
        paths.prepare().expect("prepare");
        assert!(paths.root().is_dir());
        assert_eq!(fs::read_dir(paths.root()).expect("list").count(), 0);
        paths.prepare().expect("second start");
    }

    #[test]
    fn unwritable_location_is_an_error_not_a_fallback() {
        let dir = tempfile::tempdir().expect("temp dir");
        // A file where the data folder should be cannot be written into on
        // any OS, also when tests run with administrator/root rights.
        fs::write(dir.path().join(DATA_DIR_NAME), b"not a folder").expect("blocker");
        let paths = StoragePaths::in_install_dir(dir.path()).expect("paths");
        let error = paths.prepare().expect_err("must fail");
        assert!(matches!(error, PathsError::NotWritable { .. }), "{error}");
        assert!(error.to_string().contains("Нет права записи"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn read_only_folder_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = StoragePaths::in_install_dir(dir.path()).expect("paths");
        fs::create_dir(paths.root()).expect("root");
        fs::set_permissions(paths.root(), fs::Permissions::from_mode(0o555)).expect("chmod");
        let probe = paths.root().join("root-check");
        if fs::write(&probe, b"").is_ok() {
            // Running as root: permissions are not enforced, nothing to test.
            let _ = fs::remove_file(probe);
            return;
        }
        assert!(matches!(
            paths.prepare(),
            Err(PathsError::NotWritable { .. })
        ));
        fs::set_permissions(paths.root(), fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[test]
    fn network_paths_are_rejected() {
        if cfg!(windows) {
            let error = StoragePaths::in_install_dir(Path::new(r"\\server\share\Local AI"))
                .expect_err("UNC");
            assert!(matches!(error, PathsError::Unsupported(_)));
        }
    }
}
