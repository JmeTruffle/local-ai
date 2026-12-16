/**
 * Typed facade over Tauri `invoke`. UI code calls these functions only; it never
 * passes arbitrary command names to the backend.
 */
import { invoke } from "@tauri-apps/api/core";

import {
  type AppInfo,
  type Folder,
  type IpcResult,
  type Settings,
  type StorageUsage,
  type Theme,
  parseAppInfo,
  parseSettings,
  parseStorageUsage,
  toIpcError,
} from "./dto";
import {
  type RuntimeOverview,
  type RuntimeSnapshot,
  parseLogTail,
  parseRuntimeOverview,
  parseRuntimeSnapshot,
} from "./runtime";
import { type UpdateStatus, parseUnit, parseUpdateStatus } from "./updater";

async function call<T>(
  command: string,
  parse: (value: unknown) => T | null,
  args?: Record<string, unknown>,
): Promise<IpcResult<T>> {
  let raw: unknown;
  try {
    raw = await invoke<unknown>(command, args);
  } catch (reason: unknown) {
    return { ok: false, error: toIpcError(reason) };
  }
  const value = parse(raw);
  if (value === null) {
    return {
      ok: false,
      error: { code: "INVALID_RESPONSE", message: `unexpected response from ${command}` },
    };
  }
  return { ok: true, value };
}

export function getAppInfo(): Promise<IpcResult<AppInfo>> {
  return call("get_app_info", parseAppInfo);
}

export function getSettings(): Promise<IpcResult<Settings>> {
  return call("get_settings", parseSettings);
}

export function setTheme(theme: Theme): Promise<IpcResult<Settings>> {
  return call("set_theme", parseSettings, { theme });
}

export function setSidebarCollapsed(collapsed: boolean): Promise<IpcResult<Settings>> {
  return call("set_sidebar_collapsed", parseSettings, { collapsed });
}

/** Walks the data folder in Rust; call on demand, not on every render. */
export function getStorageUsage(): Promise<IpcResult<StorageUsage>> {
  return call("storage_usage", parseStorageUsage);
}

/** The path is resolved in Rust; the WebView only names the folder. */
export function openFolder(folder: Folder): Promise<IpcResult<true>> {
  return call("open_folder", parseUnit, { folder });
}

export function getRuntimeOverview(): Promise<IpcResult<RuntimeOverview>> {
  return call("runtime_overview", parseRuntimeOverview);
}

/** Opens the native folder picker (in Rust) and stores a valid install. */
export function selectInstall(): Promise<IpcResult<RuntimeOverview>> {
  return call("runtime_select_install", parseRuntimeOverview);
}

export function setActiveProfile(profileId: string): Promise<IpcResult<RuntimeOverview>> {
  return call("runtime_set_profile", parseRuntimeOverview, { profileId });
}

export function setAutostart(enabled: boolean): Promise<IpcResult<RuntimeOverview>> {
  return call("runtime_set_autostart", parseRuntimeOverview, { enabled });
}

export function selectLogsDir(): Promise<IpcResult<RuntimeOverview>> {
  return call("runtime_select_logs_dir", parseRuntimeOverview);
}

export function resetLogsDir(): Promise<IpcResult<RuntimeOverview>> {
  return call("runtime_reset_logs_dir", parseRuntimeOverview);
}

export function startRuntime(acknowledgeWarnings: boolean): Promise<IpcResult<RuntimeSnapshot>> {
  return call("runtime_start", parseRuntimeSnapshot, { acknowledgeWarnings });
}

export function stopRuntime(): Promise<IpcResult<RuntimeSnapshot>> {
  return call("runtime_stop", parseRuntimeSnapshot);
}

export function connectExternal(): Promise<IpcResult<RuntimeSnapshot>> {
  return call("runtime_connect_external", parseRuntimeSnapshot);
}

export function disconnectExternal(): Promise<IpcResult<RuntimeSnapshot>> {
  return call("runtime_disconnect", parseRuntimeSnapshot);
}

export function getLogTail(): Promise<IpcResult<string[]>> {
  return call("runtime_log_tail", parseLogTail);
}

export function getUpdateStatus(): Promise<IpcResult<UpdateStatus>> {
  return call("updater_status", parseUpdateStatus);
}

export function checkForUpdate(): Promise<IpcResult<UpdateStatus>> {
  return call("updater_check", parseUpdateStatus);
}

export function downloadUpdate(): Promise<IpcResult<UpdateStatus>> {
  return call("updater_download", parseUpdateStatus);
}

export function cancelUpdateDownload(): Promise<IpcResult<UpdateStatus>> {
  return call("updater_cancel_download", parseUpdateStatus);
}

export function installUpdate(): Promise<IpcResult<UpdateStatus>> {
  return call("updater_install", parseUpdateStatus);
}

export function setUpdateAutoCheck(enabled: boolean): Promise<IpcResult<UpdateStatus>> {
  return call("updater_set_auto_check", parseUpdateStatus, { enabled });
}

export function setUpdateAutoInstall(enabled: boolean): Promise<IpcResult<UpdateStatus>> {
  return call("updater_set_auto_install", parseUpdateStatus, { enabled });
}

/** The value goes to Rust once and is never returned. */
export function setUpdateToken(token: string): Promise<IpcResult<UpdateStatus>> {
  return call("updater_set_token", parseUpdateStatus, { token });
}

export function clearUpdateToken(): Promise<IpcResult<UpdateStatus>> {
  return call("updater_clear_token", parseUpdateStatus);
}

/** Allowed by Rust only after a failed installation. */
export function restartApp(): Promise<IpcResult<true>> {
  return call("app_restart", parseUnit);
}
