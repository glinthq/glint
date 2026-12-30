#!/usr/bin/env bash
# Makes a Mac sweep this repository's build folders by itself (scripts/sweep-target.sh).
#
#   scripts/install-sweep-agent.sh [--days N] [--max-gb N] [--every-hours N]
#   scripts/install-sweep-agent.sh --uninstall
#
# Installs a launchd agent for the signed-in user that runs sweep-target.sh on every checkout of
# this repository (the main one and its worktrees) when it is installed, at log-in, and then every
# few hours (3 by default). It removes what no build used for 3 days, and while a build folder is
# still over 50 GB, what none used for a shorter time, down to 6 hours. A Mac that is asleep runs
# it when it wakes. Run the script again to change the numbers; --uninstall removes the agent.
#
# The log is .local/logs/sweep-target.log in the main checkout (git ignores .local/); it keeps
# its last 2,000 lines.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# The main checkout, also when this runs from a worktree: worktrees come and go, the agent stays.
MAIN="$(cd "$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir)/.." && pwd)"
LABEL="dev.tryglint.sweep-target"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"

days=3
max_gb=50
every=3
uninstall=0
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
    --every-hours)
      every="${2:-}"
      shift
      ;;
    --uninstall) uninstall=1 ;;
    -h | --help)
      sed -n '2,15p' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "unknown argument: $1 (see --help)" >&2
      exit 64
      ;;
  esac
  shift
done
for number in "$days" "$max_gb" "$every"; do
  if [[ ! "$number" =~ ^[0-9]+$ ]] || ((number < 1)); then
    echo "--days, --max-gb and --every-hours take a whole number, 1 or more" >&2
    exit 64
  fi
done

# Stops the agent if it is loaded; a missing one is not an error.
unload() {
  launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
}

if ((uninstall)); then
  unload
  rm -f "$PLIST"
  echo "removed the sweep agent ($LABEL)"
  exit 0
fi

log="$MAIN/.local/logs/sweep-target.log"
mkdir -p "$(dirname "$log")" "$(dirname "$PLIST")"

# What the agent runs. The paths go in as arguments, never into the command text, so a space or
# a quote in them changes nothing.
read -r -d '' job <<'EOF' || true
{ date; "$1/scripts/sweep-target.sh" --days "$2" --max-gb "$3"; } >>"$4" 2>&1
tail -n 2000 "$4" >"$4.tmp" && mv "$4.tmp" "$4"
EOF

# Text escaped for the plist. sed, not bash's ${x//a/b}: bash 5.2 reads "&" in the replacement
# as the matched text, and the bash of macOS does not.
xml() {
  printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'
}

cat >"$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/bash</string>
    <string>-c</string>
    <string>$(xml "$job")</string>
    <string>sweep-target</string>
    <string>$(xml "$MAIN")</string>
    <string>$days</string>
    <string>$max_gb</string>
    <string>$(xml "$log")</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>StartInterval</key>
  <integer>$((every * 3600))</integer>
  <key>LowPriorityIO</key>
  <true/>
  <key>Nice</key>
  <integer>10</integer>
  <key>ProcessType</key>
  <string>Background</string>
</dict>
</plist>
EOF

unload
launchctl bootstrap "gui/$(id -u)" "$PLIST"
echo "the sweep agent ($LABEL) runs now and every $every hours: unused for $days days, and down to"
echo "6 hours while a build folder is over $max_gb GB. Log: $log"
