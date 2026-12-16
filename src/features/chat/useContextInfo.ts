import { useEffect, useState } from "react";

import { chatContext, type ContextInfo } from "@/shared/ipc/chat";

export const CONTEXT_DEBOUNCE_MS = 400;

/**
 * Exact numbers from the server (`/apply-template` + `/tokenize` in Rust),
 * refreshed after typing stops and whenever the branch or the model changes
 * (`key`). Unknown values stay `null`; nothing here blocks sending.
 */
export function useContextInfo(
  conversationId: number | null,
  draft: string,
  key: string,
): ContextInfo | null {
  const [info, setInfo] = useState<ContextInfo | null>(null);
  useEffect(() => {
    let active = true;
    const timer = setTimeout(() => {
      void chatContext(conversationId, draft).then((result) => {
        if (active) setInfo(result.ok ? result.value : null);
      });
    }, CONTEXT_DEBOUNCE_MS);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [conversationId, draft, key]);
  return info;
}

export type ContextLevel = "unknown" | "ok" | "notice" | "warning" | "full";

/**
 * 75 % neutral notice, 90 % warning; "full" only when exact counts already
 * reach the limit (the real prompt is a few template tokens larger still).
 */
export function contextLevel(info: ContextInfo | null): { level: ContextLevel; used: number | null } {
  if (info?.limit == null || info.history === null) return { level: "unknown", used: null };
  const used = info.history + (info.draft ?? 0);
  const share = used / info.limit;
  const level =
    share >= 1 && info.draft !== null ? "full" : share >= 0.9 ? "warning" : share >= 0.75 ? "notice" : "ok";
  return { level, used };
}

export function contextWarning(info: ContextInfo | null): string | null {
  switch (contextLevel(info).level) {
    case "notice":
      return "Занято больше 75 % контекста модели.";
    case "warning":
      return "Контекст почти заполнен. Начните новый чат, если ответ оборвётся.";
    case "full":
      return "Сообщение не поместится в контекст модели. Начните новый чат или сократите текст.";
    default:
      return null;
  }
}
