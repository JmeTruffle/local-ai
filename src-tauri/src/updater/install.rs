//! Running the installer through the official plugin, and removing what the
//! plugin leaves in %TEMP% (ADR 0002, section 6, exception 3).

use std::path::Path;

use super::service::Installer;
use super::{UpdateError, UpdateErrorCode};

pub struct PluginInstaller {
    #[cfg_attr(not(windows), allow(dead_code))]
    app: tauri::AppHandle,
}

impl PluginInstaller {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app }
    }
}

fn install_failed(message: impl Into<String>) -> UpdateError {
    UpdateError::new(UpdateErrorCode::InstallFailed, message)
}

impl Installer for PluginInstaller {
    /// `restore_update` takes the manifest we already checked; `install`
    /// verifies the signature and signed version once more, writes the
    /// installer to %TEMP%, starts it with `/P /UPDATE /R` and exits.
    #[cfg(windows)]
    fn install(&self, manifest: serde_json::Value, bytes: &[u8]) -> Result<(), UpdateError> {
        use tauri_plugin_updater::UpdaterExt;
        let failed =
            |error: tauri_plugin_updater::Error| install_failed(format!("Установщик: {error}"));
        let update = self
            .app
            .updater()
            .map_err(failed)?
            .restore_update(manifest)
            .map_err(failed)?
            .ok_or_else(|| install_failed("Версия пакета не новее установленной"))?;
        update.install(bytes).map_err(failed)
    }

    #[cfg(not(windows))]
    fn install(&self, _manifest: serde_json::Value, _bytes: &[u8]) -> Result<(), UpdateError> {
        Err(install_failed(
            "Установка обновлений поддерживается только в Windows",
        ))
    }
}

/// Removes `<app>-<version>-updater-*` folders that hold nothing but the
/// plugin's `<app>-<version>-installer.exe`. Anything else is left alone;
/// failures (a file still in use) are retried on the next start.
pub fn remove_installer_leftovers(temp: &Path, app_name: &str) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    let prefix = format!("{app_name}-");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if !is_dir || !name.starts_with(&prefix) || !name.contains("-updater-") {
            continue;
        }
        let dir = entry.path();
        let Ok(inner) = std::fs::read_dir(&dir) else {
            continue;
        };
        let files: Vec<_> = inner.flatten().collect();
        let only_installers = files.iter().all(|file| {
            let file_name = file.file_name().to_string_lossy().into_owned();
            file.file_type().is_ok_and(|t| t.is_file())
                && file_name.starts_with(&prefix)
                && file_name.ends_with("-installer.exe")
        });
        if !only_installers {
            continue;
        }
        let removed = files
            .iter()
            .all(|file| std::fs::remove_file(file.path()).is_ok())
            && std::fs::remove_dir(&dir).is_ok();
        if !removed {
            tracing::info!("update installer leftover is still in use; will retry next start");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_plugins_own_installer_folders_are_removed() {
        let temp = tempfile::tempdir().expect("temp");
        let ours = temp.path().join("Local AI-0.2.2-updater-AbC123");
        std::fs::create_dir(&ours).expect("dir");
        std::fs::write(ours.join("Local AI-0.2.2-installer.exe"), b"MZ").expect("file");
        let mixed = temp.path().join("Local AI-0.2.2-updater-Zz9");
        std::fs::create_dir(&mixed).expect("dir");
        std::fs::write(mixed.join("Local AI-0.2.2-installer.exe"), b"MZ").expect("file");
        std::fs::write(mixed.join("notes.txt"), b"keep").expect("file");
        let other = temp.path().join("Other-0.1.0-updater-x");
        std::fs::create_dir(&other).expect("dir");
        std::fs::write(other.join("Other-0.1.0-installer.exe"), b"MZ").expect("file");
        std::fs::write(
            temp.path().join("Local AI-0.2.2-updater-file"),
            b"not a dir",
        )
        .expect("file");

        remove_installer_leftovers(temp.path(), "Local AI");

        assert!(!ours.exists());
        assert!(
            mixed.join("notes.txt").exists() && mixed.join("Local AI-0.2.2-installer.exe").exists()
        );
        assert!(other.exists());
        assert!(temp.path().join("Local AI-0.2.2-updater-file").exists());
    }
}
