import { vi } from "vitest";

/** Controllable `window.matchMedia` (jsdom has none); the app only asks for the narrow-window query. */
export function installMatchMedia(initialNarrow: boolean) {
  let matches = initialNarrow;
  const listeners = new Set<(event: MediaQueryListEvent) => void>();
  vi.stubGlobal(
    "matchMedia",
    vi.fn((query: string) => ({
      get matches() {
        return matches;
      },
      media: query,
      addEventListener: (_type: "change", listener: (event: MediaQueryListEvent) => void) => {
        listeners.add(listener);
      },
      removeEventListener: (_type: "change", listener: (event: MediaQueryListEvent) => void) => {
        listeners.delete(listener);
      },
    })),
  );
  return {
    setNarrow(narrow: boolean) {
      matches = narrow;
      for (const listener of listeners) listener({ matches: narrow } as MediaQueryListEvent);
    },
  };
}
