#!/usr/bin/env bash
# Builds Glint for Linux, assembles the app folder, packs it and writes it into the
# update feed (docs/RELEASING.md has the whole story).
#
#   scripts/release-linux.sh                                                          # the saved feed URL
#   GLINT_UPDATE_URL=https://example.com/glint/latest.json scripts/release-linux.sh   # any host
#
# Leaves in dist/:
#   Glint-<version>-linux-x86_64.tar.gz   what install.sh unpacks and what a running Glint
#                                         downloads: one folder, glint.app/
#   Glint-<version>-linux-x86_64-symbols.tar.gz   the executable's debug info (glint.debug),
#                                         kept with the release and never installed: it
#                                         turns addresses in a profile or a crash report
#                                         into function names and lines
#   latest.json                           the feed (this version's other platforms stay)
#
# The app folder (target/bundle/glint.app):
#   bin/glint                                      the executable
#   release.json                                   its version and platform (glint-release stamp)
#   CHANGELOG.md                                   the release notes a running Glint shows
#                                                  before it restarts into this version
#   LICENSE, NOTICE, THIRD-PARTY-LICENSES.md       Glint's licence, what it includes from others
#                                                  and their licences, which ask to go with it
#   share/applications/dev.glint.Glint.desktop     the launcher entry install.sh installs
#   share/icons/hicolor/<n>x<n>/apps/dev.glint.Glint.png
#
# The executable runs wherever the C library is at least the build machine's, so
# releases are built on the oldest system they should run on (CI: Ubuntu 22.04).
#
# Environment:
#   GLINT_UPDATE_URL    the URL latest.json will be served at (otherwise the first line of
#                       ~/.config/glint-release/update-url when it exists)
#   GLINT_RELEASE_KEY   the release key file (default ~/.config/glint-release/release.key)
#   GLINT_NOTES_URL     an https page about this version ("Release Notes")
#   GLINT_DIST          the output folder (default dist)
#   GLINT_RELEASE_UNSIGNED  1: build, stamp and pack, but read no key and write no feed.
#                       .github/workflows/release.yml builds this way, and a job of its own signs
#                       the archive. GLINT_UPDATE_PUBLIC_KEY is then the public key to compile in
set -euo pipefail

cd "$(dirname "$0")/.."

[[ "$(uname -s)" == "Linux" ]] || { echo "release-linux.sh packages the Linux app" >&2; exit 1; }
SAVED_URL="$HOME/.config/glint-release/update-url"
if [[ -z "${GLINT_UPDATE_URL:-}" && -f "$SAVED_URL" ]]; then
    # Every build must carry the same feed URL: it is kept beside the release key.
    GLINT_UPDATE_URL="$(head -n 1 "$SAVED_URL" | tr -d '[:space:]')"
fi
: "${GLINT_UPDATE_URL:?set GLINT_UPDATE_URL to the URL latest.json will be served at (or save it in $SAVED_URL)}"

UNSIGNED="${GLINT_RELEASE_UNSIGNED:-0}"
if [[ "$UNSIGNED" == 1 && ! "${GLINT_UPDATE_PUBLIC_KEY:-}" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
    echo "GLINT_RELEASE_UNSIGNED=1 needs GLINT_UPDATE_PUBLIC_KEY: the public key to compile in (base64 of 32 bytes)" >&2
    exit 1
fi
KEY="${GLINT_RELEASE_KEY:-$HOME/.config/glint-release/release.key}"
DIST="${GLINT_DIST:-dist}"
NOTES_URL="${GLINT_NOTES_URL:-}"
TARGET="${CARGO_TARGET_DIR:-target}"
APP="$TARGET/bundle/glint.app"
ID="dev.glint.Glint"

# The folders of whoever builds stay out of the binaries. A panic message names the
# source file it comes from, so a dependency's full path (the home folder, the
# checkout) would be readable in the app; the compiler writes them from neutral
# roots instead. The flags go in cargo's encoded form, so a path may hold a space.
#
# Each root also by its real path: rustc names the standard library's sources from the real
# toolchain folder, and a home behind a link reaches it that way. On macOS /var is a link to
# /private/var, so a /var/ci/.rustup came through as /private/var/ci/.rustup, which a remap of the
# path as given missed.
real_dir() {
    local dir=$1 rest=''
    # A folder not made yet is resolved through the nearest one that is there.
    while [[ ! -d "$dir" && "$dir" == /*/* ]]; do rest="/${dir##*/}$rest"; dir=${dir%/*}; done
    if [[ -d "$dir" ]]; then printf '%s%s\n' "$(cd "$dir" && pwd -P)" "$rest"; else printf '%s\n' "$1"; fi
}
REMAP=()
PREFIX_MAP=""
# remap <folder> <neutral root> [c]: rustc's flag for both paths, and with c the C compiler's.
remap() {
    local real=''
    real=$(real_dir "$1")
    REMAP+=("--remap-path-prefix=$1=$2")
    [[ "$real" == "$1" ]] || REMAP+=("--remap-path-prefix=$real=$2")
    if [[ "${3:-}" == c ]]; then
        PREFIX_MAP="${PREFIX_MAP:+$PREFIX_MAP }-ffile-prefix-map=$1=$2"
        [[ "$real" == "$1" ]] || PREFIX_MAP="$PREFIX_MAP -ffile-prefix-map=$real=$2"
    fi
}
remap "${CARGO_HOME:-$HOME/.cargo}" /cargo c
remap "${RUSTUP_HOME:-$HOME/.rustup}" /rustup
remap "$PWD" /glint c
# A build folder outside the checkout (CARGO_TARGET_DIR) gets a neutral root of its own: the code
# that dependencies generate into it (html5ever's rules, GPUI's assets) would carry its path
# otherwise.
if [[ "$TARGET" == /* ]]; then
    remap "$TARGET" /target c
fi
CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\x1f'; echo "${REMAP[*]}")"
export CARGO_ENCODED_RUSTFLAGS
# The C dependencies (tree-sitter and its grammars) name their source files in
# assertions, which rustc's remapping does not reach; the C compiler maps the same
# roots (PREFIX_MAP above). CFLAGS is split on spaces, so these paths must not hold one.
export CFLAGS="${CFLAGS:+$CFLAGS }$PREFIX_MAP" CXXFLAGS="${CXXFLAGS:+$CXXFLAGS }$PREFIX_MAP"

echo "==> glint-release"
cargo build --release --locked -p glint-update --bin glint-release
TOOL="$TARGET/release/glint-release"

VERSION="$(cargo pkgid -p glint-app | sed 's/.*[#@]//')"
PLATFORM="$("$TOOL" platform)"
NAME="Glint-$VERSION-$PLATFORM"

if [[ "$UNSIGNED" == 1 ]]; then
    # release.yml's prepare job chose the key, the next one while the key changes.
    EMBED_KEY="$GLINT_UPDATE_PUBLIC_KEY"
    echo "==> Glint $VERSION for $PLATFORM, unsigned (the public key compiled in: $EMBED_KEY)"
else
    if [[ ! -f "$KEY" ]]; then
        echo "There is no release key at $KEY. Create it once (and back it up):" >&2
        echo "    $TOOL keygen \"$KEY\"" >&2
        exit 1
    fi
    PUBLIC_KEY="$("$TOOL" public-key "$KEY")"
    echo "==> Glint $VERSION for $PLATFORM"
    # Key rotation (docs/RELEASING.md, «Changing the release key»): the build is signed with the current key, which
    # installed copies trust, but carries the next key, which this build will trust from now on.
    EMBED_KEY="${GLINT_NEXT_PUBLIC_KEY:-$PUBLIC_KEY}"
    if [[ ! "$EMBED_KEY" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
        echo "GLINT_NEXT_PUBLIC_KEY is not a public key (base64 of 32 bytes, as glint-release public-key prints it)" >&2
        exit 1
    fi
    [[ "$EMBED_KEY" == "$PUBLIC_KEY" ]] || echo "==> Key rotation: signed with the current key, the next public key compiled in"
fi
export GLINT_UPDATE_URL GLINT_UPDATE_PUBLIC_KEY="$EMBED_KEY"
# With line tables, kept apart: the debug info goes into its own file and the executable is stripped
# as the release profile strips it.
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_STRIP=false \
    cargo build --release --locked -p glint-app --bin Glint
SYMBOLS="$TARGET/bundle/$NAME-symbols"
rm -rf "$SYMBOLS" && mkdir -p "$SYMBOLS"
objcopy --only-keep-debug "$TARGET/release/Glint" "$SYMBOLS/glint.debug"
# Stripped into a copy: stripping cargo's own output in place left the next build, which cargo
# found up to date, an executable without debug info, and 0.9.2's symbols file held nothing.
BINARY="$TARGET/bundle/Glint"
objcopy --strip-all --add-gnu-debuglink="$SYMBOLS/glint.debug" "$TARGET/release/Glint" "$BINARY"

# Nothing of the build machine's home folder is left in the executable, by either of its paths.
HOMES=("$HOME")
[[ "$(real_dir "$HOME")" == "$HOME" ]] || HOMES+=("$(real_dir "$HOME")")
for home in "${HOMES[@]}"; do
    if grep -a -q "$home/" "$BINARY"; then
        echo "the executable names $home:" >&2
        grep -a -o "$home/[[:print:]]\{0,80\}" "$BINARY" | head -5 >&2 || true
        exit 1
    fi
    # The symbols are published beside the release too.
    if grep -a -q "$home/" "$SYMBOLS/glint.debug"; then
        echo "the symbols name $home:" >&2
        grep -a -o "$home/[[:print:]]\{0,80\}" "$SYMBOLS/glint.debug" | head -5 >&2 || true
        exit 1
    fi
done

echo "==> $APP"
rm -rf "$APP"
mkdir -p "$APP/bin" "$APP/share/applications"
install -m 755 "$BINARY" "$APP/bin/glint"
install -m 644 "packaging/linux/$ID.desktop" "$APP/share/applications/$ID.desktop"
install -m 644 CHANGELOG.md LICENSE NOTICE THIRD-PARTY-LICENSES.md "$APP/"
for SIZE in 16 24 32 48 64 128 256 512; do
    ICONS="$APP/share/icons/hicolor/${SIZE}x${SIZE}/apps"
    mkdir -p "$ICONS"
    install -m 644 "assets/brand/png/app-icon-$SIZE.png" "$ICONS/$ID.png"
done
"$TOOL" stamp "$APP" --version "$VERSION" --platform "$PLATFORM"

echo "==> $DIST/$NAME.tar.gz"
mkdir -p "$DIST"
"$TOOL" pack "$APP" "$DIST/$NAME.tar.gz"
echo "==> $DIST/$NAME-symbols.tar.gz"
"$TOOL" pack "$SYMBOLS" "$DIST/$NAME-symbols.tar.gz"

if [[ "$UNSIGNED" == 1 ]]; then
    echo
    echo "Unsigned: $DIST/$NAME.tar.gz and $DIST/$NAME-symbols.tar.gz. release.yml's publish job"
    echo "signs the archive and writes the feed."
    exit 0
fi

echo "==> $DIST/latest.json"
PUBLISH=(--key "$KEY" --version "$VERSION" --platform "$PLATFORM"
    --archive "$DIST/$NAME.tar.gz" --manifest "$DIST/latest.json")
if [[ -n "$NOTES_URL" ]]; then
    PUBLISH+=(--notes-url "$NOTES_URL")
fi
"$TOOL" publish "${PUBLISH[@]}"
"$TOOL" verify --public-key "$PUBLIC_KEY" --manifest "$DIST/latest.json" --dir "$DIST"

echo
echo "To try it here:  tar -xzf $DIST/$NAME.tar.gz -C ~/.local && ~/.local/glint.app/bin/glint"
echo "This is a release by hand: join this feed with the other platforms' (glint-release merge)"
echo "before it goes out. .github/workflows/release.yml builds unsigned instead and signs on GitHub's runner."
