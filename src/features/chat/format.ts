import type { ConversationSummary, Message } from "@/shared/ipc/chat";

/** "3.1K", "16K", "812". */
export function formatTokens(tokens: number): string {
  if (tokens < 1000) return String(tokens);
  const thousands = tokens / 1024;
  return `${thousands >= 10 ? Math.round(thousands) : thousands.toLocaleString("en-US", { maximumFractionDigits: 1 })}K`;
}

export type HistoryGroup = { label: string; items: ConversationSummary[] };

const DAY_MS = 24 * 60 * 60 * 1000;

/** Сегодня / Вчера / 7 дней / Ранее, by the local calendar day. */
export function groupByDate(items: readonly ConversationSummary[], now: Date): HistoryGroup[] {
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const groups: HistoryGroup[] = [
    { label: "Сегодня", items: [] },
    { label: "Вчера", items: [] },
    { label: "7 дней", items: [] },
    { label: "Ранее", items: [] },
  ];
  for (const item of items) {
    const time = Date.parse(item.updatedAt);
    const index =
      time >= startOfToday
        ? 0
        : time >= startOfToday - DAY_MS
          ? 1
          : time >= startOfToday - 7 * DAY_MS
            ? 2
            : 3;
    groups[index]?.items.push(item);
  }
  return groups.filter((group) => group.items.length > 0);
}

/** One line under a reply: model, tokens and speed reported by the server. */
export function replyMeta(message: Message): string {
  const parts: string[] = [];
  if (message.modelLabel) parts.push(message.modelLabel);
  if (message.usage) parts.push(`${message.usage.completionTokens} токенов`);
  if (message.decodeTps !== null) {
    parts.push(`${message.decodeTps.toLocaleString("ru-RU", { maximumFractionDigits: 1 })} ток/с`);
  }
  return parts.join(" · ");
}

/** Why a reply ended, when it is not a normal end. */
export function replyNotice(message: Message): string | null {
  switch (message.status) {
    case "cancelled":
      return message.content ? "Остановлено. Полученный текст сохранён." : "Остановлено до начала ответа.";
    case "interrupted":
      return message.errorCode === "RUNTIME_STOPPED"
        ? "Прервано: модель остановлена. Полученный текст сохранён."
        : "Прервано: приложение было закрыто во время ответа.";
    case "error":
      return null;
    case "complete":
      return message.finishReason === "length"
        ? "Ответ обрезан: достигнут лимит контекста или токенов."
        : null;
    case "streaming":
      return null;
  }
}

/** Seconds of reasoning, "12 с". */
export function formatSeconds(ms: number): string {
  return `${Math.max(1, Math.round(ms / 1000))} с`;
}
