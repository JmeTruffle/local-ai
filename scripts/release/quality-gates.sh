#!/usr/bin/env bash
# Quality gates before a Windows installer is built, shared by release.yml (build)
# and windows-build.yml so the two cannot drift apart. Run after `npm ci`.
set -euo pipefail

# The working tree must have LF only (.gitattributes); Prettier and the release
# notes depend on it. `git ls-files --eol` shows w/crlf for converted files.
if git ls-files --eol | grep -q 'w/crlf'; then
  git ls-files --eol | grep 'w/crlf' >&2
  echo "::error::CRLF line endings in the checkout" >&2
  exit 1
fi

npm run check
(
  cd src-tauri
  cargo fmt --check
  cargo clippy --locked --all-targets --features fake-server -- -D warnings
  cargo test --locked --features fake-server
)
(
  cd tools/verify-update
  cargo fmt --check
  cargo clippy --locked --all-targets -- -D warnings
  cargo test --locked
)
