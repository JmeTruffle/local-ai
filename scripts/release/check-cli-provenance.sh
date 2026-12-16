#!/usr/bin/env bash
# Trust check of the Tauri CLI that signs releases (docs/RELEASES.md, "Доверие к
# Tauri CLI"). Run after `npm ci --ignore-scripts` and `npm audit signatures`:
# the installed CLI packages must be the lockfile versions and carry npm SLSA
# provenance from tauri-apps/tauri publish-cli-js.yml on GitHub-hosted runners.
# Used by the sign job of release.yml and by the CI dry run.
set -euo pipefail

for pkg in @tauri-apps/cli @tauri-apps/cli-linux-x64-gnu; do
  installed=$(jq -r .version "node_modules/$pkg/package.json")
  locked=$(jq -r --arg p "node_modules/$pkg" '.packages[$p].version' package-lock.json)
  if [ "$installed" != "$locked" ]; then
    echo "::error::$pkg $installed differs from lockfile $locked"
    exit 1
  fi
  encoded=$(jq -rn --arg p "$pkg" '$p|@uri')
  if ! curl -fsS --proto '=https' "https://registry.npmjs.org/-/npm/v1/attestations/$encoded@$installed" |
    jq -e '[.attestations[] | select(.predicateType=="https://slsa.dev/provenance/v1")
        | .bundle.dsseEnvelope.payload | @base64d | fromjson | .predicate
        | select(.buildDefinition.externalParameters.workflow.repository=="https://github.com/tauri-apps/tauri"
             and .buildDefinition.externalParameters.workflow.path==".github/workflows/publish-cli-js.yml"
             and .runDetails.builder.id=="https://github.com/actions/runner/github-hosted")] | length > 0' >/dev/null; then
    echo "::error::$pkg@$installed has no expected provenance"
    exit 1
  fi
  echo "$pkg@$installed: provenance tauri-apps/tauri publish-cli-js.yml"
done
