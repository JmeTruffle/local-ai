#!/usr/bin/env node
// Checks the coding answers collected by bench-bonsai.ps1: extracts the code
// block, type-checks or compiles it and runs the hidden tests of each task.
//
//   node scripts/bench/evaluate.mjs <bench.json> [more.json ...]
//   node scripts/bench/evaluate.mjs --self-test
//
// Model output is untrusted code: run this only in the disposable cloud
// container or CI, never on the owner's PC. Each step has a time limit.
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync, copyFileSync, existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "..", "..");
const WORK = path.join(HERE, ".work");
const STEP_TIMEOUT_MS = 120_000;

export function loadTasks() {
  const data = JSON.parse(readFileSync(path.join(HERE, "tasks.json"), "utf8"));
  return new Map(data.tasks.map((task) => [task.id, task]));
}

/** All fenced code blocks of a Markdown answer, in order. */
export function codeBlocks(markdown) {
  const blocks = [];
  const fence = /^(`{3,}|~{3,})[ \t]*([^\s`]*)[^\n]*\n([\s\S]*?)^\1[ \t]*$/gm;
  for (const match of markdown.matchAll(fence)) {
    blocks.push({ lang: match[2].toLowerCase(), code: match[3] });
  }
  return blocks;
}

/** The code to test: the last block in one of the task's languages, else the only block. */
export function extractCode(markdown, fences) {
  const blocks = codeBlocks(markdown);
  const matching = blocks.filter((block) => fences.includes(block.lang));
  if (matching.length > 0) return matching[matching.length - 1].code;
  if (blocks.length === 1) return blocks[0].code;
  return null;
}

export function parseVitest(json) {
  return { passed: json.numPassedTests ?? 0, total: json.numTotalTests ?? 0 };
}

export function parseUnittest(output) {
  const ran = /^Ran (\d+) tests?/m.exec(output);
  const total = ran ? Number(ran[1]) : 0;
  const failed = /^FAILED \((.*)\)$/m.exec(output);
  let bad = 0;
  if (failed) {
    for (const part of failed[1].split(",")) {
      const [key, value] = part.trim().split("=");
      if (key === "failures" || key === "errors") bad += Number(value);
    }
  }
  return { passed: Math.max(total - bad, 0), total };
}

export function parseRustTest(output) {
  const line = /^test result: \w+\. (\d+) passed; (\d+) failed/m.exec(output);
  if (!line) return { passed: 0, total: 0 };
  const passed = Number(line[1]);
  return { passed, total: passed + Number(line[2]) };
}

function run(command, args, cwd) {
  const result = spawnSync(command, args, {
    cwd,
    encoding: "utf8",
    timeout: STEP_TIMEOUT_MS,
    maxBuffer: 16 * 1024 * 1024,
    env: { ...process.env, CI: "1", NO_COLOR: "1" },
  });
  const output = `${result.stdout ?? ""}${result.stderr ?? ""}`;
  return { ok: result.status === 0, timedOut: result.error?.code === "ETIMEDOUT", output };
}

const tail = (text) => text.split("\n").slice(-25).join("\n");

function checkTypeScript(task, code, dir) {
  const jsx = task.language === "tsx";
  const solution = `solution.${jsx ? "tsx" : "ts"}`;
  const test = `solution.test.${jsx ? "tsx" : "ts"}`;
  writeFileSync(path.join(dir, solution), code);
  copyFileSync(path.join(HERE, "tasks", task.id, test), path.join(dir, test));
  writeFileSync(
    path.join(dir, "tsconfig.json"),
    JSON.stringify({
      compilerOptions: {
        target: "ES2022",
        lib: ["ES2022", "DOM", "DOM.Iterable"],
        module: "ESNext",
        moduleResolution: "bundler",
        jsx: "react-jsx",
        strict: true,
        noUncheckedIndexedAccess: true,
        exactOptionalPropertyTypes: true,
        noEmit: true,
        skipLibCheck: true,
        types: [],
      },
      files: [solution, test],
    }),
  );
  writeFileSync(
    path.join(dir, "setup.ts"),
    'import { cleanup } from "@testing-library/react";\nimport { afterEach } from "vitest";\nafterEach(cleanup);\n',
  );
  writeFileSync(
    path.join(dir, "vitest.config.mjs"),
    `export default { test: { root: ${JSON.stringify(dir)}, include: [${JSON.stringify(test)}], environment: ${JSON.stringify(jsx ? "jsdom" : "node")}, setupFiles: ${jsx ? '["./setup.ts"]' : "[]"} } };\n`,
  );
  const tsc = run(process.execPath, [path.join(ROOT, "node_modules/typescript/bin/tsc"), "-p", dir], dir);
  const report = path.join(dir, "vitest.json");
  const vitest = run(
    process.execPath,
    [
      path.join(ROOT, "node_modules/vitest/vitest.mjs"),
      "run",
      "--config",
      path.join(dir, "vitest.config.mjs"),
      "--reporter=json",
      `--outputFile=${report}`,
    ],
    dir,
  );
  const tests = existsSync(report)
    ? parseVitest(JSON.parse(readFileSync(report, "utf8")))
    : { passed: 0, total: 0 };
  return {
    compiles: tsc.ok,
    ...tests,
    log: tsc.ok ? (vitest.ok ? "" : tail(vitest.output)) : tail(tsc.output),
    timedOut: tsc.timedOut || vitest.timedOut,
  };
}

function checkPython(task, code, dir) {
  writeFileSync(path.join(dir, "solution.py"), code);
  copyFileSync(path.join(HERE, "tasks", task.id, "test_solution.py"), path.join(dir, "test_solution.py"));
  const compile = run("python3", ["-E", "-s", "-m", "py_compile", "solution.py"], dir);
  const tests = run("python3", ["-E", "-s", "-m", "unittest", "-v", "test_solution"], dir);
  return {
    compiles: compile.ok,
    ...parseUnittest(tests.output),
    log: tests.ok ? "" : tail(tests.output),
    timedOut: compile.timedOut || tests.timedOut,
  };
}

function checkRust(task, code, dir) {
  const tests = readFileSync(path.join(HERE, "tasks", task.id, "tests.rs"), "utf8");
  writeFileSync(path.join(dir, "solution.rs"), `#![forbid(unsafe_code)]\n${code}\n${tests}`);
  const binary = path.join(dir, "solution-tests");
  const build = run("rustc", ["--edition", "2021", "--test", "-o", binary, "solution.rs"], dir);
  if (!build.ok)
    return { compiles: false, passed: 0, total: 0, log: tail(build.output), timedOut: build.timedOut };
  const result = run(binary, [], dir);
  return {
    compiles: true,
    ...parseRustTest(result.output),
    log: result.ok ? "" : tail(result.output),
    timedOut: result.timedOut,
  };
}

const CHECKERS = { typescript: checkTypeScript, tsx: checkTypeScript, python: checkPython, rust: checkRust };

export function evaluate(task, answer, slot) {
  const code = extractCode(answer, task.fence);
  if (code === null)
    return { extracted: false, compiles: false, passed: 0, total: 0, solved: false, log: "no code block" };
  const dir = path.join(WORK, slot);
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  const result = CHECKERS[task.language](task, code, dir);
  return {
    extracted: true,
    ...result,
    solved: result.compiles && result.total > 0 && result.passed === result.total,
  };
}

function referenceAnswer(task) {
  const extension = { typescript: "ts", tsx: "tsx", python: "py", rust: "rs" }[task.language];
  const code = readFileSync(path.join(HERE, "tasks", task.id, `reference.${extension}`), "utf8");
  return `Here it is:\n\n\`\`\`${task.fence[0]}\n${code}\`\`\`\n`;
}

function summarise(rows) {
  const groups = new Map();
  for (const row of rows) {
    const key = `${row.config} · ${row.mode}`;
    const group = groups.get(key) ?? { solved: 0, tasks: 0, passed: 0, total: 0 };
    group.tasks += 1;
    group.solved += row.solved ? 1 : 0;
    group.passed += row.passed;
    group.total += row.total;
    groups.set(key, group);
  }
  const lines = ["| Конфигурация · режим | Задачи решены | Тесты пройдены |", "|---|---|---|"];
  for (const [key, g] of groups)
    lines.push(`| ${key} | ${g.solved} / ${g.tasks} | ${g.passed} / ${g.total} |`);
  return lines.join("\n");
}

function main(argv) {
  const tasks = loadTasks();
  const rows = [];
  if (argv[0] === "--self-test") {
    for (const task of tasks.values()) {
      const result = evaluate(task, referenceAnswer(task), `self-${task.id}`);
      rows.push({ config: "reference", mode: "-", task: task.id, ...result });
      console.log(
        `${result.solved ? "ok  " : "FAIL"} ${task.id} ${result.passed}/${result.total}${result.log ? `\n${result.log}` : ""}`,
      );
    }
  } else {
    if (argv.length === 0) {
      console.error("usage: evaluate.mjs <bench.json> [...] | --self-test");
      return 2;
    }
    for (const file of argv) {
      const bench = JSON.parse(readFileSync(file, "utf8").replace(/^﻿/, ""));
      for (const [index, answer] of (bench.quality ?? []).entries()) {
        const task = tasks.get(answer.task);
        if (!task) continue;
        const result =
          answer.error || typeof answer.content !== "string"
            ? {
                extracted: false,
                compiles: false,
                passed: 0,
                total: 0,
                solved: false,
                log: answer.error ?? "no answer",
              }
            : evaluate(task, answer.content, `${path.basename(file, ".json")}-${index}`);
        rows.push({
          config: answer.config,
          mode: answer.mode,
          seed: answer.seed,
          task: answer.task,
          ...result,
        });
      }
    }
    const out = `${argv[0].replace(/\.json$/, "")}.eval.json`;
    writeFileSync(out, JSON.stringify(rows, null, 2));
    console.log(`details: ${out}`);
  }
  console.log(summarise(rows));
  rmSync(WORK, { recursive: true, force: true });
  return rows.every((row) => row.solved) || argv[0] !== "--self-test" ? 0 : 1;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main(process.argv.slice(2));
}
