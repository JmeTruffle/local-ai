import { invoke } from "@tauri-apps/api/core";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { getSettings, setSidebarCollapsed } from "./commands";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

describe("typed IPC facade", () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  it("sends the exact command and arguments", async () => {
    const settings = { sidebarCollapsed: true, lastConversationId: null, defaultReasoningMode: "normal" };
    invokeMock.mockResolvedValue(settings);
    await expect(setSidebarCollapsed(true)).resolves.toEqual({ ok: true, value: settings });
    expect(invokeMock).toHaveBeenCalledWith("set_sidebar_collapsed", { collapsed: true });
  });

  it("returns INVALID_RESPONSE for a payload that fails validation", async () => {
    invokeMock.mockResolvedValue({ sidebarCollapsed: "yes" });
    const result = await getSettings();
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.error.code).toBe("INVALID_RESPONSE");
  });

  it("returns the backend error from a rejected call", async () => {
    invokeMock.mockRejectedValue({ code: "STORAGE_UNAVAILABLE", message: "Хранилище настроек недоступно" });
    await expect(getSettings()).resolves.toEqual({
      ok: false,
      error: { code: "STORAGE_UNAVAILABLE", message: "Хранилище настроек недоступно" },
    });
  });
});
