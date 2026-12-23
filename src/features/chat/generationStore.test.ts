import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ActiveGeneration, ChatEvent, Message, Started } from "@/shared/ipc/chat";
import contract from "@/shared/ipc/contract.fixture.json";
import type { IpcResult } from "@/shared/ipc/dto";
import { type Deferred, deferred } from "@/test/deferred";

import { createGenerationStore } from "./generationStore";
import { withLive } from "./useConversation";

const started = contract.chatStarted as unknown as ChatEvent & { type: "started" };
const startedResult: Started = (({ type: _type, ...rest }) => rest)(started);
const finished = contract.chatFinished as unknown as ChatEvent;
const reply = contract.chatFinished.message as unknown as Message;

function setup() {
  let onEvent: (event: ChatEvent) => void = () => undefined;
  let result: Deferred<IpcResult<Started>> = deferred();
  let activeHandler: ((event: { payload: unknown }) => void) | null = null;
  const deps = {
    startGeneration: vi.fn((_request: unknown, _mode: unknown, handler: (event: ChatEvent) => void) => {
      onEvent = handler;
      result = deferred();
      return result.promise;
    }),
    chatCancel: vi.fn(() => Promise.resolve({ ok: true as const, value: true as const })),
    chatActive: vi.fn(() => Promise.resolve<IpcResult<ActiveGeneration | null>>({ ok: true, value: null })),
    listen: vi.fn((_event: string, handler: (event: { payload: unknown }) => void) => {
      activeHandler = handler;
      return Promise.resolve(() => undefined);
    }),
  };
  const store = createGenerationStore(deps as never);
  return {
    store,
    deps,
    event: (e: ChatEvent) => {
      onEvent(e);
    },
    resolve: (value: IpcResult<Started>) => {
      result.resolve(value);
    },
    active: (payload: unknown) => activeHandler?.({ payload }),
  };
}

const send = { kind: "send" as const, conversationId: null, text: "Как устроен поиск?" };

describe("generation store", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("accepts channel events that arrive before the command result", async () => {
    const t = setup();
    const done = vi.fn();
    t.store.onFinished(done);
    const pending = t.store.start(send, "normal");
    t.event(started);
    t.event({ type: "delta", requestId: 4, seq: 1, content: "Через ", reasoning: "думаю" });
    t.event({ type: "delta", requestId: 4, seq: 2, content: "FTS5", reasoning: null });
    // Deltas are rendered in batches, not per token.
    expect(t.store.getState().live?.assistant?.content).toBe("");
    vi.advanceTimersByTime(100);
    expect(t.store.getState().live?.assistant?.content).toBe("Через FTS5");
    expect(t.store.getState().live?.assistant?.reasoning).toBe("думаю");
    t.event(finished);
    expect(t.store.getState().live).toBeNull();
    expect(done).toHaveBeenCalledWith({ conversationId: 3, message: reply, error: null });
    t.resolve({ ok: true, value: startedResult });
    await expect(pending).resolves.toBe(3);
    expect(t.store.getState().live).toBeNull();
  });

  it("refuses a second request while one runs", async () => {
    const t = setup();
    void t.store.start(send, "normal");
    await expect(t.store.start(send, "normal")).resolves.toBeNull();
    expect(t.deps.startGeneration).toHaveBeenCalledTimes(1);
  });

  it("cancels a request stopped before its id was known, exactly once", async () => {
    const t = setup();
    const pending = t.store.start(send, "normal");
    t.store.cancel();
    expect(t.deps.chatCancel).not.toHaveBeenCalled();
    t.event(started);
    t.resolve({ ok: true, value: startedResult });
    await pending;
    expect(t.deps.chatCancel).toHaveBeenCalledTimes(1);
    expect(t.deps.chatCancel).toHaveBeenCalledWith(4);
  });

  it("shows why a request could not start and frees the slot", async () => {
    const t = setup();
    const pending = t.store.start(send, "normal");
    t.resolve({ ok: false, error: { code: "RUNTIME_NOT_READY", message: "Модель не запущена" } });
    await expect(pending).resolves.toBeNull();
    expect(t.store.getState()).toMatchObject({ live: null, startError: { code: "RUNTIME_NOT_READY" } });
    t.store.clearStartError();
    expect(t.store.getState().startError).toBeNull();
    expect(t.store.busy()).toBe(false);
  });

  it("ignores late events of an older request", async () => {
    const t = setup();
    const first = t.store.start(send, "normal");
    const staleHandler = t.deps.startGeneration.mock.calls[0]?.[2];
    t.event(started);
    t.event(finished);
    t.resolve({ ok: true, value: startedResult });
    await first;
    void t.store.start(send, "normal");
    staleHandler?.({ type: "delta", requestId: 4, seq: 3, content: "старое", reasoning: null });
    staleHandler?.(finished);
    vi.advanceTimersByTime(100);
    expect(t.store.getState().live).toMatchObject({ requestId: null, assistant: null });
  });

  it("picks up a generation that survived a WebView reload", async () => {
    const t = setup();
    t.deps.chatActive.mockResolvedValueOnce({ ok: true, value: contract.chatActive });
    const done = vi.fn();
    t.store.onFinished(done);
    await t.store.attach();
    expect(t.store.getState().detached).toEqual(contract.chatActive);
    expect(t.store.busy()).toBe(true);
    t.store.cancel();
    expect(t.deps.chatCancel).toHaveBeenCalledWith(4);
    t.active(null);
    expect(t.store.getState().detached).toBeNull();
    expect(done).toHaveBeenCalledWith({ conversationId: 3, message: null, error: null });
  });
});

describe("withLive", () => {
  const opened = contract.chatOpened.messages as unknown as Message[];
  const [question, answer] = opened as [Message, Message];
  const live = (patch: object) => ({
    token: 1,
    requestId: 4,
    conversationId: 3,
    userMessage: null,
    assistant: null,
    cancelRequested: false,
    ...patch,
  });

  it("replaces the reply after its parent when regenerating", () => {
    const next = { ...answer, id: 12, content: "" };
    expect(withLive(opened, live({ assistant: next }), 3).map((m) => m.id)).toEqual([10, 12]);
  });

  it("replaces an edited question and its reply", () => {
    const edited = { ...question, id: 13, content: "Иначе" };
    const next = { ...answer, id: 14, parentId: 13 };
    expect(withLive(opened, live({ userMessage: edited, assistant: next }), 3).map((m) => m.id)).toEqual([
      13, 14,
    ]);
  });

  it("leaves other conversations alone", () => {
    expect(withLive(opened, live({ assistant: answer, conversationId: 9 }), 3)).toEqual(opened);
    expect(withLive(opened, null, 3)).toEqual(opened);
  });
});
