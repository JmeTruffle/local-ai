import { useEffect, useState } from "react";

import { chatContext, type ContextInfo } from "@/shared/ipc/chat";
import type { ReasoningMode } from "@/shared/ipc/dto";

import { ANSWER_RESERVE } from "./reasoningModes";

export const CONTEXT_DEBOUNCE_MS = 400;

export type ContextView = {
  /** Last numbers received, possibly for an older text, branch or model. */
  info: ContextInfo | null;
  /** `info` was counted for exactly the current draft, branch, model and mode. */
  current: boolean;
};

/**
 * Exact numbers from the server (`/apply-template` + `/tokenize` of the whole
 * request in Rust), refreshed after typing stops and whenever the branch or
 * the model changes (`key`), and for the reasoning mode: the template differs
 * per mode. While a new count is pending the previous one is still shown, but
 * marked as not current: nothing is decided on it.
 */
export function useContextInfo(
  conversationId: number | null,
  draft: string,
  key: string,
  mode: ReasoningMode,
): ContextView {
  const requestKey = JSON.stringify([conversationId, draft, key, mode]);
  const [counted, setCounted] = useState<{ key: string; info: ContextInfo | null } | null>(null);
  useEffect(() => {
    let active = true;
    const timer = setTimeout(() => {
      void chatContext(conversationId, draft, mode).then((result) => {
        if (active) setCounted({ key: requestKey, info: result.ok ? result.value : null });
      });
    }, CONTEXT_DEBOUNCE_MS);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [conversationId, draft, mode, requestKey]);
  return { info: counted?.info ?? null, current: counted?.key === requestKey };
}

export type ContextLevel = "unknown" | "ok" | "notice" | "warning" | "full";

/** 75 % neutral notice, 90 % warning, "full" when the exact request reaches the limit. */
export function contextLevel(info: ContextInfo | null): { level: ContextLevel; used: number | null } {
  if (info?.limit == null || info.prompt === null) return { level: "unknown", used: null };
  const used = info.prompt;
  const share = used / info.limit;
  const level = share >= 1 ? "full" : share >= 0.9 ? "warning" : share >= 0.75 ? "notice" : "ok";
  return { level, used };
}

/** Sending is refused only on a current exact count; never on an old or missing one. */
export function contextBlocks(view: ContextView): boolean {
  return view.current && contextLevel(view.info).level === "full";
}

export function contextWarning(view: ContextView): string | null {
  const { level, used } = contextLevel(view.info);
  if (level === "full" && !view.current) return "Контекст почти заполнен. Проверяю, поместится ли сообщение…";
  const room = view.info?.limit != null && used !== null ? view.info.limit - used : null;
  // 2048 is the target room, not a ban: a short answer may still fit (Р6).
  if (level !== "full" && room !== null && room < ANSWER_RESERVE) {
    return `Мало места для ответа: осталось ${room.toLocaleString("ru-RU")} ток. Контекст почти заполнен, ответ может оборваться; начните новый чат, если нужен длинный ответ.`;
  }
  switch (level) {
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
