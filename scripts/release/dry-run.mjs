// CI dry run of the draft job (ci.yml, "Release pipeline dry run"): runs
// github.mjs over real HTTP against the loopback fake GitHub, which already
// has a published older release. Writes release.json and latest.json to
// <dir> and the fake API base to <dir>/api-base for verify-update.
//
//   node dry-run.mjs <dir> <version> <commit-sha>
import { writeFile } from "node:fs/promises";
import path from "node:path";

import { startFakeGitHub } from "./fake-github.mjs";
import { createClient, createDraft, guard } from "./github.mjs";

const [dir, version, commit] = process.argv.slice(2);
const repo = "JmeTruffle/local-ai";
const token = "dry-run-token";
const fake = await startFakeGitHub({
  repo,
  token,
  tags: ["v0.0.1"],
  releases: [{ tag_name: "v0.0.1", draft: false, prerelease: false }],
});
try {
  const client = createClient({ token, repo, base: { api: fake.base, uploads: fake.base } });
  const latest = await guard(client, version);
  const { id, sha256 } = await createDraft(client, { version, commit, dir });
  await writeFile(path.join(dir, "api-base"), fake.base);
  console.log(`dry run: draft ${id} after ${latest}, installer SHA-256 ${sha256}`);
} finally {
  await fake.close();
}
