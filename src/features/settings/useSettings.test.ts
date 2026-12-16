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
    invokeMock.mockResolvedValue({ theme: "dark", sidebarCollapsed: false });
    const { result } = renderHook(() => useSettings(), { reactStrictMode: true });
    expect(result.current.state.status).toBe("loading");
    await waitFor(() => {
      expect(result.current.state).toEqual({
        status: "ready",
        settings: { theme: "dark", sidebarCollapsed: false },
        saving: false,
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
    invokeMock.mockResolvedValue({ theme: "light", sidebarCollapsed: false });
    act(() => {
      result.current.reload();
    });
    await waitFor(() => {
      expect(result.current.state.status).toBe("ready");
    });
  });

  it("keeps the previous theme and shows the error when saving fails", async () => {
    invokeMock.mockResolvedValue({ theme: "system", sidebarCollapsed: false });
    const { result } = renderHook(() => useSettings(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.state.status).toBe("ready");
    });
    invokeMock.mockRejectedValue({ code: "STORAGE_FAILURE", message: "disk full" });
    act(() => {
      result.current.setTheme("dark");
    });
    await waitFor(() => {
      expect(result.current.state).toEqual({
        status: "ready",
        settings: { theme: "system", sidebarCollapsed: false },
        saving: false,
        saveError: { code: "STORAGE_FAILURE", message: "disk full" },
      });
    });
  });

  it("ignores a stale save response that arrives after a newer one", async () => {
    invokeMock.mockResolvedValue({ theme: "system", sidebarCollapsed: false });
    const { result } = renderHook(() => useSettings(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.state.status).toBe("ready");
    });
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    invokeMock.mockReset();
    invokeMock.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    act(() => {
      result.current.setTheme("dark");
      result.current.setTheme("light");
    });
    await act(async () => {
      second.resolve({ theme: "light", sidebarCollapsed: false });
      await second.promise;
    });
    await act(async () => {
      first.resolve({ theme: "dark", sidebarCollapsed: false });
      await first.promise;
    });
    expect(result.current.state).toMatchObject({
      status: "ready",
      settings: { theme: "light", sidebarCollapsed: false },
      saving: false,
    });
  });

  it("does not update state after unmount", async () => {
    const pending = deferred<unknown>();
    invokeMock.mockReturnValue(pending.promise);
    const errorSpy = vi.spyOn(console, "error");
    const { result, unmount } = renderHook(() => useSettings(), { reactStrictMode: true });
    unmount();
    await act(async () => {
      pending.resolve({ theme: "dark", sidebarCollapsed: false });
      await pending.promise;
    });
    expect(result.current.state.status).toBe("loading");
    expect(errorSpy).not.toHaveBeenCalled();
  });
});
