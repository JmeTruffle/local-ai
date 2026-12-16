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
sha256sum "$out/$installer" | cut -d' ' -f1
