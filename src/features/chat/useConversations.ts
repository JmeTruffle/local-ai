import { useCallback, useEffect, useState } from "react";

import {
  chatDelete,
  chatList,
  chatRename,
  chatSearch,
  type ConversationSummary,
  type ListCursor,
  type SearchHit,
} from "@/shared/ipc/chat";
import type { IpcError } from "@/shared/ipc/dto";

import { generationStore } from "./generationStore";

export type HistoryView =
  | { status: "loading" }
  | { status: "error"; error: IpcError }
  | { status: "ready"; items: ConversationSummary[]; nextCursor: ListCursor | null };

export type SearchView =
  | { status: "idle" }
  | { status: "searching"; query: string }
  | { status: "done"; query: string; hits: SearchHit[] }
  | { status: "error"; query: string; error: IpcError };

export type UseConversations = {
  history: HistoryView;
  search: SearchView;
  query: string;
  setQuery: (query: string) => void;
  loadMore: () => void;
  rename: (id: number, title: string) => Promise<IpcError | null>;
  remove: (id: number) => Promise<IpcError | null>;
  actionError: IpcError | null;
  clearActionError: () => void;
};

export const SEARCH_DEBOUNCE_MS = 200;

/** History list (newest first, pages of 50) and search over titles and messages. */
export function useConversations(): UseConversations {
  const [history, setHistory] = useState<HistoryView>({ status: "loading" });
  const [refreshToken, setRefreshToken] = useState(0);
  const [query, setQuery] = useState("");
  const [actionError, setActionError] = useState<IpcError | null>(null);

  useEffect(() => {
    let active = true;
    void chatList(null).then((result) => {
      if (!active) return;
      setHistory(
        result.ok
          ? { status: "ready", items: result.value.items, nextCursor: result.value.nextCursor }
          : { status: "error", error: result.error },
      );
    });
    return () => {
      active = false;
    };
  }, [refreshToken]);

  // A new chat appears and an answered one moves to the top.
  useEffect(() => {
    const refresh = () => {
      setRefreshToken((t) => t + 1);
    };
    const offFinished = generationStore.onFinished(refresh);
    let known = generationStore.getState().live?.conversationId ?? null;
    const offState = generationStore.subscribe(() => {
      const id = generationStore.getState().live?.conversationId ?? null;
      if (id !== null && id !== known) refresh();
      known = id;
    });
    return () => {
      offFinished();
      offState();
    };
  }, []);

  const trimmed = query.trim();
  // Results of the last finished search; the view is derived from the query.
  const [results, setResults] = useState<
    { query: string; hits: SearchHit[]; error: null } | { query: string; hits: null; error: IpcError } | null
  >(null);
  useEffect(() => {
    if (trimmed === "") return;
    let active = true;
    const timer = setTimeout(() => {
      void chatSearch(trimmed).then((result) => {
        if (!active) return;
        setResults(
          result.ok
            ? { query: trimmed, hits: result.value, error: null }
            : { query: trimmed, hits: null, error: result.error },
        );
      });
    }, SEARCH_DEBOUNCE_MS);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [trimmed, refreshToken]);
  const search: SearchView =
    trimmed === ""
      ? { status: "idle" }
      : results?.query !== trimmed
        ? { status: "searching", query: trimmed }
        : results.error
          ? { status: "error", query: trimmed, error: results.error }
          : { status: "done", query: trimmed, hits: results.hits };

  const loadMore = useCallback(() => {
    if (history.status !== "ready" || history.nextCursor === null) return;
    const cursor = history.nextCursor;
    void chatList(cursor).then((result) => {
      if (!result.ok) {
        setActionError(result.error);
        return;
      }
      setHistory((prev) => {
        if (prev.status !== "ready" || prev.nextCursor !== cursor) return prev;
        const seen = new Set(prev.items.map((i) => i.id));
        return {
          status: "ready",
          items: [...prev.items, ...result.value.items.filter((i) => !seen.has(i.id))],
          nextCursor: result.value.nextCursor,
        };
      });
    });
  }, [history]);

  const rename = useCallback(async (id: number, title: string) => {
    const result = await chatRename(id, title);
    if (!result.ok) {
      setActionError(result.error);
      return result.error;
    }
    setHistory((prev) =>
      prev.status === "ready"
        ? { ...prev, items: prev.items.map((item) => (item.id === id ? result.value : item)) }
        : prev,
    );
    setRefreshToken((t) => t + 1);
    return null;
  }, []);

  const remove = useCallback(async (id: number) => {
    const result = await chatDelete(id);
    if (!result.ok) return result.error;
    setHistory((prev) =>
      prev.status === "ready" ? { ...prev, items: prev.items.filter((item) => item.id !== id) } : prev,
    );
    setRefreshToken((t) => t + 1);
    return null;
  }, []);

  const clearActionError = useCallback(() => {
    setActionError(null);
  }, []);

  return { history, search, query, setQuery, loadMore, rename, remove, actionError, clearActionError };
}
