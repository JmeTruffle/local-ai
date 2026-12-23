import { invoke } from "@tauri-apps/api/core";
import { act, renderHook } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ReasoningMode } from "@/shared/ipc/dto";
import { deferred } from "@/test/deferred";

import { CONTEXT_DEBOUNCE_MS, useContextInfo } from "./useContextInfo";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

type Props = { conversationId: number | null; draft: string; key: string; mode?: ReasoningMode };

function setup(initial: Props) {
  return renderHook((p: Props) => useContextInfo(p.conversationId, p.draft, p.key, p.mode ?? "normal"), {
    initialProps: initial,
    wrapper: StrictMode,
  });
}

describe("useContextInfo", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    invokeMock.mockReset();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("counts after typing stops and marks older counts as not current", async () => {
    invokeMock.mockImplementation((_cmd, args) =>
      Promise.resolve({
        limit: 100,
        prompt: (args as { draft: string }).draft.length + 10,
        reasoning: { modes: [], budget: true },
      }),
    );
    const { result, rerender } = setup({ conversationId: 1, draft: "ab", key: "leaf:5" });
    expect(result.current).toEqual({ info: null, current: false });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(CONTEXT_DEBOUNCE_MS);
    });
    expect(result.current).toEqual({
      info: { limit: 100, prompt: 12, reasoning: { modes: [], budget: true } },
      current: true,
    });
    expect(invokeMock).toHaveBeenLastCalledWith("chat_context", {
      conversationId: 1,
      draft: "ab",
      reasoningMode: "normal",
    });

    // Text, branch or model changed: the old numbers stay visible but are not current.
    for (const next of [
      { conversationId: 1, draft: "abc", key: "leaf:5" },
      { conversationId: 1, draft: "abc", key: "leaf:6" },
      // The template differs per reasoning mode, so a mode change counts again.
      { conversationId: 1, draft: "abc", key: "leaf:6", mode: "deep" as const },
    ]) {
      rerender(next);
      expect(result.current.current).toBe(false);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(CONTEXT_DEBOUNCE_MS);
      });
      expect(result.current).toEqual({
        info: { limit: 100, prompt: 13, reasoning: { modes: [], budget: true } },
        current: true,
      });
    }
  });

  it("drops a late answer for a text that has changed since", async () => {
    const slow = deferred<unknown>();
    invokeMock.mockImplementationOnce(() => slow.promise);
    invokeMock.mockImplementation(() =>
      Promise.resolve({ limit: 100, prompt: 50, reasoning: { modes: [], budget: true } }),
    );
    const { result, rerender } = setup({ conversationId: 1, draft: "old", key: "k" });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(CONTEXT_DEBOUNCE_MS);
    });
    rerender({ conversationId: 1, draft: "new", key: "k" });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(CONTEXT_DEBOUNCE_MS);
    });
    expect(result.current).toEqual({
      info: { limit: 100, prompt: 50, reasoning: { modes: [], budget: true } },
      current: true,
    });
    await act(async () => {
      slow.resolve({ limit: 100, prompt: 99, reasoning: { modes: [], budget: true } });
      await Promise.resolve();
    });
    expect(result.current).toEqual({
      info: { limit: 100, prompt: 50, reasoning: { modes: [], budget: true } },
      current: true,
    });
  });
});
