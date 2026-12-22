import type { FailureCode, ModelProfile, RuntimeSnapshot, RuntimeState } from "@/shared/ipc/runtime";

const GIB = 1024 ** 3;

export function formatGib(bytes: number): string {
  return `${(bytes / GIB).toLocaleString("ru-RU", { maximumFractionDigits: 1, minimumFractionDigits: 1 })} ГиБ`;
}

export function formatContext(tokens: number): string {
  return tokens % 1024 === 0 ? `${tokens / 1024}K` : String(tokens);
}

/**
 * Launch parameters of a profile for "Расширенная конфигурация". The shared ones
 * are the fixed launch policy of the Rust profile code (runtime/profile.rs).
 */
export function advancedParameters(profile: ModelProfile): readonly (readonly [string, string])[] {
  return [
    ["Слои на GPU", String(profile.gpuLayers)],
    ["Параллельные запросы", String(profile.parallel)],
    ["Flash Attention", "включено"],
    ["KV-кеш", profile.cacheType === "q8_0" ? "Q8_0" : "F16"],
    ["Vision-проектор", "на CPU"],
    ["MTP", "выключено"],
    ["Автоподбор (--fit)", "выключен"],
    ["Кеш промптов в RAM", `${profile.cacheRamMib} МиБ`],
    ["Порт", String(profile.port)],
  ];
}

/** "Ternary-Bonsai-2.5-27B-PQ2_0-mtp.gguf" → "Ternary-Bonsai-2.5-27B-PQ2_0-mtp". */
export function modelName(file: string): string {
  return file.replace(/\.gguf$/i, "");
}

export function formatElapsed(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  return `${minutes}:${String(seconds % 60).padStart(2, "0")}`;
}

/** Visual tone of a runtime state; the same in the sidebar and on the models page. */
export type Tone = "neutral" | "busy" | "success" | "destructive" | "info";

export function stateTone(state: RuntimeState): Tone {
  switch (state.state) {
    case "stopped":
      return "neutral";
    case "starting":
    case "stopping":
      return "busy";
    case "ready":
      return "success";
    case "failed":
      return "destructive";
    case "external":
      return "info";
  }
}

/** One-line state as the design system names it; `elapsed` is shown while loading. */
export function stateLine(state: RuntimeState, elapsed: number | null): string {
  switch (state.state) {
    case "stopped":
      return "Остановлена";
    case "starting": {
      const label = state.phase === "preflight" ? "Проверка перед запуском" : "Загрузка модели";
      return elapsed === null ? label : `${label} · ${formatElapsed(elapsed)}`;
    }
    case "ready":
      return `Готова · порт ${state.port}`;
    case "stopping":
      return "Остановка…";
    case "failed":
      return FAILURE_TITLES[state.code];
    case "external":
      return `Подключён внешний сервер · порт ${state.port}`;
  }
}

export const FAILURE_TITLES: Record<FailureCode, string> = {
  INSTALL_INVALID: "Установка Bonsai не прошла проверку",
  PROBE_FAILED: "Не удалось проверить сборку llama-server",
  UNSUPPORTED_BUILD: "Сборка не поддерживает нужные параметры",
  PREFLIGHT_BLOCKED: "Запуск заблокирован проверкой",
  PREFLIGHT_WARNINGS: "Предупреждение перед запуском",
  SPAWN_FAILED: "Не удалось запустить процесс",
  STARTUP_EXITED: "Сервер завершился во время загрузки",
  STARTUP_TIMEOUT: "Сервер не стал готов вовремя",
  PORT_TAKEN_BY_FOREIGN: "Порт занят процессом, который приложение не запускало",
  PORT_CHECK_FAILED: "Не удалось проверить порт",
  AUTH_NOT_ENFORCED: "Сервер не требует API-ключ — остановлен",
  IDENTITY_MISMATCH: "На порту отвечает другой сервер",
  PROCESS_EXITED: "Сервер неожиданно завершился",
  TERMINATION_UNCONFIRMED: "Завершение процесса не подтверждено",
  CANCELLED: "Запуск отменён",
  INTERNAL: "Внутренняя ошибка",
};

/** The runtime owns a process or is connected: install and profile changes wait. */
export function isActive(snapshot: RuntimeSnapshot): boolean {
  const { state } = snapshot;
  return (
    state.state === "starting" ||
    state.state === "ready" ||
    state.state === "stopping" ||
    state.state === "external" ||
    (state.state === "failed" && state.processAlive)
  );
}
