import { describe, expect, it } from "vitest";

import type { ConversationSummary, Message } from "@/shared/ipc/chat";
import contract from "@/shared/ipc/contract.fixture.json";

import { formatTokens, groupByDate, replyDetails, replyNotice } from "./format";

const chat = (id: number, updatedAt: string): ConversationSummary => ({
  id,
  title: `chat ${id}`,
  titleIsAuto: true,
  reasoningMode: null,
  createdAt: updatedAt,
  updatedAt,
});

describe("chat format", () => {
  it("formats token counts compactly", () => {
    expect(formatTokens(812)).toBe("812");
    expect(formatTokens(3174)).toBe("3.1K");
    expect(formatTokens(16384)).toBe("16K");
  });

  it("groups history by local calendar day", () => {
    const now = new Date(2026, 11, 16, 10, 0);
    const at = (days: number, hour = 9) => new Date(2026, 11, 16 - days, hour).toISOString();
    const groups = groupByDate([chat(1, at(0)), chat(2, at(1, 23)), chat(3, at(6)), chat(4, at(30))], now);
    expect(groups.map((g) => [g.label, g.items.map((i) => i.id)])).toEqual([
      ["Сегодня", [1]],
      ["Вчера", [2]],
      ["7 дней", [3]],
      ["Ранее", [4]],
    ]);
  });

  const stored = contract.chatFinished.message as Message;

  it("lists only the reply details that exist", () => {
    expect(replyDetails(stored, "Обычный")).toEqual([
      "Первый токен — 0,2 с",
      "Начало ответа — 1,5 с",
      "Режим — Обычный",
      "Рассуждение — 1,2 с",
      "Лимит рассуждения — 6\u00a0058 ток.",
      "Генерация — 51,5 ток/с",
      "Обработка запроса — 611 ток/с (из кеша 0 ток.)",
      "Контекст — 122 / 8\u00a0192",
    ]);
    // A reply stored by v0.3.0 (migration 0004 leaves the new columns NULL):
    // only what v0.3.0 recorded, nothing made up.
    const v030: Message = {
      ...stored,
      ttftMs: null,
      answerMs: null,
      promptTps: null,
      promptMs: null,
      promptN: null,
      draftN: null,
      draftAccepted: null,
      reasoningMode: null,
      reasoningBudget: null,
    };
    expect(replyDetails(v030, null)).toEqual([
      "Рассуждение — 1,2 с",
      "Генерация — 51,5 ток/с",
      "Контекст — 122 / 8\u00a0192",
    ]);
    // No numbers at all (failed before the first token): no «i».
    expect(replyDetails({ ...v030, reasoningMs: null, decodeTps: null, usage: null }, null)).toEqual([]);
    expect(replyDetails({ ...stored, draftN: 40, draftAccepted: 30 }, null)).toContain("MTP — принято 75 %");
  });

  it("says the context is full only when the numbers show it", () => {
    const cut = { ...stored, finishReason: "length" };
    expect(
      replyNotice({ ...cut, usage: { promptTokens: 6000, completionTokens: 2192, cachedTokens: 0 } }),
    ).toMatch(/^Контекст заполнен/);
    expect(replyNotice(cut)).toMatch(/^Ответ обрезан/);
  });
});
