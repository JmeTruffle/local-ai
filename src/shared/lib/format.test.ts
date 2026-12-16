import { describe, expect, it } from "vitest";

import { formatBytes } from "./format";

describe("formatBytes", () => {
  it("picks the largest binary unit below 1024", () => {
    expect(formatBytes(512)).toBe("512 байт");
    expect(formatBytes(1536)).toBe("1,5 КиБ");
    expect(formatBytes(52428800)).toBe("50,0 МиБ");
    expect(formatBytes(6.5 * 1024 ** 3)).toBe("6,5 ГиБ");
  });
});
