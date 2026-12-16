import { Ellipsis, Loader2, Pencil, Search, SquarePen, Trash2, X } from "lucide-react";
import { useMemo, useRef, useState } from "react";

import type { ConversationSummary } from "@/shared/ipc/chat";
import { cn } from "@/shared/lib/cn";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/shared/ui/dropdown-menu";

import { DeleteDialog } from "./ConversationDialogs";
import { groupByDate } from "./format";
import { useGeneration } from "./generationStore";
import type { UseConversations } from "./useConversations";

const ICON = { className: "size-4 shrink-0", strokeWidth: 1.75, "aria-hidden": true } as const;

function RenameField({ title, onDone }: { title: string; onDone: (title: string | null) => void }) {
  const [value, setValue] = useState(title);
  return (
    <input
      aria-label="Название чата"
      autoFocus
      value={value}
      maxLength={200}
      onChange={(e) => {
        setValue(e.target.value);
      }}
      onBlur={() => {
        onDone(value.trim() ? value.trim() : null);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") onDone(value.trim() ? value.trim() : null);
        if (e.key === "Escape") onDone(null);
      }}
      className="h-7 w-full min-w-0 rounded-md border border-input bg-background px-1.5 text-body outline-none"
    />
  );
}

function HistoryItem({
  item,
  active,
  generating,
  onOpen,
  history,
  onDeleted,
}: {
  item: ConversationSummary;
  active: boolean;
  generating: boolean;
  onOpen: () => void;
  history: UseConversations;
  onDeleted: () => void;
}) {
  const [renaming, setRenaming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  if (renaming) {
    return (
      <li className="px-1 py-0.5">
        <RenameField
          title={item.title}
          onDone={(title) => {
            setRenaming(false);
            if (title !== null && title !== item.title) void history.rename(item.id, title);
          }}
        />
      </li>
    );
  }
  return (
    <li className="group relative">
      <button
        type="button"
        aria-current={active ? "page" : undefined}
        onClick={onOpen}
        onDoubleClick={() => {
          setRenaming(true);
        }}
        title={item.title}
        className={cn(
          "flex min-h-8 w-full items-center gap-2 rounded-md py-1 pr-8 pl-2 text-left text-foreground/85 outline-none hover:bg-muted hover:text-foreground",
          active && "bg-muted font-semibold text-foreground",
        )}
      >
        <span className="min-w-0 flex-1 truncate">{item.title}</span>
        {generating && (
          <Loader2
            className="size-3.5 shrink-0 animate-spin text-muted-foreground"
            strokeWidth={1.75}
            aria-label="Идёт генерация"
          />
        )}
      </button>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button
            type="button"
            aria-label={`Действия: ${item.title}`}
            className="absolute top-1/2 right-1 flex size-6 -translate-y-1/2 items-center justify-center rounded-md text-muted-foreground opacity-0 outline-none group-focus-within:opacity-100 group-hover:opacity-100 hover:text-foreground focus-visible:opacity-100 data-[state=open]:opacity-100"
          >
            <Ellipsis className="size-3.5" strokeWidth={1.75} aria-hidden />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start">
          <DropdownMenuItem
            onSelect={() => {
              setRenaming(true);
            }}
          >
            <Pencil strokeWidth={1.75} aria-hidden />
            Переименовать
          </DropdownMenuItem>
          <DropdownMenuItem
            destructive
            disabled={generating}
            onSelect={() => {
              setDeleting(true);
            }}
          >
            <Trash2 strokeWidth={1.75} aria-hidden />
            Удалить
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <DeleteDialog
        title={item.title}
        open={deleting}
        onOpenChange={setDeleting}
        onDelete={async () => {
          const error = await history.remove(item.id);
          if (!error && active) onDeleted();
          return error;
        }}
      />
    </li>
  );
}

/** «Новый чат», «Поиск чатов» and the history under them (expanded sidebar). */
export function ChatHistory({
  history,
  currentId,
  chatPageOpen,
  collapsed,
  onExpand,
  onNewChat,
  onOpen,
}: {
  history: UseConversations;
  currentId: number | null;
  chatPageOpen: boolean;
  collapsed: boolean;
  onExpand: () => void;
  onNewChat: () => void;
  onOpen: (conversationId: number, focusMessageId: number | null) => void;
}) {
  const generation = useGeneration();
  const busyId = generation.live?.conversationId ?? generation.detached?.conversationId ?? null;
  const searchField = useRef<HTMLInputElement>(null);
  const groups = useMemo(
    () => (history.history.status === "ready" ? groupByDate(history.history.items, new Date()) : []),
    [history.history],
  );

  const newChatButton = (
    <button
      type="button"
      onClick={onNewChat}
      aria-current={chatPageOpen && currentId === null ? "page" : undefined}
      aria-label={collapsed ? "Новый чат" : undefined}
      title={collapsed ? "Новый чат" : undefined}
      className={cn(
        "flex min-h-8 w-full items-center gap-2.5 rounded-md px-2 text-left text-foreground/85 outline-none hover:bg-muted hover:text-foreground",
        chatPageOpen && currentId === null && "bg-muted font-semibold text-foreground",
        collapsed && "justify-center px-0",
      )}
    >
      <SquarePen {...ICON} />
      {!collapsed && <span className="flex-1 truncate">Новый чат</span>}
    </button>
  );

  if (collapsed) {
    return (
      <div className="grid gap-0.5">
        {newChatButton}
        <button
          type="button"
          aria-label="Поиск чатов"
          title="Поиск чатов"
          onClick={onExpand}
          className="flex min-h-8 w-full items-center justify-center rounded-md text-foreground/85 outline-none hover:bg-muted hover:text-foreground"
        >
          <Search {...ICON} />
        </button>
      </div>
    );
  }

  const { search } = history;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-1">
      {newChatButton}
      <div className="relative flex items-center">
        <Search
          className="pointer-events-none absolute left-2 size-4 text-muted-foreground"
          strokeWidth={1.75}
          aria-hidden
        />
        <input
          ref={searchField}
          type="search"
          aria-label="Поиск чатов"
          placeholder="Поиск чатов"
          value={history.query}
          maxLength={200}
          onChange={(e) => {
            history.setQuery(e.target.value);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") history.setQuery("");
          }}
          className="h-8 w-full rounded-md bg-transparent pr-7 pl-8 outline-none placeholder:text-foreground/85 hover:bg-muted focus:bg-muted [&::-webkit-search-cancel-button]:hidden"
        />
        {history.query && (
          <button
            type="button"
            aria-label="Очистить поиск"
            onClick={() => {
              history.setQuery("");
              searchField.current?.focus();
            }}
            className="absolute right-1 flex size-6 items-center justify-center rounded-md text-muted-foreground outline-none hover:text-foreground"
          >
            <X className="size-3.5" strokeWidth={1.75} aria-hidden />
          </button>
        )}
      </div>

      <div className="-mx-1 mt-1 min-h-0 flex-1 overflow-y-auto px-1">
        {search.status !== "idle" ? (
          <div aria-live="polite">
            {search.status === "searching" && (
              <p className="px-2 py-1 text-caption text-muted-foreground">Поиск…</p>
            )}
            {search.status === "error" && (
              <p className="px-2 py-1 text-caption text-destructive">{search.error.message}</p>
            )}
            {search.status === "done" && search.hits.length === 0 && (
              <p className="px-2 py-1 text-caption text-muted-foreground">Ничего не найдено</p>
            )}
            {search.status === "done" && search.hits.length > 0 && (
              <ul className="grid grid-cols-1 gap-0.5">
                {search.hits.map((hit) => (
                  <li key={`${hit.conversationId}-${hit.messageId ?? "title"}`}>
                    <button
                      type="button"
                      onClick={() => {
                        onOpen(hit.conversationId, hit.messageId);
                      }}
                      className="grid w-full gap-0.5 rounded-md px-2 py-1.5 text-left outline-none hover:bg-muted"
                    >
                      <span className="truncate">{hit.title}</span>
                      {hit.snippet && (
                        <span className="line-clamp-2 text-meta text-muted-foreground">{hit.snippet}</span>
                      )}
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        ) : (
          <>
            {history.history.status === "error" && (
              <p className="px-2 py-1 text-caption text-destructive">{history.history.error.message}</p>
            )}
            {groups.map((group) => (
              <section key={group.label} aria-label={group.label} className="mb-3">
                <h2 className="px-2 pb-1 text-meta font-semibold text-muted-foreground">{group.label}</h2>
                <ul className="grid grid-cols-1 gap-0.5">
                  {group.items.map((item) => (
                    <HistoryItem
                      key={item.id}
                      item={item}
                      active={chatPageOpen && item.id === currentId}
                      generating={item.id === busyId}
                      onOpen={() => {
                        onOpen(item.id, null);
                      }}
                      history={history}
                      onDeleted={onNewChat}
                    />
                  ))}
                </ul>
              </section>
            ))}
            {history.history.status === "ready" && history.history.nextCursor !== null && (
              <button
                type="button"
                onClick={history.loadMore}
                className="w-full rounded-md px-2 py-1 text-left text-caption text-muted-foreground outline-none hover:bg-muted hover:text-foreground"
              >
                Показать ещё
              </button>
            )}
          </>
        )}
        {history.actionError && (
          <p className="px-2 py-1 text-caption text-destructive">{history.actionError.message}</p>
        )}
      </div>
    </div>
  );
}
