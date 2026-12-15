import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import type { RuntimeSnapshot } from "@/shared/ipc/runtime";
import { deferred } from "@/test/deferred";

import { RUNTIME_EVENT, useRuntime } from "./useRuntime";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
const invokeMock = vi.mocked(invoke);
const listenMock = vi.mocked(listen);

type Handler = (event: { payload: unknown }) => void;
let handlers: Handler[] = [];
let unlistenCalls = 0;

function emit(payload: unknown) {
  for (const handler of handlers) handler({ payload });
}

function snapshot(seq: number, state: RuntimeSnapshot["state"]): RuntimeSnapshot {
  return { seq, generation: 1, state, preflight: null, build: null };
}

const overview = {
  settings: contract.runtimeOverview.settings,
  runtime: snapshot(1, { state: "stopped" }),
};

describe("useRuntime", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockReset();
    handlers = [];
    unlistenCalls = 0;
    listenMock.mockImplementation((event, handler) => {
      expect(event).toBe(RUNTIME_EVENT);
      handlers.push(handler as Handler);
      return Promise.resolve(() => {
        unlistenCalls += 1;
        handlers = handlers.filter((h) => h !== handler);
      });
    });
  });

  it("loads the overview under StrictMode and unsubscribes on unmount", async () => {
    invokeMock.mockResolvedValue(overview);
    const { result, unmount } = renderHook(() => useRuntime(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.view.status).toBe("ready");
    });
    expect(invokeMock).toHaveBeenCalledWith("runtime_overview", undefined);
    await waitFor(() => {
      expect(handlers).toHaveLength(1);
    });
    unmount();
    expect(handlers).toHaveLength(0);
    expect(unlistenCalls).toBe(2);
  });

  it("applies events by sequence and ignores stale ones", async () => {
    invokeMock.mockResolvedValue(overview);
    const { result } = renderHook(() => useRuntime(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.view.status).toBe("ready");
    });
    act(() => {
      emit(snapshot(5, { state: "stopping", pid: 7 }));
      emit(
        snapshot(4, {
          state: "ready",
          profileId: "bonsai-8k",
          port: 8080,
          pid: 7,
          checks: contract.runtimeOverview.runtime.state.checks,
        }),
      );
      emit({ garbage: true });
    });
    const view = result.current.view;
    expect(view.status === "ready" && view.runtime.state).toEqual({ state: "stopping", pid: 7 });
  });

  it("keeps an event that arrived before a slower overview reply", async () => {
    const reply = deferred<unknown>();
    invokeMock.mockReturnValue(reply.promise);
    const { result } = renderHook(() => useRuntime(), { reactStrictMode: true });
    await waitFor(() => {
      expect(handlers.length).toBeGreaterThan(0);
    });
    act(() => {
      emit(snapshot(9, { state: "starting", phase: "loading", profileId: "bonsai-8k", port: 8080, pid: 3 }));
    });
    await act(async () => {
      reply.resolve(overview);
      await reply.promise;
    });
    const view = result.current.view;
    expect(view.status === "ready" && view.runtime.seq).toBe(9);
  });

  it("start sends the acknowledgement flag and reports command errors", async () => {
    invokeMock.mockImplementation((command: string) => {
      if (command === "runtime_overview") return Promise.resolve(overview);
      if (command === "runtime_start") {
        // Tauri rejects with the serialized IpcError object, not an Error.
        // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
        return Promise.reject({ code: "PREVIOUS_PROCESS_RUNNING", message: "busy" });
      }
      return Promise.reject(new Error(command));
    });
    const { result } = renderHook(() => useRuntime(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.view.status).toBe("ready");
    });
    act(() => {
      result.current.start(true);
    });
    expect(invokeMock).toHaveBeenCalledWith("runtime_start", { acknowledgeWarnings: true });
    await waitFor(() => {
      const view = result.current.view;
      expect(view.status === "ready" && view.actionError).toEqual({
        code: "PREVIOUS_PROCESS_RUNNING",
        message: "busy",
      });
    });
    const view = result.current.view;
    expect(view.status === "ready" && view.pending).toBe(false);
  });

  it("shows a load error", async () => {
    invokeMock.mockRejectedValue({ code: "STORAGE_UNAVAILABLE", message: "нет БД" });
    const { result } = renderHook(() => useRuntime(), { reactStrictMode: true });
    await waitFor(() => {
      expect(result.current.view).toEqual({
        status: "error",
        error: { code: "STORAGE_UNAVAILABLE", message: "нет БД" },
      });
    });
  });
});
