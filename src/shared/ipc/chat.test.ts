import { describe, expect, it } from "vitest";

import {
  parseActive,
  parseChatEvent,
  parseContextInfo,
  parseConversationPage,
  parseOpened,
  parseSearchHits,
} from "./chat";
import contract from "./contract.fixture.json";

describe("chat IPC contract (shared with Rust tests)", () => {
  it("parses history, search and an opened conversation", () => {
    expect(parseConversationPage(contract.chatConversationPage)).toEqual(contract.chatConversationPage);
    expect(parseSearchHits(contract.chatSearchHits)).toEqual(contract.chatSearchHits);
    expect(parseOpened(contract.chatOpened)).toEqual(contract.chatOpened);
  });

  it("parses every generation event", () => {
    for (const event of [
      contract.chatStarted,
      contract.chatDelta,
      contract.chatFinished,
      contract.chatFinishedError,
    ]) {
      expect(parseChatEvent(event)).toEqual(event);
    }
  });

  it("parses the active generation and context numbers", () => {
    expect(parseActive(contract.chatActive)).toEqual(contract.chatActive);
    expect(parseActive(null)).toBeNull();
    expect(parseActive({ requestId: 0 })).toBeUndefined();
    expect(parseContextInfo(contract.chatContext)).toEqual(contract.chatContext);
    const unknown = { limit: null, prompt: null, reasoning: null };
    expect(parseContextInfo(unknown)).toEqual(unknown);
    // Only known modes: a value the template would reject never reaches a request.
    expect(parseContextInfo({ ...unknown, reasoning: { modes: ["xhigh"], budget: true } })).toBeNull();
    expect(parseContextInfo({ ...unknown, reasoning: { modes: [] } })).toBeNull();
    // The v0.4.0 draft shape is not accepted.
    expect(parseContextInfo({ limit: 1, prompt: 1, reasoningModes: [] })).toBeNull();
    expect(parseContextInfo({ limit: 8192, prompt: -1 })).toBeNull();
    // The old shape (history and draft counted separately) is not accepted.
    expect(parseContextInfo({ limit: 8192, history: 82, draft: 5 })).toBeNull();
  });

  const reply = contract.chatFinished.message;
  it.each([
    { role: "system" },
    { status: "done" },
    { id: 0 },
    { content: null },
    { version: 1.5 },
    { decodeTps: "fast" },
    { usage: { promptTokens: -1, completionTokens: 0, cachedTokens: null } },
    { inContext: "yes" },
  ])("rejects a message with %j", (patch) => {
    expect(parseChatEvent({ ...contract.chatFinished, message: { ...reply, ...patch } })).toBeNull();
  });

  it("rejects unknown events and malformed deltas", () => {
    expect(parseChatEvent({ type: "progress", requestId: 4 })).toBeNull();
    expect(parseChatEvent({ ...contract.chatDelta, seq: -1 })).toBeNull();
    expect(parseChatEvent({ ...contract.chatDelta, content: 5 })).toBeNull();
  });

  it("keeps a terminal event with an unreadable error, so the reply never hangs", () => {
    const event = parseChatEvent({ ...contract.chatFinished, error: { code: 1 } });
    expect(event?.type === "finished" && event.error?.code).toBe("IPC_FAILURE");
  });
});
