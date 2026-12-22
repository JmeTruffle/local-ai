import { Boxes, Gauge, PanelLeft, Settings } from "lucide-react";
import type { ReactNode } from "react";

import type { ResourcesSnapshot } from "@/shared/ipc/resources";
import { cn } from "@/shared/lib/cn";
import { Popover, PopoverContent, PopoverTrigger } from "@/shared/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/shared/ui/tooltip";

import { statusLines } from "@/features/resources/format";
import { ResourcesPanel } from "@/features/resources/ResourcesPanel";

import { modelName, stateLine, stateTone } from "@/features/runtime/format";
import { StatusDot } from "@/features/runtime/StatusDot";
import type { UseRuntime } from "@/features/runtime/useRuntime";

export type Page = "chat" | "models" | "settings";

type NavProps = {
  icon: ReactNode;
  label: string;
  /** Extra state, e.g. "доступно обновление": in the tooltip and for screen readers. */
  note?: string | undefined;
  active?: boolean;
  collapsed: boolean;
  onClick: () => void;
  children?: ReactNode;
};

/** A sidebar button; icon-only with a tooltip when collapsed. */
function NavButton({ icon, label, note, active = false, collapsed, onClick, children }: NavProps) {
  const full = note ? `${label}, ${note}` : label;
  const button = (
    <button
      type="button"
      aria-current={active ? "page" : undefined}
      aria-label={collapsed ? full : undefined}
      onClick={onClick}
      className={cn(
        "flex min-h-8 w-full items-center gap-2.5 rounded-md px-2 text-left text-foreground/85 outline-none hover:bg-muted hover:text-foreground",
        active && "bg-muted font-semibold text-foreground",
        collapsed && "justify-center px-0",
      )}
    >
      {icon}
      {!collapsed && <span className="min-w-0 flex-1 truncate">{label}</span>}
      {children}
      {note && !collapsed && <span className="sr-only">, {note}</span>}
    </button>
  );
  if (!collapsed) return button;
  return (
    <Tooltip>
      <TooltipTrigger asChild>{button}</TooltipTrigger>
      <TooltipContent side="right">{full}</TooltipContent>
    </Tooltip>
  );
}

const ICON = { className: "size-4 shrink-0", strokeWidth: 1.75, "aria-hidden": true } as const;

/**
 * RAM and VRAM of the whole system (stage 4); a click opens «Ресурсы». Colour
 * only on a problem, always with the text. Nothing is shown before a sample.
 */
function ResourcesStatus({
  snapshot,
  collapsed,
}: {
  snapshot: ResourcesSnapshot | null;
  collapsed: boolean;
}) {
  const lines = statusLines(snapshot);
  if (lines.length === 0) return null;
  const summary = lines.map((l) => `${l.label} ${l.value}${l.low ? " (мало свободной)" : ""}`).join(", ");
  const low = lines.some((l) => l.low);
  const trigger = (
    <PopoverTrigger asChild>
      <button
        type="button"
        aria-label={`Ресурсы: ${summary}`}
        className={cn(
          "flex min-h-8 w-full items-center gap-2.5 rounded-md px-2 py-1 text-left outline-none hover:bg-muted",
          collapsed && "justify-center px-0",
        )}
      >
        <Gauge {...ICON} className={cn(ICON.className, low ? "text-warning" : "text-muted-foreground")} />
        {!collapsed && (
          <span className="grid min-w-0 text-meta tabular-nums">
            {lines.map((l) => (
              <span
                key={l.label}
                className={cn("truncate", l.low ? "text-warning" : "text-muted-foreground")}
              >
                {l.label} {l.value}
              </span>
            ))}
          </span>
        )}
      </button>
    </PopoverTrigger>
  );
  return (
    <Popover>
      {collapsed ? (
        <Tooltip>
          <TooltipTrigger asChild>{trigger}</TooltipTrigger>
          <TooltipContent side="right">{summary}</TooltipContent>
        </Tooltip>
      ) : (
        trigger
      )}
      <PopoverContent
        side="right"
        align="end"
        className="w-96 max-w-[calc(100vw-1rem)]"
        // Focus stays on the trigger: focusing the first hint would open its tooltip at once.
        onOpenAutoFocus={(e) => {
          e.preventDefault();
        }}
      >
        <ResourcesPanel snapshot={snapshot} />
      </PopoverContent>
    </Popover>
  );
}

/** Compact runtime state of the model. */
function RuntimeStatus({
  rt,
  elapsed,
  collapsed,
  onOpen,
}: {
  rt: UseRuntime;
  elapsed: number | null;
  collapsed: boolean;
  onOpen: () => void;
}) {
  const { view } = rt;
  if (view.status !== "ready") return null;
  const state = view.runtime.state;
  const line = stateLine(state, elapsed);
  const model = view.settings.install?.summary?.modelFile;
  const label = model ? `${modelName(model)}: ${line}` : line;
  const content = (
    <button
      type="button"
      onClick={onOpen}
      aria-label={collapsed ? `Модель: ${label}` : undefined}
      className={cn(
        "flex min-h-8 w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left outline-none hover:bg-muted",
        collapsed && "justify-center px-0",
      )}
    >
      <span className="flex size-4 shrink-0 items-center justify-center">
        <StatusDot tone={stateTone(state)} />
      </span>
      {!collapsed && (
        <span className="grid min-w-0">
          <span className="truncate text-caption tabular-nums">{line}</span>
          {model && <span className="truncate text-meta text-muted-foreground">{modelName(model)}</span>}
        </span>
      )}
    </button>
  );
  if (!collapsed) return content;
  return (
    <Tooltip>
      <TooltipTrigger asChild>{content}</TooltipTrigger>
      <TooltipContent side="right">{label}</TooltipContent>
    </Tooltip>
  );
}

export function Sidebar({
  page,
  onNavigate,
  collapsed,
  onToggle,
  rt,
  elapsed,
  updateAvailable,
  history,
  resources,
}: {
  resources: ResourcesSnapshot | null;
  /** Chat navigation and history (stage 3), between the header and the bottom block. */
  history: ReactNode;
  page: Page;
  onNavigate: (page: Page) => void;
  collapsed: boolean;
  onToggle: () => void;
  rt: UseRuntime;
  elapsed: number | null;
  updateAvailable: boolean;
}) {
  const toggleLabel = collapsed ? "Развернуть боковую панель (Ctrl+B)" : "Свернуть боковую панель (Ctrl+B)";
  return (
    <nav
      aria-label="Разделы"
      className={cn(
        "flex shrink-0 flex-col gap-1 border-r border-sidebar-border bg-sidebar p-2",
        collapsed ? "w-sidebar-collapsed" : "w-sidebar",
      )}
    >
      <div className={cn("flex h-9 items-center gap-2", collapsed ? "justify-center" : "pl-2")}>
        {!collapsed && <span className="flex-1 truncate font-semibold">Local AI</span>}
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              onClick={onToggle}
              aria-label={toggleLabel}
              aria-expanded={!collapsed}
              className="flex size-8 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground"
            >
              <PanelLeft {...ICON} />
            </button>
          </TooltipTrigger>
          <TooltipContent side="right">{toggleLabel}</TooltipContent>
        </Tooltip>
      </div>
      <div className="mt-2 flex min-h-0 flex-1 flex-col">{history}</div>
      <div className="grid gap-0.5 border-t border-sidebar-border pt-2">
        <RuntimeStatus
          rt={rt}
          elapsed={elapsed}
          collapsed={collapsed}
          onOpen={() => {
            onNavigate("models");
          }}
        />
        <ResourcesStatus snapshot={resources} collapsed={collapsed} />
        <NavButton
          icon={<Boxes {...ICON} />}
          label="Модели"
          active={page === "models"}
          collapsed={collapsed}
          onClick={() => {
            onNavigate("models");
          }}
        />
        <NavButton
          icon={
            <span className="relative flex">
              <Settings {...ICON} />
              {updateAvailable && collapsed && (
                <span className="absolute -top-0.5 -right-0.5 size-1.5 rounded-full bg-info" aria-hidden />
              )}
            </span>
          }
          label="Настройки"
          note={updateAvailable ? "доступно обновление" : undefined}
          active={page === "settings"}
          collapsed={collapsed}
          onClick={() => {
            onNavigate("settings");
          }}
        >
          {updateAvailable && !collapsed && <span className="size-1.5 rounded-full bg-info" aria-hidden />}
        </NavButton>
      </div>
    </nav>
  );
}
