import { useEffect, useState } from "react";

import { useMediaQuery } from "@/shared/lib/useMediaQuery";

/** Below 900 px the sidebar collapses on its own, without touching the saved choice. */
export const NARROW_QUERY = "(max-width: 899px)";

export type SidebarState = {
  collapsed: boolean;
  /** True while the window is narrow: toggling is temporary and not saved. */
  narrow: boolean;
  toggle: () => void;
};

/**
 * `saved` is the stored choice (`ui.sidebar_collapsed`), null until settings load;
 * `save` stores a new choice. Ctrl+B toggles the same way as the button.
 */
export function useSidebar(saved: boolean | null, save: (collapsed: boolean) => void): SidebarState {
  const narrow = useMediaQuery(NARROW_QUERY);
  // A temporary expand in a narrow window; dropped whenever the width class changes.
  const [narrowExpanded, setNarrowExpanded] = useState(false);
  const [prevNarrow, setPrevNarrow] = useState(narrow);
  if (prevNarrow !== narrow) {
    setPrevNarrow(narrow);
    setNarrowExpanded(false);
  }

  const collapsed = narrow ? !narrowExpanded : (saved ?? false);

  const toggle = () => {
    if (narrow) setNarrowExpanded((expanded) => !expanded);
    else if (saved !== null) save(!saved);
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.code !== "KeyB" || !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey)
        return;
      if (event.repeat || event.defaultPrevented) return;
      event.preventDefault();
      toggle();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  });

  return { collapsed, narrow, toggle };
}
