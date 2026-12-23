/// IPC commands exposed to the WebView. Listing them here makes Tauri generate
/// `allow-*` permissions, so a command is callable only if a capability grants it.
const COMMANDS: &[&str] = &[
    "get_app_info",
    "get_settings",
    "set_sidebar_collapsed",
    "storage_usage",
    "open_folder",
    "runtime_overview",
    "runtime_select_install",
    "runtime_set_profile",
    "runtime_set_autostart",
    "runtime_select_logs_dir",
    "runtime_reset_logs_dir",
    "runtime_start",
    "runtime_stop",
    "runtime_connect_external",
    "runtime_disconnect",
    "runtime_log_tail",
    "resources_snapshot",
    "settings_set_default_reasoning_mode",
    "chat_set_reasoning_mode",
    "updater_status",
    "updater_check",
    "updater_download",
    "updater_cancel_download",
    "updater_install",
    "updater_set_auto_check",
    "updater_set_auto_install",
    "updater_set_token",
    "updater_clear_token",
    "app_restart",
    "set_last_conversation",
    "chat_list",
    "chat_search",
    "chat_open",
    "chat_load_earlier",
    "chat_rename",
    "chat_delete",
    "chat_send",
    "chat_edit",
    "chat_regenerate",
    "chat_select_version",
    "chat_cancel",
    "chat_active",
    "chat_context",
    "open_external_url",
];

fn main() {
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS));
    if let Err(error) = tauri_build::try_build(attributes) {
        eprintln!("tauri build script failed: {error:#}");
        std::process::exit(1);
    }
}
