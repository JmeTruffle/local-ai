import type { ModelProfile, RuntimeState } from "@/shared/ipc/runtime";

/**
 * The profile to offer when the context is full (Р7): the smallest one with a
 * larger context than the model running now. Only for a model the app started;
 * an external server is not ours to restart.
 */
export function biggerProfile(
  profiles: ModelProfile[],
  state: RuntimeState | undefined,
): ModelProfile | null {
  if (state?.state !== "ready") return null;
  const running = profiles.find((p) => p.id === state.profileId);
  if (!running) return null;
  return profiles
    .filter((p) => p.ctxSize > running.ctxSize)
    .reduce<ModelProfile | null>((best, p) => (best === null || p.ctxSize < best.ctxSize ? p : best), null);
}
