import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { describe, expect, it, vi } from "vitest";

import type { Message } from "@/shared/ipc/chat";
import contract from "@/shared/ipc/contract.fixture.json";
import { TooltipProvider } from "@/shared/ui/tooltip";

import { type MessageActions, MessageItem } from "./MessageItem";

vi.mock("./Markdown", () => ({
  Markdown: ({ text }: { text: string }) => <div>{text}</div>,
}));

const stored = contract.chatFinished.message as Message;
// Ended by `length` with prompt + completion at the window: «Контекст заполнен» (Р7).
const filled: Message = {
  ...stored,
  finishReason: "length",
  reasoningMode: "deep",
  usage: { promptTokens: 6000, completionTokens: 2192, cachedTokens: 0 },
};

function actions(over: Partial<MessageActions["contextFull"]> = {}): MessageActions {
  return {
    onOpenLink: vi.fn(),
    onSelectVersion: vi.fn(),
    onRegenerate: vi.fn(),
    onEdit: vi.fn(),
    contextFull: { onNewChat: vi.fn(), onRetryFast: vi.fn(), switchProfile: null, ...over },
  };
}

function show(message: Message, a: MessageActions, locked = false) {
  render(
    <StrictMode>
      <TooltipProvider>
        <MessageItem message={message} streaming={false} locked={locked} highlighted={false} actions={a} />
      </TooltipProvider>
    </StrictMode>,
  );
}

describe("MessageItem", () => {
  it("offers a new chat, a fast retry and a larger profile when the context is full", async () => {
    const user = userEvent.setup();
    const run = vi.fn();
    const a = actions({ switchProfile: { label: "Переключить на профиль «Bonsai 16K»", busy: false, run } });
    show(filled, a);
    expect(screen.getByText(/^Контекст заполнен/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Новый чат" }));
    await user.click(screen.getByRole("button", { name: "Повторить в режиме «Быстрый»" }));
    await user.click(screen.getByRole("button", { name: "Переключить на профиль «Bonsai 16K»" }));
    expect(a.contextFull.onNewChat).toHaveBeenCalledTimes(1);
    expect(a.contextFull.onRetryFast).toHaveBeenCalledWith(filled.id);
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("blocks a second profile switch while one is running", () => {
    const run = vi.fn();
    show(
      filled,
      actions({ switchProfile: { label: "Переключить на профиль «Bonsai 16K»", busy: true, run } }),
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Переключение профиля…" });
    expect(button.disabled).toBe(true);
  });

  it("offers only what applies and nothing for an ordinary end", () => {
    show({ ...filled, reasoningMode: "fast" }, actions({ onRetryFast: vi.fn() }), true);
    expect(screen.getByRole("button", { name: "Новый чат" })).toBeTruthy();
    // Already «Быстрый»: no retry in the same mode; no larger profile.
    expect(screen.queryByRole("button", { name: /Повторить в режиме/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Переключить на профиль/ })).toBeNull();
  });

  it("shows no context actions when the reply ended normally", () => {
    show(stored, actions());
    expect(screen.queryByRole("button", { name: "Новый чат" })).toBeNull();
  });

  it("opens the reply details on click with the limit wording", async () => {
    const user = userEvent.setup();
    show(stored, actions());
    await user.click(screen.getByRole("button", { name: "Подробности ответа" }));
    const list = await screen.findByRole("list", { name: "Подробности ответа" });
    expect(list.textContent).toContain("Лимит рассуждения — 6\u00a0058 ток.");
    expect(list.textContent).not.toContain("ограничено");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("list", { name: "Подробности ответа" })).toBeNull();
  });

  it("keeps «i» for a v0.3.0 reply with what it recorded", () => {
    const v030: Message = {
      ...stored,
      ttftMs: null,
      answerMs: null,
      promptTps: null,
      promptMs: null,
      promptN: null,
      reasoningMode: null,
      reasoningBudget: null,
    };
    show(v030, actions());
    expect(screen.getByRole("button", { name: "Подробности ответа" })).toBeTruthy();
  });

  it("has no «i» without any numbers", () => {
    show(
      {
        ...stored,
        ttftMs: null,
        answerMs: null,
        promptTps: null,
        reasoningMode: null,
        reasoningBudget: null,
        reasoningMs: null,
        decodeTps: null,
        usage: null,
      },
      actions(),
    );
    expect(screen.queryByRole("button", { name: "Подробности ответа" })).toBeNull();
  });
});
