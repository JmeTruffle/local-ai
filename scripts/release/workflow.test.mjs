import { readFile } from "node:fs/promises";

import { describe, expect, it } from "vitest";

// Regression: the first release run passed "$VERSION" through PowerShell, the
// default shell of the Windows build job, so the guard got an empty version.
// Windows checkouts have CRLF line endings (core.autocrlf).
const workflow = (
  await readFile(new URL("../../.github/workflows/release.yml", import.meta.url), "utf8")
).replace(/\r\n/g, "\n");

describe("release.yml", () => {
  it("runs every step in bash by default", () => {
    expect(workflow).toMatch(/^defaults:\n {2}run:\n {4}shell: bash\n/m);
  });

  it("never switches a step to another shell", () => {
    const shells = [...workflow.matchAll(/^\s+shell:\s*(\S+)/gm)].map((m) => m[1]);
    expect(shells.length).toBeGreaterThan(0);
    expect(shells.every((shell) => shell === "bash")).toBe(true);
  });

  it("passes the version to the guard from the step environment", () => {
    expect(workflow).toMatch(
      /shell: bash\n\s+env:\n(?:\s+\w+: .+\n)*?\s+VERSION: \$\{\{ steps\.version\.outputs\.version \}\}\n(?:\s+\w+: .+\n)*?\s+run: node scripts\/release\/github\.mjs guard "\$VERSION"/,
    );
  });
});
