import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { Message } from "@/shared/ipc/chat";
import contract from "@/shared/ipc/contract.fixture.json";
import { TooltipProvider } from "@/shared/ui/tooltip";

import type { MessageActions } from "./MessageItem";
import { MessageList } from "./MessageList";

// Counts how often each reply's Markdown renders (the expensive part).
const renders = new Map<string, number>();
vi.mock("./Markdown", () => ({
  Markdown: ({ text }: { text: string }) => {
    renders.set(text, (renders.get(text) ?? 0) + 1);
    return <div data-testid="markdown">{text}</div>;
  },
}));

const finished = contract.chatFinished.message as Message;
const actions: MessageActions = {
  onOpenLink: vi.fn(),
  onSelectVersion: vi.fn(),
  onRegenerate: vi.fn(),
  onEdit: vi.fn(),
  contextFull: { onNewChat: vi.fn(), onRetryFast: null, switchProfile: null },
};

function list(streamingText: string) {
  const streaming: Message = {
    ...finished,
    id: 13,
    parentId: 12,
    content: streamingText,
    status: "streaming",
  };
  return [finished, streaming];
}

describe("MessageList while a reply streams", () => {
  it("re-renders only the reply being generated", async () => {
    const messages = list("Первая");
    const view = (items: Message[]) => (
      <TooltipProvider>
        <MessageList
          messages={items}
          hasEarlier={false}
          onLoadEarlier={vi.fn()}
          streamingId={13}
          locked
          focusMessageId={null}
          actions={actions}
        />
      </TooltipProvider>
    );
    const { rerender } = render(view(messages));
    // Wait for the lazily loaded renderer of both replies (until then the raw text is shown).
    await waitFor(() => {
      expect(screen.getAllByTestId("markdown")).toHaveLength(2);
    });
    const before = renders.get(finished.content) ?? 0;
    expect(before).toBeGreaterThan(0);
    // New deltas: a new array with the same finished message object.
    for (const text of ["Первая строка", "Первая строка ответа", "Первая строка ответа."]) {
      rerender(view([messages[0] as Message, ...list(text).slice(1)]));
      expect((await screen.findByText(text)).dataset.testid).toBe("markdown");
    }
    expect(renders.get(finished.content)).toBe(before);
  });
});
