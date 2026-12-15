/**
 * Typed facade over Tauri `invoke`. UI code calls these functions only; it never
 * passes arbitrary command names to the backend.
 */
import { invoke } from "@tauri-apps/api/core";

import {
  type AppInfo,
  type IpcResult,
  type Settings,
  type Theme,
  parseAppInfo,
  parseSettings,
  toIpcError,
} from "./dto";
import {
  type RuntimeOverview,
  type RuntimeSnapshot,
  parseLogTail,
  parseRuntimeOverview,
  parseRuntimeSnapshot,
} from "./runtime";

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
