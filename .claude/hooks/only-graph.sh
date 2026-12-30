#!/usr/bin/env bash
# PreToolUse(Bash) for read-only agents (explorer): the only shell command they may run is the code graph,
# .claude/graph query|path|explain|status. No chaining, redirection or substitution, so nothing else can ride along.
set -uo pipefail

cmd="$(jq -r '.tool_input.command // empty')"
deny() {
  jq -n --arg r "$1" '{hookSpecificOutput: {hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: $r}}'
  exit 0
}

if grep -Eq '^[[:space:]]*(\.claude/graph|"?\$CLAUDE_PROJECT_DIR"?/\.claude/graph)[[:space:]]+(query|path|explain|status)([[:space:]]|$)' <<<"$cmd"; then
  rest="${cmd#*graph}"
  if grep -q '[;&|`<>$]' <<<"$rest" || [[ "$cmd" == *$'\n'* ]]; then
    deny "Only a plain .claude/graph query|path|explain|status is allowed: no ; & | \` \$ < > or new lines in it."
  fi
  exit 0
fi
deny "This agent reads only. Its one shell command is the code graph: .claude/graph query \"<question>\" (or path, explain, status). Use Grep, Glob and Read for the rest."
