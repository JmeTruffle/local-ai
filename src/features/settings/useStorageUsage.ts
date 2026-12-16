import { useCallback, useEffect, useRef, useState } from "react";

import { getStorageUsage } from "@/shared/ipc/commands";
import type { IpcError, StorageUsage } from "@/shared/ipc/dto";

export type StorageUsageState = {
  usage: StorageUsage | null;
  error: IpcError | null;
  /** A walk of the data folder is running in Rust. */
  measuring: boolean;
};

/** Measures the data folder when mounted and on `refresh`; nothing runs in between. */
export function useStorageUsage(): StorageUsageState & { refresh: () => void } {
  const [state, setState] = useState<StorageUsageState>({ usage: null, error: null, measuring: true });
  const [token, setToken] = useState(0);
  const seq = useRef(0);

  useEffect(() => {
    const current = ++seq.current;
    void getStorageUsage().then((result) => {
      if (current !== seq.current) return;
      setState((prev) =>
        result.ok
          ? { usage: result.value, error: null, measuring: false }
          : { usage: prev.usage, error: result.error, measuring: false },
      );
    });
    return () => {
      // Unmount or a newer request: this response is stale.
      seq.current += 1;
    };
  }, [token]);

  const measuring = state.measuring;
  const refresh = useCallback(() => {
    // One request at a time from this view; Rust also shares a running walk.
    if (measuring) return;
    setState((prev) => ({ ...prev, measuring: true }));
    setToken((t) => t + 1);
  }, [measuring]);

  return { ...state, refresh };
}
