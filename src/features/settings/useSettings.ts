import { useCallback, useEffect, useRef, useState } from "react";

import { getSettings, setSidebarCollapsed as setSidebarCollapsedCommand } from "@/shared/ipc/commands";
import type { IpcError, Settings } from "@/shared/ipc/dto";

export type SettingsState =
  | { status: "loading" }
  | { status: "error"; error: IpcError }
  | { status: "ready"; settings: Settings; saveError: IpcError | null };

export type UseSettings = {
  state: SettingsState;
  reload: () => void;
  /** Shown at once; reverted with `saveError` if the backend refuses to store it. */
  setSidebarCollapsed: (collapsed: boolean) => void;
};

/**
 * Sidebar saves are sent one at a time: concurrent commands may reach SQLite in
 * any order, so a later click could be overwritten by an earlier one. While a
 * save is in flight only the latest wanted value is kept, and it is sent once
 * the previous save ends; SQLite therefore ends with the last user action.
 */
export function useSettings(): UseSettings {
  const [state, setState] = useState<SettingsState>({ status: "loading" });
  const [loadToken, setLoadToken] = useState(0);
  // Value last confirmed by the backend; restored if the last save fails.
  const confirmed = useRef<boolean | null>(null);
  const wanted = useRef<boolean | null>(null);
  const inFlight = useRef(false);

  useEffect(() => {
    let active = true;
    void getSettings().then((result) => {
      if (!active) return;
      if (result.ok) confirmed.current = result.value.sidebarCollapsed;
      setState(
        result.ok
          ? { status: "ready", settings: result.value, saveError: null }
          : { status: "error", error: result.error },
      );
    });
    return () => {
      active = false;
    };
  }, [loadToken]);

  const reload = useCallback(() => {
    setState({ status: "loading" });
    setLoadToken((token) => token + 1);
  }, []);

  const setSidebarCollapsed = useCallback((collapsed: boolean) => {
    setState((prev) =>
      prev.status === "ready"
        ? { ...prev, settings: { ...prev.settings, sidebarCollapsed: collapsed }, saveError: null }
        : prev,
    );
    wanted.current = collapsed;
    if (inFlight.current) return;
    inFlight.current = true;
    void (async () => {
      let sent: boolean;
      let result: Awaited<ReturnType<typeof setSidebarCollapsedCommand>>;
      do {
        sent = wanted.current ?? collapsed;
        result = await setSidebarCollapsedCommand(sent);
        if (result.ok) confirmed.current = result.value.sidebarCollapsed;
        // The user changed it again meanwhile: store the newest choice next.
      } while (wanted.current !== sent);
      inFlight.current = false;
      const final = result;
      setState((prev) => {
        if (prev.status !== "ready") return prev;
        if (final.ok) return { status: "ready", settings: final.value, saveError: null };
        const restored = confirmed.current ?? !sent;
        return {
          ...prev,
          settings: { ...prev.settings, sidebarCollapsed: restored },
          saveError: final.error,
        };
      });
    })();
  }, []);

  return { state, reload, setSidebarCollapsed };
}
