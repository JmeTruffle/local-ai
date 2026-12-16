import { useEffect, useState } from "react";

/**
 * Whole seconds since `active` became true for this `key` (the runtime
 * generation), or null when inactive. Ticks once a second only while active.
 */
export function useElapsed(active: boolean, key: number): number | null {
  const [tick, setTick] = useState<{ key: number; seconds: number } | null>(null);

  useEffect(() => {
    if (!active) return;
    const startedAt = Date.now();
    const timer = window.setInterval(() => {
      setTick({ key, seconds: Math.floor((Date.now() - startedAt) / 1000) });
    }, 1000);
    return () => {
      window.clearInterval(timer);
    };
  }, [active, key]);

  if (!active) return null;
  return tick?.key === key ? tick.seconds : 0;
}
