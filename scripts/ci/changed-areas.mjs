#!/usr/bin/env node
// Which parts of the fast CI a change needs (ci.yml, job "changes").
//
//   node scripts/ci/changed-areas.mjs
//
// On a pull request it lists the PR's files through the GitHub API and writes
// `frontend`, `rust` and `release` (true/false) to $GITHUB_OUTPUT. Anything
// else (push to main, manual run) or any error runs everything: a skipped
// check must never be the result of a failure here.
import { appendFile, readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";

const ALL = { frontend: true, rust: true, release: true };

// Files no frontend check reads: Prettier ignores *.md, the rest is Rust,
// Cargo, SQL, NSIS, PowerShell or images.
const NOT_FRONTEND = [
  /\.md$/,
  /\.rs$/,
  /\.toml$/,
  /(^|\/)Cargo\.lock$/,
  /\.sql$/,
  /\.nsh$/,
  /\.ps1$/,
  /^src-tauri\/icons\//,
  /^src-tauri\/tests\/fixtures\//,
];

// Rust also compiles these files in (include_str!) or depends on them.
const RUST = [
  /^src-tauri\//,
  /^tools\//,
  /^rust-toolchain\.toml$/,
  /^src\/shared\/ipc\/contract\.fixture\.json$/,
  /^src\/styles\.css$/,
  /^\.github\/workflows\/ci\.yml$/,
];

// Inputs of the release dry run: release scripts, the verify tool and the
// updater code it builds, the signing CLI from the lockfile, the workflows.
const RELEASE = [
  /^scripts\/release\//,
  /^tools\/verify-update\//,
  /^src-tauri\/src\/updater\//,
  /^src-tauri\/tests\/fixtures\/updater\//,
  /^src-tauri\/tauri\.conf\.json$/,
  /^package(-lock)?\.json$/,
  /^\.github\/workflows\/(ci|release)\.yml$/,
];

// Files carrying the app version: scripts/check-version.mjs runs in the frontend job.
const VERSION = [/^CHANGELOG\.md$/, /^src-tauri\/Cargo\.(toml|lock)$/];

const DOCS = /\.md$/;
const any = (patterns, file) => patterns.some((p) => p.test(file));

/** Areas a list of changed paths needs; an empty or unusable list needs everything. */
export function areas(files) {
  if (!Array.isArray(files) || files.length === 0) return { ...ALL };
  return {
    frontend: files.some((f) => any(VERSION, f) || !any(NOT_FRONTEND, f)),
    rust: files.some((f) => any(RUST, f) && !DOCS.test(f)),
    release: files.some((f) => any(RELEASE, f) && !DOCS.test(f)),
  };
}

async function pullRequestFiles({ repo, number, token, fetch = globalThis.fetch }) {
  const files = [];
  // GitHub lists at most 3000 files of a pull request, 100 per page.
  for (let page = 1; page <= 30; page += 1) {
    const response = await fetch(
      `https://api.github.com/repos/${repo}/pulls/${number}/files?per_page=100&page=${page}`,
      {
        redirect: "error",
        headers: {
          Accept: "application/vnd.github+json",
          Authorization: `Bearer ${token}`,
          "X-GitHub-Api-Version": "2022-11-28",
        },
      },
    );
    if (!response.ok) throw new Error(`pull request files: HTTP ${response.status}`);
    const chunk = await response.json();
    if (!Array.isArray(chunk)) throw new Error("pull request files: not a list");
    for (const file of chunk) {
      files.push(file.filename);
      // A rename changes both places.
      if (file.previous_filename) files.push(file.previous_filename);
    }
    if (chunk.length < 100) return files;
  }
  return null; // over the API limit: run everything
}

async function main() {
  let result = { ...ALL };
  try {
    if (process.env.GITHUB_EVENT_NAME === "pull_request") {
      const event = JSON.parse(await readFile(process.env.GITHUB_EVENT_PATH, "utf8"));
      const files = await pullRequestFiles({
        repo: process.env.GITHUB_REPOSITORY,
        number: event.pull_request.number,
        token: process.env.GH_TOKEN,
      });
      result = areas(files);
      console.log(`${files?.length ?? "too many"} changed files`);
    }
  } catch (error) {
    console.log(`::warning::changed files unknown, running every check: ${error.message}`);
    result = { ...ALL };
  }
  const lines = Object.entries(result).map(([key, value]) => `${key}=${value}`);
  console.log(lines.join("\n"));
  if (process.env.GITHUB_OUTPUT) await appendFile(process.env.GITHUB_OUTPUT, `${lines.join("\n")}\n`);
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) await main();
