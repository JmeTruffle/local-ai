import { useEffect, useState } from "react";

import { getAppInfo } from "@/shared/ipc/commands";
import type { AppInfo, IpcError } from "@/shared/ipc/dto";

export type AppInfoState =
  { status: "loading" } | { status: "ready"; info: AppInfo } | { status: "error"; error: IpcError };

export function useAppInfo(): AppInfoState {
  const [state, setState] = useState<AppInfoState>({ status: "loading" });

  useEffect(() => {
    let active = true;
    void getAppInfo().then((result) => {
      if (!active) return;
      setState(
        result.ok ? { status: "ready", info: result.value } : { status: "error", error: result.error },
      );
    });
    return () => {
      active = false;
    };
  }, []);

  return state;
}
