#!/usr/bin/env node
// Checks that every place carrying the app version agrees, and that
// CHANGELOG.md has a section for it. Used by CI and by release.yml.
//
//   node scripts/check-version.mjs            -> prints the version
//   node scripts/check-version.mjs --notes F  -> also writes the CHANGELOG section to F
import { readFileSync, writeFileSync } from "node:fs";

// Windows checkouts may have CRLF line endings.
const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8").replaceAll("\r\n", "\n");
const fail = (message) => {
  console.error(`check-version: ${message}`);
  process.exit(1);
};

const pkg = JSON.parse(read("package.json")).version;
const lock = JSON.parse(read("package-lock.json"));
const conf = JSON.parse(read("src-tauri/tauri.conf.json")).version;
const cargo = /^\[package\][^[]*?^version\s*=\s*"([^"]+)"/ms.exec(read("src-tauri/Cargo.toml"))?.[1];
const cargoLock = /\[\[package\]\]\nname = "local-ai"\nversion = "([^"]+)"/.exec(
  read("src-tauri/Cargo.lock"),
)?.[1];

const found = {
  "package.json": pkg,
  "package-lock.json": lock.version,
  "package-lock.json packages['']": lock.packages?.[""]?.version,
  "src-tauri/tauri.conf.json": conf,
  "src-tauri/Cargo.toml": cargo,
  "src-tauri/Cargo.lock": cargoLock,
};
for (const [where, version] of Object.entries(found)) {
  if (version !== pkg) fail(`${where} has version ${version}, package.json has ${pkg}`);
}
if (!/^\d+\.\d+\.\d+$/.test(pkg)) fail(`version ${pkg} is not plain X.Y.Z`);

// "## [X.Y.Z] - YYYY-MM-DD" up to the next "## " heading.
const changelog = read("CHANGELOG.md");
const heading = new RegExp(`^## \\[${pkg.replaceAll(".", "\\.")}\\][^\\n]*\\n`, "m").exec(changelog);
if (!heading) fail(`CHANGELOG.md has no "## [${pkg}]" section`);
const rest = changelog.slice(heading.index + heading[0].length);
const notes = rest.slice(0, rest.search(/^## /m) === -1 ? undefined : rest.search(/^## /m)).trim();
if (notes === "") fail(`CHANGELOG.md section ${pkg} is empty`);

const notesIndex = process.argv.indexOf("--notes");
if (notesIndex !== -1) {
  const target = process.argv[notesIndex + 1];
  if (!target) fail("--notes needs a file name");
  writeFileSync(target, `${notes}\n`);
}
console.log(pkg);
