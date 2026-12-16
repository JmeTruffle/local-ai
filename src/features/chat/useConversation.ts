import { useCallback, useEffect, useState } from "react";

import {
  chatLoadEarlier,
  chatOpen,
  chatSelectVersion,
  type ConversationSummary,
  type Message,
} from "@/shared/ipc/chat";
import type { IpcError } from "@/shared/ipc/dto";

import { generationStore, type LiveGeneration } from "./generationStore";

export type ConversationView =
  | { status: "draft" }
  | { status: "loading" }
  | { status: "error"; error: IpcError }
  | {
      status: "ready";
      conversation: ConversationSummary;
      messages: Message[];
      hasEarlier: boolean;
      focusMessageId: number | null;
      actionError: IpcError | null;
    };

export type UseConversation = {
  view: ConversationView;
  loadEarlier: () => void;
  selectVersion: (messageId: number) => void;
  reload: () => void;
  clearActionError: () => void;
};

/**
 * Messages to show: the stored branch with the running request on top. A new
 * request continues from its parent, so everything after the parent (an
 * edited question, a replaced reply) is replaced by the live messages.
 */
export function withLive(
  messages: readonly Message[],
  live: LiveGeneration | null,
  conversationId: number,
): Message[] {
  if (!live?.assistant || live.conversationId !== conversationId) return [...messages];
  const tail = live.userMessage ? [live.userMessage, live.assistant] : [live.assistant];
  const parentId = tail[0]?.parentId ?? null;
  if (parentId === null) return tail;
  const index = messages.findIndex((m) => m.id === parentId);
  return index === -1 ? [...messages, ...tail] : [...messages.slice(0, index + 1), ...tail];
}

export function useConversation(
  conversationId: number | null,
  focusMessageId: number | null,
): UseConversation {
  const [view, setView] = useState<ConversationView>(
    conversationId === null ? { status: "draft" } : { status: "loading" },
  );
  const [reloadToken, setReloadToken] = useState(0);
  const [shown, setShown] = useState({ conversationId, focusMessageId });

  // A different conversation: show "loading" at once instead of the old one.
  if (shown.conversationId !== conversationId || shown.focusMessageId !== focusMessageId) {
    setShown({ conversationId, focusMessageId });
    setReloadToken(0);
    setView(conversationId === null ? { status: "draft" } : { status: "loading" });
  }

  useEffect(() => {
    if (conversationId === null) return;
    let active = true;
    // Reloads (after a reply) keep the old messages on screen until the new ones arrive.
    void chatOpen(conversationId, reloadToken === 0 ? focusMessageId : null).then((result) => {
      if (!active) return;
      setView(
        result.ok
          ? {
              status: "ready",
              conversation: result.value.conversation,
              messages: result.value.messages,
              hasEarlier: result.value.hasEarlier,
              focusMessageId: result.value.focusMessageId,
              actionError: null,
            }
          : { status: "error", error: result.error },
      );
    });
    return () => {
      active = false;
    };
  }, [conversationId, focusMessageId, reloadToken]);

  // The stored reply replaces the live one (and sibling counts change).
  useEffect(
    () =>
      generationStore.onFinished((finished) => {
        if (finished.conversationId === conversationId) setReloadToken((t) => t + 1);
      }),
    [conversationId],
  );

  const loadEarlier = useCallback(() => {
    if (view.status !== "ready" || !view.hasEarlier) return;
    const first = view.messages[0];
    if (!first) return;
    const id = view.conversation.id;
    void chatLoadEarlier(id, first.id).then((result) => {
      setView((prev) => {
        if (prev.status !== "ready" || prev.conversation.id !== id) return prev;
        if (!result.ok) return { ...prev, actionError: result.error };
        return {
          ...prev,
          messages: [...result.value.messages, ...prev.messages],
          hasEarlier: result.value.hasEarlier,
        };
      });
    });
  }, [view]);

  const selectVersion = useCallback((messageId: number) => {
    void chatSelectVersion(messageId).then((result) => {
      setView((prev) => {
        if (prev.status !== "ready") return prev;
        if (!result.ok) return { ...prev, actionError: result.error };
        if (result.value.conversation.id !== prev.conversation.id) return prev;
        return {
          ...prev,
          conversation: result.value.conversation,
          messages: result.value.messages,
          hasEarlier: result.value.hasEarlier,
          focusMessageId: null,
          actionError: null,
        };
      });
    });
  }, []);

  const reload = useCallback(() => {
    setReloadToken((t) => t + 1);
  }, []);

  const clearActionError = useCallback(() => {
    setView((prev) => (prev.status === "ready" ? { ...prev, actionError: null } : prev));
  }, []);

  return { view, loadEarlier, selectVersion, reload, clearActionError };
}
