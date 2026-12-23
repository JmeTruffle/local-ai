import { describe, expect, it } from "vitest";

import contract from "./contract.fixture.json";
import { parseAppInfo, parseSettings, parseStorageUsage, toIpcError } from "./dto";

describe("IPC contract (shared with Rust tests)", () => {
  it("parses the ready app info payload", () => {
    expect(parseAppInfo(contract.appInfoReady)).toEqual(contract.appInfoReady);
  });

  it("parses the unavailable app info payload", () => {
    expect(parseAppInfo(contract.appInfoUnavailable)).toEqual(contract.appInfoUnavailable);
  });

  it("parses settings and backend errors", () => {
    expect(parseSettings(contract.settings)).toEqual({
      sidebarCollapsed: true,
      lastConversationId: 7,
      defaultReasoningMode: "deep",
    });
    expect(parseSettings({ ...contract.settings, defaultReasoningMode: "xhigh" })).toBeNull();
    // A v0.2.1 payload shape is not accepted: the theme is gone from the contract.
    expect(parseSettings({ theme: "dark" })).toBeNull();
    expect(toIpcError(contract.error)).toEqual(contract.error);
  });
});

describe("storage usage", () => {
  it("parses the contract payload", () => {
    expect(parseStorageUsage(contract.storageUsage)).toEqual(contract.storageUsage);
    expect(parseStorageUsage({ ...contract.storageUsage, migratedFrom: null })?.migratedFrom).toBeNull();
  });

  it.each([
    { bytes: -1 },
    { bytes: 1.5 },
    { files: "3" },
    { incomplete: "no" },
    { computedAtMs: null },
    { dataDir: null },
    { migratedFrom: 7 },
  ])("rejects %j", (patch) => {
    expect(parseStorageUsage({ ...contract.storageUsage, ...patch })).toBeNull();
  });
});

describe("validators reject malformed payloads", () => {
  it.each([
    null,
    "dark",
    [],
    {},
    { sidebarCollapsed: "true", lastConversationId: null },
    { sidebarCollapsed: 1, lastConversationId: null },
    { sidebarCollapsed: true },
    { sidebarCollapsed: true, lastConversationId: 0 },
  ])("parseSettings(%j) is null", (payload) => {
    expect(parseSettings(payload)).toBeNull();
  });

  it("rejects app info with a missing or retyped field", () => {
    const { appVersion: _omit, ...missing } = contract.appInfoReady;
    expect(parseAppInfo(missing)).toBeNull();
    expect(parseAppInfo({ ...contract.appInfoReady, dataDir: 42 })).toBeNull();
    expect(
      parseAppInfo({
        ...contract.appInfoReady,
        storage: { state: "ready", databasePath: "x", schemaVersion: 1.5 },
      }),
    ).toBeNull();
    expect(parseAppInfo({ ...contract.appInfoReady, storage: { state: "broken" } })).toBeNull();
  });

  it("maps unknown rejections to IPC_FAILURE without trusting their code", () => {
    expect(toIpcError("command set_theme not allowed by ACL")).toEqual({
      code: "IPC_FAILURE",
      message: "command set_theme not allowed by ACL",
    });
    expect(toIpcError({ code: "SOMETHING_ELSE", message: "x" }).code).toBe("IPC_FAILURE");
    expect(toIpcError(new Error("boom"))).toEqual({ code: "IPC_FAILURE", message: "boom" });
    expect(toIpcError(undefined).code).toBe("IPC_FAILURE");
  });
});
