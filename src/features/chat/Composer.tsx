import { ArrowUp, Brain, Check, Square } from "lucide-react";
import { useLayoutEffect, useRef } from "react";

import type { ReasoningMode } from "@/shared/ipc/dto";
import { cn } from "@/shared/lib/cn";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/shared/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/shared/ui/tooltip";

import { formatTokens } from "./format";
import { REASONING_MODE_INFO, unlimitedReasoningWarning } from "./reasoningModes";
import { contextBlocks, contextLevel, type ContextView, contextWarning } from "./useContextInfo";

const MAX_BYTES = 256 * 1024;

function ContextMeter({ view }: { view: ContextView }) {
  const { info, current } = view;
  const { level, used } = contextLevel(info);
  if (info?.limit == null) {
    return <span className="text-meta text-muted-foreground">Контекст неизвестен</span>;
  }
  const limit = formatTokens(info.limit);
  const text = used === null ? `Контекст ${limit}` : `Контекст ${formatTokens(used)} / ${limit}`;
  const exact =
    used === null
      ? `Лимит ${info.limit.toLocaleString("ru-RU")} токенов (данные сервера). Заполнение сейчас не посчитано.`
      : `${used.toLocaleString("ru-RU")} из ${info.limit.toLocaleString("ru-RU")} токенов: точный подсчёт сервера для запроса вместе с набранным сообщением` +
        (current ? "" : ". Обновляется…");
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

function ModeSwitcher({
  modes,
  mode,
  onChange,
  disabled,
}: {
  modes: readonly ReasoningMode[];
  mode: ReasoningMode;
  onChange: (mode: ReasoningMode) => void;
  disabled: boolean;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild disabled={disabled}>
        <button
          type="button"
          aria-label={`Режим рассуждений: ${REASONING_MODE_INFO[mode].label}`}
          title={disabled ? "Режим меняется после окончания генерации" : "Режим рассуждений"}
          className="flex h-7 items-center gap-1.5 rounded-md px-1.5 text-meta text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50 disabled:hover:bg-transparent"
        >
          <Brain className="size-3.5" strokeWidth={1.75} aria-hidden />
          {REASONING_MODE_INFO[mode].label}
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="min-w-64">
        {modes.map((m) => (
          <DropdownMenuItem
            key={m}
            onSelect={() => {
              onChange(m);
            }}
          >
            <Check className={cn(m !== mode && "invisible")} strokeWidth={1.75} aria-hidden />
            <span>
              {REASONING_MODE_INFO[m].label}
              <span className="text-muted-foreground"> — {REASONING_MODE_INFO[m].hint}</span>
            </span>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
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
  mode,
  onModeChange,
  consentShown = false,
}: {
  value: string;
  onChange: (value: string) => void;
  onSend: () => void;
  onStop: () => void;
  /** A reply is being generated (in this chat or another one). */
  generating: boolean;
  /** Why sending is not possible now, shown above the field. */
  disabledReason: string | null;
  context: ContextView;
  mode: ReasoningMode;
  onModeChange: (mode: ReasoningMode) => void;
  /** The consent line for unlimited reasoning is shown above: no early warning. */
  consentShown?: boolean;
}) {
  // Only modes the server's template accepts; none: no switcher (as in v0.3.0).
  const modes = context.info?.reasoning?.modes ?? [];
  const field = useRef<HTMLTextAreaElement>(null);
  const tooLong = new TextEncoder().encode(value).length > MAX_BYTES;
  const full = contextBlocks(context);
  const canSend = !generating && disabledReason === null && value.trim() !== "" && !tooLong && !full;

  // Grows with the text up to the CSS max height.
  useLayoutEffect(() => {
    const el = field.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);

  const warning = tooLong
    ? "Сообщение длиннее 256 КиБ."
    : (contextWarning(context) ??
      (context.current && !consentShown ? unlimitedReasoningWarning(context.info, mode) : null));

  return (
    <div className="mx-auto grid w-full max-w-chat gap-1.5 px-4 pb-3 wide:px-6">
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
          <div className="flex min-w-0 items-center gap-1">
            {modes.length > 0 && (
              <ModeSwitcher modes={modes} mode={mode} onChange={onModeChange} disabled={generating} />
            )}
            <ContextMeter view={context} />
          </div>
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
