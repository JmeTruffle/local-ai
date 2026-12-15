import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";

import * as ipc from "@/shared/ipc/commands";
import type { IpcError, IpcResult } from "@/shared/ipc/dto";
import { type UpdateStatus, parseUpdateStatus } from "@/shared/ipc/updater";

/** Emitted by the Rust update service on every change. */
export const UPDATE_EVENT = "update-state";

export type UpdaterView =
  | { status: "loading" }
  | { status: "error"; error: IpcError }
  | { status: "ready"; update: UpdateStatus; pending: boolean; actionError: IpcError | null };

export type UseUpdater = {
  view: UpdaterView;
  check: () => void;
  download: () => void;
  cancelDownload: () => void;
  install: () => void;
  setAutoCheck: (enabled: boolean) => void;
  setAutoInstall: (enabled: boolean) => void;
  /** Resolves `true` when Rust stored the token. */
  saveToken: (token: string) => Promise<boolean>;
  clearToken: () => void;
  restart: () => void;
};

function newer(current: UpdateStatus, next: UpdateStatus): UpdateStatus {
  return next.seq > current.seq ? next : current;
}

export function useUpdater(): UseUpdater {
  const [view, setView] = useState<UpdaterView>({ status: "loading" });
  const latestEvent = useRef<UpdateStatus | null>(null);

  const apply = useCallback((status: UpdateStatus) => {
    setView((prev) => {
      let next = status;
      if (latestEvent.current !== null) next = newer(next, latestEvent.current);
      if (prev.status === "ready") {
        return { ...prev, update: newer(prev.update, next) };
      }
      return { status: "ready", update: next, pending: false, actionError: null };
    });
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen<unknown>(UPDATE_EVENT, (event) => {
      const status = parseUpdateStatus(event.payload);
      if (status === null || disposed) return;
      if (latestEvent.current === null || status.seq > latestEvent.current.seq) latestEvent.current = status;
      setView((prev) => (prev.status === "ready" ? { ...prev, update: newer(prev.update, status) } : prev));
    }).then(
      (stop) => {
        if (disposed) stop();
        else unlisten = stop;
      },
      (reason: unknown) => {
        console.error("update event subscription failed", reason);
      },
    );
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let active = true;
    void ipc.getUpdateStatus().then((result) => {
      if (!active) return;
      if (result.ok) apply(result.value);
      else setView({ status: "error", error: result.error });
    });
    return () => {
      active = false;
    };
  }, [apply]);

  const run = useCallback(
    (action: () => Promise<IpcResult<UpdateStatus>>): Promise<boolean> => {
      setView((prev) => (prev.status === "ready" ? { ...prev, pending: true, actionError: null } : prev));
      return action().then((result) => {
        if (result.ok) apply(result.value);
        setView((prev) =>
          prev.status === "ready"
            ? { ...prev, pending: false, actionError: result.ok ? null : result.error }
            : prev,
        );
        return result.ok;
      });
    },
    [apply],
  );

  return {
    view,
    check: () => void run(ipc.checkForUpdate),
    download: () => void run(ipc.downloadUpdate),
    cancelDownload: () => void run(ipc.cancelUpdateDownload),
    install: () => void run(ipc.installUpdate),
    setAutoCheck: (enabled) => void run(() => ipc.setUpdateAutoCheck(enabled)),
    setAutoInstall: (enabled) => void run(() => ipc.setUpdateAutoInstall(enabled)),
    saveToken: (token) => run(() => ipc.setUpdateToken(token)),
    clearToken: () => void run(ipc.clearUpdateToken),
    restart: () => {
      void ipc.restartApp().then((result) => {
        if (!result.ok) {
          setView((prev) => (prev.status === "ready" ? { ...prev, actionError: result.error } : prev));
        }
      });
    },
  };
}
