import { vi } from "vitest";

/** Controllable `window.matchMedia` for the dark-scheme query (jsdom has none). */
export function installMatchMedia(initialDark: boolean) {
  let matches = initialDark;
  const listeners = new Set<(event: MediaQueryListEvent) => void>();
  const media = {
    get matches() {
      return matches;
    },
    media: "(prefers-color-scheme: dark)",
    addEventListener: (_type: "change", listener: (event: MediaQueryListEvent) => void) => {
      listeners.add(listener);
    },
    removeEventListener: (_type: "change", listener: (event: MediaQueryListEvent) => void) => {
      listeners.delete(listener);
    },
  };
  vi.stubGlobal(
    "matchMedia",
    vi.fn(() => media),
  );
  return {
    listenerCount: () => listeners.size,
    setDark(dark: boolean) {
      matches = dark;
      for (const listener of listeners) {
        listener({ matches: dark } as MediaQueryListEvent);
      }
    },
  };
}
