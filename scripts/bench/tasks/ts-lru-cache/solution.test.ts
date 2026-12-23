import { describe, expect, it } from "vitest";
import { LruCache } from "./solution";

describe("LruCache", () => {
  it("rejects a capacity that is not a positive integer", () => {
    expect(() => new LruCache<string, number>(0)).toThrow(RangeError);
    expect(() => new LruCache<string, number>(-1)).toThrow(RangeError);
    expect(() => new LruCache<string, number>(1.5)).toThrow(RangeError);
  });

  it("stores and returns values", () => {
    const cache = new LruCache<string, number>(2);
    cache.set("a", 1);
    expect(cache.get("a")).toBe(1);
    expect(cache.get("missing")).toBeUndefined();
    expect(cache.has("a")).toBe(true);
    expect(cache.size).toBe(1);
  });

  it("evicts the least recently used entry", () => {
    const cache = new LruCache<string, number>(2);
    cache.set("a", 1);
    cache.set("b", 2);
    cache.get("a");
    cache.set("c", 3);
    expect(cache.has("b")).toBe(false);
    expect(cache.keys()).toEqual(["a", "c"]);
  });

  it("set on an existing key updates the value and the recency", () => {
    const cache = new LruCache<string, number>(2);
    cache.set("a", 1);
    cache.set("b", 2);
    cache.set("a", 10);
    cache.set("c", 3);
    expect(cache.get("a")).toBe(10);
    expect(cache.has("b")).toBe(false);
    expect(cache.size).toBe(2);
  });

  it("has() does not change the recency", () => {
    const cache = new LruCache<string, number>(2);
    cache.set("a", 1);
    cache.set("b", 2);
    cache.has("a");
    cache.set("c", 3);
    expect(cache.has("a")).toBe(false);
  });

  it("delete removes an entry and reports whether it existed", () => {
    const cache = new LruCache<number, string>(3);
    cache.set(1, "x");
    expect(cache.delete(1)).toBe(true);
    expect(cache.delete(1)).toBe(false);
    expect(cache.size).toBe(0);
  });

  it("keeps undefined values distinguishable with has()", () => {
    const cache = new LruCache<string, number | undefined>(1);
    cache.set("u", undefined);
    expect(cache.has("u")).toBe(true);
    expect(cache.size).toBe(1);
  });
});
