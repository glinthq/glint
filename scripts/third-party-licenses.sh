#!/usr/bin/env bash
# Remakes THIRD-PARTY-LICENSES.md, which every release carries: the licence of every crate it links
# on macOS, Windows and Linux, with cargo-about (about.toml), and the ones of the fonts, icons,
# colours and code that come without a crate of their own (NOTICE says where they are used). Run it
# after a change to Cargo.lock or to one of those, and commit the result;
# infra/ci/test_repository.py checks that the file names every such crate,
# infra/ci/test_release_scripts.py the rest.
#
#   cargo install cargo-about --locked --features cli   # once
#   scripts/third-party-licenses.sh
set -euo pipefail
cd "$(dirname "$0")/.."
if ! cargo about --version >/dev/null 2>&1; then
  echo "cargo-about is missing: cargo install cargo-about --locked --features cli" >&2
  exit 1
fi
OUT=THIRD-PARTY-LICENSES.md
NEW="$(mktemp)"
trap 'rm -f "$NEW"' EXIT

# part <heading> <file>: one licence, as it is.
part() {
  printf '## %s\n\n```text\n' "$1"
  # awk ends the last line too, or the fence would stand on it.
  awk 1 "$2"
  printf '```\n\n'
}

cargo about generate --workspace --locked about.hbs -o "$NEW"
# The interface's icons are a file of the crate that brings them, whose own licence is another one.
ICONS="$(cargo metadata --format-version 1 --locked | python3 -c '
import json, sys
for package in json.load(sys.stdin)["packages"]:
    if package["name"] == "gpui-kit-assets":
        print(package["manifest_path"].removesuffix("/Cargo.toml"))')"
{
  part "JetBrains Mono, the font" assets/fonts/OFL.txt
  part "Lucide, the interface's icons, some of them from Feather" "$ICONS/LICENSE-LUCIDE"
  part "Seti UI, the icons of files" crates/glint-ui/assets/file-types/LICENSE-seti-ui.md
  part "devicon, more icons of files" crates/glint-ui/assets/file-types/LICENSE-devicon.txt
  part "Visual Studio Code, which icon a file gets" crates/glint-ui/assets/file-types/LICENSE-vscode.txt
  part "Tailwind CSS, the values of the colours" assets/licences/tailwindcss.txt
  part "shadcn/ui, how the interface's components look" assets/licences/shadcn-ui.txt
  part "Sonner, how one kind of toast looks" assets/licences/sonner.txt
  part "React Day Picker, how a calendar behaves" assets/licences/react-day-picker.txt
  part "Embla Carousel, how a carousel moves" assets/licences/embla-carousel.txt
  part "Recharts, how a chart is laid out" assets/licences/recharts.txt
  part "D3, the ticks and curves of a chart" assets/licences/d3.txt
  part "tree-sitter-julia, how Julia is highlighted" crates/glint-syntax/queries/julia/LICENSE
  # It stands at the top of the file with the ported code.
  part "T3 Code, what of a chat goes to another agent" \
    <(sed -n '\|^// MIT License$|,\|^// SOFTWARE\.$|s|^// \{0,1\}||p' crates/glint-agent/src/handoff.rs)
} >>"$NEW"
# Some crates keep their licence with Windows line ends. And the authors that stand after a crate's
# name need no address there.
tr -d '\r' <"$NEW" | sed -E '/^- \[/s/ <[^<>]*>//g' >"$OUT"
echo "$OUT: $(grep -c '^- \[' "$OUT") entries"
