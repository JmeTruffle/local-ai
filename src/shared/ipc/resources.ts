/**
 * Resource snapshot (stage 4), sampled in Rust: the WebView measures nothing
 * itself. Shapes are pinned by `contract.fixture.json`, checked by the Rust
 * tests too. Missing values are `null`, never zero.
 */
import { invoke } from "@tauri-apps/api/core";

import { type IpcResult, toIpcError } from "./dto";

/** Rust emits it to the main window when the shown values change. */
export const RESOURCES_EVENT = "resources";
export const RESOURCES_VERSION = 1;

export type MemoryMetrics = {
  totalBytes: number;
  availableBytes: number;
  /** Commit charge above physical RAM (only the pagefile can back it). */
  commitOverRamBytes: number;
  commitOverRamLimitBytes: number;
};

export type GpuMetrics = {
  unavailableReason: string | null;
  name: string | null;
  vramUsedBytes: number | null;
  vramTotalBytes: number | null;
  utilPercent: number | null;
  temperatureC: number | null;
};

export type DiskSpace = { role: "data" | "model"; mount: string; availableBytes: number; totalBytes: number };

export type ProcessMetrics = {
  processCount: number;
  privateBytes: number;
  /** Includes pages shared between the processes of the tree. */
  workingSetBytes: number;
  diskReadBytesPerSec: number;
  diskWriteBytesPerSec: number;
};

export type ResourcesSnapshot = {
  version: number;
  takenAtMs: number;
  cpuPercent: number | null;
  memory: MemoryMetrics | null;
  gpu: GpuMetrics;
  disks: DiskSpace[];
  /** The application and its WebView2 processes, without the model server. */
  app: ProcessMetrics | null;
  /** The managed model server; `null` when stopped or external. */
  server: ProcessMetrics | null;
};

type Rec = Record<string, unknown>;
const isRecord = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const isCount = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v >= 0;
const isPercent = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v >= 0;
const isString = (v: unknown): v is string => typeof v === "string";
function nullable<T>(value: unknown, check: (v: unknown) => v is T): value is T | null {
  return value === null || check(value);
}

function parseMemory(v: unknown): MemoryMetrics | null {
  if (
    !isRecord(v) ||
    !isCount(v.totalBytes) ||
    !isCount(v.availableBytes) ||
    !isCount(v.commitOverRamBytes) ||
    !isCount(v.commitOverRamLimitBytes)
  )
    return null;
  return {
    totalBytes: v.totalBytes,
    availableBytes: v.availableBytes,
    commitOverRamBytes: v.commitOverRamBytes,
    commitOverRamLimitBytes: v.commitOverRamLimitBytes,
  };
}

function parseGpu(v: unknown): GpuMetrics | null {
  if (
    !isRecord(v) ||
    !nullable(v.unavailableReason, isString) ||
    !nullable(v.name, isString) ||
    !nullable(v.vramUsedBytes, isCount) ||
    !nullable(v.vramTotalBytes, isCount) ||
    !nullable(v.utilPercent, isCount) ||
    !nullable(v.temperatureC, isCount)
  )
    return null;
  return {
    unavailableReason: v.unavailableReason,
    name: v.name,
    vramUsedBytes: v.vramUsedBytes,
    vramTotalBytes: v.vramTotalBytes,
    utilPercent: v.utilPercent,
    temperatureC: v.temperatureC,
  };
}

function parseDisk(v: unknown): DiskSpace | null {
  if (
    !isRecord(v) ||
    (v.role !== "data" && v.role !== "model") ||
    !isString(v.mount) ||
    !isCount(v.availableBytes) ||
    !isCount(v.totalBytes)
  )
    return null;
  return { role: v.role, mount: v.mount, availableBytes: v.availableBytes, totalBytes: v.totalBytes };
}

function parseProcess(v: unknown): ProcessMetrics | null {
  if (
    !isRecord(v) ||
    !isCount(v.processCount) ||
    !isCount(v.privateBytes) ||
    !isCount(v.workingSetBytes) ||
    !isCount(v.diskReadBytesPerSec) ||
    !isCount(v.diskWriteBytesPerSec)
  )
    return null;
  return {
    processCount: v.processCount,
    privateBytes: v.privateBytes,
    workingSetBytes: v.workingSetBytes,
    diskReadBytesPerSec: v.diskReadBytesPerSec,
    diskWriteBytesPerSec: v.diskWriteBytesPerSec,
  };
}

export function parseResourcesSnapshot(v: unknown): ResourcesSnapshot | null {
  if (
    !isRecord(v) ||
    v.version !== RESOURCES_VERSION ||
    !isCount(v.takenAtMs) ||
    !nullable(v.cpuPercent, isPercent) ||
    !Array.isArray(v.disks)
  )
    return null;
  const memory = v.memory === null ? null : parseMemory(v.memory);
  const gpu = parseGpu(v.gpu);
  const disks = v.disks.map(parseDisk);
  const app = v.app === null ? null : parseProcess(v.app);
  const server = v.server === null ? null : parseProcess(v.server);
  if (
    (v.memory !== null && memory === null) ||
    gpu === null ||
    disks.some((d) => d === null) ||
    (v.app !== null && app === null) ||
    (v.server !== null && server === null)
  )
    return null;
  return {
    version: v.version,
    takenAtMs: v.takenAtMs,
    cpuPercent: v.cpuPercent,
    memory,
    gpu,
    disks: disks.filter((d): d is DiskSpace => d !== null),
    app,
    server,
  };
}

/** The latest sample (`null` before the first one). */
export async function getResourcesSnapshot(): Promise<IpcResult<ResourcesSnapshot | null>> {
  let raw: unknown;
  try {
    raw = await invoke<unknown>("resources_snapshot");
  } catch (reason: unknown) {
    return { ok: false, error: toIpcError(reason) };
  }
  if (raw === null) return { ok: true, value: null };
  const value = parseResourcesSnapshot(raw);
  return value === null
    ? {
        ok: false,
        error: { code: "INVALID_RESPONSE", message: "unexpected response from resources_snapshot" },
      }
    : { ok: true, value };
}
