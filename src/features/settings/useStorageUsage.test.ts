import { invoke } from "@tauri-apps/api/core";
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import { deferred } from "@/test/deferred";

import { useStorageUsage } from "./useStorageUsage";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

describe("useStorageUsage", () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  it("does not start another measurement while one is running", async () => {
    invokeMock.mockResolvedValue(contract.storageUsage);
    const { result } = renderHook(() => useStorageUsage());
    await waitFor(() => {
      expect(result.current.usage).toEqual(contract.storageUsage);
    });
    const running = deferred<unknown>();
    invokeMock.mockReset();
    invokeMock.mockReturnValue(running.promise);
    act(() => {
      result.current.refresh();
    });
    act(() => {
      result.current.refresh();
      result.current.refresh();
    });
    expect(result.current.measuring).toBe(true);
    expect(invokeMock).toHaveBeenCalledTimes(1);
    await act(async () => {
      running.resolve({ ...contract.storageUsage, bytes: 1 });
      await running.promise;
    });
    expect(result.current).toMatchObject({ measuring: false, usage: { bytes: 1 } });
  });
});
