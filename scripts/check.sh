#!/usr/bin/env bash
# The oracle: one command that says whether the code works, with short output and a
# non-zero exit on failure.
#
#   scripts/check.sh              what CI runs: fmt, clippy -D warnings, the GPUI lints (when
#                                 cargo-dylint is installed), the unused dependencies (when
#                                 cargo-shear is installed), the dependency policy (when
#                                 cargo-deny is installed) and every crate's tests (--workspace,
#                                 through cargo-nextest, then the doctests, then the random tests
#                                 again at 100 seeds; without nextest the tests fail), then the
#                                 site's (install, lint, types, unit tests and test_site.py), the
#                                 workers' tests (updates, extension store)
#                                 and infra/ci's
#   scripts/check.sh --changed    the same, but only for what changed since this checkout's last
#                                 green check, committed or not (before the first one: since the
#                                 branch left main): the crates touched (their tests, and those of
#                                 the crates that depend on them), and the site or worker only
#                                 when touched; the whole workspace when a root file (Cargo.toml,
#                                 Cargo.lock, vendor/, toolchain, .config/nextest.toml) changed
#   scripts/check.sh rust|deny|site|worker|ci|fuzz [--changed]   one part only; deny is cargo-deny's
#                                 check of deny.toml (advisories, licences, the layers, sources;
#                                 --changed runs it when a Cargo.toml, Cargo.lock or deny.toml
#                                 changed); fuzz builds the fuzz targets of fuzz/ without
#                                 running them, when cargo-fuzz is installed (--changed: when fuzz/
#                                 or a target's body changed); ci is the workflows, the release scripts' unsigned
#                                 mode, this script's own lock, the unsafe and clippy policies and the
#                                 rest of infra/ci
#
# --changed formats and lints only the crates an agent owns, as docs/ARCHITECTURE.md asks (other
# agents share target/), and tests the crates that depend on them too, so that a change that
# breaks a dependent shows in the turn that made it. Output is written for an agent: one line per
# step, and "ERROR <step>" with the tail of its log for failures. Full logs: target/check/<step>.log.
#
# A green run of every part (no rust|deny|site|worker|ci|fuzz) records the code it checked in the checkout's
# git folder (glint-check-green). A commit made after it is still "changed": counting only
# uncommitted files would let a test broken by a commit pass the end-of-turn hook unseen.
#
# One check runs at a time in a checkout: a second one says so and waits for the first, at most
# CHECK_LOCK_WAIT seconds (1500), then exits 75 unchecked. In a checkout with .claude/scope.local,
# a change outside its paths fails before anything else runs.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT" || exit 1

LOG_DIR="$ROOT/target/check"
# The cargo-nextest that .config/nextest.toml asks for, named when it is missing.
NEXTEST_VERSION="$(sed -n 's/^nextest-version = { required = "\(.*\)" }$/\1/p' .config/nextest.toml 2>/dev/null)"
# The cargo-deny that CI installs (.github/workflows/ci.yml has the same version), named when it is
# missing.
DENY_VERSION="0.22.3"
# The cargo-fuzz to install, named when it is missing.
FUZZ_VERSION="0.13.2"
# The cargo-shear that finds unused dependencies, named when it is missing.
SHEAR_VERSION="1.14.1"
TAIL_LINES="${CHECK_TAIL:-40}"
mkdir -p "$LOG_DIR"

target="all"
changed_only=0
for arg in "$@"; do
  case "$arg" in
    all | rust | deny | fuzz | site | worker | ci) target="$arg" ;;
    --changed) changed_only=1 ;;
    -h | --help)
      sed -n '2,40p' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "unknown argument: $arg (see --help)" >&2
      exit 64
      ;;
  esac
done

run_rust=0 run_deny=0 run_fuzz=0 run_site=0 run_worker=0 run_ci=0
case "$target" in
  all) run_rust=1 run_deny=1 run_fuzz=1 run_site=1 run_worker=1 run_ci=1 ;;
  rust) run_rust=1 ;;
  deny) run_deny=1 ;;
  fuzz) run_fuzz=1 ;;
  site) run_site=1 ;;
  worker) run_worker=1 ;;
  ci) run_ci=1 ;;
esac

# A checkout that owns some paths (.claude/scope.local, one prefix a line, as the write hook
# reads it) changes nothing else, however a file is written. The hook sees only the editor's own
# writes, and a script can write past it. So what the
# branch changed since it left main, committed or not, must lie under a listed prefix. Without the
# file (the lead's checkout) there is no limit.
scope_file="$ROOT/.claude/scope.local"
if [[ -f "$scope_file" ]]; then
  prefixes=()
  while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line%%#*}"
    line="$(tr -d '[:space:]' <<<"$line")"
    [[ -n "$line" ]] && prefixes+=("$line")
  done <"$scope_file"
  scope_base="$(git merge-base HEAD main 2>/dev/null || git rev-parse --verify --quiet HEAD)"
  outside=()
  while IFS= read -r path; do
    [[ -n "$path" ]] || continue
    inside=0
    for prefix in ${prefixes[@]+"${prefixes[@]}"}; do
      if [[ "$path" == "$prefix"* ]]; then
        inside=1
        break
      fi
    done
    ((inside)) || outside+=("$path")
  done < <({
    [[ -z "$scope_base" ]] || git diff --name-only "$scope_base" --
    git ls-files --others --exclude-standard
  } | sort -u)
  if ((${#outside[@]})); then
    echo "ERROR  scope  (this checkout owns only: ${prefixes[*]:-nothing})"
    printf '       changed outside it: %s\n' "${outside[@]}"
    echo "       Ask the lead to widen .claude/scope.local; do not write around it."
    exit 1
  fi
fi

# One check at a time in a checkout. Two at once share target/ and site/.next: an end-of-turn
# hook's check started beside a background check can break the other's `next build`, and the
# check goes red with no fault in the code.
# The second waits for the first, at most CHECK_LOCK_WAIT seconds (25 minutes), and only then
# looks at what changed, so a state the first recorded green is not checked again. A lock whose
# check is gone (killed, or its pid now another program's) is taken over.
lock="$(git rev-parse --git-path glint-check.lock 2>/dev/null)"
if [[ -n "$lock" ]]; then
  lock_wait="${CHECK_LOCK_WAIT:-1500}"
  waited=0
  told=0
  until mkdir "$lock" 2>/dev/null; do
    holder="$(cat "$lock/pid" 2>/dev/null)"
    if [[ -n "$holder" ]]; then
      holder_cmd="$(ps -p "$holder" -o command= 2>/dev/null)"
      if [[ "$holder_cmd" != *check.sh* && "$(cat "$lock/pid" 2>/dev/null)" == "$holder" ]]; then
        rm -rf "$lock"
        continue
      fi
    elif [[ -n "$(find "$lock" -maxdepth 0 -mmin +1 2>/dev/null)" ]]; then
      # A pid is written right after the folder is made: a folder a minute old without one was
      # left by a check killed in between.
      rm -rf "$lock"
      continue
    fi
    if ((!told)); then
      echo "check: waiting for the check already running in this checkout (pid ${holder:-?})"
      told=1
    fi
    if ((waited >= lock_wait)); then
      echo "check: not run: the check in this checkout (pid ${holder:-?}) has held it for ${waited}s"
      exit 75
    fi
    sleep 2
    waited=$((waited + 2))
  done
  printf '%s\n' "$$" >"$lock/pid"
  trap '[[ "$(cat "$lock/pid" 2>/dev/null)" == "$$" ]] && rm -rf "$lock"' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
fi

# The code as it is on disk, untracked files included and ignored ones left out, as a git tree.
# It is built in a scratch index, so neither the real index nor the working tree changes.
code_tree() {
  local p index tree="" paths=()
  for p in crates tooling/lints fuzz Cargo.toml Cargo.lock deny.toml about.toml THIRD-PARTY-LICENSES.md AGENTS.md \
    docs/ARCHITECTURE.md clippy.toml rust-toolchain.toml .cargo .config/nextest.toml vendor site infra/update-worker \
    infra/extensions-worker infra/site-server infra/stats infra/ci .github/actions .github/workflows scripts/release-linux.sh \
    scripts/release-macos.sh scripts/release-windows.ps1 scripts/check.sh scripts/test_check.py \
    scripts/sweep-target.sh scripts/install-sweep-agent.sh scripts/test_sweep.py; do
    [[ -e "$p" || -n "$(git ls-files -- "$p" | head -n 1)" ]] && paths+=("$p")
  done
  index="$(mktemp)" || return 0
  cp "$(git rev-parse --git-path index)" "$index" 2>/dev/null || rm -f "$index"
  if GIT_INDEX_FILE="$index" git add --all -- "${paths[@]}" >/dev/null 2>&1; then
    tree="$(GIT_INDEX_FILE="$index" git write-tree 2>/dev/null)"
  fi
  rm -f "$index"
  [[ -n "$tree" ]] && printf '%s\n' "$tree"
  return 0
}
green_record="$(git rev-parse --git-path glint-check-green 2>/dev/null)"
now=""
[[ "$target" == all ]] && now="$(code_tree)"

# Crates to check with -p; empty means the whole workspace.
crates=()
if ((changed_only)); then
  [[ -n "$now" ]] || now="$(code_tree)"
  base=""
  [[ -f "$green_record" ]] && base="$(cat "$green_record")"
  if [[ -z "$base" ]] || ! git cat-file -e "$base^{tree}" 2>/dev/null; then
    base="$(git merge-base HEAD main 2>/dev/null || git rev-parse --verify --quiet HEAD)"
  fi
  if [[ -n "$now" && -n "$base" ]]; then
    changed_files="$(git diff --name-only "$base" "$now" --)"
  elif git rev-parse --verify --quiet HEAD >/dev/null; then
    changed_files="$({ git diff --name-only HEAD; git ls-files --others --exclude-standard; } | sort -u)"
  else
    changed_files="$(git ls-files --others --cached --exclude-standard)"
  fi
  if ! grep -qE '^(Cargo\.(toml|lock)|clippy\.toml|rust-toolchain\.toml|\.cargo/|\.config/nextest\.toml$|vendor/|tooling/lints/)' <<<"$changed_files"; then
    while IFS= read -r crate; do
      [[ -n "$crate" ]] && crates+=("$crate")
    done < <({
      sed -n 's#^crates/\([^/]*\)/.*#\1#p' <<<"$changed_files"
      # A kept input is replayed by the tests of the crate that reads its format.
      if grep -qE '^fuzz/(regressions/|replay\.rs$)' <<<"$changed_files"; then
        for body in crates/*/src/fuzzing.rs; do
          [[ -f "$body" ]] && basename "${body%/src/fuzzing.rs}"
        done
      fi
    } | sort -u)
    ((${#crates[@]})) || run_rust=0
  fi
  # The policy looks at the dependencies: a manifest (vendor's included), the lock or itself.
  grep -qE '(^|/)Cargo\.toml$|^Cargo\.lock$|^deny\.toml$' <<<"$changed_files" || run_deny=0
  # The targets build from their own crate and the bodies in the crates that own the formats.
  grep -qE '^(fuzz/|crates/[^/]+/src/fuzzing\.rs$)' <<<"$changed_files" || run_fuzz=0
  # infra/ci/workflows.py: the tests of the server and of the stats read compose files and run steps with it.
  grep -qE '^(site/|infra/site-server/|infra/stats/|infra/ci/workflows\.py$|\.github/workflows/site\.yml$)' \
    <<<"$changed_files" || run_site=0
  grep -qE '^infra/(update|extensions)-worker/' <<<"$changed_files" || run_worker=0
  # infra/ci/test_deny.py reads the policy, the crates' manifests and the two lists of crates;
  # test_clippy_policy.py reads the workspace's lints, clippy.toml and every Rust file of the crates;
  # test_repository.py reads the versions of the tools, and holds the licences against Cargo.lock.
  grep -qE '^(\.github/(actions|rulesets|workflows)/|fuzz/|infra/ci/|scripts/release-|scripts/(test_)?check\.(sh|py)$|scripts/(sweep-target|install-sweep-agent)\.sh$|scripts/test_sweep\.py$|\.config/nextest\.toml$|deny\.toml$|about\.toml$|THIRD-PARTY-LICENSES\.md$|crates/[^/]+/(Cargo\.toml$|.*\.rs$)|tooling/lints/Cargo\.toml$|Cargo\.(toml|lock)$|clippy\.toml$|AGENTS\.md$|docs/ARCHITECTURE\.md$)' \
    <<<"$changed_files" || run_ci=0
fi

if ((!run_rust && !run_deny && !run_fuzz && !run_site && !run_worker && !run_ci)); then
  echo "check: nothing to check"
  exit 0
fi

failed=0
skipped=0
step() {
  local name="$1"
  shift
  local log="$LOG_DIR/${name//:/_}.log"
  if "$@" >"$log" 2>&1; then
    printf 'ok     %s\n' "$name"
  else
    printf 'ERROR  %s  ($ %s)\n' "$name" "$*"
    tail -n "$TAIL_LINES" "$log" | sed 's/^/       /'
    printf '       full log: %s\n' "${log#"$ROOT"/}"
    failed=$((failed + 1))
  fi
}

# The GPUI lints (tooling/lints) run through cargo-dylint on their own pinned nightly. A machine
# without it skips them and says so; CI's Linux job always has it. The skip does not hold back the
# green record: the lints are CI's gate, and every other step still ran.
dylint_ready() {
  command -v cargo-dylint >/dev/null 2>&1 && return 0
  echo "skip   rust:lints  (lints skipped: cargo-dylint is not installed, nothing was checked; tooling/lints/README.md says how to install it)"
  return 1
}

# The dependencies no code uses. cargo-shear reads the sources without building them, so it takes
# seconds and looks at the whole workspace each time. Like the GPUI lints, a machine without it
# skips it and says so, and the skip does not hold back the green record. A dependency that is there
# for another reason than its code is named in its crate's Cargo.toml, under
# `[package.metadata.cargo-shear]`, with the reason.
unused_dependencies() {
  if command -v cargo-shear >/dev/null 2>&1; then
    step rust:shear cargo shear --locked
  else
    echo "skip   rust:shear  (unused dependencies skipped: cargo-shear is not installed, nothing was checked; to install it:"
    echo "       cargo install cargo-shear --version $SHEAR_VERSION --locked)"
  fi
}

# The workspace's crates that depend on `crates` (normal, build or dev dependencies, at any
# depth), the crates themselves included, one a line. Each crate is asked of cargo on its own, so a
# crate cargo does not know (one this change removed) stands for itself and leaves the others'
# dependents in; when cargo cannot answer for a crate that is there, the check says so.
with_dependents() {
  local crate name tree
  for crate in "$@"; do
    printf '%s\n' "$crate"
    if ! tree="$(cargo tree --workspace --locked -i "$crate" -e normal,build,dev --prefix none 2>&1)"; then
      if [[ -f "$ROOT/crates/$crate/Cargo.toml" ]]; then
        echo "note   rust:test  (cargo tree failed for $crate: only it is tested, not the crates that depend on it)" >&2
        sed 's/^/       /' <<<"$tree" | tail -n 5 >&2
      fi
      continue
    fi
    # A line is `<name> v<version> (<path>)`. The workspace's own crates are the folders under
    # crates/, each named as its package; the path is matched by its end, as cargo prints it
    # without the symlinks the checkout's own path may go through (and with \ on Windows).
    while read -r name; do
      [[ -n "$name" && -f "$ROOT/crates/$name/Cargo.toml" ]] && printf '%s\n' "$name"
    done < <(sed -n 's#^\([^ ]*\) v[^ ]* (.*[/\\]crates[/\\]\([^/\\)]*\))$#\1 \2#p' <<<"$tree" | awk '$1 == $2 { print $1 }')
  done
}

# The tests: cargo-nextest runs each test in a process of its own, every crate's tests side by side
# (.config/nextest.toml), and `cargo test --doc` runs the doctests, which nextest does not. Without
# nextest the tests fail and the check names the install command: each crate's integration tests are
# one program, and under `cargo test` its tests would share a process, which many of Glint's tests
# cannot (they hold global state).
no_nextest() {
  echo "cargo-nextest $NEXTEST_VERSION is needed: the tests run only under it. Install it:"
  echo "  cargo install cargo-nextest --version $NEXTEST_VERSION --locked"
  return 1
}

rust_tests() {
  if ((have_nextest)); then
    step rust:test cargo nextest run "$@" --locked --no-fail-fast --no-tests=warn
    step rust:doctest cargo test --doc "$@" --locked --no-fail-fast
  else
    step rust:test no_nextest
  fi
}

# The random tests: every test named `random_…` plays a random sequence per seed and compares the
# code with a plain model. Each runs its own count of seeds (20) with the other tests, which keeps
# --changed quick; the full check plays them again at 100 seeds. `ITERATIONS` would multiply every
# `#[gpui::test]`, so it is set for these alone. Without nextest, rust:test has already failed and
# said why.
random_tests() {
  if ((have_nextest)); then
    step rust:random env ITERATIONS=100 cargo nextest run "$@" --locked --no-fail-fast --no-tests=warn \
      -E 'test(/(^|::)random_/)'
  fi
}

parts=()
if ((run_rust)); then
  # nextest older than the one .config/nextest.toml requires refuses the file, so it counts as
  # missing.
  have_nextest=0
  nextest_found="$(cargo nextest --version 2>/dev/null | head -n 1)"
  nextest_found="${nextest_found#cargo-nextest }"
  nextest_found="${nextest_found%% *}"
  if [[ -n "$nextest_found" ]] &&
    [[ "$(printf '%s\n%s\n' "$NEXTEST_VERSION" "$nextest_found" | sort -t. -k1,1n -k2,2n -k3,3n | head -n 1)" == "$NEXTEST_VERSION" ]]; then
    have_nextest=1
  elif [[ -n "$nextest_found" ]]; then
    echo "note   rust:test  (cargo-nextest $nextest_found is older than $NEXTEST_VERSION, which the tests need)"
  else
    echo "note   rust:test  (cargo-nextest is not installed, and the tests need it)"
  fi
  # One integration-test program per crate: a file in a crate's tests/ that its tests/main.rs does
  # not declare would never be built.
  [[ -f infra/ci/test_test_layout.py ]] && step rust:test-layout python3 infra/ci/test_test_layout.py
  if ((${#crates[@]})); then
    scope=()
    for crate in "${crates[@]}"; do scope+=(-p "$crate"); done
    # The tests also cover the crates that depend on the changed ones: a change can break them.
    tested=()
    while IFS= read -r crate; do
      [[ -n "$crate" ]] && tested+=("$crate")
    done < <(with_dependents "${crates[@]}" | sort -u)
    test_scope=()
    for crate in "${tested[@]}"; do test_scope+=(-p "$crate"); done
    dependents=$((${#tested[@]} - ${#crates[@]}))
    if ((dependents > 0)); then
      parts+=("rust(${crates[*]}; tests also $dependents dependent crate(s))")
    else
      parts+=("rust(${crates[*]})")
    fi
    step rust:fmt cargo fmt "${scope[@]}" --check
    step rust:clippy cargo clippy "${scope[@]}" --all-targets --locked -- -D warnings
    dylint_ready && step rust:lints cargo dylint --all -- "${scope[@]}" --all-targets --locked
    unused_dependencies
    rust_tests "${test_scope[@]}"
  else
    parts+=("rust(workspace)")
    step rust:fmt cargo fmt --all --check
    step rust:clippy cargo clippy --workspace --all-targets --locked -- -D warnings
    if dylint_ready; then
      step rust:lints cargo dylint --all -- --workspace --all-targets --locked
      # The lints' own fixtures, in their own workspace and toolchain.
      step rust:lints-tests bash -c 'cd tooling/lints && cargo test --locked'
    fi
    unused_dependencies
    rust_tests --workspace
    random_tests --workspace
  fi
  # The small workspaces that exercise this script have no app binary.
  if [[ -f crates/glint-app/Cargo.toml ]]; then
    # Tests unify dev features, so check the shipped binary in its own Cargo invocation.
    step rust:release-graph python3 infra/ci/test_release_features.py
    step rust:release-features cargo check -p glint-app --bin Glint --release --locked
  fi
fi

# The dependency policy: cargo-deny checks the crates in Cargo.lock against deny.toml (published
# advisories, licences, the layers, sources). Like the GPUI lints, a machine without cargo-deny
# skips it and says so, and the skip does not hold back the green record: CI's Linux job always runs
# it.
#
# The advisory database is fetched at most once a day, into cargo-deny's own folder in the cargo
# home, which every checkout on the machine shares. A copy younger than a day is used as it is
# (--offline). When fetching fails (no network), the check still runs on the last copy and says
# how old it is; without any copy the advisories fail and the log says why.
deny_check() {
  local log="$LOG_DIR/deny.log" db="${CARGO_HOME:-$HOME/.cargo}/advisory-dbs" offline=() when
  local stamp="$db/glint-fetched"
  # Asked of cargo, not of PATH: cargo also runs a cargo-deny in $CARGO_HOME/bin when that folder
  # is not on PATH (a cargo from Homebrew).
  if ! cargo deny --version >/dev/null 2>&1; then
    echo "skip   deny  (dependency policy skipped: cargo-deny is not installed, nothing was checked; to install it:"
    echo "       cargo install cargo-deny --version $DENY_VERSION --locked)"
    return 0
  fi
  if [[ -n "$(find "$stamp" -mmin -1440 2>/dev/null)" ]]; then
    offline=(--offline)
  elif cargo deny fetch db >"$LOG_DIR/deny-fetch.log" 2>&1; then
    mkdir -p "$db" && touch "$stamp"
  else
    offline=(--offline)
    when="$(date -r "$stamp" +%F 2>/dev/null)"
    echo "note   deny  (the advisory database could not be fetched: checked against the copy from ${when:-an unknown day}; $LOG_DIR/deny-fetch.log says why)"
  fi
  local cmd=(cargo deny ${offline[@]+"${offline[@]}"} --locked check advisories licenses bans sources)
  if "${cmd[@]}" >"$log" 2>&1; then
    printf 'ok     deny\n'
  else
    printf 'ERROR  deny  ($ %s)\n' "${cmd[*]}"
    deny_findings "$log" | sed 's/^/       /'
    printf '       full log: %s\n' "${log#"$ROOT"/}"
    failed=$((failed + 1))
  fi
  local reported
  reported="$(grep -c '^warning\[duplicate\]' "$log")"
  ((reported == 0)) || echo "note   deny  ($reported crate(s) in more than one version: reported, not failed; see the full log)"
}

# One line per finding of a failed deny check. cargo-deny's own text does not say which crate
# brought a banned one in (its graph marks the repeated parents), so the findings are read again
# as JSON: a ban names the crates that depend on the banned one directly and are not among its
# `wrappers` in deny.toml. Without python3, the error lines of the text are printed as they are.
deny_findings() {
  local log="$1" json
  if command -v python3 >/dev/null 2>&1; then
    # cargo-deny writes its findings to stderr, and exits non-zero for them.
    json="$(cargo deny --offline --locked --format json check advisories licenses bans sources 2>&1 >/dev/null)"
    python3 -c '
import json, re, sys
config = open("deny.toml", encoding="utf-8").read()
wrappers = {}
for m in re.finditer(r"crate\s*=\s*\"([^\"@]+)[^\"]*\"[^{}]*?wrappers\s*=\s*\[([^\]]*)\]", config, re.S):
    wrappers[m.group(1)] = set(re.findall(r"\"([^\"]+)\"", m.group(2)))
printed = 0
for line in sys.stdin:
    try:
        item = json.loads(line)
    except ValueError:
        continue
    fields = item.get("fields", {})
    if item.get("type") != "diagnostic" or fields.get("severity") != "error":
        continue
    code = fields.get("code", "?")
    text = "error[%s]: %s" % (code, fields.get("message", ""))
    for graph in fields.get("graphs", []):
        krate = graph.get("Krate", {})
        if code == "banned":
            allowed = wrappers.get(krate.get("name", ""), set())
            by = sorted({p["Krate"]["name"] for p in graph.get("parents", [])} - allowed)
            if by:
                text += "; depended on by " + ", ".join(by)
        else:
            text += "; %s %s" % (krate.get("name", "?"), krate.get("version", ""))
    if code == "rejected":
        text += " (%s)" % ", ".join(sorted({l["span"] for l in fields.get("labels", []) if l.get("span")}))
    print(text)
    printed += 1
sys.exit(0 if printed else 1)
' <<<"$json" && return 0
  fi
  grep -E '^error(\[[a-z-]+\])?:' "$log" || tail -n "$TAIL_LINES" "$log"
}

if ((run_deny)); then
  parts+=(deny)
  deny_check
fi

# The fuzz targets are built, not run, so that a change of what they call shows here and not when
# someone runs them. They need cargo-fuzz and the nightly fuzz/rust-toolchain.toml pins. Like the
# GPUI lints, a machine without cargo-fuzz skips them and says so, and the skip does not hold back
# the green record. The scratch workspaces that exercise this script have no fuzz/.
if ((run_fuzz)) && [[ -f fuzz/Cargo.toml ]]; then
  parts+=(fuzz)
  if cargo fuzz --version >/dev/null 2>&1; then
    step fuzz fuzz/run.sh --build
  else
    echo "skip   fuzz  (fuzz targets skipped: cargo-fuzz is not installed, nothing was checked; to install it:"
    echo "       cargo install cargo-fuzz --version $FUZZ_VERSION --locked)"
  fi
fi

if ((run_site)); then
  parts+=(site)
  # The site is a Next.js app. Its dependencies come from the committed lock, the unit tests run on
  # Node, and test_site.py builds it and checks the server that build makes. The tests of its deploy
  # need no Node: deploy.sh and the workflow, the server's side, and the stats' own server.
  step site:deploy python3 site/test_deploy.py
  step site:server python3 infra/site-server/test_server.py
  if command -v npm >/dev/null 2>&1; then
    if [[ ! -d site/node_modules || site/package-lock.json -nt site/node_modules ]]; then
      step site:install npm ci --prefix site --no-audit --no-fund
    fi
    step site:lint npm --prefix site run lint
    step site:typecheck npm --prefix site run typecheck
    step site:unit npm --prefix site test
    step site:test python3 site/test_site.py
  else
    echo "skip   site  (no npm on this machine: the site is unchecked)"
    skipped=1
  fi
fi

if ((run_worker)); then
  parts+=(worker)
  # The workers have no npm dependencies (package.json lists none), so their tests need only Node.
  # Waiting for node_modules skipped them for good: npm creates none for a package without
  # dependencies. If a worker gains some, run npm ci there before its step. The extension store's
  # worker is TypeScript with types only, which Node runs as it is.
  if command -v npm >/dev/null 2>&1; then
    step worker:test npm --prefix infra/update-worker test
    step worker:store npm --prefix infra/extensions-worker test
  else
    echo "skip   worker:test worker:store  (no npm on this machine: the workers are unchecked)"
    skipped=1
  fi
fi

if ((run_ci)); then
  parts+=(ci)
  # The workflows, read with Ruby's YAML; what the repository promises (the tools at their versions,
  # the signing step with a debug glint-release, licences); the release scripts' unsigned mode; this
  # script, with a stand-in cargo; the sweep of build folders, with its launchd agent. And the
  # policies for unsafe code and Clippy: clippy refuses an unsafe block with no SAFETY
  # comment, a crate with no unsafe forbids it, a core crate has no unwrap, and each allowed cast
  # has its reason above it.
  step ci:workflows python3 infra/ci/test_workflows.py
  step ci:repository python3 infra/ci/test_repository.py
  step ci:release-scripts python3 infra/ci/test_release_scripts.py
  step ci:check-lock python3 scripts/test_check.py
  step ci:sweep python3 scripts/test_sweep.py
  step ci:string-errors python3 infra/ci/test_string_errors.py
  # No new cycle between the modules inside a crate.
  step ci:module-cycles python3 infra/ci/test_module_cycles.py
  # No crate over 60 thousand lines, and glint-app not over 120.
  step ci:crate-sizes python3 infra/ci/test_crate_sizes.py
  step ci:clippy-policy python3 infra/ci/test_clippy_policy.py
  # The dependency policy: deny.toml on a scratch copy of the workspace (with the real cargo-deny,
  # skipped without it), and the one list of UI-independent crates.
  step ci:deny python3 infra/ci/test_deny.py
  # The fuzz targets: each has its seeds, its kept inputs and the test that replays them.
  step ci:fuzz python3 infra/ci/test_fuzz.py
fi

if ((failed)); then
  echo "CHECK FAILED: $failed step(s) in ${parts[*]}"
  exit 1
fi
# Every part that differs from the last green state is green now: this code is the new one.
((skipped)) || [[ "$target" != all || -z "$now" || -z "$green_record" ]] || printf '%s\n' "$now" >"$green_record"
echo "CHECK PASSED: ${parts[*]}"
