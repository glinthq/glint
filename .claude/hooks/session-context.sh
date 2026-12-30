#!/usr/bin/env bash
# SessionStart: puts the state that lives outside the context window in front of the agent:
# the branch, uncommitted changes, the last commits, this checkout's scope and the specs in
# progress. It runs after compaction too, so a long task does not lose its place.
set -uo pipefail

input="$(cat)"
cwd="$(jq -r '.cwd // empty' <<<"$input")"
cd "${cwd:-${CLAUDE_PROJECT_DIR:-.}}" 2>/dev/null || exit 0
root="$(git rev-parse --show-toplevel 2>/dev/null)" || exit 0
cd "$root" || exit 0

echo "## Where this checkout stands"
echo "branch: $(git branch --show-current 2>/dev/null || echo '?')"
changes="$(git status --short 2>/dev/null | head -n 15)"
[[ -n "$changes" ]] && printf 'uncommitted:\n%s\n' "$changes"
echo "last commits:"
git log --format='  %h %s' -5 2>/dev/null

if [[ -f .claude/scope.local ]]; then
  echo "scope (.claude/scope.local) — write only under: $(grep -v '^[[:space:]]*#' .claude/scope.local | tr '\n' ' ')"
fi

in_progress="$(grep -l -E '^- \*\*Status:\*\* in progress' docs/specs/*.md 2>/dev/null)"
if [[ -n "$in_progress" ]]; then
  echo "specs in progress (read their Progress section before going on):"
  sed 's/^/  /' <<<"$in_progress"
fi
command -v cargo >/dev/null 2>&1 ||
  echo "note: no cargo on this machine (rustup) — scripts/check.sh and rustfmt cannot run; say so instead of claiming checks passed."
# The code graph (.claude/graph): rebuilt in the background when older than the last commit, once per repository.
[[ -x .claude/graph ]] && .claude/graph refresh 2>/dev/null
exit 0
