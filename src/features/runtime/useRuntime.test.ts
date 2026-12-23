import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import type { RuntimeSnapshot } from "@/shared/ipc/runtime";
import { deferred } from "@/test/deferred";

import { RESTART_STOP_WAIT_MS, RUNTIME_EVENT, useRuntime } from "./useRuntime";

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

  describe("restartWithProfile", () => {
    const ready = snapshot(2, {
      state: "ready",
      profileId: "bonsai-8k",
      port: 8080,
      pid: 7,
      checks: { authEnforced: true, corsRestricted: true, modelPathMatches: true, ctxSize: 8192 },
    });
    const order = () => invokeMock.mock.calls.map(([name]) => name).filter((n) => n !== "runtime_overview");

    async function mounted(handlersByCommand: Record<string, (args: unknown) => Promise<unknown>>) {
      invokeMock.mockImplementation((command: string, args?: unknown) => {
        if (command === "runtime_overview") return Promise.resolve({ ...overview, runtime: ready });
        const handler = handlersByCommand[command];
        return handler ? handler(args) : Promise.reject(new Error(command));
      });
      const hook = renderHook(() => useRuntime());
      await waitFor(() => {
        expect(hook.result.current.view.status).toBe("ready");
      });
      await waitFor(() => {
        expect(handlers).toHaveLength(1);
      });
      return hook;
    }

    it("saves, stops, waits until stopped, then starts, in that order", async () => {
      const { result } = await mounted({
        runtime_set_profile: () => Promise.resolve({ ...overview, runtime: ready }),
        runtime_stop: () => Promise.resolve(snapshot(3, { state: "stopping", pid: 7 })),
        runtime_start: () =>
          Promise.resolve(
            snapshot(5, {
              state: "starting",
              phase: "preflight",
              profileId: "bonsai-16k",
              port: 8080,
              pid: null,
            }),
          ),
      });
      let done: Promise<unknown> = Promise.resolve("not called");
      act(() => {
        done = result.current.restartWithProfile("bonsai-16k");
      });
      await waitFor(() => {
        expect(order()).toEqual(["runtime_set_profile", "runtime_stop"]);
      });
      // Not started while the old model is still stopping.
      await act(async () => {
        await Promise.resolve();
      });
      expect(order()).not.toContain("runtime_start");
      act(() => {
        emit(snapshot(4, { state: "stopped" }));
      });
      await expect(done).resolves.toBeNull();
      expect(order()).toEqual(["runtime_set_profile", "runtime_stop", "runtime_start"]);
      expect(invokeMock).toHaveBeenCalledWith("runtime_set_profile", { profileId: "bonsai-16k" });
      expect(invokeMock).toHaveBeenCalledWith("runtime_start", { acknowledgeWarnings: false });
    });

    it("goes no further when saving the profile fails", async () => {
      const { result } = await mounted({
        // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
        runtime_set_profile: () => Promise.reject({ code: "BUSY", message: "занято" }),
      });
      let error: unknown = "not called";
      await act(async () => {
        error = await result.current.restartWithProfile("bonsai-16k");
      });
      expect(error).toMatchObject({ code: "BUSY" });
      expect(order()).toEqual(["runtime_set_profile"]);
      expect(result.current.view.status === "ready" && result.current.view.actionError?.code).toBe("BUSY");
    });

    it("does not start when the stop ends in a failure", async () => {
      const { result } = await mounted({
        runtime_set_profile: () => Promise.resolve({ ...overview, runtime: ready }),
        runtime_stop: () => Promise.resolve(snapshot(3, { state: "stopping", pid: 7 })),
      });
      let done: Promise<unknown> = Promise.resolve(null);
      act(() => {
        done = result.current.restartWithProfile("bonsai-16k");
      });
      await waitFor(() => {
        expect(order()).toEqual(["runtime_set_profile", "runtime_stop"]);
      });
      act(() => {
        emit(
          snapshot(4, { state: "failed", code: "TERMINATION_UNCONFIRMED", message: "x", processAlive: true }),
        );
      });
      const error = (await done) as { message: string } | null;
      expect(error?.message).toMatch(/переключение профиля прервано/);
      expect(order()).not.toContain("runtime_start");
    });

    it("reports and stops when the model is not stopped within the wait", async () => {
      const { result } = await mounted({
        runtime_set_profile: () => Promise.resolve({ ...overview, runtime: ready }),
        runtime_stop: () => Promise.resolve(snapshot(3, { state: "stopping", pid: 7 })),
      });
      vi.useFakeTimers();
      try {
        let done: Promise<unknown> = Promise.resolve(null);
        act(() => {
          done = result.current.restartWithProfile("bonsai-16k");
        });
        await act(async () => {
          await vi.advanceTimersByTimeAsync(RESTART_STOP_WAIT_MS + 1);
        });
        await expect(done).resolves.toMatchObject({ code: "TIMEOUT" });
        const view = result.current.view;
        expect(view.status === "ready" && view.actionError?.code).toBe("TIMEOUT");
        // Stopped later: nothing starts by itself.
        act(() => {
          emit(snapshot(9, { state: "stopped" }));
        });
        expect(order()).toEqual(["runtime_set_profile", "runtime_stop"]);
      } finally {
        vi.useRealTimers();
      }
    });
  });
});
