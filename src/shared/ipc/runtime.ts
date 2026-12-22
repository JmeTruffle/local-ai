/**
 * Runtime manager DTOs and validators. Shapes are pinned by
 * `contract.fixture.json`, which the Rust tests check as well.
 */

export type ModelProfile = {
  id: string;
  name: string;
  ctxSize: number;
  gpuLayers: number;
  parallel: number;
  cacheRamMib: number;
  port: number;
  /** KV cache data type, the same for K and V. */
  cacheType: CacheType;
};

export const CACHE_TYPES = ["f16", "q8_0"] as const;
export type CacheType = (typeof CACHE_TYPES)[number];

export type InstallSummary = {
  root: string;
  release: string | null;
  modelFile: string;
  modelBytes: number;
  mmprojFile: string;
};

export type InstallStatus = { root: string; summary: InstallSummary | null; error: string | null };

export type RuntimeSettings = {
  install: InstallStatus | null;
  profiles: ModelProfile[];
  activeProfileId: string;
  autostart: boolean;
  logsDir: string | null;
  logsDirIsDefault: boolean;
};

export const ISSUE_CODES = [
  "PORT_BUSY",
  "EXTERNAL_SERVER",
  "FOREIGN_LLAMA_SERVER",
  "PORT_CHECK_FAILED",
  "LOW_RAM",
  "LOW_VRAM",
] as const;
export type IssueCode = (typeof ISSUE_CODES)[number];
export type Issue = { code: IssueCode; message: string };

export type MemoryReport = {
  ramAvailableBytes: number | null;
  ramTotalBytes: number | null;
  vramFreeBytes: number | null;
  vramTotalBytes: number | null;
  vramUnavailableReason: string | null;
};

export type PreflightReport = {
  blockers: Issue[];
  warnings: Issue[];
  memory: MemoryReport;
  externalServerPort: number | null;
};

export type BuildInfo = { version: string; build: number | null; commit: string | null };

export type SecurityChecks = {
  authEnforced: boolean;
  corsRestricted: boolean;
  modelPathMatches: boolean | null;
  ctxSize: number | null;
};

export const FAILURE_CODES = [
  "INSTALL_INVALID",
  "PROBE_FAILED",
  "UNSUPPORTED_BUILD",
  "PREFLIGHT_BLOCKED",
  "PREFLIGHT_WARNINGS",
  "SPAWN_FAILED",
  "STARTUP_EXITED",
  "STARTUP_TIMEOUT",
  "PORT_TAKEN_BY_FOREIGN",
  "PORT_CHECK_FAILED",
  "AUTH_NOT_ENFORCED",
  "IDENTITY_MISMATCH",
  "PROCESS_EXITED",
  "TERMINATION_UNCONFIRMED",
  "CANCELLED",
  "INTERNAL",
] as const;
export type FailureCode = (typeof FAILURE_CODES)[number];

export type RuntimeState =
  | { state: "stopped" }
  | { state: "starting"; phase: "preflight" | "loading"; profileId: string; port: number; pid: number | null }
  | { state: "ready"; profileId: string; port: number; pid: number; checks: SecurityChecks }
  | { state: "stopping"; pid: number | null }
  | { state: "failed"; code: FailureCode; message: string; processAlive: boolean }
  | { state: "external"; port: number; healthy: boolean | null };

export type RuntimeSnapshot = {
  seq: number;
  generation: number;
  state: RuntimeState;
  preflight: PreflightReport | null;
  build: BuildInfo | null;
};

export type RuntimeOverview = { settings: RuntimeSettings; runtime: RuntimeSnapshot };

type Rec = Record<string, unknown>;

function isRecord(value: unknown): value is Rec {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
const isString = (v: unknown): v is string => typeof v === "string";
const isBool = (v: unknown): v is boolean => typeof v === "boolean";
const isCount = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 0;
const isPort = (v: unknown): v is number => isCount(v) && v > 0 && v <= 65535;

function nullable<T>(value: unknown, check: (v: unknown) => v is T): value is T | null {
  return value === null || check(value);
}

function oneOf<T extends string>(list: readonly T[]) {
  return (value: unknown): value is T => isString(value) && (list as readonly string[]).includes(value);
}

const isIssueCode = oneOf(ISSUE_CODES);
const isFailureCode = oneOf(FAILURE_CODES);

function parseList<T>(value: unknown, parse: (item: unknown) => T | null): T[] | null {
  if (!Array.isArray(value)) return null;
  const out: T[] = [];
  for (const item of value) {
    const parsed = parse(item);
    if (parsed === null) return null;
    out.push(parsed);
  }
  return out;
}

function parseProfile(v: unknown): ModelProfile | null {
  if (
    !isRecord(v) ||
    !isString(v.id) ||
    !isString(v.name) ||
    !isCount(v.ctxSize) ||
    !isCount(v.gpuLayers) ||
    !isCount(v.parallel) ||
    !isCount(v.cacheRamMib) ||
    !isPort(v.port) ||
    !(CACHE_TYPES as readonly unknown[]).includes(v.cacheType)
  ) {
    return null;
  }
  return {
    id: v.id,
    name: v.name,
    ctxSize: v.ctxSize,
    gpuLayers: v.gpuLayers,
    parallel: v.parallel,
    cacheRamMib: v.cacheRamMib,
    port: v.port,
    cacheType: v.cacheType as CacheType,
  };
}

function parseInstallSummary(v: unknown): InstallSummary | null {
  if (
    !isRecord(v) ||
    !isString(v.root) ||
    !nullable(v.release, isString) ||
    !isString(v.modelFile) ||
    !isCount(v.modelBytes) ||
    !isString(v.mmprojFile)
  ) {
    return null;
  }
  return {
    root: v.root,
    release: v.release,
    modelFile: v.modelFile,
    modelBytes: v.modelBytes,
    mmprojFile: v.mmprojFile,
  };
}

function parseInstallStatus(v: unknown): InstallStatus | null {
  if (!isRecord(v) || !isString(v.root) || !nullable(v.error, isString)) return null;
  const summary = v.summary === null ? null : parseInstallSummary(v.summary);
  if (v.summary !== null && summary === null) return null;
  return { root: v.root, summary, error: v.error };
}

export function parseRuntimeSettings(v: unknown): RuntimeSettings | null {
  if (
    !isRecord(v) ||
    !isString(v.activeProfileId) ||
    !isBool(v.autostart) ||
    !nullable(v.logsDir, isString) ||
    !isBool(v.logsDirIsDefault)
  ) {
    return null;
  }
  const profiles = parseList(v.profiles, parseProfile);
  const install = v.install === null ? null : parseInstallStatus(v.install);
  if (profiles === null || (v.install !== null && install === null)) return null;
  return {
    install,
    profiles,
    activeProfileId: v.activeProfileId,
    autostart: v.autostart,
    logsDir: v.logsDir,
    logsDirIsDefault: v.logsDirIsDefault,
  };
}

function parseIssue(v: unknown): Issue | null {
  if (!isRecord(v) || !isIssueCode(v.code) || !isString(v.message)) return null;
  return { code: v.code, message: v.message };
}

function parseMemory(v: unknown): MemoryReport | null {
  if (
    !isRecord(v) ||
    !nullable(v.ramAvailableBytes, isCount) ||
    !nullable(v.ramTotalBytes, isCount) ||
    !nullable(v.vramFreeBytes, isCount) ||
    !nullable(v.vramTotalBytes, isCount) ||
    !nullable(v.vramUnavailableReason, isString)
  ) {
    return null;
  }
  return {
    ramAvailableBytes: v.ramAvailableBytes,
    ramTotalBytes: v.ramTotalBytes,
    vramFreeBytes: v.vramFreeBytes,
    vramTotalBytes: v.vramTotalBytes,
    vramUnavailableReason: v.vramUnavailableReason,
  };
}

function parsePreflight(v: unknown): PreflightReport | null {
  if (!isRecord(v) || !nullable(v.externalServerPort, isPort)) return null;
  const blockers = parseList(v.blockers, parseIssue);
  const warnings = parseList(v.warnings, parseIssue);
  const memory = parseMemory(v.memory);
  if (blockers === null || warnings === null || memory === null) return null;
  return { blockers, warnings, memory, externalServerPort: v.externalServerPort };
}

function parseBuild(v: unknown): BuildInfo | null {
  if (!isRecord(v) || !isString(v.version) || !nullable(v.build, isCount) || !nullable(v.commit, isString)) {
    return null;
  }
  return { version: v.version, build: v.build, commit: v.commit };
}

function parseChecks(v: unknown): SecurityChecks | null {
  if (
    !isRecord(v) ||
    !isBool(v.authEnforced) ||
    !isBool(v.corsRestricted) ||
    !nullable(v.modelPathMatches, isBool) ||
    !nullable(v.ctxSize, isCount)
  ) {
    return null;
  }
  return {
    authEnforced: v.authEnforced,
    corsRestricted: v.corsRestricted,
    modelPathMatches: v.modelPathMatches,
    ctxSize: v.ctxSize,
  };
}

function parseState(v: unknown): RuntimeState | null {
  if (!isRecord(v)) return null;
  switch (v.state) {
    case "stopped":
      return { state: "stopped" };
    case "starting":
      if (
        (v.phase === "preflight" || v.phase === "loading") &&
        isString(v.profileId) &&
        isPort(v.port) &&
        nullable(v.pid, isCount)
      ) {
        return { state: "starting", phase: v.phase, profileId: v.profileId, port: v.port, pid: v.pid };
      }
      return null;
    case "ready": {
      const checks = parseChecks(v.checks);
      if (checks !== null && isString(v.profileId) && isPort(v.port) && isCount(v.pid)) {
        return { state: "ready", profileId: v.profileId, port: v.port, pid: v.pid, checks };
      }
      return null;
    }
    case "stopping":
      return nullable(v.pid, isCount) ? { state: "stopping", pid: v.pid } : null;
    case "failed":
      if (isFailureCode(v.code) && isString(v.message) && isBool(v.processAlive)) {
        return { state: "failed", code: v.code, message: v.message, processAlive: v.processAlive };
      }
      return null;
    case "external":
      if (isPort(v.port) && nullable(v.healthy, isBool)) {
        return { state: "external", port: v.port, healthy: v.healthy };
      }
      return null;
    default:
      return null;
  }
}

export function parseRuntimeSnapshot(v: unknown): RuntimeSnapshot | null {
  if (!isRecord(v) || !isCount(v.seq) || !isCount(v.generation)) return null;
  const state = parseState(v.state);
  const preflight = v.preflight === null ? null : parsePreflight(v.preflight);
  const build = v.build === null ? null : parseBuild(v.build);
  if (
    state === null ||
    (v.preflight !== null && preflight === null) ||
    (v.build !== null && build === null)
  ) {
    return null;
  }
  return { seq: v.seq, generation: v.generation, state, preflight, build };
}

export function parseRuntimeOverview(v: unknown): RuntimeOverview | null {
  if (!isRecord(v)) return null;
  const settings = parseRuntimeSettings(v.settings);
  const runtime = parseRuntimeSnapshot(v.runtime);
  if (settings === null || runtime === null) return null;
  return { settings, runtime };
}

export function parseLogTail(v: unknown): string[] | null {
  return Array.isArray(v) && v.every(isString) ? v : null;
}
