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
  /**
   * Saves `profileId` as active, stops the running model and starts it with
   * that profile, each step only after the previous one succeeded. Stops at
   * the first failure and resolves with its error (also kept as the action
   * error); `null` once the start was accepted.
   */
  restartWithProfile: (profileId: string) => Promise<IpcError | null>;
};

/** How long a restart waits for the model to stop (the supervisor's own timeout is shorter). */
export const RESTART_STOP_WAIT_MS = 60_000;

/** Keeps the newest snapshot: events and command replies may arrive in any order. */
function newer(current: RuntimeSnapshot, next: RuntimeSnapshot): RuntimeSnapshot {
  return next.seq > current.seq ? next : current;
}

export function useRuntime(): UseRuntime {
  const [view, setView] = useState<RuntimeView>({ status: "loading" });
  const [loadToken, setLoadToken] = useState(0);
  // Snapshots that arrive before the first overview are kept here.
  const latestEvent = useRef<RuntimeSnapshot | null>(null);

  // Waiters for a state change (restart waits for the stop to finish).
  const waiters = useRef(new Set<(snapshot: RuntimeSnapshot) => void>());
  const applySnapshot = useCallback((snapshot: RuntimeSnapshot) => {
    if (latestEvent.current === null || snapshot.seq > latestEvent.current.seq) {
      latestEvent.current = snapshot;
      for (const waiter of [...waiters.current]) waiter(snapshot);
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

  const call = useCallback(
    async <T>(action: () => Promise<IpcResult<T>>, apply: (value: T) => void): Promise<IpcError | null> => {
      setView((prev) => (prev.status === "ready" ? { ...prev, pending: true, actionError: null } : prev));
      const result = await action();
      if (result.ok) apply(result.value);
      setView((prev) =>
        prev.status === "ready"
          ? { ...prev, pending: false, actionError: result.ok ? null : result.error }
          : prev,
      );
      return result.ok ? null : result.error;
    },
    [],
  );
  const run = useCallback(
    <T>(action: () => Promise<IpcResult<T>>, apply: (value: T) => void) => {
      void call(action, apply);
    },
    [call],
  );

  /** Resolves with the first snapshot (current or later) that is not "stopping"; `null` on timeout. */
  const settled = useCallback(
    () =>
      new Promise<RuntimeSnapshot | null>((resolve) => {
        const done = (snapshot: RuntimeSnapshot | null) => {
          clearTimeout(timer);
          waiters.current.delete(check);
          resolve(snapshot);
        };
        const check = (snapshot: RuntimeSnapshot) => {
          if (snapshot.state.state !== "stopping") done(snapshot);
        };
        const timer = setTimeout(() => {
          done(null);
        }, RESTART_STOP_WAIT_MS);
        waiters.current.add(check);
        if (latestEvent.current !== null) check(latestEvent.current);
      }),
    [],
  );

  const restartWithProfile = useCallback(
    async (profileId: string): Promise<IpcError | null> => {
      const saved = await call(() => ipc.setActiveProfile(profileId), applyOverview);
      if (saved) return saved;
      const stopping = await call(ipc.stopRuntime, applySnapshot);
      if (stopping) return stopping;
      const after = await settled();
      if (after?.state.state !== "stopped") {
        const error: IpcError =
          after === null
            ? {
                code: "TIMEOUT",
                message: `Модель не остановилась за ${RESTART_STOP_WAIT_MS / 1000} с; переключение профиля прервано`,
              }
            : { code: "BUSY", message: "Модель не остановилась; переключение профиля прервано" };
        setView((prev) => (prev.status === "ready" ? { ...prev, actionError: error } : prev));
        return error;
      }
      return call(() => ipc.startRuntime(false), applySnapshot);
    },
    [call, applyOverview, applySnapshot, settled],
  );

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
    restartWithProfile,
  };
}
