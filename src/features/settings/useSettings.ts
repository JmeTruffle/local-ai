import { useCallback, useEffect, useRef, useState } from "react";

import { getSettings, setTheme as setThemeCommand } from "@/shared/ipc/commands";
import type { IpcError, Settings, Theme } from "@/shared/ipc/dto";

export type SettingsState =
  | { status: "loading" }
  | { status: "error"; error: IpcError }
  | { status: "ready"; settings: Settings; saving: boolean; saveError: IpcError | null };

export type UseSettings = {
  state: SettingsState;
  reload: () => void;
  setTheme: (theme: Theme) => void;
};

export function useSettings(): UseSettings {
  const [state, setState] = useState<SettingsState>({ status: "loading" });
  const [loadToken, setLoadToken] = useState(0);
  // Only the latest save may update state; older responses are stale.
  const saveSeq = useRef(0);

  useEffect(() => {
    let active = true;
    void getSettings().then((result) => {
      if (!active) return;
      setState(
        result.ok
          ? { status: "ready", settings: result.value, saving: false, saveError: null }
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

  const setTheme = useCallback((theme: Theme) => {
    const seq = ++saveSeq.current;
    setState((prev) => (prev.status === "ready" ? { ...prev, saving: true, saveError: null } : prev));
    void setThemeCommand(theme).then((result) => {
      if (seq !== saveSeq.current) return;
      setState((prev) => {
        if (prev.status !== "ready") return prev;
        return result.ok
          ? { status: "ready", settings: result.value, saving: false, saveError: null }
          : { ...prev, saving: false, saveError: result.error };
      });
    });
  }, []);

  return { state, reload, setTheme };
}
