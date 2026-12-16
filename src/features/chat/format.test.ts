import { describe, expect, it } from "vitest";

import type { ConversationSummary } from "@/shared/ipc/chat";

import { formatTokens, groupByDate } from "./format";

const chat = (id: number, updatedAt: string): ConversationSummary => ({
  id,
  title: `chat ${id}`,
  titleIsAuto: true,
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
});
