import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";

import * as ipc from "@/shared/ipc/commands";
import type { IpcError, IpcResult } from "@/shared/ipc/dto";
import {
  type RuntimeOverview,
  type RuntimeSettings,
  type RuntimeSnapshot,
  parseRuntimeSnapshot,
} from "@/shared/ipc/runtime";

/** Emitted by the Rust supervisor on every state change. */
export const RUNTIME_EVENT = "runtime-state";

export type RuntimeView =
  | { status: "loading" }
  | { status: "error"; error: IpcError }
  | {
      status: "ready";
      settings: RuntimeSettings;
      runtime: RuntimeSnapshot;
      pending: boolean;
      actionError: IpcError | null;
    };

export type UseRuntime = {
  view: RuntimeView;
  reload: () => void;
  selectInstall: () => void;
  setProfile: (id: string) => void;
  setAutostart: (enabled: boolean) => void;
  selectLogsDir: () => void;
  resetLogsDir: () => void;
  start: (acknowledgeWarnings: boolean) => void;
  stop: () => void;
  connect: () => void;
  disconnect: () => void;
};

/** Keeps the newest snapshot: events and command replies may arrive in any order. */
function newer(current: RuntimeSnapshot, next: RuntimeSnapshot): RuntimeSnapshot {
  return next.seq > current.seq ? next : current;
}

export function useRuntime(): UseRuntime {
  const [view, setView] = useState<RuntimeView>({ status: "loading" });
  const [loadToken, setLoadToken] = useState(0);
  // Snapshots that arrive before the first overview are kept here.
  const latestEvent = useRef<RuntimeSnapshot | null>(null);

  const applySnapshot = useCallback((snapshot: RuntimeSnapshot) => {
    if (latestEvent.current === null || snapshot.seq > latestEvent.current.seq) {
      latestEvent.current = snapshot;
    }
    setView((prev) => (prev.status === "ready" ? { ...prev, runtime: newer(prev.runtime, snapshot) } : prev));
  }, []);

  const applyOverview = useCallback((overview: RuntimeOverview) => {
    setView((prev) => {
      let runtime = overview.runtime;
      if (latestEvent.current !== null) runtime = newer(runtime, latestEvent.current);
      if (prev.status === "ready") runtime = newer(prev.runtime, runtime);
      return {
        status: "ready",
        settings: overview.settings,
        runtime,
        pending: prev.status === "ready" ? prev.pending : false,
        actionError: prev.status === "ready" ? prev.actionError : null,
      };
    });
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen<unknown>(RUNTIME_EVENT, (event) => {
      const snapshot = parseRuntimeSnapshot(event.payload);
      if (snapshot !== null && !disposed) applySnapshot(snapshot);
    }).then(
      (stop) => {
        if (disposed) stop();
        else unlisten = stop;
      },
      (reason: unknown) => {
        // Without events the screen still updates from command replies.
        console.error("runtime event subscription failed", reason);
      },
    );
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [applySnapshot]);

  useEffect(() => {
    let active = true;
    void ipc.getRuntimeOverview().then((result) => {
      if (!active) return;
      if (result.ok) applyOverview(result.value);
      else setView({ status: "error", error: result.error });
    });
    return () => {
      active = false;
    };
  }, [loadToken, applyOverview]);

  const reload = useCallback(() => {
    setView({ status: "loading" });
    setLoadToken((token) => token + 1);
  }, []);

  const run = useCallback(<T>(action: () => Promise<IpcResult<T>>, apply: (value: T) => void) => {
    setView((prev) => (prev.status === "ready" ? { ...prev, pending: true, actionError: null } : prev));
    void action().then((result) => {
      if (result.ok) apply(result.value);
      setView((prev) =>
        prev.status === "ready"
          ? { ...prev, pending: false, actionError: result.ok ? null : result.error }
          : prev,
      );
    });
  }, []);

  return {
    view,
    reload,
    selectInstall: () => {
      run(ipc.selectInstall, applyOverview);
    },
    setProfile: (id) => {
      run(() => ipc.setActiveProfile(id), applyOverview);
    },
    setAutostart: (enabled) => {
      run(() => ipc.setAutostart(enabled), applyOverview);
    },
    selectLogsDir: () => {
      run(ipc.selectLogsDir, applyOverview);
    },
    resetLogsDir: () => {
      run(ipc.resetLogsDir, applyOverview);
    },
    start: (acknowledgeWarnings) => {
      run(() => ipc.startRuntime(acknowledgeWarnings), applySnapshot);
    },
    stop: () => {
      run(ipc.stopRuntime, applySnapshot);
    },
    connect: () => {
      run(ipc.connectExternal, applySnapshot);
    },
    disconnect: () => {
      run(ipc.disconnectExternal, applySnapshot);
    },
  };
}
