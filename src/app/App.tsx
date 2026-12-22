import { useCallback, useEffect, useMemo, useState } from "react";

import { setLastConversation } from "@/shared/ipc/chat";
import { Button } from "@/shared/ui/button";
import { Dialog, DialogClose, DialogContent, DialogFooter } from "@/shared/ui/dialog";
import { TooltipProvider } from "@/shared/ui/tooltip";

import { ChatHistory } from "@/features/chat/ChatHistory";
import { ChatPage } from "@/features/chat/ChatPage";
import { generationStore, useGeneration } from "@/features/chat/generationStore";
import { useConversations } from "@/features/chat/useConversations";
import { ModelsPage } from "@/features/models/ModelsPage";
import { useElapsed } from "@/features/runtime/useElapsed";
import { type UseRuntime, useRuntime } from "@/features/runtime/useRuntime";
import { SettingsPage } from "@/features/settings/SettingsPage";
import { useResources } from "@/features/resources/useResources";
import { useSettings } from "@/features/settings/useSettings";
import { useUpdater } from "@/features/updates/useUpdater";

import { type Page, Sidebar } from "./Sidebar";
import { useSidebar } from "./useSidebar";

type Open = { id: number | null; focus: number | null };

export function App() {
  const [page, setPage] = useState<Page>("chat");
  const settings = useSettings();
  const rt = useRuntime();
  const updater = useUpdater();
  const history = useConversations();
  const resources = useResources();
  const generation = useGeneration();
  const ready = settings.state.status === "ready" ? settings.state.settings : null;
  const sidebar = useSidebar(ready?.sidebarCollapsed ?? null, settings.setSidebarCollapsed);

  const runtime = rt.view.status === "ready" ? rt.view.runtime : null;
  const elapsed = useElapsed(runtime?.state.state === "starting", runtime?.generation ?? 0);
  const updateAvailable = updater.view.status === "ready" && updater.view.update.update !== null;

  // The chat open when the app was closed comes back once settings are loaded.
  const [open, setOpen] = useState<Open | null>(null);
  if (open === null && settings.state.status !== "loading") {
    setOpen({ id: ready?.lastConversationId ?? null, focus: null });
  }
  const current = open ?? { id: null, focus: null };

  const openConversation = useCallback((id: number | null, focus: number | null = null) => {
    setOpen({ id, focus });
    setPage("chat");
    void setLastConversation(id);
  }, []);
  const onConversationCreated = useCallback((id: number) => {
    setOpen((prev) => (prev?.id === null ? { id, focus: null } : prev));
    void setLastConversation(id);
  }, []);

  // A generation still running in Rust after a WebView reload.
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;
    void generationStore.attach().then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Stopping the model during a reply asks first; the received text is kept.
  const busy = generation.live !== null || generation.detached !== null;
  const [confirmStop, setConfirmStop] = useState<null | (() => void)>(null);
  const guardedRt = useMemo<UseRuntime>(
    () => ({
      ...rt,
      stop: () => {
        if (busy) setConfirmStop(() => rt.stop);
        else rt.stop();
      },
      disconnect: () => {
        if (busy) setConfirmStop(() => rt.disconnect);
        else rt.disconnect();
      },
    }),
    [rt, busy],
  );

  const historyPanel = (
    <ChatHistory
      history={history}
      currentId={current.id}
      chatPageOpen={page === "chat"}
      collapsed={sidebar.collapsed}
      onExpand={sidebar.toggle}
      onNewChat={() => {
        openConversation(null);
      }}
      onOpen={openConversation}
    />
  );

  return (
    <TooltipProvider delayDuration={400}>
      <div className="flex h-full min-w-0">
        <Sidebar
          page={page}
          onNavigate={setPage}
          collapsed={sidebar.collapsed}
          onToggle={sidebar.toggle}
          rt={rt}
          elapsed={elapsed}
          updateAvailable={updateAvailable}
          history={historyPanel}
          resources={resources}
        />
        <main className="min-w-0 flex-1 overflow-y-auto">
          {page === "chat" ? (
            open !== null && (
              <ChatPage
                conversationId={current.id}
                focusMessageId={current.focus}
                onConversationCreated={onConversationCreated}
                onConversationDeleted={() => {
                  openConversation(null);
                }}
                onOpenModels={() => {
                  setPage("models");
                }}
                onNewChat={() => {
                  openConversation(null);
                }}
                rt={guardedRt}
                history={history}
                defaultMode={ready?.defaultReasoningMode ?? "normal"}
              />
            )
          ) : (
            <div className="p-4 wide:p-6">
              {page === "models" ? (
                <ModelsPage rt={guardedRt} elapsed={elapsed} />
              ) : (
                <SettingsPage
                  settings={settings}
                  rt={guardedRt}
                  updater={updater}
                  updateAvailable={updateAvailable}
                />
              )}
            </div>
          )}
        </main>
      </div>
      <Dialog
        open={confirmStop !== null}
        onOpenChange={(next) => {
          if (!next) setConfirmStop(null);
        }}
      >
        <DialogContent
          title="Остановить модель?"
          description="Сейчас генерируется ответ. Генерация прервётся, полученный текст сохранится в чате."
        >
          <DialogFooter>
            <DialogClose asChild>
              <Button variant="ghost">Отмена</Button>
            </DialogClose>
            <Button
              variant="destructive"
              onClick={() => {
                confirmStop?.();
                setConfirmStop(null);
              }}
            >
              Остановить
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </TooltipProvider>
  );
}
