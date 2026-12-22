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
      if (message.finishReason !== "length") return null;
      return contextFilled(message)
        ? "Контекст заполнен: ответ оборван. Полученный текст сохранён; для продолжения начните новый чат."
        : "Ответ обрезан: достигнут лимит контекста или токенов.";
    case "streaming":
      return null;
  }
}

/**
 * The app never limits the answer length, so a `length` end at the full window
 * means the context ran out (Р7). Checked by the numbers, not assumed: an
 * external server may have its own limit.
 */
function contextFilled(message: Message): boolean {
  if (message.usage === null || message.ctxSize === null) return false;
  return message.usage.promptTokens + message.usage.completionTokens >= message.ctxSize - 1;
}

const seconds = (ms: number) =>
  `${(ms / 1000).toLocaleString("ru-RU", { minimumFractionDigits: 1, maximumFractionDigits: 1 })} с`;
const count = (n: number) => n.toLocaleString("ru-RU");
const rate = (tps: number) =>
  `${tps.toLocaleString("ru-RU", { maximumFractionDigits: tps < 100 ? 1 : 0 })} ток/с`;

/**
 * Details behind «i» (plan, section 5.3): only values the reply has. Older
 * replies (before v0.4.0) and external servers may have none of them.
 */
export function replyDetails(message: Message, modeLabel: string | null): string[] {
  const lines: string[] = [];
  if (message.ttftMs !== null) lines.push(`Первый токен — ${seconds(message.ttftMs)}`);
  if (message.answerMs !== null && message.answerMs !== message.ttftMs) {
    lines.push(`Начало ответа — ${seconds(message.answerMs)}`);
  }
  if (modeLabel !== null) lines.push(`Режим — ${modeLabel}`);
  if (message.reasoningMs !== null) lines.push(`Рассуждение — ${seconds(message.reasoningMs)}`);
  if (message.reasoningBudget !== null) {
    lines.push(`Рассуждение ограничено ${count(message.reasoningBudget)} ток.`);
  }
  if (message.decodeTps !== null) lines.push(`Генерация — ${rate(message.decodeTps)}`);
  if (message.promptTps !== null) {
    const cached = message.usage?.cachedTokens;
    lines.push(
      `Обработка запроса — ${rate(message.promptTps)}` +
        (cached != null ? ` (из кеша ${count(cached)} ток.)` : ""),
    );
  }
  if (message.draftN !== null && message.draftN > 0 && message.draftAccepted !== null) {
    lines.push(`MTP — принято ${Math.round((message.draftAccepted / message.draftN) * 100)} %`);
  }
  if (message.usage !== null && message.ctxSize !== null) {
    const used = message.usage.promptTokens + message.usage.completionTokens;
    lines.push(`Контекст — ${count(used)} / ${count(message.ctxSize)}`);
  }
  return lines;
}

/** Seconds of reasoning, "12 с". */
export function formatSeconds(ms: number): string {
  return `${Math.max(1, Math.round(ms / 1000))} с`;
}
