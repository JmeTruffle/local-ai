/**
 * Update service DTOs and validators (ADR 0002). Shapes are pinned by
 * `contract.fixture.json`, which the Rust tests check as well. The token is
 * never part of any of them.
 */

export const UPDATE_ERROR_CODES = [
  "OFFLINE",
  "TOKEN_MISSING",
  "TOKEN_INVALID",
  "TOKEN_FORBIDDEN",
  "RATE_LIMITED",
  "TOO_LARGE",
  "REDIRECT_REJECTED",
  "RELEASE_INVALID",
  "MANIFEST_INVALID",
  "ASSET_MISMATCH",
  "TARGET_NOT_FOUND",
  "SIGNATURE_INVALID",
  "SIGNED_VERSION_MISMATCH",
  "INSTALL_FAILED",
  "DOWNLOAD_FAILED",
  "CANCELLED",
  "HTTP_ERROR",
  "INTERNAL",
] as const;
export type UpdateErrorCode = (typeof UPDATE_ERROR_CODES)[number];

export const POSTPONE_REASONS = ["ACTIVE_TASKS", "RUNTIME_STOP_UNCONFIRMED"] as const;
export type PostponeReason = (typeof POSTPONE_REASONS)[number];

export type UpdateState =
  | { state: "idle" }
  | { state: "checking" }
  | { state: "upToDate"; checkedAt: number }
  | { state: "available" }
  | { state: "downloading"; received: number; total: number | null }
  | { state: "ready" }
  | { state: "installing" }
  | { state: "postponed"; reason: PostponeReason }
  | { state: "failed"; code: UpdateErrorCode; message: string };

export type UpdateInfo = { version: string; notes: string | null; publishedAt: string | null };

export type UpdateStatus = {
  seq: number;
  currentVersion: string;
  state: UpdateState;
  update: UpdateInfo | null;
  downloaded: boolean;
  autoCheck: boolean;
  autoInstall: boolean;
  tokenSaved: boolean;
  tokenExpiresAt: string | null;
  lastCheckAt: number | null;
  restartRequired: boolean;
};

type Rec = Record<string, unknown>;
const isRecord = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const isString = (v: unknown): v is string => typeof v === "string";
const isBool = (v: unknown): v is boolean => typeof v === "boolean";
const isCount = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 0;
const isStringOrNull = (v: unknown): v is string | null => v === null || isString(v);
const isCountOrNull = (v: unknown): v is number | null => v === null || isCount(v);

function oneOf<T extends string>(list: readonly T[]) {
  return (value: unknown): value is T => isString(value) && (list as readonly string[]).includes(value);
}
const isUpdateErrorCode = oneOf(UPDATE_ERROR_CODES);
const isPostponeReason = oneOf(POSTPONE_REASONS);

function parseState(v: unknown): UpdateState | null {
  if (!isRecord(v)) return null;
  switch (v.state) {
    case "idle":
    case "checking":
    case "available":
    case "ready":
    case "installing":
      return { state: v.state };
    case "upToDate":
      return isCount(v.checkedAt) ? { state: "upToDate", checkedAt: v.checkedAt } : null;
    case "downloading":
      return isCount(v.received) && isCountOrNull(v.total)
        ? { state: "downloading", received: v.received, total: v.total }
        : null;
    case "postponed":
      return isPostponeReason(v.reason) ? { state: "postponed", reason: v.reason } : null;
    case "failed":
      return isUpdateErrorCode(v.code) && isString(v.message)
        ? { state: "failed", code: v.code, message: v.message }
        : null;
    default:
      return null;
  }
}

function parseInfo(v: unknown): UpdateInfo | null {
  if (!isRecord(v) || !isString(v.version) || !isStringOrNull(v.notes) || !isStringOrNull(v.publishedAt)) {
    return null;
  }
  return { version: v.version, notes: v.notes, publishedAt: v.publishedAt };
}

export function parseUpdateStatus(v: unknown): UpdateStatus | null {
  if (
    !isRecord(v) ||
    !isCount(v.seq) ||
    !isString(v.currentVersion) ||
    !isBool(v.downloaded) ||
    !isBool(v.autoCheck) ||
    !isBool(v.autoInstall) ||
    !isBool(v.tokenSaved) ||
    !isStringOrNull(v.tokenExpiresAt) ||
    !isCountOrNull(v.lastCheckAt) ||
    !isBool(v.restartRequired)
  ) {
    return null;
  }
  const state = parseState(v.state);
  const update = v.update === null ? null : parseInfo(v.update);
  if (state === null || (v.update !== null && update === null)) return null;
  return {
    seq: v.seq,
    currentVersion: v.currentVersion,
    state,
    update,
    downloaded: v.downloaded,
    autoCheck: v.autoCheck,
    autoInstall: v.autoInstall,
    tokenSaved: v.tokenSaved,
    tokenExpiresAt: v.tokenExpiresAt,
    lastCheckAt: v.lastCheckAt,
    restartRequired: v.restartRequired,
  };
}

/** `app_restart` returns nothing. */
export function parseUnit(v: unknown): true | null {
  return v === null || v === undefined ? true : null;
}
