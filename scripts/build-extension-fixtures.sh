#!/usr/bin/env bash
# Rebuilds the test components of crates/glint-extension-host from their sources in
# crates/glint-extension-host/tests/fixtures/src, and copies them into tests/fixtures, where the
# tests read them. Then builds the extension examples in infra/extensions-registry/examples, as
# their authors would, and checks them as the registry does.
#
# Not part of the oracle: scripts/check.sh tests the committed components, so it needs no
# WebAssembly toolchain. Run this after changing a fixture's source, the guest crate
# (infra/extensions-registry/api) or the WIT world, and commit the components it writes.
#
# Needs the wasm32-wasip2 target of the pinned toolchain:
#   rustup target add wasm32-wasip2 --toolchain "$(rustup show active-toolchain | cut -d' ' -f1)"
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! rustup target list --installed | grep -qx wasm32-wasip2; then
  echo "ERROR  the wasm32-wasip2 target is not installed for this toolchain:" >&2
  echo "       rustup target add wasm32-wasip2" >&2
  exit 1
fi

FIXTURES="$ROOT/crates/glint-extension-host/tests/fixtures"
TARGET="$ROOT/target/extension-fixtures"

# A panic names its source file, so a component would carry the home folder, and the user name,
# of whoever builds it. The same neutral roots as in scripts/release-linux.sh, and the standard
# library's sources as rustc names them on a machine without the rust-src component. The last
# prefix that matches wins.
COMMIT="$(rustc -vV | sed -n 's/^commit-hash: //p')"
REMAP=(
  "--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
  "--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup"
  "--remap-path-prefix=$ROOT=/glint"
  "--remap-path-prefix=$(rustc --print sysroot)/lib/rustlib/src/rust=/rustc/$COMMIT"
)
CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\x1f'; echo "${REMAP[*]}")"
export CARGO_ENCODED_RUSTFLAGS

for name in probe sockets newer-api views panel editing; do
  # One at a time: built together they would share the guest crate with the features of all of
  # them, and the probe would be a component for API 0.2 too.
  cargo build --release --locked -p "$name" \
    --manifest-path "$FIXTURES/src/Cargo.toml" \
    --target wasm32-wasip2 \
    --target-dir "$TARGET"
  cp "$TARGET/wasm32-wasip2/release/${name//-/_}.wasm" "$FIXTURES/$name.wasm"
  echo "built  tests/fixtures/$name.wasm ($(wc -c <"$FIXTURES/$name.wasm" | tr -d ' ') bytes)"
done

for example in "$ROOT"/infra/extensions-registry/examples/*/; do
  # The documented command, in the example's own folder.
  (cd "$example" && cargo build --release --locked --target wasm32-wasip2 --target-dir "$TARGET/examples")
  # The app tests install the exact example an extension author builds.
  if [[ "$(basename "$example")" == panel || "$(basename "$example")" == board ]]; then
    name="$(basename "$example")"
    cp "$TARGET/examples/wasm32-wasip2/release/$name.wasm" "$FIXTURES/example-$name.wasm"
  fi
  echo "built  example $(basename "$example")"
done

# The registry's checks on the same components.
env -u CARGO_ENCODED_RUSTFLAGS cargo build --locked -p glint-extensions --bin glint-store
for example in "$ROOT"/infra/extensions-registry/examples/*/; do
  name="$(basename "$example")"
  "$ROOT/target/debug/glint-store" check "$example" --owner glinthq --glint --offline \
    --registry infra/extensions-registry \
    --id "$name" --component "$TARGET/examples/wasm32-wasip2/release/${name//-/_}.wasm"
done

# Leave an installable copy for a developer running this checkout. Until
# release day the checkout reports the preceding release's version. The
# published manifest above must still require a Glint with panel support.
version="$(cargo pkgid -p glint-app)"
mkdir -p "$TARGET/panel"
sed "s/>=0\.13\.0/>=${version##*#}/" \
  infra/extensions-registry/examples/panel/glint-extension.json > "$TARGET/panel/glint-extension.json"
cp "$FIXTURES/example-panel.wasm" "$TARGET/panel/extension.wasm"
echo "built  target/extension-fixtures/panel for this checkout"

mkdir -p "$TARGET/board"
sed "s/>=0\.13\.0/>=${version##*#}/" \
  infra/extensions-registry/examples/board/glint-extension.json > "$TARGET/board/glint-extension.json"
cp "$FIXTURES/example-board.wasm" "$TARGET/board/extension.wasm"
echo "built  target/extension-fixtures/board for this checkout"
