import { describe, expect, it } from "vitest";
import { parseDuration } from "./solution";

describe("parseDuration", () => {
  it("parses single units", () => {
    expect(parseDuration("250ms")).toBe(250);
    expect(parseDuration("2s")).toBe(2000);
    expect(parseDuration("3m")).toBe(180_000);
    expect(parseDuration("1h")).toBe(3_600_000);
    expect(parseDuration("1d")).toBe(86_400_000);
  });

  it("sums several parts separated by optional spaces", () => {
    expect(parseDuration("1h 30m")).toBe(5_400_000);
    expect(parseDuration("1h30m15s")).toBe(5_415_000);
    expect(parseDuration("  2m   5s  ")).toBe(125_000);
  });

  it("accepts decimal values", () => {
    expect(parseDuration("1.5s")).toBe(1500);
    expect(parseDuration("0.25h")).toBe(900_000);
  });

  it("rounds the total to the nearest millisecond", () => {
    expect(parseDuration("0.0004s")).toBe(0);
    expect(parseDuration("1.0006s")).toBe(1001);
  });

  it("rejects invalid input with a SyntaxError", () => {
    for (const bad of ["", "   ", "10", "5x", "h", "1h 1h", "1m1h", "-1s", "1..5s", "1s2", "1 s"]) {
      expect(() => parseDuration(bad), bad).toThrow(SyntaxError);
    }
  });
});
