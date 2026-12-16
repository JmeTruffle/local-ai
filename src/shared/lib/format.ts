const UNITS = ["байт", "КиБ", "МиБ", "ГиБ", "ТиБ"] as const;

/** Binary units, one decimal from KiB up: "48,3 МиБ". */
export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  if (unit === 0) return `${bytes} ${UNITS[0]}`;
  return `${value.toLocaleString("ru-RU", { maximumFractionDigits: 1, minimumFractionDigits: 1 })} ${UNITS[unit]}`;
}

export function formatDateTime(ms: number): string {
  return new Date(ms).toLocaleString("ru-RU", { dateStyle: "short", timeStyle: "short" });
}
