#!/usr/bin/env bash
# Builds Glint.app (universal: Apple Silicon and Intel), packs it and writes it into
# the update feed (docs/RELEASING.md has the whole story).
#
#   scripts/release-macos.sh                                                          # the saved feed URL
#   GLINT_GITHUB_REPO=glinthq/glint scripts/release-macos.sh                          # GitHub Releases
#   GLINT_UPDATE_URL=https://example.com/glint/latest.json scripts/release-macos.sh   # any host
#
# Leaves in dist/ what the update server serves:
#   latest.json                              the feed (this version's other platforms stay)
#   Glint-<version>-macos-universal.tar.gz   what a running Glint downloads
#   Glint-<version>.dmg                      what a person downloads the first time
#   Glint-<version>-macos-universal-symbols.tar.gz   Glint.dSYM, the executable's debug
#                                            info: kept with the release, never in the app.
#                                            `sample`, `atos` and crash reports read it to
#                                            name functions and lines
# (Glint-<version>-macos-<arch>.* with GLINT_UNIVERSAL=0.)
#
# Environment:
#   GLINT_GITHUB_REPO        owner/name of a public repository: the release goes to its
#                            GitHub Releases as v<version>. Sets the three URLs below
#   GLINT_UPDATE_URL         the URL latest.json will be served at (with a repository:
#                            its releases/latest/download/latest.json; otherwise the first
#                            line of ~/.config/glint-release/update-url when it exists)
#   GLINT_UNIVERSAL          1 (default): one app for Apple Silicon and Intel; 0: this Mac's
#   GLINT_RELEASE_KEY        the release key (default ~/.config/glint-release/release.key)
#   GLINT_RELEASE_REPO       where the release goes when the feed is dl.tryglint.dev, served
#                            by infra/update-worker (default glinthq/glint)
#   GLINT_NOTES_URL          an https page about this version ("Release Notes"; with a
#                            repository: the release's page)
#   GLINT_CODESIGN_IDENTITY  "Developer ID Application: …" (default: ad-hoc signature)
#   GLINT_NOTARY_PROFILE     a `notarytool store-credentials` profile: notarize and staple
#   GLINT_DIST               the output folder (default dist)
#   GLINT_RELEASE_UNSIGNED   1: build, pack and make the disk image, but read no key and write no
#                            feed. .github/workflows/release.yml builds this way on the Mac's
#                            runner, and its hosted job signs the archive.
#                            GLINT_UPDATE_PUBLIC_KEY is then the public key to compile in
set -euo pipefail

cd "$(dirname "$0")/.."

[[ "$(uname -s)" == "Darwin" ]] || { echo "release-macos.sh packages the macOS app" >&2; exit 1; }
REPO="${GLINT_GITHUB_REPO:-}"
SAVED_URL="$HOME/.config/glint-release/update-url"
if [[ -n "$REPO" && -z "${GLINT_UPDATE_URL:-}" ]]; then
    # GitHub serves the newest release's files under a fixed address.
    GLINT_UPDATE_URL="https://github.com/$REPO/releases/latest/download/latest.json"
fi
if [[ -z "${GLINT_UPDATE_URL:-}" && -f "$SAVED_URL" ]]; then
    # Every build must carry the same feed URL: it is kept beside the release key.
    GLINT_UPDATE_URL="$(head -n 1 "$SAVED_URL" | tr -d '[:space:]')"
fi
: "${GLINT_UPDATE_URL:?set GLINT_GITHUB_REPO, or GLINT_UPDATE_URL to the URL latest.json will be served at (or save it in $SAVED_URL)}"
UNIVERSAL="${GLINT_UNIVERSAL:-1}"
UNSIGNED="${GLINT_RELEASE_UNSIGNED:-0}"
if [[ "$UNSIGNED" == 1 && ! "${GLINT_UPDATE_PUBLIC_KEY:-}" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
    echo "GLINT_RELEASE_UNSIGNED=1 needs GLINT_UPDATE_PUBLIC_KEY: the public key to compile in (base64 of 32 bytes)" >&2
    exit 1
fi

KEY="${GLINT_RELEASE_KEY:-$HOME/.config/glint-release/release.key}"
DIST="${GLINT_DIST:-dist}"
IDENTITY="${GLINT_CODESIGN_IDENTITY:--}"
NOTARY="${GLINT_NOTARY_PROFILE:-}"
TARGET="${CARGO_TARGET_DIR:-target}"
BUNDLE="$TARGET/bundle"
APP="$BUNDLE/Glint.app"

if [[ -n "$NOTARY" && "$IDENTITY" == "-" ]]; then
    echo "notarization needs a Developer ID: set GLINT_CODESIGN_IDENTITY" >&2
    exit 1
fi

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
cargo build --release -p glint-update --bin glint-release
TOOL="$TARGET/release/glint-release"

if [[ "$UNSIGNED" != 1 ]]; then
    if [[ ! -f "$KEY" ]]; then
        echo "There is no release key at $KEY. Create it once (and back it up):" >&2
        echo "    $TOOL keygen \"$KEY\"" >&2
        exit 1
    fi
    PUBLIC_KEY="$("$TOOL" public-key "$KEY")"
fi
VERSION="$(cargo pkgid -p glint-app | sed 's/.*[#@]//')"
if [[ "$UNIVERSAL" == "1" ]]; then
    # One app for both: each platform's feed entry names the same archive.
    PLATFORMS=(macos-aarch64 macos-x86_64)
    NAME="Glint-$VERSION-macos-universal"
    DMG="Glint-$VERSION"
else
    PLATFORMS=("$("$TOOL" platform)")
    NAME="Glint-$VERSION-${PLATFORMS[0]}"
    DMG="$NAME"
fi
TAG="v$VERSION"
ARCHIVE_URL=""
NOTES_URL="${GLINT_NOTES_URL:-}"
if [[ -n "$REPO" ]]; then
    # The tagged release's own file, not "latest": a copy that read the feed just
    # before the next release still finds its archive.
    ARCHIVE_URL="https://github.com/$REPO/releases/download/$TAG/$NAME.tar.gz"
    [[ -n "$NOTES_URL" ]] || NOTES_URL="https://github.com/$REPO/releases/tag/$TAG"
fi

# Both halves for the macOS the bundle names. Rust's default for Intel is 10.12,
# for which the linker expects the app to carry its own Swift runtime (@rpath),
# and such a build does not start.
MACOSX_DEPLOYMENT_TARGET="$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' crates/glint-app/bundle/Info.plist)"
echo "==> Glint $VERSION for ${PLATFORMS[*]}, macOS $MACOSX_DEPLOYMENT_TARGET and later (updates from $GLINT_UPDATE_URL)"
# Key rotation (docs/RELEASING.md, «Changing the release key»): the build is signed with the current key, which
# installed copies trust, but carries the next key, which this build will trust from now on.
if [[ "$UNSIGNED" == 1 ]]; then
    # release.yml's prepare job chose the key, the next one while the key changes.
    EMBED_KEY="$GLINT_UPDATE_PUBLIC_KEY"
    echo "==> Unsigned: the public key compiled in is $EMBED_KEY"
else
    EMBED_KEY="${GLINT_NEXT_PUBLIC_KEY:-$PUBLIC_KEY}"
    if [[ ! "$EMBED_KEY" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
        echo "GLINT_NEXT_PUBLIC_KEY is not a public key (base64 of 32 bytes, as glint-release public-key prints it)" >&2
        exit 1
    fi
    [[ "$EMBED_KEY" == "$PUBLIC_KEY" ]] || echo "==> Key rotation: signed with the current key, the next public key compiled in"
fi
export MACOSX_DEPLOYMENT_TARGET GLINT_UPDATE_URL GLINT_UPDATE_PUBLIC_KEY="$EMBED_KEY"
# With line tables, kept apart: rustc writes Glint.dSYM beside the executable before it strips the
# executable as the release profile says.
export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=packed
cargo build --release -p glint-app --bin Glint
BINARY="$TARGET/release/Glint"
SYMBOLS="$BUNDLE/$NAME-symbols"
rm -rf "$SYMBOLS" && mkdir -p "$SYMBOLS"
# Cargo leaves target/release/Glint.dSYM as a symlink into deps/: -L copies the folder it points
# at, not a link that breaks once it is moved.
cp -RL "$TARGET/release/Glint.dSYM" "$SYMBOLS/Glint.dSYM"
if [[ "$UNIVERSAL" == "1" ]]; then
    HOST="$(uname -m)"
    if [[ "$HOST" == "arm64" ]]; then OTHER=x86_64-apple-darwin; else OTHER=aarch64-apple-darwin; fi
    rustup target add "$OTHER" >/dev/null
    cargo build --release -p glint-app --bin Glint --target "$OTHER"
    BINARY="$BUNDLE/Glint-universal"
    mkdir -p "$BUNDLE"
    lipo -create -output "$BINARY" "$TARGET/release/Glint" "$TARGET/$OTHER/release/Glint"
    # One dSYM for both halves, as for the executable: each half is found by its UUID.
    DWARF=Contents/Resources/DWARF/Glint
    lipo -create -output "$SYMBOLS/Glint.dSYM/$DWARF" \
        "$TARGET/release/Glint.dSYM/$DWARF" "$TARGET/$OTHER/release/Glint.dSYM/$DWARF"
fi
unset CARGO_PROFILE_RELEASE_DEBUG CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO
# Every half loads only what macOS itself has.
for ARCH in $(lipo -archs "$BINARY"); do
    if otool -arch "$ARCH" -L "$BINARY" | grep -q "@rpath/"; then
        echo "the $ARCH build links a library the app does not carry:" >&2
        otool -arch "$ARCH" -L "$BINARY" | grep "@rpath/" >&2
        exit 1
    fi
    MINOS="$(otool -arch "$ARCH" -l "$BINARY" | awk '/minos|^ *version/ {print $2; exit}')"
    if [[ "$MINOS" != "$MACOSX_DEPLOYMENT_TARGET" ]]; then
        echo "the $ARCH build is for macOS $MINOS, not $MACOSX_DEPLOYMENT_TARGET" >&2
        exit 1
    fi
done

# Nothing of the build machine's home folder is left in the executable, by either of its paths.
# grep reads the binary itself: `strings | grep -q` never fired under pipefail, since grep's early
# exit killed strings with SIGPIPE and the pipeline failed.
HOMES=("$HOME")
[[ "$(real_dir "$HOME")" == "$HOME" ]] || HOMES+=("$(real_dir "$HOME")")
for home in "${HOMES[@]}"; do
    if grep -a -q "$home/" "$BINARY"; then
        echo "the executable names $home:" >&2
        grep -a -o "$home/[[:print:]]\{0,80\}" "$BINARY" | head -5 >&2 || true
        exit 1
    fi
    # The symbols are published beside the release too.
    if grep -a -q "$home/" "$SYMBOLS/Glint.dSYM/Contents/Resources/DWARF/Glint"; then
        echo "the symbols name $home:" >&2
        grep -a -o "$home/[[:print:]]\{0,80\}" "$SYMBOLS/Glint.dSYM/Contents/Resources/DWARF/Glint" | head -5 >&2 || true
        exit 1
    fi
done

echo "==> $APP"
rm -rf "$APP" "$BUNDLE/dmg"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BINARY" "$APP/Contents/MacOS/Glint"
cp assets/brand/app-icon.icns "$APP/Contents/Resources/app-icon.icns"
# The release notes: the running version reads them from the installed update to
# show what is new before the restart (glint_update::install::staged_notes).
cp CHANGELOG.md "$APP/Contents/Resources/CHANGELOG.md"
# Glint's licence, what it includes from others and their licences, which ask to go with it.
cp LICENSE NOTICE THIRD-PARTY-LICENSES.md "$APP/Contents/Resources/"
sed "s/VERSION/$VERSION/g" crates/glint-app/bundle/Info.plist > "$APP/Contents/Info.plist"

if [[ "$IDENTITY" == "-" ]]; then
    # Ad hoc: runs on this Mac and wherever Gatekeeper is told to let it.
    codesign --force --sign - "$APP"
else
    codesign --force --options runtime --timestamp \
        --entitlements crates/glint-app/bundle/Glint.entitlements \
        --sign "$IDENTITY" "$APP"
fi
codesign --verify --strict "$APP"

if [[ -n "$NOTARY" ]]; then
    echo "==> notarizing the app"
    ditto -c -k --keepParent "$APP" "$BUNDLE/Glint.zip"
    xcrun notarytool submit "$BUNDLE/Glint.zip" --keychain-profile "$NOTARY" --wait
    xcrun stapler staple "$APP"
fi

echo "==> $DIST/$NAME.tar.gz"
mkdir -p "$DIST"
"$TOOL" pack "$APP" "$DIST/$NAME.tar.gz"
echo "==> $DIST/$NAME-symbols.tar.gz"
"$TOOL" pack "$SYMBOLS" "$DIST/$NAME-symbols.tar.gz"

echo "==> $DIST/$DMG.dmg"
mkdir -p "$BUNDLE/dmg"
cp -R "$APP" "$BUNDLE/dmg/"
ln -s /Applications "$BUNDLE/dmg/Applications"
hdiutil create -quiet -volname "Glint" -srcfolder "$BUNDLE/dmg" -ov -format UDZO "$DIST/$DMG.dmg"
if [[ "$IDENTITY" != "-" ]]; then
    codesign --force --timestamp --sign "$IDENTITY" "$DIST/$DMG.dmg"
fi
if [[ -n "$NOTARY" ]]; then
    echo "==> notarizing the disk image"
    xcrun notarytool submit "$DIST/$DMG.dmg" --keychain-profile "$NOTARY" --wait
    xcrun stapler staple "$DIST/$DMG.dmg"
fi

if [[ "$UNSIGNED" == 1 ]]; then
    echo
    echo "Unsigned: $DIST/$NAME.tar.gz, $DIST/$NAME-symbols.tar.gz and $DIST/$DMG.dmg."
    echo "release.yml's publish job signs the"
    echo "archive for ${PLATFORMS[*]} and writes the feed."
    exit 0
fi

echo "==> $DIST/latest.json"
for PLATFORM in "${PLATFORMS[@]}"; do
    PUBLISH=(--key "$KEY" --version "$VERSION" --platform "$PLATFORM"
        --archive "$DIST/$NAME.tar.gz" --manifest "$DIST/latest.json")
    if [[ -n "$ARCHIVE_URL" ]]; then
        PUBLISH+=(--url "$ARCHIVE_URL")
    fi
    if [[ -n "$NOTES_URL" ]]; then
        PUBLISH+=(--notes-url "$NOTES_URL")
    fi
    "$TOOL" publish "${PUBLISH[@]}"
done
"$TOOL" verify --public-key "$PUBLIC_KEY" --manifest "$DIST/latest.json" --dir "$DIST"

echo
if [[ -z "$REPO" && "$GLINT_UPDATE_URL" == https://dl.tryglint.dev/* ]]; then
    # infra/update-worker serves dl.tryglint.dev from this repository's releases.
    REPO="${GLINT_RELEASE_REPO:-glinthq/glint}"
fi
if [[ -n "$REPO" ]]; then
    # tryglint.dev reads the checksums and the release notes from the release.
    echo "Publish it as release $TAG of $REPO (a draft first, so the feed appears with its files):"
    echo "    (cd $DIST && shasum -a 256 $NAME.tar.gz $NAME-symbols.tar.gz $DMG.dmg) > $DIST/SHA256SUMS"
    echo "    gh release create $TAG --repo $REPO --draft --title \"Glint $VERSION\" --notes \"\" \\"
    echo "        $DIST/$NAME.tar.gz $DIST/$NAME-symbols.tar.gz $DIST/$DMG.dmg $DIST/latest.json \\"
    echo "        $DIST/SHA256SUMS CHANGELOG.md"
    echo "    gh release edit $TAG --repo $REPO --draft=false --latest"
else
    echo "Upload the contents of $DIST/ to the folder of $GLINT_UPDATE_URL:"
    echo "the archive and the disk image first, latest.json last."
fi
echo "Then ask the feed what a running Glint will get:"
echo "    $TOOL check --public-key $PUBLIC_KEY --feed $GLINT_UPDATE_URL"
echo "The website names the new release by itself within ten minutes. To check it:"
echo "    python3 site/scripts/check_live.py https://tryglint.dev"
