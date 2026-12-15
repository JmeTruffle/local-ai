import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { Theme } from "@/shared/ipc/dto";
import { installMatchMedia } from "@/test/matchMedia";

import { useAppliedTheme } from "./useAppliedTheme";

const root = () => document.documentElement.classList;

describe("useAppliedTheme", () => {
  it("applies explicit themes regardless of the OS setting", () => {
    installMatchMedia(true);
    const { rerender } = renderHook(
      ({ theme }: { theme: Theme | null }) => {
        useAppliedTheme(theme);
      },
      {
        reactStrictMode: true,
        initialProps: { theme: "light" },
      },
    );
    expect(root().contains("light")).toBe(true);
    expect(root().contains("dark")).toBe(false);
    rerender({ theme: "dark" });
    expect(root().contains("dark")).toBe(true);
    expect(root().contains("light")).toBe(false);
  });

  it("follows OS changes in system mode and unsubscribes afterwards", () => {
    const media = installMatchMedia(false);
    const { rerender, unmount } = renderHook(
      ({ theme }: { theme: Theme | null }) => {
        useAppliedTheme(theme);
      },
      {
        reactStrictMode: true,
        initialProps: { theme: "system" },
      },
    );
    expect(root().contains("light")).toBe(true);
    expect(media.listenerCount()).toBe(1);
    media.setDark(true);
    expect(root().contains("dark")).toBe(true);

    rerender({ theme: "light" });
    expect(media.listenerCount()).toBe(0);
    media.setDark(false);
    media.setDark(true);
    expect(root().contains("light")).toBe(true);

    rerender({ theme: null });
    expect(media.listenerCount()).toBe(1);
    unmount();
    expect(media.listenerCount()).toBe(0);
  });
});
