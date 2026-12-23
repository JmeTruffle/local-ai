import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

import {
  getResourcesSnapshot,
  parseResourcesSnapshot,
  RESOURCES_EVENT,
  type ResourcesSnapshot,
} from "@/shared/ipc/resources";

/** How often an open panel re-reads the stored sample: Rust's visible sampling period. */
export const PANEL_REFRESH_MS = 2000;

const newest = (a: ResourcesSnapshot | null, b: ResourcesSnapshot) =>
  a !== null && a.takenAtMs > b.takenAtMs ? a : b;

/**
 * The latest resource sample: the `resources` events, and the stored sample
 * for the first paint. Rust samples and decides when to send; nothing is
 * measured here. The stored sample is read only once the subscription is in
 * place, so a sample taken between the read and the subscription cannot be
 * missed; the newer sample wins whichever arrives first.
 */
export function useResources(): ResourcesSnapshot | null {
  const [snapshot, setSnapshot] = useState<ResourcesSnapshot | null>(null);
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    const accept = (next: ResourcesSnapshot | null) => {
      if (next !== null && !disposed) setSnapshot((prev) => newest(prev, next));
    };
    const readStored = () => {
      void getResourcesSnapshot().then((result) => {
        accept(result.ok ? result.value : null);
      });
    };
    listen<unknown>(RESOURCES_EVENT, (event) => {
      accept(parseResourcesSnapshot(event.payload));
    }).then(
      (stop) => {
        if (disposed) {
          stop();
          return;
        }
        unlisten = stop;
        readStored();
      },
      (reason: unknown) => {
        console.error("resources event subscription failed", reason);
        readStored();
      },
    );
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);
  return snapshot;
}

/**
 * For an open «Ресурсы» panel. Events come only when a rounded sidebar value
 * changes, so the panel's finer numbers and its «Обновлено» time would lag;
 * while it is open it re-reads the stored sample (a copy of the last
 * measurement, no new measurement) at the sampling period.
 */
export function useFreshResources(snapshot: ResourcesSnapshot | null): ResourcesSnapshot | null {
  const [own, setOwn] = useState<ResourcesSnapshot | null>(null);
  useEffect(() => {
    let disposed = false;
    const read = () => {
      void getResourcesSnapshot().then((result) => {
        if (!disposed && result.ok && result.value !== null) {
          const value = result.value;
          setOwn((prev) => newest(prev, value));
        }
      });
    };
    read();
    const timer = setInterval(read, PANEL_REFRESH_MS);
    return () => {
      disposed = true;
      clearInterval(timer);
    };
  }, []);
  if (snapshot === null) return own;
  return own === null ? snapshot : newest(snapshot, own);
}
