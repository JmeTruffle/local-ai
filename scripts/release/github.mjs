#!/usr/bin/env node
// GitHub side of release.yml (docs/RELEASES.md, section 3). No dependencies:
// the draft job runs it with plain Node, without npm install.
//
//   node github.mjs guard <version>
//     No tag or release (draft included, if the token can see drafts) exists
//     for v<version>, and <version> is newer than every published release.
//   node github.mjs draft <version> <commit-sha> <dir>
//     Repeats the guard, creates the draft from <dir> (installer, .sig,
//     notes.md), uploads installer, signature, SHA256SUMS and latest.json,
//     re-reads the draft and checks the asset set. Writes <dir>/release.json
//     and <dir>/latest.json for the check-release job.
//
// Every GitHub error fails the run: nothing is assumed absent unless GitHub
// answered so. From the command line the token goes only to api.github.com
// and uploads.github.com; tests pass a loopback fake GitHub to createClient.
import { createHash } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";

export const PRODUCTION = {
  api: "https://api.github.com",
  uploads: "https://uploads.github.com",
};
export const TARGET = "windows-x86_64";
const PER_PAGE = 100;
const MAX_PAGES = 100;
const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

export class ReleaseError extends Error {}

/** Plain X.Y.Z (the only form check-version.mjs allows) as BigInts, or null. */
export function parseVersion(text) {
  const match = VERSION.exec(text);
  return match ? match.slice(1).map(BigInt) : null;
}

export function compareVersions(a, b) {
  for (let i = 0; i < 3; i += 1) {
    if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
  }
  return 0;
}

export const installerName = (version) => `Local.AI_${version}_x64-setup.exe`;

export function createClient({ token, repo, base = PRODUCTION, fetch = globalThis.fetch }) {
  if (!token) throw new ReleaseError("GH_TOKEN is not set");
  if (!/^[\w.-]+\/[\w.-]+$/.test(repo ?? "")) throw new ReleaseError(`bad repository ${repo}`);

  async function request(method, url, { body, contentType, allow404 = false } = {}) {
    let response;
    try {
      response = await fetch(url, {
        method,
        body,
        redirect: "error",
        headers: {
          Accept: "application/vnd.github+json",
          Authorization: `Bearer ${token}`,
          "User-Agent": "local-ai-release",
          "X-GitHub-Api-Version": "2022-11-28",
          ...(contentType ? { "Content-Type": contentType } : {}),
        },
      });
    } catch (error) {
      throw new ReleaseError(`${method} ${url}: ${error.message}`);
    }
    if (allow404 && response.status === 404) return null;
    if (!response.ok) {
      throw new ReleaseError(`${method} ${url}: HTTP ${response.status}`);
    }
    try {
      return await response.json();
    } catch {
      throw new ReleaseError(`${method} ${url}: response is not JSON`);
    }
  }

  /** All pages of a list endpoint; a page shorter than PER_PAGE is the last one. */
  async function list(endpoint) {
    const items = [];
    for (let page = 1; page <= MAX_PAGES; page += 1) {
      const url = `${base.api}/repos/${repo}/${endpoint}?per_page=${PER_PAGE}&page=${page}`;
      const chunk = await request("GET", url);
      if (!Array.isArray(chunk)) throw new ReleaseError(`GET ${url}: not a list`);
      items.push(...chunk);
      if (chunk.length < PER_PAGE) return items;
    }
    throw new ReleaseError(`${endpoint}: more than ${MAX_PAGES} pages`);
  }

  return {
    repo,
    base,
    list,
    request,
    assetUrl: (id) => `${base.api}/repos/${repo}/releases/assets/${id}`,
    createRelease: (fields) =>
      request("POST", `${base.api}/repos/${repo}/releases`, {
        body: JSON.stringify(fields),
        contentType: "application/json",
      }),
    getRelease: (id) => request("GET", `${base.api}/repos/${repo}/releases/${id}`),
    upload: (id, name, bytes) =>
      request(
        "POST",
        `${base.uploads}/repos/${repo}/releases/${id}/assets?name=${encodeURIComponent(name)}`,
        { body: bytes, contentType: "application/octet-stream" },
      ),
  };
}

/** Fails unless <version> is new: no tag, no release, newer than all published. */
export async function guard(client, version) {
  const wanted = parseVersion(version);
  if (!wanted) throw new ReleaseError(`version ${version} is not X.Y.Z`);
  const tag = `v${version}`;

  const refs = await client.list(`git/matching-refs/tags/${tag}`);
  if (refs.some((ref) => ref.ref === `refs/tags/${tag}`)) {
    throw new ReleaseError(`tag ${tag} already exists`);
  }

  let latest = null;
  for (const release of await client.list("releases")) {
    if (release.tag_name === tag) {
      throw new ReleaseError(`a release for ${tag} already exists (draft: ${release.draft})`);
    }
    if (release.draft) continue;
    const published = parseVersion(String(release.tag_name).replace(/^v/, ""));
    if (!published || !String(release.tag_name).startsWith("v")) {
      throw new ReleaseError(`published release has unexpected tag ${release.tag_name}`);
    }
    if (!latest || compareVersions(published, latest.version) > 0) {
      latest = { tag: release.tag_name, version: published };
    }
  }
  if (latest && compareVersions(wanted, latest.version) <= 0) {
    throw new ReleaseError(`${tag} is not newer than the published ${latest.tag}`);
  }
  return latest?.tag ?? null;
}

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** Release description: CHANGELOG notes, then the commit and installer hash. */
export function draftBody(notes, commit, installer, hash) {
  return `${notes.trimEnd()}\n\n---\nCommit: \`${commit}\`\nSHA-256 \`${installer}\`: \`${hash}\`\n`;
}

export async function createDraft(client, { version, commit, dir, now = new Date() }) {
  if (!/^[0-9a-f]{40}$/.test(commit)) throw new ReleaseError(`bad commit ${commit}`);
  await guard(client, version);

  const installer = installerName(version);
  const installerBytes = await readFile(path.join(dir, installer));
  const signature = (await readFile(path.join(dir, `${installer}.sig`), "utf8")).trimEnd();
  const notes = await readFile(path.join(dir, "notes.md"), "utf8");
  const hash = sha256(installerBytes);
  if (!signature) throw new ReleaseError("signature file is empty");

  const tag = `v${version}`;
  const created = await client.createRelease({
    tag_name: tag,
    target_commitish: commit,
    name: tag,
    body: draftBody(notes, commit, installer, hash),
    draft: true,
    prerelease: false,
  });
  if (created?.draft !== true || created.tag_name !== tag || !Number.isSafeInteger(created.id)) {
    throw new ReleaseError("GitHub did not create the expected draft");
  }

  const sums = Buffer.from(`${hash}  ${installer}\n`);
  await writeFile(path.join(dir, "SHA256SUMS"), sums);
  const installerAsset = await client.upload(created.id, installer, installerBytes);
  if (installerAsset?.url !== client.assetUrl(installerAsset?.id)) {
    throw new ReleaseError("installer asset has an unexpected API URL");
  }
  const manifest = {
    version,
    notes: notes.trimEnd(),
    pub_date: now.toISOString().replace(/\.\d{3}Z$/, "Z"),
    platforms: { [TARGET]: { signature, url: installerAsset.url } },
  };
  const manifestBytes = Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`);
  const expected = new Map([
    [installer, installerBytes.length],
    [`${installer}.sig`, Buffer.byteLength(`${signature}\n`)],
    ["SHA256SUMS", sums.length],
    ["latest.json", manifestBytes.length],
  ]);
  await client.upload(created.id, `${installer}.sig`, Buffer.from(`${signature}\n`));
  await client.upload(created.id, "SHA256SUMS", sums);
  await client.upload(created.id, "latest.json", manifestBytes);

  const release = await client.getRelease(created.id);
  checkDraft(release, { tag, commit, expected, installerUrl: installerAsset.url });
  await writeFile(path.join(dir, "release.json"), `${JSON.stringify(release, null, 2)}\n`);
  await writeFile(path.join(dir, "latest.json"), manifestBytes);
  return { id: created.id, sha256: hash };
}

/** The draft as GitHub now reports it has exactly the uploaded assets. */
export function checkDraft(release, { tag, commit, expected, installerUrl }) {
  if (release?.draft !== true || release.tag_name !== tag) {
    throw new ReleaseError(`release ${tag} is not the draft that was created`);
  }
  if (release.target_commitish !== commit) {
    throw new ReleaseError(`draft targets ${release.target_commitish}, not ${commit}`);
  }
  const assets = Array.isArray(release.assets) ? release.assets : [];
  const names = assets.map((asset) => asset.name).sort();
  const wanted = [...expected.keys()].sort();
  if (names.join("\n") !== wanted.join("\n")) {
    throw new ReleaseError(`draft assets are [${names.join(", ")}], expected [${wanted.join(", ")}]`);
  }
  for (const asset of assets) {
    if (asset.state !== "uploaded" || asset.size !== expected.get(asset.name)) {
      throw new ReleaseError(`asset ${asset.name} is ${asset.state}, ${asset.size} bytes`);
    }
  }
  const installer = assets.find((asset) => asset.name === wanted.find((n) => n.endsWith(".exe")));
  if (installer.url !== installerUrl) {
    throw new ReleaseError("latest.json does not point at the draft's installer");
  }
}

async function main(argv, env) {
  const client = createClient({
    token: env.GH_TOKEN,
    repo: env.GITHUB_REPOSITORY,
  });
  const [command, ...args] = argv;
  if (command === "guard" && args.length === 1) {
    const latest = await guard(client, args[0]);
    console.log(`v${args[0]} is new; latest published: ${latest ?? "none"}`);
  } else if (command === "draft" && args.length === 3) {
    const [version, commit, dir] = args;
    const { id, sha256: hash } = await createDraft(client, { version, commit, dir });
    console.log(`draft v${version} (id ${id}) for ${commit}, installer SHA-256 ${hash}`);
  } else {
    throw new ReleaseError("usage: github.mjs guard <version> | draft <version> <sha> <dir>");
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  main(process.argv.slice(2), process.env).catch((error) => {
    console.error(`::error::${error.message}`);
    process.exit(1);
  });
}
