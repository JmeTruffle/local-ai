#!/usr/bin/env node
// Builds the fixed text the benchmark feeds to the model: this repository's
// own Rust and TypeScript sources at the current commit, in a stable order,
// each file preceded by a `===== FILE: <path>` line.
//
//   node scripts/bench/make-corpus.mjs <out.txt>
//
// bench-bonsai.ps1 uses it for long prompts and llama-perplexity.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const INCLUDE = [/^src-tauri\/src\/.*\.rs$/, /^src\/.*\.tsx?$/];

const out = process.argv[2];
if (!out) {
  console.error("usage: make-corpus.mjs <out.txt>");
  process.exit(2);
}
const files = execFileSync("git", ["ls-files"], { cwd: ROOT, encoding: "utf8" })
  .split("\n")
  .filter((file) => INCLUDE.some((pattern) => pattern.test(file)))
  .sort();
const commit = execFileSync("git", ["rev-parse", "--short", "HEAD"], { cwd: ROOT, encoding: "utf8" }).trim();
const parts = files.map(
  (file) => `===== FILE: ${file}\n${readFileSync(path.join(ROOT, file), "utf8").replace(/\r\n/g, "\n")}`,
);
writeFileSync(out, parts.join("\n"));
console.log(`${files.length} files, ${parts.join("\n").length} chars, commit ${commit}`);
