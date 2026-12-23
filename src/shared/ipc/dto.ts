/**
 * IPC data transfer objects and runtime validators. Payloads from the Rust core
 * arrive as `unknown` and are validated here; the shapes are pinned by
 * `contract.fixture.json`, which the Rust tests check too.
 */

/** Reasoning modes (stage 4): «Быстрый», «Обычный», «Глубокий». */
export const REASONING_MODES = ["fast", "normal", "deep"] as const;
export type ReasoningMode = (typeof REASONING_MODES)[number];
export const isReasoningMode = (value: unknown): value is ReasoningMode =>
  typeof value === "string" && (REASONING_MODES as readonly string[]).includes(value);

export type Settings = {
  sidebarCollapsed: boolean;
  lastConversationId: number | null;
  defaultReasoningMode: ReasoningMode;
};

export type StorageUsage = {
  dataDir: string;
  bytes: number;
  files: number;
  /** Some entries could not be read; `bytes` is a lower bound. */
  incomplete: boolean;
  computedAtMs: number;
  migratedFrom: string | null;
};

/** Folders the backend can open in Explorer. */
export type Folder = "data" | "logs";

export type StorageStatus =
  | { state: "ready"; databasePath: string; schemaVersion: number }
  | { state: "unavailable"; databasePath: string | null; reason: string };

export type AppInfo = {
  appVersion: string;
  os: string;
  arch: string;
  dataDir: string | null;
  sqliteVersion: string;
  storage: StorageStatus;
};

/** Codes produced by the Rust core. */
export const BACKEND_ERROR_CODES = [
  "INVALID_ARGUMENT",
  "STORAGE_UNAVAILABLE",
  "STORAGE_FAILURE",
  "INSTALL_NOT_SELECTED",
  "INSTALL_INVALID",
  "ALREADY_RUNNING",
  "BUSY",
  "PREVIOUS_PROCESS_RUNNING",
  "EXTERNAL_CONNECTED",
  "NOT_EXTERNAL",
  "SHUTTING_DOWN",
  "SUPERVISOR_UNAVAILABLE",
  "DIALOG_FAILED",
  "FOLDER_UNAVAILABLE",
  "UPDATE_IN_PROGRESS",
  "UPDATER_UNAVAILABLE",
  "RUNTIME_NOT_READY",
  "GENERATION_BUSY",
  "GENERATION_ACTIVE",
  "CONTEXT_EXCEEDED",
  "RUNTIME_STOPPED",
  "CONNECTION_LOST",
  "TIMEOUT",
  "SERVER_ERROR",
  "RESPONSE_INVALID",
  "RESPONSE_TOO_LARGE",
  "REASONING_CHECK_FAILED",
  "REASONING_LIMIT_UNSUPPORTED",
  "NOT_FOUND",
  "INTERNAL",
] as const;
export type BackendErrorCode = (typeof BACKEND_ERROR_CODES)[number];

/** Codes produced on the frontend when IPC itself fails or returns bad data. */
export type FrontendErrorCode = "IPC_FAILURE" | "INVALID_RESPONSE";

export type IpcError = { code: BackendErrorCode | FrontendErrorCode; message: string };

export type IpcResult<T> = { ok: true; value: T } | { ok: false; error: IpcError };

function isBackendErrorCode(value: unknown): value is BackendErrorCode {
  return typeof value === "string" && (BACKEND_ERROR_CODES as readonly string[]).includes(value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isString(value: unknown): value is string {
  return typeof value === "string";
}

function isStringOrNull(value: unknown): value is string | null {
  return value === null || typeof value === "string";
}

export function parseSettings(value: unknown): Settings | null {
  if (!isRecord(value) || typeof value.sidebarCollapsed !== "boolean") return null;
  const last = value.lastConversationId;
  if (last !== null && !(typeof last === "number" && Number.isSafeInteger(last) && last > 0)) return null;
  if (!isReasoningMode(value.defaultReasoningMode)) return null;
  return {
    sidebarCollapsed: value.sidebarCollapsed,
    lastConversationId: last,
    defaultReasoningMode: value.defaultReasoningMode,
  };
}

const isCount = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;

export function parseStorageUsage(value: unknown): StorageUsage | null {
  if (
    !isRecord(value) ||
    !isString(value.dataDir) ||
    !isCount(value.bytes) ||
    !isCount(value.files) ||
    typeof value.incomplete !== "boolean" ||
    !isCount(value.computedAtMs) ||
    !isStringOrNull(value.migratedFrom)
  ) {
    return null;
  }
  return {
    dataDir: value.dataDir,
    bytes: value.bytes,
    files: value.files,
    incomplete: value.incomplete,
    computedAtMs: value.computedAtMs,
    migratedFrom: value.migratedFrom,
  };
}

function parseStorageStatus(value: unknown): StorageStatus | null {
  if (!isRecord(value)) return null;
  if (
    value.state === "ready" &&
    isString(value.databasePath) &&
    typeof value.schemaVersion === "number" &&
    Number.isInteger(value.schemaVersion) &&
    value.schemaVersion >= 0
  ) {
    return { state: "ready", databasePath: value.databasePath, schemaVersion: value.schemaVersion };
  }
  if (value.state === "unavailable" && isStringOrNull(value.databasePath) && isString(value.reason)) {
    return { state: "unavailable", databasePath: value.databasePath, reason: value.reason };
  }
  return null;
}

export function parseAppInfo(value: unknown): AppInfo | null {
  if (!isRecord(value)) return null;
  const storage = parseStorageStatus(value.storage);
  if (
    storage === null ||
    !isString(value.appVersion) ||
    !isString(value.os) ||
    !isString(value.arch) ||
    !isStringOrNull(value.dataDir) ||
    !isString(value.sqliteVersion)
  ) {
    return null;
  }
  return {
    appVersion: value.appVersion,
    os: value.os,
    arch: value.arch,
    dataDir: value.dataDir,
    sqliteVersion: value.sqliteVersion,
    storage,
  };
}

/** Normalizes a rejected `invoke` value into an `IpcError`. */
export function toIpcError(reason: unknown): IpcError {
  if (isRecord(reason) && isBackendErrorCode(reason.code) && isString(reason.message)) {
    return { code: reason.code, message: reason.message };
  }
  // Tauri reports transport/ACL failures (e.g. a denied command) as plain strings.
  const message = isString(reason) ? reason : reason instanceof Error ? reason.message : "unknown IPC error";
  return { code: "IPC_FAILURE", message };
}
