import { describe, expect, it } from "vitest";

import contract from "./contract.fixture.json";
import { toIpcError } from "./dto";
import { parseLogTail, parseRuntimeOverview, parseRuntimeSnapshot } from "./runtime";

describe("runtime IPC contract (shared with Rust tests)", () => {
  it("parses the runtime overview", () => {
    expect(parseRuntimeOverview(contract.runtimeOverview)).toEqual(contract.runtimeOverview);
  });

  it("parses a failed snapshot and a runtime command error", () => {
    expect(parseRuntimeSnapshot(contract.runtimeFailed)).toEqual(contract.runtimeFailed);
    expect(toIpcError(contract.runtimeError)).toEqual(contract.runtimeError);
  });
});

describe("runtime validators reject malformed payloads", () => {
  const ready = contract.runtimeOverview.runtime;

  it.each([
    { ...ready, seq: -1 },
    { ...ready, state: { state: "running" } },
    { ...ready, state: { ...ready.state, port: 70000 } },
    { ...ready, state: { state: "failed", code: "SOMETHING_NEW", message: "x", processAlive: false } },
    { ...ready, state: { state: "starting", phase: "warming", profileId: "a", port: 8080, pid: null } },
    { ...ready, preflight: { ...ready.preflight, warnings: [{ code: "LOW_RAM" }] } },
    { ...ready, build: { version: 1 } },
  ])("parseRuntimeSnapshot rejects variant %#", (payload) => {
    expect(parseRuntimeSnapshot(payload)).toBeNull();
  });

  it("rejects settings with retyped fields", () => {
    const { settings } = contract.runtimeOverview;
    expect(parseRuntimeOverview({ runtime: ready, settings: { ...settings, autostart: "yes" } })).toBeNull();
    expect(
      parseRuntimeOverview({
        runtime: ready,
        settings: { ...settings, profiles: [{ ...settings.profiles[0], ctxSize: "8K" }] },
      }),
    ).toBeNull();
  });

  it("accepts only arrays of strings as log tail", () => {
    expect(parseLogTail(["a", "b"])).toEqual(["a", "b"]);
    expect(parseLogTail(["a", 1])).toBeNull();
    expect(parseLogTail("a")).toBeNull();
  });
});
