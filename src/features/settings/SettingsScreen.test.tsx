import { invoke } from "@tauri-apps/api/core";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import { installMatchMedia } from "@/test/matchMedia";

import { SettingsScreen } from "./SettingsScreen";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

type Handlers = Partial<Record<string, (args: unknown) => Promise<unknown>>>;

function routeInvoke(handlers: Handlers) {
  invokeMock.mockImplementation((command: string, args?: unknown) => {
    const handler = handlers[command];
    return handler ? handler(args) : Promise.reject(new Error(`unexpected command ${command}`));
  });
}

function renderScreen() {
  return render(
    <StrictMode>
      <SettingsScreen />
    </StrictMode>,
  );
}

describe("SettingsScreen", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    installMatchMedia(false);
  });

  it("shows the stored theme and real app info", async () => {
    routeInvoke({
      get_settings: () => Promise.resolve({ theme: "dark" }),
      get_app_info: () => Promise.resolve(contract.appInfoReady),
    });
    renderScreen();
    const dark = await screen.findByRole("radio", { name: "Тёмная" });
    expect(dark.getAttribute("aria-checked")).toBe("true");
    expect(await screen.findByText(contract.appInfoReady.storage.databasePath)).toBeTruthy();
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("saves a new theme through IPC and applies it", async () => {
    const user = userEvent.setup();
    routeInvoke({
      get_settings: () => Promise.resolve({ theme: "system" }),
      get_app_info: () => Promise.resolve(contract.appInfoReady),
      set_theme: (args) => Promise.resolve(args),
    });
    renderScreen();
    await user.click(await screen.findByRole("radio", { name: "Светлая" }));
    await waitFor(() => {
      expect(screen.getByRole("radio", { name: "Светлая" }).getAttribute("aria-checked")).toBe("true");
    });
    expect(invokeMock).toHaveBeenCalledWith("set_theme", { theme: "light" });
    expect(document.documentElement.classList.contains("light")).toBe(true);
  });

  it("explains an unavailable database instead of offering a useless retry", async () => {
    routeInvoke({
      get_settings: () =>
        // Tauri rejects with the serialized IpcError object, not an Error instance.
        // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
        Promise.reject({ code: "STORAGE_UNAVAILABLE", message: "Хранилище настроек недоступно" }),
      get_app_info: () => Promise.resolve(contract.appInfoUnavailable),
    });
    renderScreen();
    expect(await screen.findByText("Хранилище настроек недоступно")).toBeTruthy();
    expect(await screen.findByText(/недоступна: cannot resolve application data directory/)).toBeTruthy();
    expect(screen.getByText(/Файл базы данных не изменён/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Повторить" })).toBeNull();
  });

  it("retries a transient failure and recovers", async () => {
    const user = userEvent.setup();
    let fail = true;
    routeInvoke({
      get_settings: () =>
        fail ? Promise.reject(new Error("IPC channel closed")) : Promise.resolve({ theme: "light" }),
      get_app_info: () => Promise.resolve(contract.appInfoReady),
    });
    renderScreen();
    expect(await screen.findByText("IPC channel closed")).toBeTruthy();
    fail = false;
    await user.click(screen.getByRole("button", { name: "Повторить" }));
    const light = await screen.findByRole("radio", { name: "Светлая" });
    expect(light.getAttribute("aria-checked")).toBe("true");
  });
});
