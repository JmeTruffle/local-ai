import type { ResourcesSnapshot } from "@/shared/ipc/resources";

const GIB = 1024 ** 3;
const MIB = 1024 ** 2;

/** Warn below these (plan, section 3.1); the same limits as the bench guard. */
export const LOW_RAM_BYTES = 1.5 * GIB;
export const LOW_VRAM_BYTES = 300 * MIB;

export const gb = (bytes: number) =>
  (bytes / GIB).toLocaleString("ru-RU", { minimumFractionDigits: 1, maximumFractionDigits: 1 });

/** Process memory: "182 МБ" below 1 GiB, "6,9 ГБ" above. */
export const size = (bytes: number) =>
  bytes < GIB ? `${Math.round(bytes / MIB).toLocaleString("ru-RU")} МБ` : `${gb(bytes)} ГБ`;

/** "11,2 / 15,6 ГБ". */
export const usedOfTotal = (used: number, total: number) => `${gb(used)} / ${gb(total)} ГБ`;

export const mbPerSec = (bytes: number) =>
  `${(bytes / 1e6).toLocaleString("ru-RU", { maximumFractionDigits: bytes < 10e6 ? 1 : 0 })} МБ/с`;

export type ResourceLine = { label: string; value: string; low: boolean };

/** The two sidebar lines; only values that exist. */
export function statusLines(s: ResourcesSnapshot | null): ResourceLine[] {
  if (s === null) return [];
  const lines: ResourceLine[] = [];
  if (s.memory) {
    lines.push({
      label: "RAM",
      value: usedOfTotal(s.memory.totalBytes - s.memory.availableBytes, s.memory.totalBytes),
      low: s.memory.availableBytes < LOW_RAM_BYTES,
    });
  }
  const { vramUsedBytes: used, vramTotalBytes: total } = s.gpu;
  if (used !== null && total !== null) {
    lines.push({ label: "VRAM", value: usedOfTotal(used, total), low: total - used < LOW_VRAM_BYTES });
  }
  return lines;
}
