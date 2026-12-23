/**
 * The running generation, kept outside any page: switching to «Модели»,
 * «Настройки» or another chat does not stop or lose it (it is owned by Rust).
 * One request at a time, like the backend.
 *
 * Events of a request come on its own channel, so a late event of an older
 * request cannot touch the current one. Channel events may arrive before the
 * command's own result; whichever comes first fills the ids.
 */
import { listen } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";

import {
  type ActiveGeneration,
  CHAT_EVENT,
  type ChatEvent,
  chatActive,
  chatCancel,
  type GenerationRequest,
  type Message,
  parseActive,
  startGeneration,
  type Started,
} from "@/shared/ipc/chat";
import type { IpcError, ReasoningMode } from "@/shared/ipc/dto";

export type LiveGeneration = {
  /** Increases with every request started from this window. */
  token: number;
  requestId: number | null;
  conversationId: number | null;
  userMessage: Message | null;
  /** Growing reply; `null` until the request is stored. */
  assistant: Message | null;
  cancelRequested: boolean;
};

export type GenerationState = {
  live: LiveGeneration | null;
  /** Running in Rust but started before a WebView reload: only the indicator. */
  detached: ActiveGeneration | null;
  /** Why the last request could not start. */
  startError: IpcError | null;
};

export type Finished = {
  conversationId: number;
  message: Message | null;
  error: IpcError | null;
};

type Listener = () => void;

/** Live text is shown at most this often; Rust already sends it in 50 ms batches. */
const RENDER_INTERVAL_MS = 100;

export function createGenerationStore(deps = { startGeneration, chatCancel, chatActive, listen }) {
  let state: GenerationState = { live: null, detached: null, startError: null };
  let token = 0;
  const listeners = new Set<Listener>();
  const finishedListeners = new Set<(finished: Finished) => void>();
  let renderTimer: ReturnType<typeof setTimeout> | null = null;
  let pending: { content: string; reasoning: string } = { content: "", reasoning: "" };

  const current = () => state;
  const emit = () => {
    for (const listener of listeners) listener();
  };
  const set = (next: GenerationState) => {
    state = next;
    emit();
  };
  const setLive = (update: (live: LiveGeneration) => LiveGeneration) => {
    if (state.live) set({ ...state, live: update(state.live) });
  };

  const flush = () => {
    renderTimer = null;
    const { content, reasoning } = pending;
    pending = { content: "", reasoning: "" };
    setLive((live) =>
      live.assistant
        ? {
            ...live,
            assistant: {
              ...live.assistant,
              content: live.assistant.content + content,
              reasoning: reasoning ? (live.assistant.reasoning ?? "") + reasoning : live.assistant.reasoning,
            },
          }
        : live,
    );
  };

  const fillIds = (started: Started | (ChatEvent & { type: "started" })) => {
    const live = state.live;
    if (!live || live.requestId !== null) return;
    setLive((l) => ({
      ...l,
      requestId: started.requestId,
      conversationId: started.conversation.id,
      userMessage: started.userMessage,
      assistant: started.assistantMessage,
    }));
    // Stop was pressed before the request id was known.
    if (live.cancelRequested) void deps.chatCancel(started.requestId);
  };

  const onEvent = (own: number) => (event: ChatEvent) => {
    if (state.live?.token !== own) return;
    switch (event.type) {
      case "started":
        fillIds(event);
        break;
      case "delta":
        pending.content += event.content ?? "";
        pending.reasoning += event.reasoning ?? "";
        renderTimer ??= setTimeout(flush, RENDER_INTERVAL_MS);
        break;
      case "finished": {
        if (renderTimer !== null) clearTimeout(renderTimer);
        renderTimer = null;
        pending = { content: "", reasoning: "" };
        const conversationId = current().live?.conversationId;
        set({ ...state, live: null });
        if (conversationId != null) {
          for (const listener of finishedListeners) {
            listener({ conversationId, message: event.message, error: event.error });
          }
        }
        break;
      }
    }
  };

  return {
    getState: () => state,
    subscribe: (listener: Listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    /** Called with the stored reply when a request of this window ends. */
    onFinished: (listener: (finished: Finished) => void) => {
      finishedListeners.add(listener);
      return () => {
        finishedListeners.delete(listener);
      };
    },
    busy: () => state.live !== null || state.detached !== null,
    /** Starts a request; resolves with the conversation id once stored. */
    start: async (
      request: GenerationRequest,
      mode: ReasoningMode,
      allowUnlimited = false,
    ): Promise<number | null> => {
      if (state.live !== null) return null;
      const own = ++token;
      set({
        ...state,
        startError: null,
        live: {
          token: own,
          requestId: null,
          conversationId: request.kind === "send" ? request.conversationId : null,
          userMessage: null,
          assistant: null,
          cancelRequested: false,
        },
      });
      const result = await deps.startGeneration(request, { mode, allowUnlimited }, onEvent(own));
      // `state` changed while awaiting (events, cancel); read it afresh.
      if (current().live?.token !== own) {
        // Already finished (events came first) or replaced.
        return result.ok ? result.value.conversation.id : null;
      }
      if (!result.ok) {
        set({ ...state, live: null, startError: result.error });
        return null;
      }
      fillIds(result.value);
      return result.value.conversation.id;
    },
    /** Works before the first token and even before the request is stored. */
    cancel: () => {
      const live = state.live;
      if (live) {
        setLive((l) => ({ ...l, cancelRequested: true }));
        if (live.requestId !== null) void deps.chatCancel(live.requestId);
      } else if (state.detached) {
        void deps.chatCancel(state.detached.requestId);
      }
    },
    clearStartError: () => {
      if (state.startError) set({ ...state, startError: null });
    },
    /** Picks up a generation still running in Rust after a WebView reload. */
    attach: async (): Promise<() => void> => {
      const unlisten = await deps.listen<unknown>(CHAT_EVENT, (event) => {
        const active = parseActive(event.payload);
        if (active === undefined) return;
        const ours =
          state.live !== null &&
          (state.live.requestId === null || state.live.requestId === active?.requestId);
        if (active !== null && ours) return;
        const ended = state.detached;
        set({ ...state, detached: active });
        if (active === null && ended?.conversationId != null) {
          for (const listener of finishedListeners) {
            listener({ conversationId: ended.conversationId, message: null, error: null });
          }
        }
      });
      const current = await deps.chatActive();
      if (current.ok && current.value !== null && state.live === null) {
        set({ ...state, detached: current.value });
      }
      return unlisten;
    },
  };
}

export type GenerationStore = ReturnType<typeof createGenerationStore>;

export const generationStore = createGenerationStore();

export function useGeneration(store: GenerationStore = generationStore): GenerationState {
  return useSyncExternalStore(store.subscribe, store.getState);
}
