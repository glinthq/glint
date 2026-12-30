#!/usr/bin/env bash
# Runs one fuzz target with the limits every run has: a panic, an input that takes over 1 second or
# a single allocation over 256 MB is a finding, kept in fuzz/artifacts/<target>/. An input over the
# second is run again alone first: a machine that stalled is no finding.
#
#   fuzz/run.sh <target> [seconds]     60 seconds unless said; `cargo fuzz list` names the targets
#   fuzz/run.sh --build                builds every target and runs none
#
# What the run learns goes to fuzz/corpus/<target>/ (or $FUZZ_CORPUS/<target>), which git ignores.
# It starts from there, fuzz/seeds/ and fuzz/regressions/. Needs cargo-fuzz:
#   cargo install cargo-fuzz --version 0.13.2 --locked
set -euo pipefail

target="${1:?usage: fuzz/run.sh <target> [seconds] | --build}"
seconds="${2:-60}"
cd "$(dirname "${BASH_SOURCE[0]}")"

# The targets run against the versions Glint ships: the repository's lock, which has libFuzzer's
# crates too, is copied here and copied again when it changes. Git ignores the copy.
if [[ ! -f Cargo.lock || ../Cargo.lock -nt Cargo.lock ]]; then
  cp ../Cargo.lock Cargo.lock
fi
# The checkout's own build folder, so that scripts/sweep-target.sh finds this build as well.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(cd .. && pwd)/target}"

if [[ "$target" == --build ]]; then
  exec cargo fuzz build
fi
corpus="${FUZZ_CORPUS:-corpus}/$target"
mkdir -p "$corpus"
# libFuzzer reports an allocation of the limit itself, and a language server's message may be
# exactly 256 MB: hence 257.
limits=(-timeout=1 -malloc_limit_mb=257 -max_len=65536)

# libFuzzer measures the second by the wall clock, so when the machine stalls it blames the input it
# was at. An input that hangs does so every time; one that is in time alone was not the cause.
in_time_alone() {
  local try
  for try in 1 2 3; do
    if cargo fuzz run "$target" "$1" -- "${limits[@]}"; then
      return 0
    fi
  done
  return 1
}

started="$(mktemp)"
trap 'rm -f "$started"' EXIT
left="$seconds"
while true; do
  touch "$started"
  before=$SECONDS
  status=0
  cargo fuzz run "$target" "$corpus" "seeds/$target" "regressions/$target" -- \
    -max_total_time="$left" "${limits[@]}" -print_final_stats=1 || status=$?
  if [[ $status == 0 ]]; then
    exit 0
  fi
  # libFuzzer stops at the first finding, so a run leaves one input at most.
  input="$(find "artifacts/$target" -type f -newer "$started" 2>/dev/null | head -n 1)"
  if [[ "$(basename "$input")" != timeout-* ]] || ! in_time_alone "$input"; then
    exit "$status"
  fi
  echo "$input took over a second once and is in time alone: the machine stalled, not the target."
  # Into the corpus, so that every later run tries it again.
  mv "$input" "$corpus/"
  # 0 seconds means no limit, to this script as to libFuzzer.
  if [[ "$seconds" != 0 ]]; then
    left=$((left - (SECONDS - before)))
    if [[ $left -le 0 ]]; then
      exit 0
    fi
  fi
done
