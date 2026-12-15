/// IPC commands exposed to the WebView. Listing them here makes Tauri generate
/// `allow-*` permissions, so a command is callable only if a capability grants it.
const COMMANDS: &[&str] = &["get_app_info", "get_settings", "set_theme"];

fn main() {
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS));
    if let Err(error) = tauri_build::try_build(attributes) {
        eprintln!("tauri build script failed: {error:#}");
        std::process::exit(1);
    }
}
