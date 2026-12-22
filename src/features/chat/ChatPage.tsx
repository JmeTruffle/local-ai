import { Ellipsis, Pencil, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";

import { chatSetReasoningMode, openExternalUrl } from "@/shared/ipc/chat";
import type { IpcError, ReasoningMode } from "@/shared/ipc/dto";
import { Alert, AlertDescription } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/shared/ui/dropdown-menu";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/shared/ui/select";

import { isActive, stateLine, stateTone } from "@/features/runtime/format";
import { StatusDot } from "@/features/runtime/StatusDot";
import type { UseRuntime } from "@/features/runtime/useRuntime";

import { Composer } from "./Composer";
import { DeleteDialog, LinkDialog, RenameDialog } from "./ConversationDialogs";
import { generationStore, useGeneration } from "./generationStore";
import type { MessageActions } from "./MessageItem";
import { MessageList } from "./MessageList";
import { useContextInfo } from "./useContextInfo";
import { useConversation, withLive } from "./useConversation";
import type { UseConversations } from "./useConversations";

/** Unsent text per chat ("new" for a new one); kept while the app runs. */
const drafts = new Map<string, string>();

function ErrorLine({ error, onDismiss }: { error: IpcError; onDismiss: () => void }) {
  return (
    <div className="mx-auto w-full max-w-chat px-4 pb-2 wide:px-6">
      <Alert variant="destructive">
        <AlertDescription className="flex items-center justify-between gap-3">
          <span>{error.message}</span>
          <Button variant="ghost" size="sm" onClick={onDismiss}>
            Скрыть
          </Button>
        </AlertDescription>
      </Alert>
    </div>
  );
}

function ModelControl({ rt, locked }: { rt: UseRuntime; locked: boolean }) {
  if (rt.view.status !== "ready") return null;
  const { runtime, settings, pending } = rt.view;
  const state = runtime.state;
  const external = state.state === "external";
  return (
    <div className="flex min-w-0 items-center gap-2">
      <span
        className="flex min-w-0 items-center gap-1.5 text-caption text-muted-foreground"
        title={stateLine(state, null)}
      >
        <StatusDot tone={stateTone(state)} />
        <span className="hidden truncate tabular-nums wide:inline">{stateLine(state, null)}</span>
      </span>
      {!external && settings.profiles.length > 0 && (
        <Select value={settings.activeProfileId} onValueChange={rt.setProfile} disabled={pending || locked}>
          <SelectTrigger aria-label="Профиль модели" className="h-7 min-w-32">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {settings.profiles.map((p) => (
              <SelectItem key={p.id} value={p.id}>
                {p.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
      {!external &&
        isActive(runtime) &&
        runtime.state.state === "ready" &&
        runtime.state.profileId !== settings.activeProfileId && (
          <span className="hidden text-meta text-muted-foreground wide:inline">
            Применится при следующем запуске
          </span>
        )}
    </div>
  );
}

export function ChatPage({
  conversationId,
  focusMessageId,
  onConversationCreated,
  onConversationDeleted,
  onOpenModels,
  rt,
  history,
  defaultMode,
}: {
  conversationId: number | null;
  focusMessageId: number | null;
  onConversationCreated: (id: number) => void;
  onConversationDeleted: () => void;
  onOpenModels: () => void;
  rt: UseRuntime;
  history: UseConversations;
  /** Reasoning mode of a chat that has not chosen one (settings). */
  defaultMode: ReasoningMode;
}) {
  const conv = useConversation(conversationId, focusMessageId);
  const generation = useGeneration();
  const draftKey = conversationId === null ? "new" : String(conversationId);
  const [draft, setDraftState] = useState(() => drafts.get(draftKey) ?? "");
  const [shownKey, setShownKey] = useState(draftKey);
  if (shownKey !== draftKey) {
    setShownKey(draftKey);
    setDraftState(drafts.get(draftKey) ?? "");
  }
  const setDraft = (text: string) => {
    drafts.set(draftKey, text);
    setDraftState(text);
  };
  const [linkUrl, setLinkUrl] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"rename" | "delete" | null>(null);

  const live = generation.live;
  const busyId = live ? live.conversationId : (generation.detached?.conversationId ?? null);
  const busy = live !== null || generation.detached !== null;
  const generatingHere = busy && busyId === conversationId;

  const runtime = rt.view.status === "ready" ? rt.view.runtime : null;
  const runtimeReady = runtime?.state.state === "ready" || runtime?.state.state === "external";
  const disabledReason =
    busy && !generatingHere
      ? "Идёт генерация ответа в другом чате. Дождитесь её окончания или остановите её там."
      : !runtimeReady && !generatingHere
        ? "Модель не запущена. Запустите её на странице «Модели»."
        : null;

  const ready = conv.view.status === "ready" ? conv.view : null;
  // The mode picked here wins until another chat is opened; then the chat's
  // own stored choice, then the default from settings.
  const [picked, setPicked] = useState<{ key: string; mode: ReasoningMode } | null>(null);
  const mode = picked?.key === draftKey ? picked.mode : (ready?.conversation.reasoningMode ?? defaultMode);
  const changeMode = (next: ReasoningMode) => {
    setPicked({ key: draftKey, mode: next });
    // A new chat stores its mode with the first message.
    if (conversationId !== null) void chatSetReasoningMode(conversationId, next);
  };
  const messages = useMemo(
    () =>
      ready
        ? withLive(ready.messages, live, ready.conversation.id)
        : live?.assistant
          ? withLive([], live, live.assistant.conversationId)
          : [],
    [ready, live],
  );
  // What the count depends on besides the draft: the branch (its last message,
  // including a reply that finished, failed or was cancelled under the same
  // id) and the running model.
  const leaf = messages.at(-1);
  const context = useContextInfo(
    conversationId,
    draft,
    [
      leaf?.id ?? 0,
      leaf?.status ?? "",
      leaf?.content.length ?? 0,
      runtime?.generation ?? 0,
      runtime?.state.state ?? "",
    ].join(":"),
    mode,
  );

  // A new chat is stored with its first message: show it as a normal chat.
  useEffect(() => {
    if (conversationId === null && live?.conversationId != null && live.assistant) {
      onConversationCreated(live.conversationId);
    }
  }, [conversationId, live, onConversationCreated]);

  const send = () => {
    const text = draft;
    setDraft("");
    void generationStore.start({ kind: "send", conversationId, text }, mode).then((id) => {
      if (id === null) setDraft(text);
    });
  };

  const openLink = useCallback((url: string) => {
    setLinkUrl(url);
  }, []);
  const selectVersion = conv.selectVersion;
  const actions = useMemo<MessageActions>(
    () => ({
      onOpenLink: openLink,
      onSelectVersion: selectVersion,
      // A new version uses the mode chosen now (plan, section 6.2).
      onRegenerate: (assistantMessageId) => {
        void generationStore.start({ kind: "regenerate", assistantMessageId }, mode);
      },
      onEdit: (userMessageId, text) => {
        void generationStore.start({ kind: "edit", userMessageId, text }, mode);
      },
    }),
    [openLink, selectVersion, mode],
  );

  const title = ready?.conversation.title ?? "Новый чат";
  const streamingId = generatingHere
    ? (live?.assistant?.id ?? generation.detached?.assistantMessageId ?? null)
    : null;
  const empty = messages.length === 0 && (conv.view.status === "draft" || ready !== null);

  return (
    <div className="@container/chat flex h-full min-h-0 flex-col">
      <header className="flex h-12 shrink-0 items-center gap-3 border-b px-4">
        <h1 className="min-w-0 flex-1 truncate font-semibold">{title}</h1>
        <ModelControl rt={rt} locked={busy} />
        {ready && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                aria-label="Действия с чатом"
                className="flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground"
              >
                <Ellipsis className="size-4" strokeWidth={1.75} aria-hidden />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem
                onSelect={() => {
                  setDialog("rename");
                }}
              >
                <Pencil strokeWidth={1.75} aria-hidden />
                Переименовать
              </DropdownMenuItem>
              <DropdownMenuItem
                destructive
                disabled={generatingHere}
                onSelect={() => {
                  setDialog("delete");
                }}
              >
                <Trash2 strokeWidth={1.75} aria-hidden />
                Удалить
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </header>

      {conv.view.status === "loading" && (
        <p className="m-auto text-caption text-muted-foreground" role="status">
          Загрузка чата…
        </p>
      )}
      {conv.view.status === "error" && (
        <div className="m-auto grid justify-items-center gap-2 text-center">
          <p className="text-caption text-destructive">{conv.view.error.message}</p>
          <Button variant="outline" size="sm" onClick={conv.reload}>
            Повторить
          </Button>
        </div>
      )}
      {empty && (
        <div className="m-auto grid justify-items-center gap-1 px-4 text-center">
          <p className="text-title font-semibold">Чем могу помочь?</p>
          <p className="text-caption text-muted-foreground">Локальный ИИ-ассистент</p>
        </div>
      )}
      {!empty && messages.length > 0 && (
        <MessageList
          messages={messages}
          hasEarlier={ready?.hasEarlier ?? false}
          onLoadEarlier={conv.loadEarlier}
          streamingId={streamingId}
          locked={busy}
          focusMessageId={ready?.focusMessageId ?? null}
          actions={actions}
        />
      )}

      {generation.startError && (
        <ErrorLine error={generation.startError} onDismiss={generationStore.clearStartError} />
      )}
      {ready?.actionError && <ErrorLine error={ready.actionError} onDismiss={conv.clearActionError} />}
      {disabledReason && !runtimeReady && (
        <div className="mx-auto -mb-1 flex w-full max-w-chat justify-end px-4 wide:px-6">
          <Button variant="link" size="sm" onClick={onOpenModels}>
            Открыть «Модели»
          </Button>
        </div>
      )}
      <Composer
        value={draft}
        onChange={setDraft}
        onSend={send}
        onStop={generationStore.cancel}
        generating={generatingHere}
        disabledReason={disabledReason}
        context={context}
        mode={mode}
        onModeChange={changeMode}
      />

      <LinkDialog
        url={linkUrl}
        onClose={() => {
          setLinkUrl(null);
        }}
        onOpen={(url) => {
          void openExternalUrl(url);
        }}
      />
      {ready && (
        <>
          <RenameDialog
            key={`rename-${ready.conversation.id}`}
            title={ready.conversation.title}
            open={dialog === "rename"}
            onOpenChange={(open) => {
              setDialog(open ? "rename" : null);
            }}
            onRename={async (newTitle) => {
              const error = await history.rename(ready.conversation.id, newTitle);
              if (!error) conv.reload();
              return error;
            }}
          />
          <DeleteDialog
            title={ready.conversation.title}
            open={dialog === "delete"}
            onOpenChange={(open) => {
              setDialog(open ? "delete" : null);
            }}
            onDelete={async () => {
              const error = await history.remove(ready.conversation.id);
              if (!error) onConversationDeleted();
              return error;
            }}
          />
        </>
      )}
    </div>
  );
}
