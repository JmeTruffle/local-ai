import { Ellipsis, Pencil, Trash2, TriangleAlert } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { chatSetReasoningMode, type GenerationRequest, openExternalUrl } from "@/shared/ipc/chat";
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
import { biggerProfile } from "./biggerProfile";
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

/**
 * Р6: the server has no working reasoning limit and the room is short. The
 * request was refused before anything was stored; it goes only on an explicit
 * choice.
 */
function UnlimitedConsent({
  message,
  onSendUnlimited,
  onSendFast,
  onNewChat,
  onCancel,
}: {
  message: string;
  onSendUnlimited: () => void;
  onSendFast: () => void;
  onNewChat: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="mx-auto w-full max-w-chat px-4 pb-2 wide:px-6">
      <Alert variant="warning">
        <TriangleAlert strokeWidth={1.75} aria-hidden />
        <AlertDescription className="grid gap-2">
          <span>{message}. Отправить всё равно?</span>
          <span className="flex flex-wrap gap-2">
            <Button size="sm" variant="outline" onClick={onSendUnlimited}>
              Отправить без лимита
            </Button>
            <Button size="sm" variant="outline" onClick={onSendFast}>
              Отправить в режиме «Быстрый»
            </Button>
            <Button size="sm" variant="ghost" onClick={onNewChat}>
              Новый чат
            </Button>
            <Button size="sm" variant="ghost" onClick={onCancel}>
              Отмена
            </Button>
          </span>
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
  onNewChat,
  rt,
  history,
  defaultMode,
}: {
  conversationId: number | null;
  focusMessageId: number | null;
  onConversationCreated: (id: number) => void;
  onConversationDeleted: () => void;
  onOpenModels: () => void;
  /** Opens a new empty chat. */
  onNewChat: () => void;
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
  // A failed save is shown and the shown mode goes back to the stored one;
  // only the answer to the latest change counts.
  const [modeError, setModeError] = useState<IpcError | null>(null);
  const modeSave = useRef(0);
  const changeMode = (next: ReasoningMode) => {
    const previous = mode;
    setPicked({ key: draftKey, mode: next });
    setModeError(null);
    // A new chat stores its mode with the first message.
    if (conversationId === null) return;
    const own = ++modeSave.current;
    void chatSetReasoningMode(conversationId, next).then((result) => {
      if (result.ok || own !== modeSave.current) return;
      setPicked({ key: draftKey, mode: previous });
      setModeError({
        ...result.error,
        message: `Не удалось сохранить режим рассуждения: ${result.error.message}`,
      });
    });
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
  const branchKey = [
    leaf?.id ?? 0,
    leaf?.status ?? "",
    leaf?.content.length ?? 0,
    runtime?.generation ?? 0,
    runtime?.state.state ?? "",
  ].join(":");
  const context = useContextInfo(conversationId, draft, branchKey, mode);

  // A new chat is stored with its first message: show it as a normal chat.
  useEffect(() => {
    if (conversationId === null && live?.conversationId != null && live.assistant) {
      onConversationCreated(live.conversationId);
    }
  }, [conversationId, live, onConversationCreated]);

  // A request refused for want of a working reasoning limit (Р6), kept for
  // the user's choice. The consent belongs to that exact request: the chat,
  // the draft, the branch, the running model and the mode it was refused
  // with. Any change makes it stale and it is no longer offered.
  const [refused, setRefused] = useState<{ request: GenerationRequest; key: string } | null>(null);
  const consentKey = (text: string, runMode: ReasoningMode) =>
    JSON.stringify([draftKey, text, branchKey, runMode]);
  const submit = useCallback(
    (request: GenerationRequest, runMode: ReasoningMode, allowUnlimited = false) => {
      setRefused(null);
      // For a new message the draft is its text (it is put back on refusal).
      const key = consentKey(request.kind === "send" ? request.text : draft, runMode);
      if (request.kind === "send") setDraft("");
      void generationStore.start(request, runMode, allowUnlimited).then((id) => {
        if (id !== null) return;
        if (request.kind === "send") setDraft(request.text);
        if (generationStore.getState().startError?.code === "REASONING_LIMIT_UNSUPPORTED") {
          setRefused({ request, key });
        }
      });
    },
    // setDraft and consentKey only read what is listed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [draftKey, draft, branchKey],
  );
  const send = () => {
    submit({ kind: "send", conversationId, text: draft }, mode);
  };
  // A stale consent is dropped for good: going back to the same text or mode
  // does not bring it back.
  if (refused !== null && refused.key !== consentKey(draft, mode)) setRefused(null);
  const consent = refused?.key === consentKey(draft, mode) ? refused.request : null;
  // A refusal whose consent went stale is not an error to show either.
  const staleRefusal = consent === null && generation.startError?.code === "REASONING_LIMIT_UNSUPPORTED";
  const startNewChat = useCallback(
    (text: string | null) => {
      setRefused(null);
      generationStore.clearStartError();
      if (text !== null) drafts.set("new", text);
      onNewChat();
    },
    [onNewChat],
  );

  // «Переключить на профиль N K» (Р7): save the profile, stop, start, each
  // step after the previous one succeeded (useRuntime). One switch at a time.
  const [switching, setSwitching] = useState(false);
  const [switchError, setSwitchError] = useState<IpcError | null>(null);
  const switchingRef = useRef(false);
  const bigger = rt.view.status === "ready" ? biggerProfile(rt.view.settings.profiles, runtime?.state) : null;
  const restartWithProfile = rt.restartWithProfile;
  const switchProfile = useMemo(
    () =>
      bigger === null
        ? null
        : {
            label: `Переключить на профиль «${bigger.name}»`,
            busy: switching,
            run: () => {
              if (switchingRef.current) return;
              switchingRef.current = true;
              setSwitching(true);
              setSwitchError(null);
              void restartWithProfile(bigger.id).then((error) => {
                switchingRef.current = false;
                setSwitching(false);
                setSwitchError(error);
              });
            },
          },
    [bigger, restartWithProfile, switching],
  );
  const modes = context.info?.reasoning?.modes ?? [];
  const canFast = modes.includes("fast");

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
        submit({ kind: "regenerate", assistantMessageId }, mode);
      },
      onEdit: (userMessageId, text) => {
        submit({ kind: "edit", userMessageId, text }, mode);
      },
      contextFull: {
        onNewChat: () => {
          startNewChat(null);
        },
        onRetryFast: canFast
          ? (assistantMessageId) => {
              changeMode("fast");
              submit({ kind: "regenerate", assistantMessageId }, "fast");
            }
          : null,
        switchProfile,
      },
    }),
    // changeMode is recreated each render; it only depends on what is listed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [openLink, selectVersion, mode, submit, startNewChat, canFast, switchProfile, conversationId, draftKey],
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

      {consent && generation.startError?.code === "REASONING_LIMIT_UNSUPPORTED" ? (
        <UnlimitedConsent
          message={generation.startError.message}
          onSendUnlimited={() => {
            submit(consent, mode, true);
          }}
          onSendFast={() => {
            changeMode("fast");
            submit(consent, "fast");
          }}
          onNewChat={() => {
            startNewChat(consent.kind === "send" ? consent.text : null);
          }}
          onCancel={() => {
            setRefused(null);
            generationStore.clearStartError();
          }}
        />
      ) : (
        generation.startError &&
        !staleRefusal && (
          <ErrorLine error={generation.startError} onDismiss={generationStore.clearStartError} />
        )
      )}
      {switchError && (
        <ErrorLine
          error={switchError}
          onDismiss={() => {
            setSwitchError(null);
          }}
        />
      )}
      {modeError && (
        <ErrorLine
          error={modeError}
          onDismiss={() => {
            setModeError(null);
          }}
        />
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
        consentShown={consent !== null && generation.startError?.code === "REASONING_LIMIT_UNSUPPORTED"}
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
