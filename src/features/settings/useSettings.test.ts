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
    invokeMock.mockResolvedValue({
      sidebarCollapsed: true,
      lastConversationId: null,
      defaultReasoningMode: "normal",
    });
    const { result } = renderHook(() => useSettings(), { reactStrictMode: true });
    expect(result.current.state.status).toBe("loading");
    await waitFor(() => {
      expect(result.current.state).toEqual({
        status: "ready",
        settings: { sidebarCollapsed: true, lastConversationId: null, defaultReasoningMode: "normal" },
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
    invokeMock.mockResolvedValue({
      sidebarCollapsed: false,
      lastConversationId: null,
      defaultReasoningMode: "normal",
    });
    act(() => {
      result.current.reload();
    });
    await waitFor(() => {
      expect(result.current.state.status).toBe("ready");
    });
  });

  async function ready(collapsed: boolean) {
    invokeMock.mockResolvedValue({
      sidebarCollapsed: collapsed,
      lastConversationId: null,
      defaultReasoningMode: "normal",
    });
    const hook = renderHook(() => useSettings(), { reactStrictMode: true });
    await waitFor(() => {
      expect(hook.result.current.state.status).toBe("ready");
    });
    invokeMock.mockReset();
    return hook;
  }

  /** Backend whose saves finish only when the test says so, like a slow disk. */
  function slowBackend() {
    const pending: { value: boolean; done: ReturnType<typeof deferred<unknown>> }[] = [];
    invokeMock.mockImplementation((command: string, args?: unknown) => {
      expect(command).toBe("set_sidebar_collapsed");
      const done = deferred<unknown>();
      pending.push({ value: (args as { collapsed: boolean }).collapsed, done });
      return done.promise;
    });
    return pending;
  }

  it("sends rapid toggles one at a time so the stored value is the last action", async () => {
    const { result } = await ready(false);
    const pending = slowBackend();
    act(() => {
      result.current.setSidebarCollapsed(true);
      result.current.setSidebarCollapsed(false);
      result.current.setSidebarCollapsed(true);
      result.current.setSidebarCollapsed(false);
    });
    expect(result.current.state).toMatchObject({
      settings: { sidebarCollapsed: false, lastConversationId: null, defaultReasoningMode: "normal" },
    });
    expect(pending.map((p) => p.value)).toEqual([true]);
    await act(async () => {
      pending[0]?.done.resolve({
        sidebarCollapsed: true,
        lastConversationId: null,
        defaultReasoningMode: "normal",
      });
      await pending[0]?.done.promise;
    });
    // The second save starts only after the first ended and carries the latest choice.
    expect(pending.map((p) => p.value)).toEqual([true, false]);
    expect(result.current.state).toMatchObject({
      settings: { sidebarCollapsed: false, lastConversationId: null, defaultReasoningMode: "normal" },
    });
    await act(async () => {
      pending[1]?.done.resolve({
        sidebarCollapsed: false,
        lastConversationId: null,
        defaultReasoningMode: "normal",
      });
      await pending[1]?.done.promise;
    });
    expect(pending).toHaveLength(2);
    expect(result.current.state).toEqual({
      status: "ready",
      settings: { sidebarCollapsed: false, lastConversationId: null, defaultReasoningMode: "normal" },
      saveError: null,
    });
  });

  it("restores the last stored value when the final save fails", async () => {
    const { result } = await ready(false);
    const pending = slowBackend();
    act(() => {
      result.current.setSidebarCollapsed(true);
    });
    await act(async () => {
      pending[0]?.done.resolve({
        sidebarCollapsed: true,
        lastConversationId: null,
        defaultReasoningMode: "normal",
      });
      await pending[0]?.done.promise;
    });
    act(() => {
      result.current.setSidebarCollapsed(false);
    });
    expect(result.current.state).toMatchObject({
      settings: { sidebarCollapsed: false, lastConversationId: null, defaultReasoningMode: "normal" },
    });
    await act(async () => {
      pending[1]?.done.reject({ code: "STORAGE_FAILURE", message: "disk full" });
      await pending[1]?.done.promise.catch(() => undefined);
    });
    expect(result.current.state).toEqual({
      status: "ready",
      settings: { sidebarCollapsed: true, lastConversationId: null, defaultReasoningMode: "normal" },
      saveError: { code: "STORAGE_FAILURE", message: "disk full" },
    });
  });

  it("keeps going with the newest choice when an earlier save fails", async () => {
    const { result } = await ready(false);
    const pending = slowBackend();
    act(() => {
      result.current.setSidebarCollapsed(true);
      result.current.setSidebarCollapsed(false);
    });
    await act(async () => {
      pending[0]?.done.reject({ code: "STORAGE_FAILURE", message: "busy" });
      await pending[0]?.done.promise.catch(() => undefined);
    });
    expect(pending.map((p) => p.value)).toEqual([true, false]);
    await act(async () => {
      pending[1]?.done.resolve({
        sidebarCollapsed: false,
        lastConversationId: null,
        defaultReasoningMode: "normal",
      });
      await pending[1]?.done.promise;
    });
    expect(result.current.state).toEqual({
      status: "ready",
      settings: { sidebarCollapsed: false, lastConversationId: null, defaultReasoningMode: "normal" },
      saveError: null,
    });
  });

  it("does not update state after unmount", async () => {
    const pending = deferred<unknown>();
    invokeMock.mockReturnValue(pending.promise);
    const errorSpy = vi.spyOn(console, "error");
    const { result, unmount } = renderHook(() => useSettings(), { reactStrictMode: true });
    unmount();
    await act(async () => {
      pending.resolve({ sidebarCollapsed: false, lastConversationId: null, defaultReasoningMode: "normal" });
      await pending.promise;
    });
    expect(result.current.state.status).toBe("loading");
    expect(errorSpy).not.toHaveBeenCalled();
  });
});
