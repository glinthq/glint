#!/usr/bin/env bash
# PreToolUse(Edit|Write|MultiEdit|NotebookEdit): docs/ARCHITECTURE.md says each agent owns one
# crate and writes nowhere else. When a checkout has .claude/scope.local (one path prefix per
# line, relative to the repository root), writes inside the repository must fall under one of
# them. Without the file there is no limit: that is the lead's checkout.
set -uo pipefail

input="$(cat)"
file="$(jq -r '.tool_input.file_path // .tool_input.notebook_path // empty' <<<"$input")"
cwd="$(jq -r '.cwd // empty' <<<"$input")"
[[ -n "$file" ]] || exit 0

root="$(cd "${cwd:-.}" 2>/dev/null && git rev-parse --show-toplevel 2>/dev/null)" || exit 0
scope_file="$root/.claude/scope.local"
[[ -f "$scope_file" ]] || exit 0

[[ "$file" == /* ]] || file="${cwd:-$root}/$file"
case "$file" in
  "$root"/*) ;;
  *) exit 0 ;; # outside the repository (a scratch folder, say): not this rule's business
esac
rel="${file#"$root"/}"

allowed=()
while IFS= read -r line || [[ -n "$line" ]]; do
  line="${line%%#*}"
  line="$(tr -d '[:space:]' <<<"$line")"
  [[ -n "$line" ]] || continue
  allowed+=("$line")
  [[ "$rel" == "$line"* ]] && exit 0
done <"$scope_file"

jq -n --arg rel "$rel" --arg scope "${allowed[*]:-nothing}" '{
  hookSpecificOutput: {
    hookEventName: "PreToolUse",
    permissionDecision: "deny",
    permissionDecisionReason: ("This checkout owns only: " + $scope + " (.claude/scope.local). " + $rel + " is outside it: work around it inside your scope and report what you need from that file.")
  }
}'
exit 0
