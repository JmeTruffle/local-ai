import { invoke } from "@tauri-apps/api/core";
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { deferred } from "@/test/deferred";

import { useSettings } from "./useSettings";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

describe("useSettings", () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  it("loads settings under StrictMode", async () => {
    invokeMock.mockResolvedValue({ sidebarCollapsed: true });
    const { result } = renderHook(() => useSettings(), { reactStrictMode: true });
    expect(result.current.state.status).toBe("loading");
    await waitFor(() => {
      expect(result.current.state).toEqual({
        status: "ready",
        settings: { sidebarCollapsed: true },
        saveError: null,
      });
    });
    expect(invokeMock).toHaveBeenCalledWith("get_settings", undefined);
  });

  it("exposes a load error and recovers on reload", async () => {
    invokeMock.mockRejectedValue({ code: "STORAGE_UNAVAILABLE", message: "нет БД" });
    const { result } = renderHook(() => useSettings(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.state).toEqual({
        status: "error",
        error: { code: "STORAGE_UNAVAILABLE", message: "нет БД" },
      });
    });
    invokeMock.mockResolvedValue({ sidebarCollapsed: false });
    act(() => {
      result.current.reload();
    });
    await waitFor(() => {
      expect(result.current.state.status).toBe("ready");
    });
  });

  it("shows the sidebar choice at once and reverts it when saving fails", async () => {
    invokeMock.mockResolvedValue({ sidebarCollapsed: false });
    const { result } = renderHook(() => useSettings(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.state.status).toBe("ready");
    });
    const save = deferred<unknown>();
    invokeMock.mockReturnValue(save.promise);
    act(() => {
      result.current.setSidebarCollapsed(true);
    });
    expect(result.current.state).toMatchObject({ settings: { sidebarCollapsed: true } });
    await act(async () => {
      save.reject({ code: "STORAGE_FAILURE", message: "disk full" });
      await save.promise.catch(() => undefined);
    });
    expect(result.current.state).toEqual({
      status: "ready",
      settings: { sidebarCollapsed: false },
      saveError: { code: "STORAGE_FAILURE", message: "disk full" },
    });
  });

  it("ignores a stale save response that arrives after a newer one", async () => {
    invokeMock.mockResolvedValue({ sidebarCollapsed: false });
    const { result } = renderHook(() => useSettings(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.state.status).toBe("ready");
    });
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    invokeMock.mockReset();
    invokeMock.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    act(() => {
      result.current.setSidebarCollapsed(true);
      result.current.setSidebarCollapsed(false);
    });
    await act(async () => {
      second.resolve({ sidebarCollapsed: false });
      await second.promise;
    });
    await act(async () => {
      first.resolve({ sidebarCollapsed: true });
      await first.promise;
    });
    expect(result.current.state).toMatchObject({ status: "ready", settings: { sidebarCollapsed: false } });
  });

  it("does not update state after unmount", async () => {
    const pending = deferred<unknown>();
    invokeMock.mockReturnValue(pending.promise);
    const errorSpy = vi.spyOn(console, "error");
    const { result, unmount } = renderHook(() => useSettings(), { reactStrictMode: true });
    unmount();
    await act(async () => {
      pending.resolve({ sidebarCollapsed: false });
      await pending.promise;
    });
    expect(result.current.state.status).toBe("loading");
    expect(errorSpy).not.toHaveBeenCalled();
  });
});
