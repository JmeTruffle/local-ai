import { describe, expect, it } from "vitest";

import contract from "./contract.fixture.json";
import { parseUpdateStatus } from "./updater";

describe("update IPC contract (shared with Rust tests)", () => {
  it("parses the update status", () => {
    expect(parseUpdateStatus(contract.updateStatus)).toEqual(contract.updateStatus);
  });

  it("parses a failed state", () => {
    const status = { ...contract.updateStatus, state: contract.updateFailed };
    expect(parseUpdateStatus(status)).toEqual(status);
  });

  it.each([
    { ...contract.updateStatus, seq: -1 },
    { ...contract.updateStatus, state: { state: "exploding" } },
    { ...contract.updateStatus, state: { state: "failed", code: "SOMETHING_NEW", message: "x" } },
    { ...contract.updateStatus, state: { state: "postponed", reason: "BUSY" } },
    { ...contract.updateStatus, state: { state: "downloading", received: "1", total: null } },
    { ...contract.updateStatus, update: { version: 2 } },
    { ...contract.updateStatus, tokenSaved: "yes" },
  ])("rejects malformed status %#", (payload) => {
    expect(parseUpdateStatus(payload)).toBeNull();
  });
});
