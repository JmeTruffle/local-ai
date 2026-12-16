import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import { startFakeGitHub } from "./fake-github.mjs";
import {
  checkDraft,
  compareVersions,
  createClient,
  createDraft,
  guard,
  installerName,
  parseVersion,
} from "./github.mjs";

const repo = "JmeTruffle/local-ai";
const token = "test-token";
const commit = "0123456789abcdef0123456789abcdef01234567";
let fake;
let dir;

afterEach(async () => {
  await fake?.close();
  fake = undefined;
  if (dir) await rm(dir, { recursive: true, force: true });
  dir = undefined;
});

async function github(seed = {}) {
  fake = await startFakeGitHub({ repo, token, ...seed });
  return createClient({ token, repo, base: { api: fake.base, uploads: fake.base } });
}

const published = (tag) => ({ tag_name: tag, draft: false, prerelease: false });

describe("versions", () => {
  it("compares numerically, not as text", () => {
    expect(compareVersions(parseVersion("0.10.0"), parseVersion("0.9.9"))).toBe(1);
    expect(compareVersions(parseVersion("1.0.0"), parseVersion("0.99.99"))).toBe(1);
    expect(compareVersions(parseVersion("0.2.1"), parseVersion("0.2.1"))).toBe(0);
    expect(compareVersions(parseVersion("0.2.1"), parseVersion("0.2.10"))).toBe(-1);
  });

  it("accepts only plain X.Y.Z", () => {
    for (const bad of ["v0.2.1", "0.2", "0.2.1-beta.1", "0.2.1+b", "01.2.3", " 0.2.1"]) {
      expect(parseVersion(bad), bad).toBeNull();
    }
  });
});

describe("guard", () => {
  it("passes with no releases and no tags", async () => {
    expect(await guard(await github(), "0.2.1")).toBeNull();
  });

  it("requires a version strictly newer than every published release", async () => {
    const client = await github({
      releases: [published("v0.9.0"), published("v0.10.0"), published("v0.2.0")],
    });
    await expect(guard(client, "0.9.5")).rejects.toThrow("not newer than the published v0.10.0");
    await expect(guard(client, "0.10.0")).rejects.toThrow("already exists");
    expect(await guard(client, "0.10.1")).toBe("v0.10.0");
  });

  it("ignores drafts for the version order but refuses a draft with the tag", async () => {
    const client = await github({
      releases: [{ tag_name: "v0.3.0", draft: true }, published("v0.2.0")],
    });
    expect(await guard(client, "0.2.1")).toBe("v0.2.0");
    await expect(guard(client, "0.3.0")).rejects.toThrow("draft: true");
  });

  it("finds an existing release on a later page", async () => {
    const releases = Array.from({ length: 150 }, (_, i) => published(`v0.0.${i}`));
    releases.splice(120, 0, { tag_name: "v1.0.0", draft: true });
    const client = await github({ releases });
    await expect(guard(client, "1.0.0")).rejects.toThrow("already exists");
    expect(await guard(client, "1.0.1")).toBe("v0.0.149");
  });

  it("finds an existing tag exactly, on any page", async () => {
    const tags = Array.from({ length: 230 }, (_, i) => `v0.2.1${i}`);
    const client = await github({ tags: [...tags, "v0.2.1"] });
    await expect(guard(client, "0.2.1")).rejects.toThrow("tag v0.2.1 already exists");
    // Prefix matches such as v0.2.10 are not the tag itself.
    expect(await guard(await github({ tags }), "0.2.1")).toBeNull();
  });

  it("refuses an unexpected published tag instead of skipping it", async () => {
    const client = await github({ releases: [published("release-1")] });
    await expect(guard(client, "0.2.1")).rejects.toThrow("unexpected tag release-1");
  });

  it.each([
    ["GET", `/repos/${repo}/releases`, 500],
    ["GET", `/repos/${repo}/releases`, 404],
    ["GET", `/repos/${repo}/releases`, 403],
    ["GET", `/repos/${repo}/git/matching-refs/tags/v0.2.1`, 500],
    ["GET", `/repos/${repo}/git/matching-refs/tags/v0.2.1`, 404],
  ])("fails closed on %s %s HTTP %i", async (method, route, status) => {
    const client = await github({ fail: { [`${method} ${route}`]: status } });
    await expect(guard(client, "0.2.1")).rejects.toThrow(`HTTP ${status}`);
  });

  it("fails closed when GitHub cannot be reached", async () => {
    const client = await github();
    await fake.close();
    fake = undefined;
    await expect(guard(client, "0.2.1")).rejects.toThrow();
  });

  it("fails closed on a wrong token", async () => {
    fake = await startFakeGitHub({ repo, token });
    const client = createClient({ token: "wrong", repo, base: { api: fake.base, uploads: fake.base } });
    await expect(guard(client, "0.2.1")).rejects.toThrow("HTTP 401");
  });
});

async function releaseDir(version) {
  dir = await mkdtemp(path.join(tmpdir(), "release-"));
  const installer = installerName(version);
  await writeFile(path.join(dir, installer), Buffer.from("installer bytes"));
  await writeFile(path.join(dir, `${installer}.sig`), "c2lnbmF0dXJl\n");
  await writeFile(path.join(dir, "notes.md"), "- Автообновление\n");
  return dir;
}

describe("createDraft", () => {
  it("creates a draft with the full asset set, hashes in the body and a matching latest.json", async () => {
    const client = await github({ releases: [published("v0.2.0")] });
    const out = await releaseDir("0.2.1");
    const now = new Date("2026-12-20T10:00:00.123Z");
    const { id, sha256 } = await createDraft(client, { version: "0.2.1", commit, dir: out, now });

    const release = fake.state.releases.find((r) => r.id === id);
    expect(release).toMatchObject({ tag_name: "v0.2.1", draft: true, target_commitish: commit });
    expect(release.body).toContain("- Автообновление");
    expect(release.body).toContain(`Commit: \`${commit}\``);
    expect(release.body).toContain(`SHA-256 \`Local.AI_0.2.1_x64-setup.exe\`: \`${sha256}\``);
    expect(release.assets.map((a) => a.name).sort()).toEqual([
      "Local.AI_0.2.1_x64-setup.exe",
      "Local.AI_0.2.1_x64-setup.exe.sig",
      "SHA256SUMS",
      "latest.json",
    ]);

    const installer = release.assets.find((a) => a.name.endsWith(".exe"));
    const manifest = JSON.parse(fake.state.uploads["latest.json"].toString());
    expect(manifest).toEqual({
      version: "0.2.1",
      notes: "- Автообновление",
      pub_date: "2026-12-20T10:00:00Z",
      platforms: { "windows-x86_64": { signature: "c2lnbmF0dXJl", url: installer.url } },
    });
    expect(fake.state.uploads["SHA256SUMS"].toString()).toBe(`${sha256}  Local.AI_0.2.1_x64-setup.exe\n`);
    expect(JSON.parse(await readFile(path.join(out, "latest.json"), "utf8"))).toEqual(manifest);
    expect(JSON.parse(await readFile(path.join(out, "release.json"), "utf8")).id).toBe(id);
  });

  it("creates nothing when the guard refuses", async () => {
    const client = await github({ releases: [published("v0.2.1")] });
    await expect(
      createDraft(client, { version: "0.2.1", commit, dir: await releaseDir("0.2.1") }),
    ).rejects.toThrow("already exists");
    expect(fake.state.releases).toHaveLength(1);
  });

  it("fails when an upload fails", async () => {
    // The fake gives the first created release id 1000.
    const client = await github({ fail: { [`POST /repos/${repo}/releases/1000/assets`]: 502 } });
    await expect(
      createDraft(client, { version: "0.2.1", commit, dir: await releaseDir("0.2.1") }),
    ).rejects.toThrow("HTTP 502");
  });

  it("refuses a malformed commit", async () => {
    const client = await github();
    await expect(
      createDraft(client, { version: "0.2.1", commit: "main", dir: await releaseDir("0.2.1") }),
    ).rejects.toThrow("bad commit");
  });
});

describe("checkDraft", () => {
  const url = "https://api.github.com/repos/JmeTruffle/local-ai/releases/assets/1";
  const expected = new Map([
    ["Local.AI_0.2.1_x64-setup.exe", 10],
    ["Local.AI_0.2.1_x64-setup.exe.sig", 5],
    ["SHA256SUMS", 3],
    ["latest.json", 7],
  ]);
  const asset = (name, size, extra = {}) => ({
    name,
    size,
    state: "uploaded",
    url: `${url}${name}`,
    ...extra,
  });
  const release = (assets) => ({ draft: true, tag_name: "v0.2.1", target_commitish: commit, assets });
  const good = () => [...expected].map(([name, size]) => asset(name, size));
  const options = { tag: "v0.2.1", commit, expected, installerUrl: `${url}Local.AI_0.2.1_x64-setup.exe` };

  it("accepts exactly the uploaded set", () => {
    expect(() => checkDraft(release(good()), options)).not.toThrow();
  });

  it.each([
    ["a missing asset", (assets) => assets.slice(1)],
    ["an extra asset", (assets) => [...assets, asset("other.zip", 1)]],
    ["a wrong size", (assets) => assets.map((a) => (a.name === "SHA256SUMS" ? { ...a, size: 4 } : a))],
    ["an unfinished upload", (assets) => assets.map((a) => ({ ...a, state: "starter" }))],
    [
      "another installer URL",
      (assets) => assets.map((a) => (a.name.endsWith(".exe") ? { ...a, url: `${url}9` } : a)),
    ],
  ])("refuses %s", (_, change) => {
    expect(() => checkDraft(release(change(good())), options)).toThrow();
  });

  it("refuses a published release or another commit", () => {
    expect(() => checkDraft({ ...release(good()), draft: false }, options)).toThrow("not the draft");
    expect(() => checkDraft({ ...release(good()), target_commitish: "main" }, options)).toThrow(
      "targets main",
    );
  });
});
