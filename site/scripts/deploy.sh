#!/usr/bin/env bash
# Builds, tests and deploys tryglint.dev (site/README.md).
#
#   site/scripts/deploy.sh              build the committed tree, test it, copy it, start it, check live,
#                               tell Bing and Yandex what changed, test the landing page's motion
#   site/scripts/deploy.sh --dry-run    build and test only: nothing on the server, nothing read under
#                               ~/.config/glint-release
#   site/scripts/deploy.sh --rollback   point the server at the release before the live one, start it,
#                               check live
#
# The same script runs on a maintainer's Mac and on GitHub's runner (.github/workflows/site.yml):
#
#   destination  the first line of ~/.config/glint-release/site-dest, else $GLINT_SITE_DEST:
#                glint-deploy@<server>, or glint-deploy@<server>:/opt/glint-site-app/
#   connection   $GLINT_SITE_SSH (default ssh), for every ssh call and as rsync's -e
#   words        $GLINT_SITE_PERSONAL: words no build may contain, besides the machine's own
#                (required on a runner, where the machine is not a maintainer's)
#
# No server address lives in the repository. Every call on the server is a request to its
# wrapper, glint-site-deploy (infra/site-server/), whether or not the key is restricted:
#   - the releases are in releases/<build id>/, and a link `current` names the live one;
#   - glint-site-start makes the glint-site container anew on the Node of the release;
#   - a lock keeps two deploys apart.
#
# Bash 3.2 is enough: macOS's bash runs it, and so do the tests (site/test/test_deploy.py).
set -euo pipefail

SITE="$(cd "$(dirname "$0")/.." && pwd)"
REPO="$(cd "$SITE/.." && pwd)"
# What the build and its tests read. .github/workflows/site.yml deploys on a push that changes
# one of these; site/test/test_deploy.py keeps the two lists equal.
ARCHIVE=(
  site
  CHANGELOG.md
  assets/fonts
  crates/glint-syntax/src/language.rs
  crates/glint-syntax/src/grammar.rs
  crates/glint-theme/src/palette.rs
  crates/glint-theme/src/style.rs
  crates/glint-tools/src/onboarding.rs
)
LIVE_URL=https://tryglint.dev

mode="deploy"
case "${1:-}" in
  "") ;;
  --dry-run) mode="dry-run" ;;
  --rollback) mode="rollback" ;;
  *) echo "usage: site/scripts/deploy.sh [--dry-run | --rollback]" >&2; exit 2 ;;
esac

on_runner=0
[[ "${GITHUB_ACTIONS:-}" == true ]] && on_runner=1

# The ssh command, split into words: GLINT_SITE_SSH holds no quoted arguments.
SSH_CMD="${GLINT_SITE_SSH:-ssh}"
read -r -a SSH <<<"$SSH_CMD"

destination() {
  local file="$HOME/.config/glint-release/site-dest" dest=""
  if [[ -f "$file" ]]; then
    dest="$(head -n 1 "$file" | tr -d '[:space:]')"
  else
    dest="$(tr -d '[:space:]' <<<"${GLINT_SITE_DEST:-}")"
  fi
  if [[ ! "$dest" =~ ^[A-Za-z0-9._-]+@[A-Za-z0-9.-]+(:/.*)?$ ]]; then
    echo "Put the destination (glint-deploy@<server>) on the first line of $file," >&2
    echo "or in GLINT_SITE_DEST when there is no such file." >&2
    exit 1
  fi
  printf '%s' "$dest"
}

# The holder of the server's lock: this run of the workflow, or this machine and process.
holder() {
  if ((on_runner)); then
    printf 'actions-%s' "${GITHUB_RUN_ID:-0}"
  else
    printf '%s-%s' "$(hostname -s 2>/dev/null | tr -c 'A-Za-z0-9._\n-' '-' | cut -c1-40)" "$$"
  fi
}

remote() { "${SSH[@]}" "$host" glint-site-deploy "$@"; }

# On every exit: the lock back to the server, if this run took it, and the build folder gone.
work=""
locked=0
unlock() {
  if ((locked)); then remote end "$me" || true; fi
  locked=0
}
cleanup() {
  unlock
  if [[ -n "$work" ]]; then rm -rf "$work"; fi
}
trap cleanup EXIT

live_check() { python3 "$SITE/scripts/check_live.py" "$LIVE_URL"; }

# The last step, with the release live and checked. A rollback need not wait for it, so the server
# has its lock back first. The site is up whatever the engines answer: a failure is said and changes
# nothing.
tell_search_engines() {
  unlock
  echo "==> tell Bing and Yandex what changed"
  python3 "$SITE/scripts/indexnow.py" "$LIVE_URL" || echo "The site is live all the same. The next deploy tells them." >&2
}

# The tests of the build, by their parts (site/test/test_site.py). A skipped one fails the run: a deploy
# checks everything.
site_tests() {
  (cd "$work/site" && GLINT_SITE_SKIP_BUILD=1 GLINT_SITE_NO_SKIP=1 python3 test/test_site.py "$@")
}

# The landing page's motion comes last: it takes a browser and time, and a page whose entrance
# stutters is no reason to hold back the rest. A failure is a red run, and the site stays.
test_motion() {
  echo "==> test the landing page's motion"
  site_tests motion && return 0
  echo "The site is live all the same: only its motion fails a test (above)." >&2
  exit 1
}

# The server's answer to `status`, kept in shell variables.
read_status() {
  local line
  root="" live_id="-" live_commit="-" started_id="-" lock_holder=""
  releases=()
  release_commits=()
  while IFS= read -r line; do
    set -- $line
    case "${1:-}" in
      root) root="${2:-}" ;;
      live) live_id="${2:--}" live_commit="${3:--}" ;;
      release) releases+=("$2"); release_commits+=("${3:--}") ;;
      started) started_id="${2:--}" ;;
      lock) lock_holder="${2:-}" ;;
    esac
  done < <(remote status)
  [[ -n "$root" ]] || { echo "The server's glint-site-deploy gave no status." >&2; exit 1; }
}

# The release uploaded before the live one, and its commit; empty when there is none.
previous_release() {
  local i found=0
  previous="" previous_commit="-"
  for ((i = 0; i < ${#releases[@]}; i++)); do
    if ((found)); then
      previous="${releases[$i]}" previous_commit="${release_commits[$i]}"
      return 0
    fi
    [[ "${releases[$i]}" == "$live_id" ]] && found=1
  done
  return 0
}

connect() {
  dest="$(destination)"
  host="${dest%%:*}"
  want_root=""
  [[ "$dest" == *:* ]] && want_root="${dest#*:}"
  me="$(holder)"
  local code=0
  remote begin "$me" || code=$?
  if ((code == 4)); then
    echo "Another deploy is running (above). Nothing was changed." >&2
    exit 1
  elif ((code != 0)); then
    echo "Could not reach glint-site-deploy on $host (exit $code; ssh's own message is above). Nothing was changed." >&2
    exit 1
  fi
  locked=1
  read_status
  if [[ -n "$want_root" && "${want_root%/}" != "${root%/}" ]]; then
    echo "The destination names $want_root, but the server's releases are in $root/." >&2
    exit 1
  fi
}

# `|| return 1`: called in an `if`, a function runs without set -e, and a failed start would
# otherwise pass as the sleep's success.
start_live() {
  remote start "$me" || return 1
  # The container takes a moment to listen; Caddy holds requests meanwhile (lb_try_duration).
  sleep "${GLINT_SITE_START_WAIT:-3}"
}

# After a failed start or live check of a new release: the release that ran before, again.
go_back() {
  if [[ "$live_id" == - ]]; then
    echo "==> $1, and there is no release to go back to." >&2
    return 0
  fi
  echo "==> $1: back to $live_id" >&2
  remote switch "$me" "$live_id" -
  start_live || echo "Could not start $live_id either: see glint-site-deploy's message above." >&2
}

if [[ "$mode" == "rollback" ]]; then
  connect
  previous_release
  if [[ -z "$previous" ]]; then
    echo "No release before $live_id to go back to." >&2
    exit 1
  fi
  echo "==> back from $live_id to $previous"
  remote switch "$me" "$previous" -
  start_live || exit 1
  live_check
  exit 0
fi

# Before anything is built: the checks that need nothing built.
want_node="v$(tr -d '[:space:]' <"$SITE/.nvmrc")"
have_node="$(node --version 2>/dev/null || echo none)"
if [[ "$have_node" != "$want_node" ]]; then
  echo "site/.nvmrc names Node ${want_node#v}, and this machine has ${have_node#v}." >&2
  echo "The container runs the release on the Node it was built and tested with: build with ${want_node#v}." >&2
  exit 1
fi
personal=()
set -f # the words are split on white space, never expanded as file names
for word in ${GLINT_SITE_PERSONAL:-}; do personal+=("$word"); done
set +f
if ((on_runner)) && ((${#personal[@]} == 0)); then
  echo "GLINT_SITE_PERSONAL is empty. On a runner the machine's words are not the owner's, so the" >&2
  echo "nothing-personal check needs the owner's words from that secret." >&2
  exit 1
fi
if [[ "$mode" == "deploy" ]]; then
  destination >/dev/null
  # The server's rrsync accepts what GNU rsync 3 sends. macOS's /usr/bin/rsync is openrsync, whose
  # --dirs rrsync refuses.
  rsync_version="$(rsync --version 2>&1 || true)"
  rsync_version="${rsync_version%%$'\n'*}"
  if [[ ! "$rsync_version" =~ ^rsync\ +version\ [3-9] ]]; then
    echo "This rsync ($rsync_version) is not GNU rsync 3, and the server's rrsync refuses what it sends." >&2
    echo "Install GNU rsync so that it comes first on PATH: brew install rsync" >&2
    exit 1
  fi
fi

# The words no file the server gets may contain: the machine's (user, home folder, git identity)
# and GLINT_SITE_PERSONAL's. On a runner they are masked before anything else is printed, so no
# line of a build or a test can show one.
words=()
# GitHub's runner is nobody's machine, and its user, `runner`, is a word of Next.js's own files.
((on_runner)) || words=("$(id -un)" "$(basename "$HOME")")
set -f
for key in user.name user.email; do
  value="$(git -C "$REPO" config "$key" || true)"
  for part in $(tr '@<>+ ' '\n' <<<"$value"); do words+=("$part"); done
done
set +f
words+=(${personal[@]+"${personal[@]}"})
if ((on_runner)); then
  # GitHub hides a masked value wherever the log would show it; the lowercase form too.
  for word in "${words[@]}"; do
    echo "::add-mask::$word"
    echo "::add-mask::$(tr '[:upper:]' '[:lower:]' <<<"$word")"
  done
fi

# 1. The committed tree, built outside the repository: the build carries no personal path and
#    holds only committed work.
work="$(mktemp -d "${TMPDIR:-/tmp}/glint-site-XXXXXX")"
echo "==> build $(git -C "$REPO" rev-parse --short HEAD) in $work"
git -C "$REPO" archive HEAD "${ARCHIVE[@]}" | tar -x -C "$work"
git -C "$REPO" ls-files site >"$work/site-files"
export GLINT_SITE_FILES="$work/site-files"
(cd "$work/site" && npm ci --no-audit --no-fund >/dev/null && npm run build >/dev/null)
build_id="$(cat "$work/site/.next/BUILD_ID")"
if [[ ! "$build_id" =~ ^[0-9a-f]{12}$ ]]; then
  echo "The build id ($build_id) is not 12 hex digits (site/next.config.ts)." >&2
  exit 1
fi
echo "    build $build_id"

# 2. The tests, against that build. A failed step shows the end of its output, so a red run on the
#    runner says why.
echo "==> test"
quiet() {
  local name="$1" log="$work/$1.log"
  shift
  if ! (cd "$work/site" && "$@") >"$log" 2>&1; then
    echo "$name failed:" >&2
    tail -n 40 "$log" >&2
    exit 1
  fi
}
quiet lint npm run lint
quiet typecheck npm run typecheck
quiet unit npm test
site_tests pages look stats

# 3. Nothing personal in any file the server gets.
echo "==> nothing personal"
found=0
for word in "${words[@]}"; do
  word_lc="$(tr '[:upper:]' '[:lower:]' <<<"$word")"
  if ((${#word_lc} < 4)) || [[ "$word_lc" == glint || "$word_lc" == users || "$word_lc" == github ]]; then
    continue
  fi
  # -F: a word is text, not a pattern (a `[` in it would make grep fail and the word pass).
  if grep -rIliF -- "$word_lc" "$work/site/.next/standalone" "$work/site/.next/static" >/dev/null 2>&1; then
    echo "The build names something personal ($word_lc):" >&2
    grep -rIliF -- "$word_lc" "$work/site/.next/standalone" "$work/site/.next/static" | head -n 5 >&2
    found=1
  fi
done
((found)) && exit 1
echo "    none"

# The release says which Node runs it (glint-site-start reads it through the wrapper).
printf '%s\n' "${want_node#v}" >"$work/site/.next/standalone/.node-version"

if [[ "$mode" == "dry-run" ]]; then
  site_tests motion
  echo "dry run: build $build_id is tested; nothing was copied"
  exit 0
fi

# 4–7. Copy, seal, switch, start, check; back to the previous release when the start or the
#      check fails.
connect
head_commit="$(git -C "$REPO" rev-parse HEAD)"

if [[ "$live_id" == "$build_id" ]]; then
  if [[ "$started_id" == "$build_id" ]]; then
    echo "==> build $build_id is already live: nothing to copy"
  else
    # It was switched in, but its start failed and nothing went back: it never ran.
    echo "==> build $build_id is in place but was not started: starting it"
    start_live || exit 1
  fi
  live_check
  tell_search_engines
  test_motion
  exit 0
fi

# Never back by accident: a re-run of an old workflow run must not replace newer work.
if [[ "$live_commit" != - && "$live_commit" != "$head_commit" ]] \
  && git -C "$REPO" cat-file -e "$live_commit^{commit}" 2>/dev/null \
  && git -C "$REPO" merge-base --is-ancestor "$head_commit" "$live_commit"; then
  echo "The live release ($live_id) is of $live_commit, which is newer than this $head_commit." >&2
  echo "To go back on purpose: site/scripts/deploy.sh --rollback, or git revert and push." >&2
  exit 1
fi

echo "==> copy build $build_id to $host:$root/releases/$build_id/"
chmod -R u=rwX,go=rX "$work/site/.next/standalone"
# Into <id>.part/, which becomes the release only once sealed: a copy cut off part-way is never
# a release.
rsync -rlpc --delete -e "$SSH_CMD" --rsync-path="glint-site-deploy rsync $me" \
  "$work/site/.next/standalone/" "$host:$build_id.part/"
remote seal "$me" "$build_id"
remote switch "$me" "$build_id" "$head_commit"
if ! start_live; then
  go_back "build $build_id did not start"
  exit 1
fi
if ! live_check; then
  go_back "the live check failed"
  exit 1
fi
remote prune "$me"
echo "deployed $build_id"
tell_search_engines
test_motion
