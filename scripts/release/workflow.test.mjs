import { readFile } from "node:fs/promises";

import { describe, expect, it } from "vitest";

// Windows checkouts used to have CRLF line endings; normalize to be safe.
const read = async (name) =>
  (await readFile(new URL(`../../.github/workflows/${name}`, import.meta.url), "utf8")).replace(
    /\r\n/g,
    "\n",
  );
const release = await read("release.yml");
const windows = await read("windows-build.yml");

/** Text of one job: from its key to the next job key. */
function job(workflow, name) {
  const start = workflow.indexOf(`\n  ${name}:\n`);
  expect(start, name).toBeGreaterThan(-1);
  const next = workflow.slice(start + 1).search(/\n {2}[\w-]+:\n/);
  return next === -1 ? workflow.slice(start) : workflow.slice(start, start + 1 + next);
}

describe("release.yml", () => {
  // Regression: the first release run passed "$VERSION" through PowerShell, the
  // default shell of the Windows build job, so the guard got an empty version.
  it("runs every step in bash", () => {
    expect(release).toMatch(/^defaults:\n {2}run:\n {4}shell: bash\n/m);
    const shells = [...release.matchAll(/^\s+shell:\s*(\S+)/gm)].map((m) => m[1]);
    expect(shells.every((shell) => shell === "bash")).toBe(true);
  });

  it("passes the version to the guard from the step environment", () => {
    expect(release).toMatch(
      /shell: bash\n\s+env:\n(?:\s+\w+: .+\n)*?\s+VERSION: \$\{\{ steps\.version\.outputs\.version \}\}\n(?:\s+\w+: .+\n)*?\s+run: node scripts\/release\/github\.mjs guard "\$VERSION"/,
    );
  });

  it("uses no cache of any kind", () => {
    expect(release).not.toMatch(/actions\/cache@/);
    expect(release).not.toMatch(/^\s+cache:/m);
    const setups = release.match(/uses: actions\/setup-node@/g) ?? [];
    const disabled = release.match(/\n\s+package-manager-cache: false\n/g) ?? [];
    expect(setups.length).toBeGreaterThan(0);
    expect(disabled).toHaveLength(setups.length);
  });

  it("never hides a failed command substitution inside echo", () => {
    expect(release).not.toMatch(/echo "[^"\n]*\$\(/);
    expect(windows).not.toMatch(/echo "[^"\n]*\$\(/);
  });
});

describe("Windows CI runs what the release runs", () => {
  it("has the build job's steps, with the same scripts", () => {
    const build = job(release, "build");
    const win = job(windows, "windows");
    for (const command of [
      'bash scripts/release/version.sh "$RUNNER_TEMP/notes.md"',
      "bash scripts/release/quality-gates.sh",
      "npx tauri build --bundles nsis -- --locked",
      'bash scripts/release/package.sh "$VERSION" "$RUNNER_TEMP/notes.md" "$RUNNER_TEMP/out"',
    ]) {
      expect(build, command).toContain(command);
      expect(win, command).toContain(command);
    }
  });

  it("rehearses the sign, verify, draft and check-draft jobs with their commands", () => {
    const rehearsal = job(windows, "release-rehearsal");
    for (const command of [
      "npm ci --ignore-scripts --no-audit --no-fund",
      "npm audit signatures",
      "bash scripts/release/check-cli-provenance.sh",
      'echo "$EXPECTED  out/Local.AI_${VERSION}_x64-setup.exe" | sha256sum -c -',
      'node_modules/.bin/tauri signer sign --app-version "$VERSION" "out/Local.AI_${VERSION}_x64-setup.exe"',
    ]) {
      expect(job(release, "sign"), command).toContain(command);
      expect(rehearsal, command).toContain(command);
    }
    expect(job(release, "draft")).toContain('node scripts/release/github.mjs draft "$VERSION" "$SHA" out');
    expect(job(release, "check-draft")).toContain("check-release");
    expect(rehearsal).toContain("node scripts/release/dry-run.mjs out");
    expect(rehearsal).toContain("verify-update check-release");
  });
});
