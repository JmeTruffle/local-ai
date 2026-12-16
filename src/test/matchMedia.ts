import { vi } from "vitest";

const DARK = "(prefers-color-scheme: dark)";

/**
 * Controllable `window.matchMedia` (jsdom has none). The dark-scheme query follows
 * `setDark`; every other query (the app only asks for a max-width one) follows `setNarrow`.
 */
export function installMatchMedia(initialDark: boolean, initialNarrow = false) {
  const values = { dark: initialDark, narrow: initialNarrow };
  const listeners = {
    dark: new Set<(e: MediaQueryListEvent) => void>(),
    narrow: new Set<(e: MediaQueryListEvent) => void>(),
  };
  const mediaFor = (query: string) => {
    const key = query === DARK ? "dark" : "narrow";
    return {
      get matches() {
        return values[key];
      },
      media: query,
      addEventListener: (_type: "change", listener: (event: MediaQueryListEvent) => void) => {
        listeners[key].add(listener);
      },
      removeEventListener: (_type: "change", listener: (event: MediaQueryListEvent) => void) => {
        listeners[key].delete(listener);
      },
    };
  };
  vi.stubGlobal("matchMedia", vi.fn(mediaFor));
  const set = (key: "dark" | "narrow", value: boolean) => {
    values[key] = value;
    for (const listener of listeners[key]) listener({ matches: value } as MediaQueryListEvent);
  };
  return {
    listenerCount: () => listeners.dark.size,
    setDark(dark: boolean) {
      set("dark", dark);
    },
    setNarrow(narrow: boolean) {
      set("narrow", narrow);
    },
  };
}
