#!/usr/bin/env bash
# Signs a release's archives and writes its feed. This is release.yml's publish job, on GitHub's
# runner, with a glint-release that job built itself from the tag: no program a build job made ever
# runs next to the release key.
#
#   infra/ci/sign-release.sh <glint-release> <key file> <version> <parts> <dist>
#
# <parts> holds what the build jobs uploaded, in folders of any names. Exactly the
# eight files of the version must be there, as regular files: a missing, an extra or a doubled one
# stops the script before anything is signed. Each is copied into <dist>, which must be empty or
# missing. Each archive is signed for its platforms, one at a time, into <dist>/latest.json, and the
# feed is then checked against the files.
#
# Two files for the website come last: SHA256SUMS of those eight, and this checkout's CHANGELOG.md.
#
# infra/ci/test_repository.py runs it with a debug glint-release and a test key.
set -Eeuo pipefail

die() { printf 'sign-release.sh: %s\n' "$*" >&2; exit 1; }

[ $# -eq 5 ] || die "usage: sign-release.sh <glint-release> <key file> <version> <parts> <dist>"
tool=$1 key=$2 version=$3 parts=$4 dist=$5
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || die "$version is not a version"
[ -x "$tool" ] || die "$tool is not a program"
[ -f "$key" ] || die "no key file $key"
[ -d "$parts" ] || die "no folder $parts"

# Each archive and the platforms its signature names. The universal macOS archive serves both.
SIGNED=(
  "linux-x86_64 Glint-$version-linux-x86_64.tar.gz"
  "windows-x86_64 Glint-$version-windows-x86_64.tar.gz"
  "macos-aarch64 Glint-$version-macos-universal.tar.gz"
  "macos-x86_64 Glint-$version-macos-universal.tar.gz"
)
# Uploaded beside the feed, not in it: what a person downloads the first time, and each system's
# symbols, which a profile or a crash report is read with.
UNSIGNED=("Glint-$version-windows-x86_64-setup.exe" "Glint-$version.dmg"
  "Glint-$version-linux-x86_64-symbols.tar.gz" "Glint-$version-windows-x86_64-symbols.tar.gz"
  "Glint-$version-macos-universal-symbols.tar.gz")
EXPECTED=$(printf '%s\n' "Glint-$version-linux-x86_64.tar.gz" "Glint-$version-windows-x86_64.tar.gz" \
  "Glint-$version-macos-universal.tar.gz" "${UNSIGNED[@]}" | sort)

others=$(find "$parts" -mindepth 1 ! -type d ! -type f)
[ -z "$others" ] || die "not regular files in $parts: $others"
found=$(find "$parts" -type f | sort)
names=$(while IFS= read -r path; do if [ -n "$path" ]; then basename "$path"; fi; done <<<"$found" | sort)
doubled=$(uniq -d <<<"$names")
[ -z "$doubled" ] || die "uploaded twice: $doubled"
missing=$(comm -23 <(printf '%s\n' "$EXPECTED") <(printf '%s\n' "$names"))
[ -z "$missing" ] || die "missing for $version: $missing"
extra=$(comm -13 <(printf '%s\n' "$EXPECTED") <(printf '%s\n' "$names"))
[ -z "$extra" ] || die "not part of release $version: $extra"

mkdir -p "$dist"
[ -z "$(ls -A "$dist")" ] || die "$dist is not empty"
while IFS= read -r path; do
  cp "$path" "$dist/$(basename "$path")"
done <<<"$found"

public=$("$tool" public-key "$key")
for entry in "${SIGNED[@]}"; do
  read -r platform archive <<<"$entry"
  "$tool" publish --key "$key" --version "$version" --platform "$platform" \
    --archive "$dist/$archive" --manifest "$dist/latest.json"
done
"$tool" verify --public-key "$public" --manifest "$dist/latest.json" --dir "$dist"

# infra/update-worker reads nothing but a release's files, and the feed has no sum of what a person
# downloads the first time. shasum is on a Mac and on GitHub's Ubuntu alike.
(cd "$dist" && shasum -a 256 Glint-*) >"$dist/SHA256SUMS"
cp "$(dirname "${BASH_SOURCE[0]}")/../../CHANGELOG.md" "$dist/CHANGELOG.md"
