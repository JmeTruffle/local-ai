import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import type { RuntimeSnapshot } from "@/shared/ipc/runtime";

import { RuntimeScreen } from "./RuntimeScreen";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
const invokeMock = vi.mocked(invoke);
const listenMock = vi.mocked(listen);

type Handler = (event: { payload: unknown }) => void;
let handlers: Handler[] = [];

function emit(payload: RuntimeSnapshot) {
  for (const handler of handlers) handler({ payload });
}

function snap(seq: number, state: RuntimeSnapshot["state"], preflight: RuntimeSnapshot["preflight"] = null) {
  return { seq, generation: 1, state, preflight, build: null } satisfies RuntimeSnapshot;
}

const settings = contract.runtimeOverview.settings;

function setup(runtime: RuntimeSnapshot, extra: Record<string, (args: unknown) => unknown> = {}) {
  invokeMock.mockImplementation((command: string, args?: unknown) => {
    if (command === "runtime_overview") return Promise.resolve({ settings, runtime });
    const handler = extra[command];
    return handler ? Promise.resolve(handler(args)) : Promise.reject(new Error(`unexpected ${command}`));
  });
  return render(
    <StrictMode>
      <RuntimeScreen />
    </StrictMode>,
  );
}

describe("RuntimeScreen", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockReset();
    handlers = [];
    listenMock.mockImplementation((_event, handler) => {
      handlers.push(handler as Handler);
      return Promise.resolve(() => {
        handlers = handlers.filter((h) => h !== handler);
      });
    });
  });

  it("shows install details, profiles and a start button when stopped", async () => {
    const user = userEvent.setup();
    setup(snap(1, { state: "stopped" }), {
      runtime_start: () =>
        snap(2, { state: "starting", phase: "preflight", profileId: "bonsai-8k", port: 8080, pid: null }),
    });
    await waitFor(() => {
      expect(screen.getByRole("status").textContent).toContain("Остановлена");
    });
    expect(screen.getByText("Bonsai-27B-PTQ1_0-mtp.gguf (5,8 ГиБ)")).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Bonsai 8K" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(/GPU layers 99 · parallel 1 · MTP выкл\./)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Остановить" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Запустить" }));
    expect(invokeMock).toHaveBeenCalledWith("runtime_start", { acknowledgeWarnings: false });
    await waitFor(() => {
      expect(screen.getByRole("status").textContent).toContain("Проверка перед запуском…");
    });
    // Stop is available during preflight, and the install cannot be changed while running.
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Остановить" }).disabled).toBe(false);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Изменить папку…" }).disabled).toBe(true);
  });

  it("updates from events and shows verified security checks when ready", async () => {
    setup(snap(1, { state: "stopped" }));
    await waitFor(() => {
      expect(screen.getByRole("status").textContent).toContain("Остановлена");
    });
    act(() => {
      emit(contract.runtimeOverview.runtime as RuntimeSnapshot);
    });
    await waitFor(() => {
      expect(screen.getByRole("status").textContent).toContain("Готова");
    });
    expect(screen.getByText(/PID 4242/)).toBeTruthy();
    expect(screen.getByText("обязателен (проверено)")).toBeTruthy();
    expect(screen.getByText("совпадает с профилем")).toBeTruthy();
    expect(screen.getByText("доступно 1,5 ГиБ из 16,0 ГиБ")).toBeTruthy();
    expect(screen.getByText(/нет данных: NVML: library not found/)).toBeTruthy();
  });

  it("offers an explicit override for memory warnings", async () => {
    const user = userEvent.setup();
    const preflight = {
      blockers: [],
      warnings: [{ code: "LOW_RAM" as const, message: "only 1.0 GiB of RAM available" }],
      memory: contract.runtimeOverview.runtime.preflight.memory,
      externalServerPort: null,
    };
    setup(
      snap(
        3,
        {
          state: "failed",
          code: "PREFLIGHT_WARNINGS",
          message: "only 1.0 GiB of RAM available",
          processAlive: false,
        },
        preflight,
      ),
      {
        runtime_start: () =>
          snap(4, { state: "starting", phase: "preflight", profileId: "bonsai-8k", port: 8080, pid: null }),
      },
    );
    expect(await screen.findByText("Предупреждение перед запуском")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Запустить всё равно" }));
    expect(invokeMock).toHaveBeenCalledWith("runtime_start", { acknowledgeWarnings: true });
  });

  it("offers to connect when a server already answers on the port", async () => {
    const user = userEvent.setup();
    const preflight = {
      blockers: [{ code: "EXTERNAL_SERVER" as const, message: "port 8080 is used by a running server" }],
      warnings: [],
      memory: contract.runtimeOverview.runtime.preflight.memory,
      externalServerPort: 8080,
    };
    setup(
      snap(
        3,
        { state: "failed", code: "PREFLIGHT_BLOCKED", message: "port 8080 is used", processAlive: false },
        preflight,
      ),
      { runtime_connect_external: () => snap(4, { state: "external", port: 8080, healthy: true }) },
    );
    await user.click(await screen.findByRole("button", { name: "Подключиться к серверу на порту 8080" }));
    expect(await screen.findByText("Внешний сервер отвечает")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Отключиться" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Остановить" })).toBeNull();
  });

  it("blocks a new start while termination is unconfirmed", async () => {
    setup(
      snap(3, {
        state: "failed",
        code: "TERMINATION_UNCONFIRMED",
        message: "not confirmed",
        processAlive: true,
      }),
    );
    expect(await screen.findByText("Завершение процесса не подтверждено")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Запустить" })).toBeNull();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Остановить" }).disabled).toBe(false);
  });

  it("loads the server log only when opened", async () => {
    const user = userEvent.setup();
    setup(snap(1, { state: "stopped" }), { runtime_log_tail: () => ["2026-12-15T10:00:00Z [stderr] hello"] });
    await waitFor(() => {
      expect(screen.getByRole("status").textContent).toContain("Остановлена");
    });
    expect(invokeMock).not.toHaveBeenCalledWith("runtime_log_tail", undefined);
    await user.click(screen.getByRole("button", { name: "Показать журнал сервера" }));
    await waitFor(() => {
      expect(screen.getByLabelText("Журнал сервера").textContent).toContain("[stderr] hello");
    });
  });

  it("toggles autostart explicitly", async () => {
    const user = userEvent.setup();
    setup(snap(1, { state: "stopped" }), {
      runtime_set_autostart: (args) => ({
        settings: { ...settings, autostart: (args as { enabled: boolean }).enabled },
        runtime: snap(1, { state: "stopped" }),
      }),
    });
    const toggle = await screen.findByRole("switch", { name: "Запускать модель при старте приложения" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    await user.click(toggle);
    expect(invokeMock).toHaveBeenCalledWith("runtime_set_autostart", { enabled: true });
    await waitFor(() => {
      expect(toggle.getAttribute("aria-checked")).toBe("true");
    });
  });
});
