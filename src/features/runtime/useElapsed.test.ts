import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useElapsed } from "./useElapsed";

describe("useElapsed", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("counts whole seconds only while active and restarts for a new generation", () => {
    const { result, rerender } = renderHook(({ active, key }) => useElapsed(active, key), {
      initialProps: { active: false, key: 1 },
      reactStrictMode: true,
    });
    expect(result.current).toBeNull();
    rerender({ active: true, key: 1 });
    expect(result.current).toBe(0);
    act(() => {
      vi.advanceTimersByTime(12_000);
    });
    expect(result.current).toBe(12);
    rerender({ active: true, key: 2 });
    expect(result.current).toBe(0);
    rerender({ active: false, key: 2 });
    expect(result.current).toBeNull();
    // No interval keeps running once inactive.
    expect(vi.getTimerCount()).toBe(0);
  });
});
