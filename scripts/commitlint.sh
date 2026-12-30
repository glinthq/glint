#!/usr/bin/env bash
# Checks commit messages against infra/ci/commitlint/commitlint.config.mjs: Conventional Commits, and no
# co-authors (CONTRIBUTING.md, "Commits and pull requests").
#
#   scripts/commitlint.sh                   the commits of this branch that origin/main does not have
#   scripts/commitlint.sh --install         from now on, every message of this clone before its commit is made
#   scripts/commitlint.sh --edit <file>     the message in a file: what the hook runs
#   scripts/commitlint.sh --title <text>    a pull request's title: the subject of its commit on main
#   scripts/commitlint.sh --landed <a> <b>  what a push brought to main, from commit a to commit b
#
# commitlint itself comes from npm, at the versions of infra/ci/commitlint/package-lock.json.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tool="$root/infra/ci/commitlint"
mode="${1:-}"

# Before a commit nothing but a bad message stands in the way: no network or an old Node.js does not,
# since GitHub checks what lands.
give_up() {
  echo "commitlint: $1" >&2
  [[ "$mode" == --edit ]] || exit 1
  echo "commitlint: the message was not checked" >&2
  exit 0
}

commitlint() {
  command -v npm >/dev/null || give_up "it runs on Node.js (https://nodejs.org), and there is none here"
  # npm writes this file last, so an install that was cut off runs again, and so does one of older versions.
  local installed="$tool/node_modules/.package-lock.json" code=0
  if [[ ! -f "$installed" || "$tool/package-lock.json" -nt "$installed" ]]; then
    echo "commitlint: installing it, once" >&2
    npm ci --prefix "$tool" --ignore-scripts --no-audit --no-fund --loglevel=error \
      --fetch-retries=0 --fetch-timeout=20000 >&2 || give_up "npm could not install it"
  fi
  # With --strict a refused message ends in 3 and one with a warning in 2. What cannot run at all ends in 1.
  (cd "$root" && node "$tool/node_modules/@commitlint/cli/cli.js" --config "$tool/commitlint.config.mjs" --strict "$@") || code=$?
  case "$code" in
    0 | 2) ;;
    3) exit 1 ;;
    *) give_up "it could not do its work, as it says above (Node.js $(node --version), and site/.nvmrc has the one it needs)" ;;
  esac
}

# The hook goes among this clone's own. With core.hooksPath on a folder of the repository git would run what
# a branch brings there, and a stranger's pull request would run on the machine that only looks at it.
install_hook() {
  local hook others mark="Written by scripts/commitlint.sh --install" guard='[ ! -x scripts/commitlint.sh ] ||'
  if others="$(git -C "$root" config --get core.hooksPath)"; then
    echo "commitlint: this clone takes its hooks from $others (core.hooksPath), so nothing was installed" >&2
    exit 1
  fi
  hook="$(cd "$root" && cd "$(git rev-parse --git-common-dir)" && pwd)/hooks/commit-msg"
  # A branch from before this script has nothing to run.
  if [[ -e "$hook" ]] && ! grep -q "$mark" "$hook"; then
    echo "commitlint: $hook is a hook of your own, and stays as it is. This line near its top checks messages:" >&2
    echo "$guard scripts/commitlint.sh --edit \"\$1\" || exit 1" >&2
    exit 1
  fi
  mkdir -p "$(dirname "$hook")"
  printf '%s\n' "#!/bin/sh" "# $mark" "$guard exec scripts/commitlint.sh --edit \"\$1\"" >"$hook"
  chmod +x "$hook"
  echo "commitlint: the messages of this clone are checked before their commits are made ($hook)"
}

case "$mode" in
  "")
    commitlint --verbose --from "$(git -C "$root" merge-base origin/main HEAD)" --to HEAD
    ;;
  --install)
    install_hook
    ;;
  --edit)
    commitlint --edit "$2"
    ;;
  --title)
    printf '%s\n' "$2" | GLINT_COMMITLINT=title commitlint --verbose
    ;;
  --landed)
    # A branch that is new to GitHub has no commit before the push: its last one is checked.
    range=(--from "$2" --to "$3")
    [[ "$2" =~ ^0+$ ]] && range=(--last)
    GLINT_COMMITLINT=landed commitlint --verbose "${range[@]}"
    ;;
  *)
    sed -n '2,/^set /{/^#/s/^# \{0,1\}//p;}' "$0" >&2
    exit 2
    ;;
esac
