import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import type { UpdateStatus } from "@/shared/ipc/updater";

import { UpdatesSection } from "./UpdatesSection";
import { UPDATE_EVENT, useUpdater } from "./useUpdater";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
const invokeMock = vi.mocked(invoke);
const listenMock = vi.mocked(listen);

type Handler = (event: { payload: unknown }) => void;
let emit: Handler = () => undefined;

const base: UpdateStatus = {
  ...(contract.updateStatus as UpdateStatus),
  state: { state: "available" },
  downloaded: false,
};

function status(patch: Partial<UpdateStatus>): UpdateStatus {
  return { ...base, ...patch };
}

function route(handlers: Partial<Record<string, (args: unknown) => Promise<unknown>>>) {
  invokeMock.mockImplementation((command: string, args?: unknown) => {
    const handler = handlers[command];
    return handler ? handler(args) : Promise.reject(new Error(`unexpected command ${command}`));
  });
}

function Harness() {
  return <UpdatesSection updater={useUpdater()} />;
}

function renderSection() {
  return render(
    <StrictMode>
      <Harness />
    </StrictMode>,
  );
}

describe("UpdatesSection", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockReset();
    listenMock.mockImplementation((_event, handler) => {
      emit = handler as Handler;
      return Promise.resolve(() => undefined);
    });
  });

  it("offers the found version with its notes and downloads it", async () => {
    const user = userEvent.setup();
    route({
      updater_status: () => Promise.resolve(base),
      updater_download: () =>
        Promise.resolve(status({ seq: 5, state: { state: "downloading", received: 0, total: 4096 } })),
    });
    renderSection();
    expect(await screen.findByText("Исправления")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Скачать 0.2.2" }));
    expect(invokeMock).toHaveBeenCalledWith("updater_download", undefined);
    expect(await screen.findByRole("button", { name: "Отменить загрузку" })).toBeTruthy();
  });

  it("applies newer events and ignores stale ones", async () => {
    route({ updater_status: () => Promise.resolve(base) });
    renderSection();
    await screen.findByRole("button", { name: "Скачать 0.2.2" });
    act(() => {
      emit({ payload: status({ seq: 9, state: { state: "ready" }, downloaded: true }) });
    });
    expect(await screen.findByRole("button", { name: "Установить и перезапустить" })).toBeTruthy();
    act(() => {
      emit({ payload: status({ seq: 6, state: { state: "available" } }) });
    });
    expect(screen.getByRole("button", { name: "Установить и перезапустить" })).toBeTruthy();
  });

  it("sends the token once, clears the field and never shows it back", async () => {
    const user = userEvent.setup();
    const secret = "github_pat_11AAAATESTONLY0000000000_x";
    route({
      updater_status: () => Promise.resolve(status({ tokenSaved: false, tokenExpiresAt: null })),
      updater_set_token: () => Promise.resolve(status({ seq: 5, tokenSaved: true, tokenExpiresAt: null })),
    });
    renderSection();
    const field = await screen.findByLabelText<HTMLInputElement>("Токен");
    await user.type(field, secret);
    await user.click(screen.getByRole("button", { name: "Сохранить" }));
    expect(invokeMock).toHaveBeenCalledWith("updater_set_token", { token: secret });
    expect(field.value).toBe("");
    expect(await screen.findByText(/сохранён в диспетчере учётных данных/)).toBeTruthy();
    expect(document.body.innerHTML).not.toContain(secret);
  });

  it("shows the failure and the restart button after a failed installation", async () => {
    const user = userEvent.setup();
    route({
      updater_status: () =>
        Promise.resolve(
          status({
            state: { state: "failed", code: "INSTALL_FAILED", message: "Установщик не запустился" },
            downloaded: true,
            restartRequired: true,
          }),
        ),
      app_restart: () => Promise.resolve(null),
    });
    renderSection();
    expect(await screen.findByText("Установщик не запустился")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Перезапустить приложение" }));
    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith("app_restart", undefined);
    });
    expect(screen.queryByRole("button", { name: "Установить и перезапустить" })).toBeNull();
  });

  it("explains a postponed installation", async () => {
    route({
      updater_status: () =>
        Promise.resolve(status({ state: { state: "postponed", reason: "ACTIVE_TASKS" }, downloaded: true })),
    });
    renderSection();
    expect(await screen.findByText(/Установка отложена: модель запускается/)).toBeTruthy();
  });

  it("listens to the update event", async () => {
    route({ updater_status: () => Promise.resolve(base) });
    renderSection();
    await screen.findByRole("button", { name: "Скачать 0.2.2" });
    expect(listenMock).toHaveBeenCalledWith(UPDATE_EVENT, expect.any(Function));
  });
});
