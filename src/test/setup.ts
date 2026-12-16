import { cleanup } from "@testing-library/react";
import { afterEach, vi } from "vitest";

// jsdom has no layout: scrolling is recorded, not performed.
Element.prototype.scrollIntoView = vi.fn();

afterEach(() => {
  cleanup();
  document.documentElement.className = "";
});
