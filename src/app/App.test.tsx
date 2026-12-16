import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import type { RuntimeSnapshot } from "@/shared/ipc/runtime";
import type { UpdateStatus } from "@/shared/ipc/updater";
import { installMatchMedia } from "@/test/matchMedia";

import { App } from "./App";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
const invokeMock = vi.mocked(invoke);
const listenMock = vi.mocked(listen);

type Handler = (args: unknown) => Promise<unknown>;
type EventHandler = (event: { payload: unknown }) => void;
let eventHandlers: Record<string, EventHandler[]> = {};

function emit(event: string, payload: unknown) {
  for (const handler of eventHandlers[event] ?? []) handler({ payload });
}

/** Tauri rejects with the serialized IpcError object, not an Error instance. */
function rejectWith(code: string, message: string): Promise<never> {
  // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
  return Promise.reject({ code, message });
}

function runtime(state: RuntimeSnapshot["state"], seq = 10): RuntimeSnapshot {
  return { seq, generation: 3, state, preflight: null, build: null };
}

const idleUpdate: UpdateStatus = {
  ...(contract.updateStatus as UpdateStatus),
  state: { state: "idle" },
  update: null,
};

const STARTING: RuntimeSnapshot["state"] = {
  state: "starting",
  phase: "loading",
  profileId: "bonsai-8k",
  port: 8080,
  pid: null,
};

function overview(state: RuntimeSnapshot["state"]) {
  return { settings: contract.runtimeOverview.settings, runtime: runtime(state, 1) };
}

/** Commands the shell calls on start, with a stopped model and no update. */
function route(overrides: Partial<Record<string, Handler>> = {}) {
  const handlers: Record<string, Handler> = {
    get_settings: () => Promise.resolve({ theme: "light", sidebarCollapsed: false }),
    runtime_overview: () => Promise.resolve(overview({ state: "stopped" })),
    updater_status: () => Promise.resolve(idleUpdate),
    get_app_info: () => Promise.resolve(contract.appInfoReady),
    storage_usage: () => Promise.resolve(contract.storageUsage),
    set_sidebar_collapsed: (args) =>
      Promise.resolve({ theme: "light", sidebarCollapsed: (args as { collapsed: boolean }).collapsed }),
    set_theme: (args) =>
      Promise.resolve({ theme: (args as { theme: string }).theme, sidebarCollapsed: false }),
    open_folder: () => Promise.resolve(null),
    runtime_log_tail: () => Promise.resolve(["llama-server: listening on 127.0.0.1:8080"]),
    ...overrides,
  };
  invokeMock.mockImplementation((command: string, args?: unknown) => {
    const handler = handlers[command];
    return handler ? handler(args) : Promise.reject(new Error(`unexpected command ${command}`));
  });
}

function renderApp() {
  return render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

const calls = (command: string) => invokeMock.mock.calls.filter(([name]) => name === command);

describe("App", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockReset();
    eventHandlers = {};
    listenMock.mockImplementation((event, handler) => {
      (eventHandlers[event] ??= []).push(handler as EventHandler);
      return Promise.resolve(() => {
        eventHandlers[event] = (eventHandlers[event] ?? []).filter((h) => h !== handler);
      });
    });
  });

  describe("models page", () => {
    beforeEach(() => {
      installMatchMedia(false);
    });

    it("shows the installed model as one row with its state and main action", async () => {
      route({ runtime_start: () => Promise.resolve(runtime(STARTING, 2)) });
      const user = userEvent.setup();
      renderApp();
      const list = await screen.findByRole("list", { name: "Установленные модели" });
      expect(within(list).getByText("Bonsai-27B-PTQ1_0-mtp")).toBeTruthy();
      expect(within(list).getByRole("status").textContent).toBe("Остановлена");
      await user.click(within(list).getByRole("button", { name: "Запустить" }));
      expect(calls("runtime_start")[0]?.[1]).toEqual({ acknowledgeWarnings: false });
    });

    it("offers cancel while loading and stop once ready, in the row and the sidebar", async () => {
      route({ runtime_stop: () => Promise.resolve(runtime({ state: "stopping", pid: null }, 20)) });
      const user = userEvent.setup();
      renderApp();
      const list = await screen.findByRole("list", { name: "Установленные модели" });
      act(() => {
        emit("runtime-state", runtime(STARTING, 5));
      });
      expect(await within(list).findByText("Загрузка модели · 0:00")).toBeTruthy();
      expect(within(list).getByRole("button", { name: "Отменить" })).toBeTruthy();
      act(() => {
        emit("runtime-state", { ...contract.runtimeOverview.runtime, seq: 6 });
      });
      expect(await within(list).findByText("Готова · порт 8080")).toBeTruthy();
      const nav = screen.getByRole("navigation", { name: "Разделы" });
      expect(within(nav).getByText("Готова · порт 8080")).toBeTruthy();
      await user.click(within(list).getByRole("button", { name: "Остановить" }));
      expect(calls("runtime_stop")).toHaveLength(1);
    });

    it("opens the server log from a failure's Подробнее; the log is not read before", async () => {
      route({
        runtime_overview: () =>
          Promise.resolve({ settings: contract.runtimeOverview.settings, runtime: contract.runtimeFailed }),
      });
      const user = userEvent.setup();
      renderApp();
      const list = await screen.findByRole("list", { name: "Установленные модели" });
      expect(calls("runtime_log_tail")).toHaveLength(0);
      await user.click(within(list).getByRole("button", { name: "Подробнее" }));
      expect(await screen.findByText(/listening on 127.0.0.1:8080/)).toBeTruthy();
      expect(screen.getByRole("button", { name: "Открыть папку журналов" })).toBeTruthy();
    });

    it("keeps advanced configuration closed by default", async () => {
      route();
      const user = userEvent.setup();
      renderApp();
      const toggle = await screen.findByRole("button", { name: /Расширенная конфигурация/ });
      expect(screen.queryByText("Слои на GPU")).toBeNull();
      await user.click(toggle);
      expect(screen.getByText("Слои на GPU")).toBeTruthy();
    });
  });

  describe("sidebar", () => {
    it("collapses with the button and Ctrl+B and stores the choice", async () => {
      installMatchMedia(false);
      route();
      const user = userEvent.setup();
      renderApp();
      await user.click(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" }));
      expect(calls("set_sidebar_collapsed").at(-1)?.[1]).toEqual({ collapsed: true });
      expect(await screen.findByRole("button", { name: "Развернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      // Collapsed items keep their names for screen readers.
      expect(screen.getByRole("button", { name: "Модели" })).toBeTruthy();
      await user.keyboard("{Control>}b{/Control}");
      expect(calls("set_sidebar_collapsed").at(-1)?.[1]).toEqual({ collapsed: false });
      expect(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" })).toBeTruthy();
    });

    it("restores the stored collapsed state on start", async () => {
      installMatchMedia(false);
      route({ get_settings: () => Promise.resolve({ theme: "dark", sidebarCollapsed: true }) });
      renderApp();
      expect(await screen.findByRole("button", { name: "Развернуть боковую панель (Ctrl+B)" })).toBeTruthy();
    });

    it("reverts and explains when the choice cannot be stored", async () => {
      installMatchMedia(false);
      route({
        set_sidebar_collapsed: () => rejectWith("STORAGE_FAILURE", "disk full"),
      });
      const user = userEvent.setup();
      renderApp();
      await user.click(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" }));
      expect(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      await user.click(screen.getByRole("button", { name: /^Настройки/ }));
      expect(await screen.findByText("disk full")).toBeTruthy();
    });

    it("collapses in a narrow window without changing the stored choice", async () => {
      const media = installMatchMedia(false, true);
      route();
      const user = userEvent.setup();
      renderApp();
      const expand = await screen.findByRole("button", { name: "Развернуть боковую панель (Ctrl+B)" });
      await user.click(expand);
      expect(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      expect(calls("set_sidebar_collapsed")).toHaveLength(0);
      act(() => {
        media.setNarrow(false);
      });
      expect(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      act(() => {
        media.setNarrow(true);
      });
      expect(await screen.findByRole("button", { name: "Развернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      expect(calls("set_sidebar_collapsed")).toHaveLength(0);
    });

    it("marks Settings when an update is available", async () => {
      installMatchMedia(false);
      route({
        updater_status: () =>
          Promise.resolve({
            ...idleUpdate,
            state: { state: "available" },
            update: contract.updateStatus.update,
          }),
      });
      renderApp();
      expect(await screen.findByRole("button", { name: "Настройки, доступно обновление" })).toBeTruthy();
    });
  });

  describe("settings", () => {
    beforeEach(() => {
      installMatchMedia(false);
    });

    async function openSettings(user: ReturnType<typeof userEvent.setup>) {
      await user.click(await screen.findByRole("button", { name: /^Настройки/ }));
    }

    it("changes the theme and applies it", async () => {
      route();
      const user = userEvent.setup();
      renderApp();
      await openSettings(user);
      await user.click(await screen.findByRole("radio", { name: "Тёмная" }));
      await waitFor(() => {
        expect(screen.getByRole("radio", { name: "Тёмная" }).getAttribute("aria-checked")).toBe("true");
      });
      expect(calls("set_theme").at(-1)?.[1]).toEqual({ theme: "dark" });
      expect(document.documentElement.classList.contains("dark")).toBe(true);
    });

    it("shows the real data folder, its size and the migration source, and opens the folder", async () => {
      route();
      const user = userEvent.setup();
      renderApp();
      await openSettings(user);
      expect(await screen.findByText(contract.storageUsage.dataDir)).toBeTruthy();
      expect(screen.getByText(/50,0 МиБ · 120 файлов/)).toBeTruthy();
      expect(screen.getByText(contract.storageUsage.migratedFrom)).toBeTruthy();
      await user.click(screen.getByRole("button", { name: "Открыть папку" }));
      expect(calls("open_folder").at(-1)?.[1]).toEqual({ folder: "data" });
      await user.click(screen.getByRole("button", { name: "Пересчитать" }));
      await waitFor(() => {
        expect(calls("storage_usage").length).toBeGreaterThanOrEqual(2);
      });
    });

    it("explains an unavailable database instead of offering a useless retry", async () => {
      route({
        get_settings: () => rejectWith("STORAGE_UNAVAILABLE", "Хранилище настроек недоступно"),
        get_app_info: () => Promise.resolve(contract.appInfoUnavailable),
      });
      const user = userEvent.setup();
      renderApp();
      await openSettings(user);
      expect(await screen.findByText("Хранилище настроек недоступно")).toBeTruthy();
      expect(screen.getByText(/Файл базы данных не изменён/)).toBeTruthy();
      expect(screen.queryByRole("button", { name: "Повторить" })).toBeNull();
      await user.click(screen.getByRole("button", { name: "О приложении" }));
      expect(await screen.findByText(/недоступна: cannot resolve application data directory/)).toBeTruthy();
    });

    it("keeps model options in the Модель subsection", async () => {
      route({ runtime_set_autostart: () => Promise.resolve(overview({ state: "stopped" })) });
      const user = userEvent.setup();
      renderApp();
      await openSettings(user);
      await user.click(screen.getByRole("button", { name: "Модель" }));
      await user.click(await screen.findByRole("switch", { name: "Запускать модель при старте приложения" }));
      expect(calls("runtime_set_autostart").at(-1)?.[1]).toEqual({ enabled: true });
      await user.click(screen.getByRole("button", { name: "Открыть" }));
      expect(calls("open_folder").at(-1)?.[1]).toEqual({ folder: "logs" });
    });
  });
});
