import { describe, expect, it } from "vitest";

import { areas } from "./changed-areas.mjs";

describe("changed areas", () => {
  it("runs everything when the list is empty or unknown", () => {
    expect(areas([])).toEqual({ frontend: true, rust: true, release: true });
    expect(areas(null)).toEqual({ frontend: true, rust: true, release: true });
  });

  it("documentation alone needs no check", () => {
    expect(
      areas(["docs/ROADMAP.md", "CLAUDE.md", ".claude/rules/workflow.md", "src-tauri/README.md"]),
    ).toEqual({
      frontend: false,
      rust: false,
      release: false,
    });
  });

  it("UI changes need only the frontend", () => {
    expect(areas(["src/features/models/ModelsPage.tsx"])).toEqual({
      frontend: true,
      rust: false,
      release: false,
    });
  });

  it("Rust changes need Rust and no frontend", () => {
    expect(areas(["src-tauri/src/runtime/process.rs", "src-tauri/migrations/0003_x.sql"])).toEqual({
      frontend: false,
      rust: true,
      release: false,
    });
  });

  it("a file no rule knows runs everything", () => {
    for (const file of [
      ".gitignore",
      "scripts/ci/windows-upgrade.ps1",
      "newmodule/main.go",
      "docs/diagram.svg",
    ]) {
      expect(areas(["src/App.tsx", file]), file).toEqual({ frontend: true, rust: true, release: true });
    }
  });

  it("benchmark tools need only the frontend", () => {
    expect(
      areas([
        "scripts/bench/bench-bonsai.ps1",
        "scripts/bench/tasks/rust-rle/tests.rs",
        "scripts/bench/evaluate.mjs",
      ]),
    ).toEqual({ frontend: true, rust: false, release: false });
  });

  it("version files run the version check of the frontend job", () => {
    for (const file of ["CHANGELOG.md", "src-tauri/Cargo.toml", "src-tauri/Cargo.lock"]) {
      expect(areas([file]).frontend, file).toBe(true);
    }
    expect(areas(["src-tauri/Cargo.toml"]).rust).toBe(true);
  });

  it("frontend files compiled into Rust tests also run Rust", () => {
    expect(areas(["src/shared/ipc/contract.fixture.json"])).toMatchObject({ frontend: true, rust: true });
    expect(areas(["src/styles.css"])).toMatchObject({ frontend: true, rust: true });
  });

  it("updater code, release scripts, the lockfile and the window config run the release dry run", () => {
    for (const file of [
      "src-tauri/src/updater/signature.rs",
      "scripts/release/github.mjs",
      "package-lock.json",
      "src-tauri/tauri.conf.json",
      ".github/workflows/release.yml",
    ]) {
      expect(areas([file]).release, file).toBe(true);
    }
  });

  it("JSON and workflow files are checked by Prettier and the workflow tests", () => {
    expect(areas(["src-tauri/capabilities/default.json"])).toMatchObject({ frontend: true, rust: true });
    expect(areas([".github/workflows/windows-build.yml"])).toEqual({
      frontend: true,
      rust: false,
      release: false,
    });
  });
});
