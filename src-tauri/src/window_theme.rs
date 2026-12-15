use tauri::{Runtime, WebviewWindow};

use crate::storage::settings::Theme;

/// Matches the native title bar to the selected theme. `System` lets Windows decide.
pub fn apply<R: Runtime>(window: &WebviewWindow<R>, theme: Theme) {
    let native = match theme {
        Theme::System => None,
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::Light => Some(tauri::Theme::Light),
    };
    if let Err(error) = window.set_theme(native) {
        // Cosmetic only: the setting is already stored and the WebView theme applies.
        tracing::warn!(%error, "failed to apply native window theme");
    }
}
