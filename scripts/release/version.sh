#!/usr/bin/env bash
# Release version of this commit, shared by release.yml (build) and windows-build.yml
# so both check the same things: versions agree and CHANGELOG has the section
# (its notes go to <notes-file>), and tauri.conf.json has a production public key,
# not the test key of the app's own tests. Prints the version.
#
#   bash scripts/release/version.sh <notes-file>
set -euo pipefail

version=$(node scripts/check-version.mjs --notes "$1")
pubkey=$(node -p 'require("./src-tauri/tauri.conf.json").plugins?.updater?.pubkey ?? ""')
test_key=$(tr -d '\r\n' < src-tauri/tests/fixtures/updater/test.key.pub)
if [ -z "$pubkey" ] || [ "$pubkey" = "$test_key" ]; then
  echo "::error::plugins.updater.pubkey must be the production public key" >&2
  exit 1
fi
echo "$version"
