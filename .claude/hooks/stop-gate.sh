#!/usr/bin/env bash
# Stop: an agent that changed code cannot end its turn while the oracle is red.
# Exit 2 sends Claude back to work with the tail of the check's output. A second Stop right
# after one this hook forced (stop_hook_active) is let through, so it never loops.
#
# "Changed" is the oracle's own word: anything since this checkout's last green check, committed
# or not. Gating on uncommitted files would let a session that committed during its turn end it
# with a red test. A green state is not checked twice: the oracle
# answers "nothing to check" for it at once.
set -uo pipefail

input="$(cat)"
[[ "$(jq -r '.stop_hook_active // false' <<<"$input")" == "true" ]] && exit 0

cwd="$(jq -r '.cwd // empty' <<<"$input")"
cd "${cwd:-${CLAUDE_PROJECT_DIR:-.}}" 2>/dev/null || exit 0
root="$(git rev-parse --show-toplevel 2>/dev/null)" || exit 0
cd "$root" || exit 0
[[ -x scripts/check.sh ]] || exit 0
if ! command -v cargo >/dev/null 2>&1; then
  # No toolchain: do not hold the turn, but the agent must say plainly that nothing was checked.
  [[ -n "$(git status --porcelain -- crates Cargo.toml Cargo.lock 2>/dev/null)" ]] &&
    echo "The oracle did not run: no cargo on this machine. Tell the user plainly that the code is unchecked." >&2
  exit 0
fi

if out="$(scripts/check.sh --changed 2>&1)"; then
  exit 0
fi

{
  echo "The oracle is red: code changed since the last green check (committed or not), and"
  echo "scripts/check.sh --changed fails."
  echo "Fix it, or tell the user plainly what you are leaving broken and why."
  tail -n 60 <<<"$out"
} >&2
exit 2
