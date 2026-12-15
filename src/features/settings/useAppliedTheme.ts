import { useEffect } from "react";

import type { Theme } from "@/shared/ipc/dto";

const DARK_QUERY = "(prefers-color-scheme: dark)";

function applyClass(dark: boolean): void {
  const root = document.documentElement;
  root.classList.toggle("dark", dark);
  root.classList.toggle("light", !dark);
}

/**
 * Applies the theme to <html>. `null` (settings not loaded yet) and `system`
 * follow the OS setting and react to its changes.
 */
export function useAppliedTheme(theme: Theme | null): void {
  useEffect(() => {
    if (theme === "dark" || theme === "light") {
      applyClass(theme === "dark");
      return;
    }
    const media = window.matchMedia(DARK_QUERY);
    applyClass(media.matches);
    const onChange = (event: MediaQueryListEvent): void => {
      applyClass(event.matches);
    };
    media.addEventListener("change", onChange);
    return () => {
      media.removeEventListener("change", onChange);
    };
  }, [theme]);
}
