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
