import { ArrowUp, Square } from "lucide-react";
import { useLayoutEffect, useRef } from "react";

import type { ContextInfo } from "@/shared/ipc/chat";
import { cn } from "@/shared/lib/cn";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/shared/ui/tooltip";

import { formatTokens } from "./format";
import { contextLevel, contextWarning } from "./useContextInfo";

const MAX_BYTES = 256 * 1024;

function ContextMeter({ info }: { info: ContextInfo | null }) {
  const { level, used } = contextLevel(info);
  if (info?.limit == null) {
    return <span className="text-meta text-muted-foreground">Контекст неизвестен</span>;
  }
  const limit = formatTokens(info.limit);
  const text = used === null ? `Контекст ${limit}` : `Контекст ${formatTokens(used)} / ${limit}`;
  const exact =
    used === null
      ? `Лимит ${info.limit.toLocaleString("ru-RU")} токенов (данные сервера). Заполнение сейчас не посчитано.`
      : `${used.toLocaleString("ru-RU")} из ${info.limit.toLocaleString("ru-RU")} токенов по данным сервера` +
        (info.draft ? "; шаблон чата добавит ещё несколько токенов" : "");
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          tabIndex={0}
          className={cn(
            "rounded-md px-1 text-meta tabular-nums outline-none",
            level === "warning" || level === "full" ? "text-warning" : "text-muted-foreground",
          )}
        >
          {text}
        </span>
      </TooltipTrigger>
      <TooltipContent>{exact}</TooltipContent>
    </Tooltip>
  );
}

export function Composer({
  value,
  onChange,
  onSend,
  onStop,
  generating,
  disabledReason,
  context,
}: {
  value: string;
  onChange: (value: string) => void;
  onSend: () => void;
  onStop: () => void;
  /** A reply is being generated (in this chat or another one). */
  generating: boolean;
  /** Why sending is not possible now, shown above the field. */
  disabledReason: string | null;
  context: ContextInfo | null;
}) {
  const field = useRef<HTMLTextAreaElement>(null);
  const tooLong = new TextEncoder().encode(value).length > MAX_BYTES;
  const full = contextLevel(context).level === "full";
  const canSend = !generating && disabledReason === null && value.trim() !== "" && !tooLong && !full;

  // Grows with the text up to the CSS max height.
  useLayoutEffect(() => {
    const el = field.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);

  const warning = tooLong ? "Сообщение длиннее 256 КиБ." : contextWarning(context);

  return (
    <div className="mx-auto grid w-full max-w-3xl gap-1.5 px-4 pb-3 wide:px-6">
      {(disabledReason ?? warning) && (
        <p
          className={cn("text-caption", disabledReason ? "text-muted-foreground" : "text-warning")}
          role="status"
        >
          {disabledReason ?? warning}
        </p>
      )}
      <div className="grid gap-1 rounded-lg border border-input bg-background px-3 pt-2 pb-2 focus-within:border-ring">
        <textarea
          ref={field}
          aria-label="Сообщение"
          placeholder="Напишите сообщение…"
          rows={1}
          value={value}
          onChange={(e) => {
            onChange(e.target.value);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              if (canSend) onSend();
            }
            if (e.key === "Escape" && generating) onStop();
          }}
          className="max-h-60 min-h-6 w-full resize-none bg-transparent outline-none placeholder:text-muted-foreground"
        />
        <div className="flex items-center justify-between gap-2">
          <ContextMeter info={context} />
          {generating ? (
            <button
              type="button"
              aria-label="Остановить генерацию"
              title="Остановить (Esc)"
              onClick={onStop}
              className="flex size-8 items-center justify-center rounded-full bg-primary text-primary-foreground outline-none hover:bg-primary/88"
            >
              <Square className="size-3.5 fill-current" strokeWidth={1.75} aria-hidden />
            </button>
          ) : (
            <button
              type="button"
              aria-label="Отправить"
              title="Отправить (Enter)"
              disabled={!canSend}
              onClick={onSend}
              className="flex size-8 items-center justify-center rounded-full bg-primary text-primary-foreground outline-none hover:bg-primary/88 disabled:opacity-40"
            >
              <ArrowUp className="size-4" strokeWidth={1.75} aria-hidden />
            </button>
          )}
        </div>
      </div>
      <p className="text-center text-meta text-muted-foreground">
        Локальная генерация · Без облачных сервисов
      </p>
    </div>
  );
}
