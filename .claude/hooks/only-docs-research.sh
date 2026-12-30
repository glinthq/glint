#!/usr/bin/env bash
# PreToolUse for the researcher agent: it writes only inside docs/research/.
# The limit is code, not a request in the prompt.
set -uo pipefail

file="$(jq -r '.tool_input.file_path // empty')"
case "$file" in
  */docs/research/* | docs/research/*) exit 0 ;;
esac

jq -n --arg path "$file" '{
  hookSpecificOutput: {
    hookEventName: "PreToolUse",
    permissionDecision: "deny",
    permissionDecisionReason: ("researcher writes only inside docs/research/, not " + $path)
  }
}'
exit 0
