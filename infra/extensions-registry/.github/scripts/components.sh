#!/usr/bin/env bash
# components.sh: builds the code of extensions from their source (docs/EXTENSIONS.md in Glint's
# repository), for the jobs `code` of check.yml and publish.yml.
#
#   components.sh <glint-store> <out> <id>=<folder>…
#
# Building a crate runs its build scripts and macros: other people's programs. So this runs
# only in a job that has no secret and a token that can only read this public repository, and
# each extension is built by a user of its own, who
#   - cannot use sudo, and cannot write to anything of the runner's, or to the toolchain;
#   - starts with an empty environment (no token of the job's);
#   - has a copy of the source in a home folder of their own, with its own cargo home, so one
#     build cannot change what another one takes;
#   - has every program stopped when the build ends.
# What comes out is one file, <out>/<id>.wasm, which the next job checks and never runs. An
# extension without code makes none. One that does not build has its log in <out>/<id>.log
# instead, and does not hold the others back: this exits 0 for it.
set -euo pipefail

# The toolchain the documentation names. Installed for the runner's user, who alone can write
# to it; builds use its programs directly, so a rust-toolchain.toml in a source changes nothing.
RUST=1.100.0
TARGET=wasm32-wasip2

store=$(realpath "$1")
out=$2
shift 2
mkdir -p "$out"
[ $# -gt 0 ] || { echo "No extension to build."; exit 0; }

sudo install -d -o "$USER" -m 755 /opt/extension-rust /opt/extension-tools
RUSTUP_HOME=/opt/extension-rust rustup toolchain install "$RUST" --profile minimal --target "$TARGET" --no-self-update
bin=$(echo /opt/extension-rust/toolchains/"$RUST"-*/bin)
install -m 755 "$store" /opt/extension-tools/glint-store

number=0
for extension in "$@"; do
  id=${extension%%=*}
  folder=${extension#*=}
  printf '%s' "$id" | grep -Eq '^[a-z0-9][a-z0-9-]{1,39}$' || { echo "$id: not an extension id"; exit 1; }
  [ -d "$folder" ] || { echo "$id: no folder $folder"; exit 1; }
  number=$((number + 1))
  user="extension-$number"
  # The same folder for the same extension each time: the same source gives the same bytes.
  home="/build/$id"
  sudo install -d -m 755 /build
  # An empty home folder. One that useradd makes would get a copy of all the tools that GitHub's machines
  # keep for a new user, Rust's among them, and the disk would be full after some extensions.
  sudo useradd --home-dir "$home" --no-create-home --shell /usr/sbin/nologin "$user"
  sudo install -d -o "$user" -g "$user" -m 700 "$home"
  # Links stay links: nothing outside the source is read for them.
  source="$home/extensions/source"
  sudo mkdir "$home/extensions"
  sudo cp -R --no-dereference "$folder" "$source"
  # The registry's own extensions and the examples take the guest crate from this repository,
  # as `../../api`: it stands there for them, from the same commit.
  case "$folder" in
    glint/"$id" | examples/"$id" | */glint/"$id" | */examples/"$id")
      api="$(dirname "$(dirname "$folder")")/api"
      if [ -f "$api/Cargo.toml" ]; then
        sudo cp -R --no-dereference "$api" "$home/api"
        sudo chown -R --no-dereference "$user:$user" "$home/api"
      fi
      ;;
  esac
  sudo chown -R --no-dereference "$user:$user" "$home/extensions"
  echo "::group::$id"
  # env goes to the folder, not sudo: GitHub's machines do not permit its --chdir.
  as_user=(sudo --user "$user" env --chdir "$home" --ignore-environment "HOME=$home" "PATH=$bin:/usr/bin:/bin" "TMPDIR=$home")
  log="$RUNNER_TEMP/build-$id.log"
  if timeout --kill-after 10s 15m "${as_user[@]}" /opt/extension-tools/glint-store compile extensions/source \
    --out "$home/component.wasm" > "$log" 2>&1; then
    # Read as the user who built it, so a link in its place shows nothing they could not read.
    # The store's limit for an archive is 20 MB; a cut component does not load.
    if "${as_user[@]}" test -s component.wasm; then
      "${as_user[@]}" head -c 20971520 component.wasm > "$out/$id.wasm"
    fi
  else
    cp "$log" "$out/$id.log"
    echo "::warning::$id: its code does not build"
  fi
  cat "$log"
  echo "::endgroup::"
  sudo pkill -KILL --uid "$user" || true
  sudo rm -rf -- "$home"
done
