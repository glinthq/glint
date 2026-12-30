#!/usr/bin/env bash
# Frees disk by removing build output nothing has used for a while.
#
#   scripts/sweep-target.sh [--days N] [--max-gb N] [--dry-run] [--target <dir>]... [<checkout>...]
#
# Cargo never deletes a crate's old builds: every change leaves a new copy beside the old ones,
# and every worktree has a target/ of its own. Left alone, that reaches well over 100 GB in the
# main checkout and tens of GB in each worktree.
#
# In each checkout's target/ (the main checkout and every worktree when neither a checkout nor
# --target is named), and in each folder named with --target (a build folder that lives outside
# a checkout, as the CI's does), this removes each unit no file of which was read or written in
# the last N days (3 by default):
#   - a crate's build folder (<profile>/build/<crate>/<hash>, or <crate>-<hash> before cargo's
#     build-dir layout);
#   - an incremental session (<profile>/incremental/<name>);
#   - a fingerprint (<profile>/.fingerprint/<name>);
#   - a file of deps/ or examples/;
#   - a file in the profile folder itself, except cargo's lock.
# What a build still uses is read on every build, so its access time is recent (macOS and Linux
# record it on read), and a unit removed by mistake is only built again. Folders that are not
# cargo's (target/check, the oracle's logs) are left alone.
#
# With --max-gb, a build folder still larger than that after the sweep is swept again with a
# shorter age (2 days, 1 day, 12 hours, then 6 hours) until it fits. Nothing used in the last
# 6 hours is removed, so a folder that a day of builds filled past the limit stays over it, and
# the script says so. scripts/install-sweep-agent.sh runs this on a schedule on a Mac.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

days=3
max_gb=0
dry=0
checkouts=()
targets=()
while (($#)); do
  case "$1" in
    --days)
      days="${2:-}"
      shift
      ;;
    --max-gb)
      max_gb="${2:-}"
      shift
      ;;
    --target)
      targets+=("${2:-}")
      shift
      ;;
    --dry-run) dry=1 ;;
    -h | --help)
      sed -n '2,28p' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    -*)
      echo "unknown option: $1 (see --help)" >&2
      exit 64
      ;;
    *) checkouts+=("$1") ;;
  esac
  shift
done
if [[ ! "$days" =~ ^[0-9]+$ ]] || ((days < 1)); then
  echo "--days takes a whole number of days, 1 or more" >&2
  exit 64
fi
if [[ ! "$max_gb" =~ ^[0-9]+$ ]]; then
  echo "--max-gb takes a whole number of gigabytes (0, the default, sets no limit)" >&2
  exit 64
fi
for target in ${targets[@]+"${targets[@]}"}; do
  if [[ -z "$target" ]]; then
    echo "--target takes a build folder" >&2
    exit 64
  fi
done
if ((${#checkouts[@]} == 0 && ${#targets[@]} == 0)); then
  while IFS= read -r path; do
    checkouts+=("$path")
  done < <(git -C "$ROOT" worktree list --porcelain | sed -n 's/^worktree //p')
fi

# Each unit of `target`, NUL-separated. A profile is a folder that holds what cargo writes:
# target/<profile> or target/<triple>/<profile>.
units() {
  local target="$1" profile entry unit kind
  while IFS= read -r -d '' profile; do
    for entry in "$profile"/build/*; do
      [[ -d "$entry" ]] || continue
      if [[ "$(basename "$entry")" =~ -[0-9a-f]{16}$ ]]; then
        printf '%s\0' "$entry"
      else
        for unit in "$entry"/*; do
          [[ -e "$unit" ]] && printf '%s\0' "$unit"
        done
      fi
    done
    for kind in incremental .fingerprint deps examples; do
      for unit in "$profile/$kind"/* "$profile/$kind"/.[!.]*; do
        [[ -e "$unit" ]] && printf '%s\0' "$unit"
      done
    done
    for unit in "$profile"/* "$profile"/.[!.]*; do
      [[ -f "$unit" && "$(basename "$unit")" != .cargo-lock ]] && printf '%s\0' "$unit"
    done
  done < <(find "$target" -mindepth 2 -maxdepth 3 -type d \
    \( -name build -o -name deps -o -name incremental -o -name .fingerprint \) \
    -exec dirname {} \; 2>/dev/null | sort -u | tr '\n' '\0')
}

# Whether `unit` was used in the last $minutes minutes: a file of it read or written, or a
# folder of it written to (a build that has made its folders and not yet its files is in use).
# A folder's access time does not count: listing it, as this script does, changes that.
recent() {
  local within="${2:-$minutes}"
  [[ -n "$(find "$1" \( \( -type f \( -amin "-$within" -o -mmin "-$within" \) \) \
    -o \( -type d -mmin "-$within" \) \) -print 2>/dev/null | head -n 1)" ]]
}

# How long ago, said in words: "3 days", "12 hours".
age() {
  if (($1 % 1440 == 0)); then
    (($1 == 1440)) && echo "1 day" || echo "$(($1 / 1440)) days"
  else
    echo "$(($1 / 60)) hours"
  fi
}

human() {
  awk -v kb="$1" 'BEGIN {
    if (kb >= 1048576) printf "%.1f GB", kb / 1048576
    else if (kb >= 1024) printf "%.0f MB", kb / 1024
    else printf "%d KB", kb
  }'
}

verb="freed"
((dry)) && verb="would free"
total=0

# Removes the units of `target` unused for $minutes minutes, and says what that freed. A dry run
# removes nothing, so a second pass with a shorter age skips what the pass before it ($before
# minutes) already counted.
sweep() {
  local target="$1" label="$2" before="${3:-0}" unit size freed=0 count=0
  while IFS= read -r -d '' unit; do
    recent "$unit" && continue
    ((dry && before)) && ! recent "$unit" "$before" && continue
    size="$(du -sk "$unit" 2>/dev/null | cut -f1)"
    freed=$((freed + ${size:-0}))
    count=$((count + 1))
    if ((dry)); then
      echo "  ${unit#"$target"/}"
    else
      rm -rf "$unit"
    fi
  done < <(units "$target")
  total=$((total + freed))
  swept=$((swept + freed))
  if ((count)); then
    echo "$verb $(human "$freed") in $label ($count units unused for $(age "$minutes"))"
  else
    echo "nothing unused for $(age "$minutes") in $label"
  fi
}

size_kb() {
  du -sk "$1" 2>/dev/null | cut -f1
}

# Each build folder and how to name it: a checkout's target/ by the checkout.
folders=()
labels=()
for checkout in ${checkouts[@]+"${checkouts[@]}"}; do
  folders+=("$checkout/target")
  labels+=("$checkout")
done
for target in ${targets[@]+"${targets[@]}"}; do
  folders+=("$target")
  labels+=("$target")
done

for i in "${!folders[@]}"; do
  target="${folders[i]}"
  label="${labels[i]}"
  if [[ ! -d "$target" ]]; then
    echo "nothing to sweep in $label (no build folder)"
    continue
  fi
  minutes=$((days * 1440))
  swept=0
  sweep "$target" "$label"
  ((max_gb)) || continue
  limit=$((max_gb * 1024 * 1024))
  for shorter in 2880 1440 720 360; do
    ((shorter < minutes)) || continue
    left=$(($(size_kb "$target") - (dry ? swept : 0)))
    ((left > limit)) || break
    echo "$label is $(human "$left"), over $max_gb GB: also what is unused for $(age "$shorter")"
    before=$minutes
    minutes=$shorter
    sweep "$target" "$label" "$before"
  done
  left=$(($(size_kb "$target") - (dry ? swept : 0)))
  if ((left > limit)); then
    echo "$label is still $(human "$left"), over $max_gb GB: everything left was used in the last $(age "$minutes")"
  fi
done
((${#folders[@]} > 1)) && echo "$verb $(human "$total") in all"
exit 0
