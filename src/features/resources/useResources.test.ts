import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, renderHook } from "@testing-library/react";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import { parseResourcesSnapshot, RESOURCES_EVENT } from "@/shared/ipc/resources";
import { deferred } from "@/test/deferred";

import { statusLines } from "./format";
import { PANEL_REFRESH_MS, useFreshResources, useResources } from "./useResources";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
const invokeMock = vi.mocked(invoke);
const listenMock = vi.mocked(listen);

type Handler = (event: { payload: unknown }) => void;
let handlers: Handler[] = [];
let unlistened = 0;
const sample = (takenAtMs: number) => ({ ...contract.resourcesSnapshot, takenAtMs });

describe("useResources", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockReset();
    handlers = [];
    unlistened = 0;
    listenMock.mockImplementation((event, handler) => {
      expect(event).toBe(RESOURCES_EVENT);
      handlers.push(handler as Handler);
      return Promise.resolve(() => {
        unlistened += 1;
      });
    });
  });

  it("keeps the newest sample when an event beats the first reply", async () => {
    const first = deferred<unknown>();
    invokeMock.mockImplementation(() => first.promise);
    const { result, unmount } = renderHook(() => useResources(), { wrapper: StrictMode });
    expect(result.current).toBeNull();
    await act(async () => {
      await Promise.resolve();
    });
    act(() => {
      for (const h of handlers) h({ payload: sample(200) });
    });
    expect(result.current?.takenAtMs).toBe(200);
    await act(async () => {
      first.resolve(sample(100));
      await Promise.resolve();
    });
    expect(result.current?.takenAtMs).toBe(200);
    // Garbage from the event is ignored, not shown as zeros.
    act(() => {
      for (const h of handlers) h({ payload: { version: 1 } });
    });
    expect(result.current?.takenAtMs).toBe(200);
    unmount();
    // StrictMode mounts twice; every subscription is released.
    expect(unlistened).toBe(listenMock.mock.calls.length);
  });

  it("reads the stored sample only once the subscription is in place", async () => {
    const subscribed = deferred<() => void>();
    listenMock.mockImplementation((_event, handler) => {
      handlers.push(handler as Handler);
      return subscribed.promise;
    });
    invokeMock.mockImplementation(() => Promise.resolve(sample(100)));
    const { result, unmount } = renderHook(() => useResources());
    await act(async () => {
      await Promise.resolve();
    });
    // A read now could return a sample older than an event sent before the
    // listener exists, and that event would be lost.
    expect(invokeMock).not.toHaveBeenCalled();
    await act(async () => {
      subscribed.resolve(() => undefined);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(invokeMock).toHaveBeenCalledWith("resources_snapshot");
    expect(result.current?.takenAtMs).toBe(100);
    unmount();
  });

  it("still shows the stored sample when the subscription fails", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    listenMock.mockImplementation(() => Promise.reject(new Error("no events")));
    invokeMock.mockImplementation(() => Promise.resolve(sample(100)));
    const { result } = renderHook(() => useResources());
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(result.current?.takenAtMs).toBe(100);
  });

  it("re-reads the stored sample while the panel is open, and stops when closed", async () => {
    vi.useFakeTimers();
    try {
      let taken = 300;
      invokeMock.mockImplementation(() => Promise.resolve(sample(taken)));
      const { result, unmount } = renderHook(() => useFreshResources(parseResourcesSnapshot(sample(200))), {
        wrapper: StrictMode,
      });
      await act(async () => {
        await Promise.resolve();
      });
      expect(result.current?.takenAtMs).toBe(300);
      taken = 400;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(PANEL_REFRESH_MS);
      });
      expect(result.current?.takenAtMs).toBe(400);
      const reads = invokeMock.mock.calls.length;
      unmount();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(PANEL_REFRESH_MS * 3);
      });
      expect(invokeMock.mock.calls.length).toBe(reads);
    } finally {
      vi.useRealTimers();
    }
  });

  it("warns on low free RAM or VRAM only from real numbers", () => {
    const s = parseResourcesSnapshot(contract.resourcesSnapshot);
    if (s === null || s.memory === null || s.gpu.vramTotalBytes === null) throw new Error("fixture");
    expect(statusLines(null)).toEqual([]);
    expect(statusLines({ ...s, gpu: { ...s.gpu, vramUsedBytes: null } }).map((l) => l.label)).toEqual([
      "RAM",
    ]);
    const tight = {
      ...s,
      memory: { ...s.memory, availableBytes: 1024 ** 3 },
      gpu: { ...s.gpu, vramUsedBytes: s.gpu.vramTotalBytes - 100 * 1024 ** 2 },
    };
    expect(statusLines(tight).map((l) => l.low)).toEqual([true, true]);
    expect(statusLines(s).map((l) => l.low)).toEqual([false, false]);
  });
});
