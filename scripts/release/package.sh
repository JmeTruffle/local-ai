#!/usr/bin/env bash
# Puts the NSIS installer of <version> and its release notes into <out> under the
# asset names of the release and prints the installer SHA-256. Shared by
# release.yml (build) and windows-build.yml.
#
#   bash scripts/release/package.sh <version> <notes-file> <out>
set -euo pipefail

version=$1 notes=$2 out=$3
installer="Local.AI_${version}_x64-setup.exe"
mkdir -p "$out"
cp "src-tauri/target/release/bundle/nsis/Local AI_${version}_x64-setup.exe" "$out/$installer"
cp "$notes" "$out/notes.md"
# From stdin: with a file name Git Bash on Windows escapes the backslashes of the
# runner path and prefixes the line with "\" (found by the release rehearsal).
sha=$(sha256sum < "$out/$installer" | cut -d' ' -f1)
if ! [[ $sha =~ ^[0-9a-f]{64}$ ]]; then
  echo "::error::unexpected SHA-256 output: $sha" >&2
  exit 1
fi
echo "$sha"
