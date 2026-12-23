import { describe, expect, it } from "vitest";

import contract from "./contract.fixture.json";
import { parseResourcesSnapshot } from "./resources";

describe("resources IPC contract (shared with Rust tests)", () => {
  it("parses the snapshot as Rust serializes it", () => {
    expect(parseResourcesSnapshot(contract.resourcesSnapshot)).toEqual(contract.resourcesSnapshot);
  });

  it("refuses another version and zeros in place of missing values", () => {
    expect(parseResourcesSnapshot({ ...contract.resourcesSnapshot, version: 2 })).toBeNull();
    expect(
      parseResourcesSnapshot({
        ...contract.resourcesSnapshot,
        gpu: { ...contract.resourcesSnapshot.gpu, vramUsedBytes: -1 },
      }),
    ).toBeNull();
    expect(parseResourcesSnapshot({ ...contract.resourcesSnapshot, disks: [{ role: "temp" }] })).toBeNull();
  });
});
