import { ChevronLeft, ChevronRight, ChevronDown, Info, Pencil, RotateCcw, TriangleAlert } from "lucide-react";
import { lazy, memo, Suspense, useState } from "react";
import { Collapsible as CollapsiblePrimitive } from "radix-ui";

import type { Message } from "@/shared/ipc/chat";
import { cn } from "@/shared/lib/cn";
import { Button } from "@/shared/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/shared/ui/popover";

import { contextFilled, formatSeconds, replyDetails, replyMeta, replyNotice } from "./format";
import { CopyButton } from "./CopyButton";
import type { OpenLink } from "./Markdown";
import { REASONING_MODE_INFO } from "./reasoningModes";

export type MessageActions = {
  onOpenLink: OpenLink;
  onSelectVersion: (messageId: number) => void;
  onRegenerate: (assistantMessageId: number) => void;
  onEdit: (userMessageId: number, text: string) => void;
  /** What a reply that filled the context offers (Р7). */
  contextFull: {
    onNewChat: () => void;
    /** `null` when the server has no modes. */
    onRetryFast: ((assistantMessageId: number) => void) | null;
    /** `null` when no profile has a larger context. */
    switchProfile: { label: string; busy: boolean; run: () => void } | null;
  };
};

/**
 * Markdown, GFM and highlighting are a separate chunk (plan, section 7): the
 * first paint does not wait for them. Until it loads, the text is shown as is.
 */
const Markdown = lazy(() => import("./Markdown").then((m) => ({ default: m.Markdown })));

function ReplyText({ text, onOpenLink }: { text: string; onOpenLink: OpenLink }) {
  return (
    <Suspense fallback={<div className="whitespace-pre-wrap select-text">{text}</div>}>
      <Markdown text={text} onOpenLink={onOpenLink} />
    </Suspense>
  );
}

const ICON = { className: "size-3.5", strokeWidth: 1.75, "aria-hidden": true } as const;

function IconButton({
  label,
  onClick,
  disabled,
  children,
}: {
  label: string;
  onClick: () => void;
  disabled?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={onClick}
      className="flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground disabled:pointer-events-none disabled:opacity-40"
    >
      {children}
    </button>
  );
}

function Versions({
  message,
  onSelect,
  disabled,
}: {
  message: Message;
  onSelect: (id: number) => void;
  disabled: boolean;
}) {
  if (message.versionCount < 2) return null;
  return (
    <span className="flex items-center text-meta text-muted-foreground tabular-nums">
      <IconButton
        label="Предыдущая версия"
        disabled={disabled || message.prevVersionId === null}
        onClick={() => {
          if (message.prevVersionId !== null) onSelect(message.prevVersionId);
        }}
      >
        <ChevronLeft {...ICON} />
      </IconButton>
      <span aria-label={`Версия ${message.version} из ${message.versionCount}`}>
        {message.version}/{message.versionCount}
      </span>
      <IconButton
        label="Следующая версия"
        disabled={disabled || message.nextVersionId === null}
        onClick={() => {
          if (message.nextVersionId !== null) onSelect(message.nextVersionId);
        }}
      >
        <ChevronRight {...ICON} />
      </IconButton>
    </span>
  );
}

/** Reasoning of the model, closed by default and never mixed with the answer. */
function Reasoning({ message, streaming }: { message: Message; streaming: boolean }) {
  const thinking = streaming && message.content === "";
  const label = thinking
    ? "Рассуждает…"
    : message.reasoningMs !== null
      ? `Рассуждение · ${formatSeconds(message.reasoningMs)}`
      : "Рассуждение";
  return (
    <CollapsiblePrimitive.Root className="mb-2">
      <CollapsiblePrimitive.Trigger className="group flex h-7 items-center gap-1 rounded-md px-1.5 text-caption text-muted-foreground outline-none hover:bg-muted hover:text-foreground">
        <ChevronDown
          className="size-3.5 -rotate-90 transition-transform duration-100 group-data-[state=open]:rotate-0"
          strokeWidth={1.75}
          aria-hidden
        />
        <span aria-live={streaming ? "polite" : undefined}>{label}</span>
      </CollapsiblePrimitive.Trigger>
      <CollapsiblePrimitive.Content className="mt-1 border-l-2 pl-3 text-caption whitespace-pre-wrap text-muted-foreground select-text">
        {message.reasoning}
      </CollapsiblePrimitive.Content>
    </CollapsiblePrimitive.Root>
  );
}

function EditBox({
  initial,
  onSave,
  onCancel,
}: {
  initial: string;
  onSave: (text: string) => void;
  onCancel: () => void;
}) {
  const [text, setText] = useState(initial);
  return (
    <div className="grid gap-2">
      <textarea
        aria-label="Изменить сообщение"
        autoFocus
        value={text}
        onChange={(e) => {
          setText(e.target.value);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") onCancel();
          if (e.key === "Enter" && !e.shiftKey && text.trim()) {
            e.preventDefault();
            onSave(text);
          }
        }}
        rows={Math.min(12, Math.max(2, text.split("\n").length))}
        className="w-full resize-y rounded-lg border border-input bg-background px-3 py-2 outline-none focus-visible:outline-2"
      />
      <div className="flex justify-end gap-2">
        <Button variant="ghost" size="sm" onClick={onCancel}>
          Отмена
        </Button>
        <Button
          size="sm"
          disabled={!text.trim()}
          onClick={() => {
            onSave(text);
          }}
        >
          Отправить
        </Button>
      </div>
    </div>
  );
}

function ReplyDetails({ message }: { message: Message }) {
  const lines = replyDetails(
    message,
    message.reasoningMode ? REASONING_MODE_INFO[message.reasoningMode].label : null,
  );
  if (lines.length === 0) return null;
  // A panel in the theme's own colours (not the inverted tooltip), opened by
  // click or keyboard; the text can be selected and copied.
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label="Подробности ответа"
          title="Подробности ответа"
          className="flex size-7 items-center justify-center rounded-md outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring data-[state=open]:bg-muted data-[state=open]:text-foreground"
        >
          <Info {...ICON} />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-auto max-w-80 px-3 py-2">
        <ul
          aria-label="Подробности ответа"
          className="grid gap-0.5 text-caption text-foreground tabular-nums select-text"
        >
          {lines.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      </PopoverContent>
    </Popover>
  );
}

function ContextFullActions({
  message,
  locked,
  actions,
}: {
  message: Message;
  locked: boolean;
  actions: MessageActions["contextFull"];
}) {
  const { onRetryFast, switchProfile } = actions;
  return (
    <div className="flex flex-wrap gap-2">
      <Button size="sm" variant="outline" onClick={actions.onNewChat}>
        Новый чат
      </Button>
      {onRetryFast && message.reasoningMode !== "fast" && (
        <Button
          size="sm"
          variant="outline"
          disabled={locked}
          onClick={() => {
            onRetryFast(message.id);
          }}
        >
          Повторить в режиме «Быстрый»
        </Button>
      )}
      {switchProfile && (
        <Button
          size="sm"
          variant="outline"
          disabled={locked || switchProfile.busy}
          aria-busy={switchProfile.busy}
          onClick={switchProfile.run}
        >
          {switchProfile.busy ? "Переключение профиля…" : switchProfile.label}
        </Button>
      )}
    </div>
  );
}

function MessageItemImpl({
  message,
  streaming,
  locked,
  highlighted,
  actions,
}: {
  message: Message;
  /** This reply is being generated now. */
  streaming: boolean;
  /** A generation is running: no edits, versions or regenerations. */
  locked: boolean;
  highlighted: boolean;
  actions: MessageActions;
}) {
  const [editing, setEditing] = useState(false);

  if (message.role === "user") {
    return (
      <div
        data-message-id={message.id}
        className={cn("group flex flex-col items-end gap-1", highlighted && "message-highlight")}
      >
        {editing ? (
          <div className="w-full max-w-[85%]">
            <EditBox
              initial={message.content}
              onCancel={() => {
                setEditing(false);
              }}
              onSave={(text) => {
                setEditing(false);
                actions.onEdit(message.id, text);
              }}
            />
          </div>
        ) : (
          <div className="max-w-[85%] rounded-lg bg-muted px-3 py-2 whitespace-pre-wrap select-text">
            {message.content}
          </div>
        )}
        {!editing && (
          <div className="flex items-center gap-0.5 opacity-0 transition-opacity duration-100 group-focus-within:opacity-100 group-hover:opacity-100">
            <Versions message={message} onSelect={actions.onSelectVersion} disabled={locked} />
            <CopyButton text={message.content} label="Копировать сообщение" />
            <IconButton
              label="Изменить сообщение"
              disabled={locked}
              onClick={() => {
                setEditing(true);
              }}
            >
              <Pencil {...ICON} />
            </IconButton>
          </div>
        )}
      </div>
    );
  }

  const notice = replyNotice(message);
  const meta = replyMeta(message);
  return (
    <div data-message-id={message.id} className={cn("group grid gap-1", highlighted && "message-highlight")}>
      {message.reasoning && <Reasoning message={message} streaming={streaming} />}
      {streaming && message.content === "" && !message.reasoning && (
        <p className="text-caption text-muted-foreground" aria-live="polite">
          Обработка запроса…
        </p>
      )}
      {message.content && <ReplyText text={message.content} onOpenLink={actions.onOpenLink} />}
      {message.status === "error" && (
        <p className="flex items-start gap-1.5 text-caption text-destructive">
          <TriangleAlert className="mt-0.5 size-3.5 shrink-0" strokeWidth={1.75} aria-hidden />
          <span>
            Ответ не получен полностью{message.errorCode ? ` (${message.errorCode})` : ""}. Не входит в
            контекст модели.
          </span>
        </p>
      )}
      {notice && <p className="text-caption text-muted-foreground">{notice}</p>}
      {!streaming && contextFilled(message) && (
        <ContextFullActions message={message} locked={locked} actions={actions.contextFull} />
      )}
      {!streaming && (
        <div className="flex flex-wrap items-center gap-0.5 text-meta text-muted-foreground">
          <Versions message={message} onSelect={actions.onSelectVersion} disabled={locked} />
          {message.content && <CopyButton text={message.content} label="Копировать ответ" />}
          <IconButton
            label="Повторить ответ"
            disabled={locked}
            onClick={() => {
              actions.onRegenerate(message.id);
            }}
          >
            <RotateCcw {...ICON} />
          </IconButton>
          {meta && <span className="ml-1 truncate tabular-nums">{meta}</span>}
          <ReplyDetails message={message} />
        </div>
      )}
    </div>
  );
}

/** Finished messages keep their element and Markdown while a reply streams. */
export const MessageItem = memo(MessageItemImpl);
