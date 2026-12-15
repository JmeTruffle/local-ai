import type { FailureCode, ModelProfile, RuntimeState } from "@/shared/ipc/runtime";

const GIB = 1024 ** 3;

export function formatGib(bytes: number): string {
  return `${(bytes / GIB).toLocaleString("ru-RU", { maximumFractionDigits: 1, minimumFractionDigits: 1 })} ГиБ`;
}

export function formatContext(tokens: number): string {
  return tokens % 1024 === 0 ? `${tokens / 1024}K` : String(tokens);
}

/** Read-only summary of the launch policy shared by the v0.2.0 profiles. */
export function profileDetails(profile: ModelProfile): string {
  return [
    `контекст ${formatContext(profile.ctxSize)}`,
    `GPU layers ${profile.gpuLayers}`,
    `parallel ${profile.parallel}`,
    "MTP выкл.",
    "Flash Attention вкл.",
    "KV cache F16",
    "vision на CPU",
    "fit выкл.",
    `cache RAM ${profile.cacheRamMib}`,
    `порт ${profile.port}`,
  ].join(" · ");
}

export function stateLabel(state: RuntimeState): string {
  switch (state.state) {
    case "stopped":
      return "Остановлена";
    case "starting":
      return state.phase === "preflight" ? "Проверка перед запуском…" : "Загрузка модели…";
    case "ready":
      return "Готова";
    case "stopping":
      return "Остановка…";
    case "failed":
      return "Ошибка";
    case "external":
      return "Подключено к внешнему серверу";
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
