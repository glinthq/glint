#!/usr/bin/env bash
# PreToolUse(Bash): hard rules that hold whatever the model remembers, and survive
# compaction. A refusal comes back as JSON with the reason, so the agent picks another way.
set -uo pipefail

input="$(cat)"
cmd="$(jq -r '.tool_input.command // empty' <<<"$input")"
cwd="$(jq -r '.cwd // empty' <<<"$input")"
[[ -n "$cmd" ]] || exit 0

decide() {
  jq -n --arg decision "$1" --arg reason "$2" '{
    hookSpecificOutput: {
      hookEventName: "PreToolUse",
      permissionDecision: $decision,
      permissionDecisionReason: $reason
    }
  }'
  exit 0
}

sep='(^|[;&|(`[:space:]])'

# Force-push never; a push to main or of a tag only with the user's yes (main is how a branch
# lands here, a tag starts the Release workflow). Each `git … push …`, up to the next ; & | ) or
# backtick, is judged on its own, so a flag of a later command is not taken for the push's.
# git's own options may come before `push` (`git -C <dir> push`, `git -c k=v push`,
# `git --git-dir=<dir> push`): a pattern for a plain `git push` alone lets those through.
git_opt='(-[Cc][[:space:]]+[^[:space:]]+|--(git-dir|work-tree|namespace|config-env)[[:space:]]+[^[:space:]]+|-[^[:space:]]+)'
seg_rest='[^;&|)`]*'
seg_end='([;&|)`]|$)'
pushes="$(grep -oE "${sep}git([[:space:]]+${git_opt})*[[:space:]]+push([[:space:]]${seg_rest})?${seg_end}" <<<"$cmd")"
if [[ -n "$pushes" ]]; then
  # --mirror overwrites and deletes remote refs the way a force-push does.
  if grep -Eq -- '--force|--mirror|[[:space:]]-[[:alpha:]]*f[[:alpha:]]*([[:space:];&|)`]|$)|[[:space:]]\+[^[:space:]]' <<<"$pushes"; then
    decide deny "Force-push (or --mirror) is not allowed in this repository. If history really must be rewritten, ask the user to do it."
  fi

  reasons=()
  if grep -Eq -- '--tags|--follow-tags|refs/tags/|[[:space:]:]v[0-9][^[:space:]]*([[:space:];&|)`]|$)' <<<"$pushes"; then
    reasons+=("pushing a tag starts the Release workflow")
  fi
  if grep -Eq -- '--all|[[:space:]:/](main|master)([[:space:];&|)`]|$)' <<<"$pushes"; then
    reasons+=("pushing to main publishes the change and starts CI")
  else
    # `git push`, `git push origin` and `git push -u origin HEAD` name no branch: from a
    # checkout on main they push main all the same.
    dir="${cwd:-.}"
    c_dir="$(sed -nE 's/.*[[:space:]]-C[[:space:]]+([^[:space:]]+).*/\1/p' <<<"$pushes" | head -n 1)"
    c_dir="${c_dir//[\"\']/}"
    if [[ -n "$c_dir" ]]; then
      if [[ "$c_dir" == /* ]]; then dir="$c_dir"; else dir="$dir/$c_dir"; fi
    fi
    branch="$(git -C "$dir" symbolic-ref --short -q HEAD 2>/dev/null)"
    if [[ "$branch" == main || "$branch" == master ]]; then
      reasons+=("this checkout is on $branch, so the push publishes $branch and starts CI")
    fi
  fi
  if ((${#reasons[@]})); then
    joined="$(printf '%s; ' "${reasons[@]}")"
    decide ask "Confirm with the user: ${joined%; }."
  fi
fi

# Versions are pinned on purpose (GPUI snapshot, one tree-sitter); other agents share target/.
if grep -Eq "${sep}cargo[[:space:]]+update([[:space:]]|$)" <<<"$cmd" &&
  ! grep -Eq -- '(-p|--package)[[:space:]=]' <<<"$cmd"; then
  decide deny "A blanket cargo update is not allowed: every version is pinned on purpose (Cargo.toml). Bump one crate deliberately with cargo update -p <crate> --precise <version>, and only when asked."
fi
if grep -Eq "${sep}cargo[[:space:]]+clean([[:space:]]|$)" <<<"$cmd"; then
  decide deny "cargo clean is not allowed: other agents share target/ and would rebuild GPUI from nothing. Ask the user if a clean build is really needed."
fi

# rm -r of the root, home, the current or parent folder, or "*".
if grep -Eq "${sep}rm[[:space:]]+(-[[:alpha:]]+[[:space:]]+)*-[[:alpha:]]*[rR][[:alpha:]]*([[:space:]]+-[[:alpha:]]+)*[[:space:]]+(/|~/?|\\\$HOME/?|\*|\.\.?/?)([[:space:];&|]|$)" <<<"$cmd"; then
  decide deny "Recursive removal of the root, home, the current or parent folder, or '*' is not allowed. Remove specific paths."
fi

# Secrets: .env files and the release key. The pattern also matches a field named `env` that
# rustfmt puts on its own line (`.env`) in a heredoc. It stays as it is, since `cat \` with
# `.env` on the next line has the same shape; the reason says what to do instead.
stripped="${cmd//.env.example/}"
if grep -Eq "(^|[[:space:]/'\"=])\.env([.][[:alnum:]_-]+)*([[:space:];&|'\"]|$)" <<<"$stripped" ||
  grep -Eq 'glint-release/release\.key|\.config/glint-release' <<<"$cmd"; then
  decide deny "Secrets (.env files, the release key in ~/.config/glint-release) are off limits to agents, by any route. This rule reads the command's whole text, heredocs included. If the command reads no secret and only mentions .env in code (rustfmt puts a field named env on its own line as .env), write that code to a file with the Write tool and run the file by path."
fi

# Scripts from the internet straight into a shell.
if grep -Eq '(curl|wget)[^|]*\|[[:space:]]*(sudo[[:space:]]+)?(ba|z)?sh([[:space:]]|$)' <<<"$cmd"; then
  decide deny "curl | sh is not allowed: download the script, show it to the user, run it only with their yes."
fi

exit 0
