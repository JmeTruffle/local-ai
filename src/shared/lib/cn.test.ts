import { describe, expect, it } from "vitest";

import { cn } from "./cn";

describe("cn", () => {
  it("keeps a type-scale size next to a text colour", () => {
    expect(cn("text-meta", "text-muted-foreground")).toBe("text-meta text-muted-foreground");
  });

  it("still lets a later size or colour win", () => {
    expect(cn("text-meta", "text-caption")).toBe("text-caption");
    expect(cn("text-muted-foreground", "text-warning")).toBe("text-warning");
  });
});
