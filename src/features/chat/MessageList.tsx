import { ArrowDown } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";

import type { Message } from "@/shared/ipc/chat";
import { Button } from "@/shared/ui/button";

import { type MessageActions, MessageItem } from "./MessageItem";

/** Within this distance of the end the view follows new text. */
const BOTTOM_THRESHOLD_PX = 48;

export function MessageList({
  messages,
  hasEarlier,
  onLoadEarlier,
  streamingId,
  locked,
  focusMessageId,
  actions,
}: {
  messages: readonly Message[];
  hasEarlier: boolean;
  onLoadEarlier: () => void;
  streamingId: number | null;
  locked: boolean;
  focusMessageId: number | null;
  actions: MessageActions;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  const [showJump, setShowJump] = useState(false);
  const focused = useRef<number | null>(null);

  // Follow the end only while the user is there; never pull them back down.
  // Content grows without new messages too (streaming, highlighting, rows
  // with `content-visibility` getting their real height), so watch its size.
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = scroller.current;
    const inner = content.current;
    if (!el || !inner) return;
    const observer = new ResizeObserver(() => {
      if (atBottom.current) el.scrollTop = el.scrollHeight;
    });
    observer.observe(inner);
    return () => {
      observer.disconnect();
    };
  }, []);

  // Earlier messages are added above: keep what the user is reading in place.
  const firstId = messages[0]?.id ?? null;
  const shown = useRef<{ firstId: number | null; height: number }>({ firstId, height: 0 });
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    // A search hit is scrolled to by the effect below, after this one.
    if (atBottom.current) {
      el.scrollTop = el.scrollHeight;
    } else if (shown.current.firstId !== firstId && shown.current.height > 0) {
      el.scrollTop += el.scrollHeight - shown.current.height;
    }
    shown.current = { firstId, height: el.scrollHeight };
  }, [messages, firstId]);

  // A search hit: scroll to it once.
  useEffect(() => {
    if (focusMessageId === null || focused.current === focusMessageId) return;
    const target = scroller.current?.querySelector(`[data-message-id="${focusMessageId}"]`);
    if (target) {
      focused.current = focusMessageId;
      target.scrollIntoView({ block: "center" });
    }
  }, [focusMessageId, messages]);

  return (
    <div className="relative min-h-0 flex-1">
      <div
        ref={scroller}
        onScroll={(e) => {
          const el = e.currentTarget;
          const bottom = el.scrollHeight - el.scrollTop - el.clientHeight <= BOTTOM_THRESHOLD_PX;
          atBottom.current = bottom;
          setShowJump(!bottom);
        }}
        className="h-full overflow-y-auto"
      >
        <div ref={content} className="mx-auto grid w-full max-w-chat gap-6 px-4 py-6 wide:px-6">
          {hasEarlier && (
            <div className="flex justify-center">
              <Button variant="ghost" size="sm" onClick={onLoadEarlier}>
                Загрузить более ранние сообщения
              </Button>
            </div>
          )}
          {messages.map((message) => (
            <div key={message.id} className="message-row">
              <MessageItem
                message={message}
                streaming={message.id === streamingId}
                locked={locked}
                highlighted={message.id === focusMessageId}
                actions={actions}
              />
            </div>
          ))}
        </div>
      </div>
      {showJump && (
        <Button
          variant="outline"
          size="sm"
          className="absolute bottom-3 left-1/2 -translate-x-1/2"
          onClick={() => {
            const el = scroller.current;
            if (el) el.scrollTop = el.scrollHeight;
          }}
        >
          <ArrowDown className="size-3.5" strokeWidth={1.75} aria-hidden />К последнему
        </Button>
      )}
    </div>
  );
}
