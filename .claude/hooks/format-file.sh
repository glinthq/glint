#!/usr/bin/env bash
# PostToolUse(Edit|Write|MultiEdit): formats an edited Rust file at once, and hands a file
# rustfmt cannot parse back to the agent (exit 2 sends stderr to Claude).
set -uo pipefail

file="$(jq -r '.tool_input.file_path // empty')"
[[ -n "$file" && -f "$file" && "$file" == *.rs ]] || exit 0
# vendor/ holds upstream sources with Glint's patches marked in them (vendor/README.md), and they
# are not formatted the way Glint is: rustfmt would bury the patch among unrelated changes and
# make the next upgrade harder.
case "$file" in */vendor/* | vendor/*) exit 0 ;; esac
# No Rust toolchain on this machine: nothing to format with. session-context.sh says so at start.
command -v rustfmt >/dev/null 2>&1 || exit 0

# Run from the file's folder so rustup picks the toolchain rust-toolchain.toml pins.
if ! out="$(cd "$(dirname "$file")" && rustfmt --edition 2024 "$file" 2>&1)"; then
  echo "rustfmt could not format ${file##*/} (most likely a syntax error):" >&2
  tail -n 30 <<<"$out" >&2
  exit 2
fi
exit 0
