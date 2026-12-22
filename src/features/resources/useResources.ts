import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

import {
  getResourcesSnapshot,
  parseResourcesSnapshot,
  RESOURCES_EVENT,
  type ResourcesSnapshot,
} from "@/shared/ipc/resources";

const newest = (a: ResourcesSnapshot | null, b: ResourcesSnapshot) =>
  a !== null && a.takenAtMs > b.takenAtMs ? a : b;

/**
 * The latest resource sample: the stored one for the first paint, then the
 * `resources` events. Rust samples and decides when to send; nothing is polled
 * or measured here. An event may arrive before the first command reply, so the
 * newer sample wins.
 */
export function useResources(): ResourcesSnapshot | null {
  const [snapshot, setSnapshot] = useState<ResourcesSnapshot | null>(null);
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen<unknown>(RESOURCES_EVENT, (event) => {
      const next = parseResourcesSnapshot(event.payload);
      if (next !== null && !disposed) setSnapshot((prev) => newest(prev, next));
    }).then(
      (stop) => {
        if (disposed) stop();
        else unlisten = stop;
      },
      (reason: unknown) => {
        console.error("resources event subscription failed", reason);
      },
    );
    void getResourcesSnapshot().then((result) => {
      const value = result.ok ? result.value : null;
      if (value !== null && !disposed) setSnapshot((prev) => newest(prev, value));
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);
  return snapshot;
}
