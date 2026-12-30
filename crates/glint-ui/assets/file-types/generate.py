#!/usr/bin/env python3
"""Regenerates Glint's file-type icons from VS Code's Seti icon theme.

    python3 generate.py <seti-ui checkout> <vs-seti-icon-theme.json> <devicon icons dir>

Inputs (all MIT licensed, see the LICENSE files next to this script):
- seti-ui (https://github.com/jesseweed/seti-ui): `icons/*.svg`, one glyph each.
- VS Code's `extensions/theme-seti/icons/vs-seti-icon-theme.json`: which file
  names, extensions and language ids get which glyph in which color (dark and
  light). Its glyphs are font characters: seti's font assigns U+E001 onwards to
  the SVGs sorted by file name, which maps them back to the SVGs.
- devicon (https://github.com/devicons/devicon): single-color logos for the
  languages Seti has no glyph for.

Writes the used SVGs next to this script and `src/file_icon/table.rs`.
"""

import glob
import json
import os
import re
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TABLE = os.path.join(HERE, "..", "..", "src", "file_icon", "table.rs")

# Seti's palette (dark, light), as VS Code's theme uses it.
BLUE = ("#519aba", "#498ba7")
GREY_LIGHT = ("#6d8086", "#627379")
GREEN = ("#8dc149", "#7fae42")
ORANGE = ("#e37933", "#cc6d2e")
PURPLE = ("#a074c4", "#9068b0")
RED = ("#cc3e44", "#b8383d")
WHITE = ("#d4d7d6", "#bfc2c1")
YELLOW = ("#cbcb41", "#b7b73b")

# Glyphs Seti lacks: devicon logo file -> our glyph name.
DEVICON = {
    "erlang-plain.svg": "erlang",
    "nixos-plain.svg": "nix",
    "visualbasic-plain.svg": "visualbasic",
    "unity-plain.svg": "unity",
}

# Definitions of our own: name -> (glyph, (dark, light)).
EXTRA_DEFS = {
    "_erlang": ("erlang", RED),
    "_nix": ("nix", BLUE),
    "_visualbasic": ("visualbasic", BLUE),
    "_shaderlab": ("unity", WHITE),
    "_proto": ("db", ORANGE),
    "_diff": ("git", ORANGE),
    "_ini": ("config", GREY_LIGHT),
    "_log": ("default", GREY_LIGHT),
}

# Glint's languages Seti maps no glyph to (VS Code ids) -> definition.
EXTRA_LANGUAGES = {
    "erlang": "_erlang",
    "nix": "_nix",
    "vb": "_visualbasic",
    "shaderlab": "_shaderlab",
    "hlsl": "_shaderlab",
    "proto3": "_proto",
    "diff": "_diff",
    "git-rebase": "_git",
    "ini": "_ini",
    "log": "_log",
    "xsl": "_xml",
    "hcl": "_terraform",
    "tsv": "_csv",
    "bibtex": "_tex",
    "restructuredtext": "_markdown",
    "raku": "_perl",
    "toml": "_config",
    "cmake": "_makefile_3",
    "plaintext": "_default",
}

# File names and extensions Seti leaves to the default glyph.
EXTRA_FILE_NAMES = {
    "cargo.lock": "_lock",
    "package.json": "_npm",
    "package-lock.json": "_npm",
    "pnpm-lock.yaml": "_lock",
    "bun.lockb": "_lock",
    "poetry.lock": "_lock",
    "uv.lock": "_lock",
    "flake.lock": "_lock",
    "gemfile.lock": "_lock",
    "composer.lock": "_lock",
    "go.sum": "_lock",
    "rust-toolchain": "_config",
    "rust-toolchain.toml": "_config",
    "justfile": "_makefile",
    ".gitkeep": "_git",
    ".mailmap": "_git",
}
EXTRA_EXTENSIONS = {
    "lock": "_lock",
    "erl": "_erlang",
    "hrl": "_erlang",
    "nix": "_nix",
    "proto": "_proto",
    "diff": "_diff",
    "patch": "_diff",
    "ini": "_ini",
    "log": "_log",
    "vb": "_visualbasic",
    "vbs": "_visualbasic",
    "shader": "_shaderlab",
    "hlsl": "_shaderlab",
    "xsl": "_xml",
    "xslt": "_xml",
    "hcl": "_terraform",
    "tsv": "_csv",
    "bib": "_tex",
    "rst": "_markdown",
    "raku": "_perl",
    "rakumod": "_perl",
    "cmake": "_makefile_3",
}


def color(hex_color):
    return int(hex_color.lstrip("#"), 16)


def main(seti_dir, theme_json, devicon_dir):
    svgs = sorted(os.path.basename(p) for p in glob.glob(os.path.join(seti_dir, "icons", "*.svg")))
    theme = json.load(open(theme_json))
    defs = {}
    for name, value in theme["iconDefinitions"].items():
        if name.endswith("_light"):
            continue
        code = int(value["fontCharacter"].strip("\\"), 16)
        glyph = svgs[code - 0xE001][: -len(".svg")]
        # A definition without a color (`_todo`) uses the text color.
        dark = value.get("fontColor", WHITE[0])
        light = theme["iconDefinitions"].get(name + "_light", value).get("fontColor", WHITE[1])
        defs[name] = (glyph, (dark, light))
    defs.update(EXTRA_DEFS)
    # Seti's Rust is grey and reads as a blob next to the text; Glint is written in
    # Rust, so its files get Seti's orange.
    defs["_rust"] = (defs["_rust"][0], ORANGE)

    file_names = {k.lower(): v for k, v in theme["fileNames"].items()}
    file_names.update(EXTRA_FILE_NAMES)
    extensions = {k.lower(): v for k, v in theme["fileExtensions"].items()}
    extensions.update(EXTRA_EXTENSIONS)
    languages = dict(theme["languageIds"])
    languages.update(EXTRA_LANGUAGES)
    default = theme["file"]

    used = {default} | set(file_names.values()) | set(extensions.values()) | set(languages.values())
    missing = used - defs.keys()
    assert not missing, f"undefined icon definitions: {missing}"
    names = sorted(used)
    index = {name: i for i, name in enumerate(names)}
    glyphs = sorted({defs[name][0] for name in names})

    # The SVGs.
    for old in glob.glob(os.path.join(HERE, "*.svg")):
        os.remove(old)
    devicon = {glyph: file for file, glyph in DEVICON.items()}
    for glyph in glyphs:
        if glyph in devicon:
            source = os.path.join(devicon_dir, devicon[glyph])
        else:
            source = os.path.join(seti_dir, "icons", glyph + ".svg")
        shutil.copyfile(source, os.path.join(HERE, glyph + ".svg"))

    def entries(table):
        return "\n".join(f'    ("{key}", {index[value]}),' for key, value in sorted(table.items()))

    out = []
    out.append("// Generated by assets/file-types/generate.py from VS Code's Seti icon theme")
    out.append("// (MIT; see assets/file-types/README.md). Do not edit by hand.")
    out.append("")
    out.append("use super::Definition;")
    out.append("")
    out.append("/// Glyph names; each is `assets/file-types/<name>.svg`.")
    out.append(f"pub(super) static GLYPHS: [(&str, &[u8]); {len(glyphs)}] = [")
    for glyph in glyphs:
        out.append(f'    ("{glyph}", include_bytes!("../../assets/file-types/{glyph}.svg")),')
    out.append("];")
    out.append("")
    out.append("/// Icon definitions: a glyph and its dark and light colors.")
    out.append(f"pub(super) static DEFINITIONS: [Definition; {len(names)}] = [")
    for name in names:
        glyph, (dark, light) = defs[name]
        out.append(
            f"    Definition {{ glyph: {glyphs.index(glyph)}, dark: 0x{color(dark):06x}, light: 0x{color(light):06x} }}, // {name}"
        )
    out.append("];")
    out.append("")
    out.append(f"/// The definition of files nothing else matches.")
    out.append(f"pub(super) const DEFAULT: u16 = {index[default]};")
    out.append("")
    out.append("/// Exact file names, lowercase, sorted.")
    out.append(f"pub(super) static FILE_NAMES: [(&str, u16); {len(file_names)}] = [")
    out.append(entries(file_names))
    out.append("];")
    out.append("")
    out.append("/// Extensions without the leading dot (compound ones too: `d.ts`), lowercase, sorted.")
    out.append(f"pub(super) static EXTENSIONS: [(&str, u16); {len(extensions)}] = [")
    out.append(entries(extensions))
    out.append("];")
    out.append("")
    out.append("/// VS Code language ids, sorted.")
    out.append(f"pub(super) static LANGUAGES: [(&str, u16); {len(languages)}] = [")
    out.append(entries(languages))
    out.append("];")
    out.append("")
    os.makedirs(os.path.dirname(TABLE), exist_ok=True)
    open(TABLE, "w").write("\n".join(out))
    print(f"{len(glyphs)} glyphs, {len(names)} definitions, {len(file_names)} file names, "
          f"{len(extensions)} extensions, {len(languages)} languages")


if __name__ == "__main__":
    main(*sys.argv[1:])
