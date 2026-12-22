import { describe, expect, it } from "vitest";

import type { ModelProfile, RuntimeState } from "@/shared/ipc/runtime";

import { biggerProfile } from "./biggerProfile";

const profile = (id: string, ctxSize: number): ModelProfile => ({
  id,
  name: id,
  ctxSize,
  gpuLayers: 99,
  parallel: 1,
  cacheRamMib: 0,
  port: 8080,
  cacheType: "f16",
});
const profiles = [profile("32k", 32768), profile("8k", 8192), profile("16k", 16384)];
const ready = (profileId: string): RuntimeState => ({
  state: "ready",
  profileId,
  port: 8080,
  pid: 1,
  checks: { authEnforced: true, corsRestricted: true, modelPathMatches: true, ctxSize: null },
});

describe("biggerProfile", () => {
  it("offers the next larger context of a model the app runs", () => {
    expect(biggerProfile(profiles, ready("8k"))?.id).toBe("16k");
    expect(biggerProfile(profiles, ready("16k"))?.id).toBe("32k");
    expect(biggerProfile(profiles, ready("32k"))).toBeNull();
  });

  it("offers nothing for an external server or a stopped model", () => {
    expect(biggerProfile(profiles, { state: "external", port: 8080, healthy: true })).toBeNull();
    expect(biggerProfile(profiles, { state: "stopped" })).toBeNull();
    expect(biggerProfile(profiles, undefined)).toBeNull();
  });
});
