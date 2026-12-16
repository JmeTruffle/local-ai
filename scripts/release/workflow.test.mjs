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
const check = await read("windows-check.yml");
const ci = await read("ci.yml");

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

describe("ci.yml and the release guard", () => {
  // release.yml signs only a commit whose CI push run succeeded, so every commit on
  // main, documentation-only ones included, must get a complete run.
  it("runs on every push to main, uncancelled and unfiltered", () => {
    expect(release).toContain("actions/workflows/ci.yml/runs?head_sha=$SHA&event=push&status=success");
    expect(ci).toMatch(/\n {2}push:\n {4}branches: \[main\]\n {2}pull_request:\n/);
    expect(ci).toContain("cancel-in-progress: ${{ github.event_name == 'pull_request' }}");
  });
});

describe("caches", () => {
  const cacheKey = (workflow) => /key: (cargo-windows-[^\n]+)/.exec(workflow)?.[1];

  // A cache saved by a PR is visible to that PR alone; main's cache serves every PR.
  it("are saved only from pushes to main", () => {
    for (const workflow of [ci, check, windows]) {
      expect(workflow).not.toMatch(/actions\/cache@/);
      const saves = workflow.split("actions/cache/save@").length - 1;
      const guarded =
        workflow.match(/- if: github\.event_name == 'push' && [^\n]+\n\s+uses: actions\/cache\/save@/g) ?? [];
      expect(guarded).toHaveLength(saves);
    }
    expect(windows).not.toContain("actions/cache/save@");
  });

  it("the full Windows build restores the dependencies the Windows check saves", () => {
    expect(cacheKey(check)).toBeDefined();
    expect(cacheKey(windows)).toBe(cacheKey(check));
    for (const setting of ['CARGO_PROFILE_DEV_DEBUG: "0"', 'CARGO_PROFILE_TEST_DEBUG: "0"']) {
      expect(check).toContain(setting);
      expect(windows).toContain(setting);
    }
  });
});

describe("Windows upgrade checks", () => {
  it("use the published v0.2.1 installer with a fixed SHA-256 instead of building old releases", () => {
    expect(windows).toMatch(/V021_SHA256: [0-9a-f]{64}\n/);
    expect(windows).toContain('echo "$V021_SHA256  $dir/$V021_SETUP" | sha256sum -c -');
    expect(windows).not.toMatch(/\n\s+ref: [0-9a-f]{40}\n/);
    expect(windows.match(/npx tauri build/g)).toHaveLength(1);
  });
});
