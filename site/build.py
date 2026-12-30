#!/usr/bin/env python3
"""The assets of tryglint.dev. The site itself is a Next.js app: `npm run build` in site/ builds it
(README.md).

    python3 site/build.py assets     # everything below, then the files are committed
    python3 site/build.py previews   # only the link previews (app/og*.png)
    python3 site/build.py themes     # the catalog's themes, from Open VSX; Python alone is enough

`assets`:
  - renders the one-window-chats scene for the social link previews only;
  - cuts Inter, Merriweather and JetBrains Mono down to the characters the pages use
    (app/fonts/), from sources checked by SHA-256;
  - writes content/languages.json and content/language-ids.json from glint-syntax;
  - copies the logos and the agents' marks (brand/), and draws the icons and link previews;
  - writes app/look.css and each accent's favicon (brand/icons/) from glint-theme
    (scripts/look.ts).

`themes` takes the list in content/themes.json (the extension on Open VSX, its version, the theme's label in it),
reads the colors of each preview from the theme's own file, and writes them there and into app/themes.css.

`assets` needs macOS (glint-shot renders through Metal), cargo, node, and Pillow and
fontTools with brotli, pinned:

    uv run --no-project --with pillow==12.3.0 --with fonttools==4.65.0 --with brotli==1.2.0 \\
        python3 site/build.py assets
"""

import hashlib
import json
import os
import posixpath
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

SITE = Path(__file__).resolve().parent
REPO = SITE.parent
CACHE = SITE / ".cache"
FONTS_DIR = SITE / "app" / "fonts"
BRAND_DIR = SITE / "brand"

PREVIEW_SCENE = "one-window-chats"

# Characters the fonts carry: printable ASCII and Latin-1, Russian, the punctuation, arrows
# and keyboard symbols the copy and the release notes use, and the shapes the hero's window
# and the status cells draw.
FONT_RANGES = [
    (0x20, 0x7E), (0xA0, 0xFF), (0x401, 0x401), (0x410, 0x44F), (0x451, 0x451),
    (0x2010, 0x2027), (0x2030, 0x203A), (0x2116, 0x2116), (0x2190, 0x2193),
    (0x2212, 0x2212), (0x21E7, 0x21E7), (0x2303, 0x2303), (0x2318, 0x2318), (0x2325, 0x2325),
    (0x23CE, 0x23CE), (0x25B8, 0x25B8), (0x25BE, 0x25BE), (0x25CB, 0x25CB), (0x25CF, 0x25CF),
    (0x26A0, 0x26A0), (0x2713, 0x2713), (0x2715, 0x2715),
]


def unicodes():
    return [c for lo, hi in FONT_RANGES for c in range(lo, hi + 1)]


def latin_unicodes():
    return [c for c in unicodes() if not 0x400 <= c < 0x500]


def italic_unicodes():
    """The italic sets two strings: the headline's second line and the keystroke's time ("~2 ms").
    It carries their characters in every language and any number, so a new headline means running
    `assets` again."""
    langs = json.loads((SITE / "content" / "langs.json").read_text(encoding="utf-8"))
    text = "~0123456789., \u00a0"
    for lang, info in langs.items():
        strings = json.loads((SITE / "content" / f"{lang}.json").read_text(encoding="utf-8"))
        text += strings["h1_line2"] + info["ms"]
    return sorted({ord(c) for c in text} & set(unicodes()))


# google/fonts at a pinned commit; each file is checked by its SHA-256.
GOOGLE_FONTS = "https://raw.githubusercontent.com/google/fonts/5026800714d07231937d92eb4cceabf06e05d74e/ofl/"
FONT_SOURCES = {
    "Inter.ttf": ("inter/Inter%5Bopsz,wght%5D.ttf", "29160a80ff49ddcab2c97711247e08b1fab27a484a329ce8b813d820dc559031"),
    "Inter-OFL.txt": ("inter/OFL.txt", "5b9321a4298cfeb6b34354164a1c3afc3db114569984c502b9b35d988fd58c57"),
    "Merriweather.ttf": ("merriweather/Merriweather%5Bopsz,wdth,wght%5D.ttf", "d0ed0e359e396af7ad05e73dffd11a3a4c326ea0d0283c56bd9361cb2cc86a96"),
    "Merriweather-Italic.ttf": ("merriweather/Merriweather-Italic%5Bopsz,wdth,wght%5D.ttf", "f68a8f4989258679e4fbaf50aa42400132b5373c2d9d2514ba82ef6e85947a0b"),
    "Merriweather-OFL.txt": ("merriweather/OFL.txt", "715bd349bfa6116f99e351e1548321dcfa25b91df65502d22ca8d624557697d2"),
}
# The headings' cut of Merriweather: its lightest, narrowest, largest optical size. The license
# reserves the name Merriweather for the unchanged font, so ours is called Glint Serif.
DISPLAY = {"wght": 300, "wdth": 87, "opsz": 144}
# Each face we ship: (output, source, axes to pin or None, its characters).
FONTS = [
    ("jetbrains-mono-400.woff2", REPO / "assets" / "fonts" / "JetBrainsMono-Regular.ttf", None, unicodes),
    ("jetbrains-mono-500.woff2", REPO / "assets" / "fonts" / "JetBrainsMono-Medium.ttf", None, unicodes),
    ("inter.woff2", "Inter.ttf", {"wght": (400, 600), "opsz": 14}, unicodes),
    # Only /ru/ pays for the Cyrillic.
    ("glint-serif-latin.woff2", "Merriweather.ttf", DISPLAY, latin_unicodes),
    ("glint-serif-cyrillic.woff2", "Merriweather.ttf", DISPLAY, unicodes),
    ("glint-serif-italic.woff2", "Merriweather-Italic.ttf", DISPLAY, italic_unicodes),
]
LICENSES = {
    "OFL-JetBrainsMono.txt": REPO / "assets" / "fonts" / "OFL.txt",
    "OFL-Inter.txt": "Inter-OFL.txt",
    "OFL-Merriweather.txt": "Merriweather-OFL.txt",
}


# ----------------------------------------------------------------- languages


def languages():
    """The languages glint-syntax recognizes (`LANGUAGES`, in the enum's order) and those
    `GrammarId::of` gives a grammar, by their display names."""
    src = REPO / "crates" / "glint-syntax" / "src"
    language = (src / "language.rs").read_text(encoding="utf-8")
    grammar = (src / "grammar.rs").read_text(encoding="utf-8")
    table = language[language.index("static LANGUAGES"):]
    names = dict(re.findall(r'id: L::(\w+),\s*name: "([^"]+)"', table))
    body = grammar[grammar.index("let id = match language {"):]
    body = body[: body.index("};")]
    highlighted = set()
    for patterns, value in re.findall(r"((?:\s*\|?\s*L::\w+)+)\s*=>\s*([^,\n]+)", body):
        if value.strip().startswith("Self::"):
            highlighted.update(re.findall(r"L::(\w+)", patterns))
    missing = highlighted - set(names)
    if missing:
        raise SystemExit(f"no name for {sorted(missing)}")
    return names, sorted((names[v] for v in highlighted), key=str.casefold)


def language_ids():
    """The name of each language by the id that a manifest writes (`LanguageId::as_str`)."""
    names, _ = languages()
    source = (REPO / "crates" / "glint-syntax" / "src" / "language.rs").read_text(encoding="utf-8")
    body = source[source.index("pub const fn as_str"):]
    return {name: names[variant] for variant, name in
            re.findall(r'Self::(\w+) => "([^"]+)"', body[: body.index("\n    }\n")])}


def write_languages():
    names, highlighted = languages()
    data = {"recognized": len(names), "highlighted": highlighted}
    (SITE / "content" / "language-ids.json").write_text(
        json.dumps(language_ids(), ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    (SITE / "content" / "languages.json").write_text(
        json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"content/languages.json: {len(names)} recognized, {len(highlighted)} highlighted")


# ----------------------------------------------------------------- fonts


def font_source(name):
    """A pinned font source, downloaded once into .cache/fonts and checked."""
    path, digest = FONT_SOURCES[name]
    out = CACHE / "fonts" / name
    if not out.exists():
        out.parent.mkdir(parents=True, exist_ok=True)
        request = urllib.request.Request(GOOGLE_FONTS + path, headers={"User-Agent": "glint-site-build"})
        with urllib.request.urlopen(request, timeout=60) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != digest:
            raise SystemExit(f"{name}: the download is not the pinned file")
        out.write_bytes(data)
    if hashlib.sha256(out.read_bytes()).hexdigest() != digest:
        raise SystemExit(f"{out}: not the pinned file; delete it and run again")
    return out


def class_kerning(font):
    """Kerning by classes of glyphs. Merriweather lists its 28,000 pairs one by one, which is half
    of the file. Rounded to 1.5% of the em (at most 0.7 px off at 88 px), most glyphs repeat
    another's row, so the same pairs fit in one small table."""
    from fontTools.feaLib.builder import addOpenTypeFeaturesFromString

    table = font["GPOS"].table
    step = font["head"].unitsPerEm * 0.015
    kerning = [i for r in table.FeatureList.FeatureRecord if r.FeatureTag == "kern" for i in r.Feature.LookupListIndex]
    pairs = {}
    for index in sorted(set(kerning)):
        lookup = {}
        for subtable in table.LookupList.Lookup[index].SubTable:
            subtable = getattr(subtable, "ExtSubTable", subtable)
            if (subtable.LookupType, subtable.Format) != (2, 1):
                raise SystemExit("the kerning is not a list of pairs any more")
            for left, row in zip(subtable.Coverage.glyphs, subtable.PairSet):
                for pair in row.PairValueRecord:
                    # In one lookup the first subtable that names a pair wins.
                    lookup.setdefault((left, pair.SecondGlyph), getattr(pair.Value1, "XAdvance", 0))
        for pair, value in lookup.items():
            pairs[pair] = pairs.get(pair, 0) + value
    pairs = {pair: round(round(value / step) * step) for pair, value in pairs.items()}
    pairs = {pair: value for pair, value in pairs.items() if value}

    def classes(side):
        """The glyphs of one side of the pairs, grouped by equal kerning against the other."""
        rows = {}
        for pair, value in sorted(pairs.items()):
            rows.setdefault(pair[side], []).append((pair[1 - side], value))
        groups = {}
        for glyph, row in rows.items():
            groups.setdefault(tuple(row), []).append(glyph)
        return groups.values()

    rules = [
        f"pos [{' '.join(left)}] [{' '.join(right)}] {pairs[left[0], right[0]]};"
        for left in classes(0) for right in classes(1) if (left[0], right[0]) in pairs
    ]
    scripts = "".join(f"languagesystem {script} dflt;\n" for script in ("DFLT", "latn", "cyrl"))
    del font["GPOS"]
    addOpenTypeFeaturesFromString(font, scripts + "feature kern {\n" + "\n".join(rules) + "\n} kern;")


def set_widths(font):
    """Merriweather's largest optical size sets words close, and with tight letters they run
    together. The space grows here rather than by `word-spacing`, which a canvas does not read.

    A machine with no font for Hindi or Bengali draws an empty `.notdef` for each letter, wider
    than a W here. At 0.6 em, close to Inter's, the headline takes no extra lines."""
    metrics, names, em = font["hmtx"], font.getBestCmap(), font["head"].unitsPerEm
    for name in {names[0x20], names[0xA0]}:
        width, left = metrics[name]
        metrics[name] = (width + round(em * 0.05), left)
    metrics[".notdef"] = (round(em * 0.6), metrics[".notdef"][1])


def rename(font, family):
    for record in font["name"].names:
        if record.nameID in (1, 3, 4, 6):
            record.string = family.replace(" ", "") if record.nameID == 6 else family


def make_fonts():
    from fontTools import subset
    from fontTools.ttLib import TTFont
    from fontTools.varLib import instancer

    FONTS_DIR.mkdir(parents=True, exist_ok=True)
    for old in FONTS_DIR.glob("*.woff2"):
        old.unlink()
    for out, source, axes, characters in FONTS:
        path = source if isinstance(source, Path) else font_source(source)
        font = TTFont(path)
        options = subset.Options()
        options.hinting = False
        options.layout_features = ["kern", "locl"]
        options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
        options.name_legacy = False
        subsetter = subset.Subsetter(options)
        subsetter.populate(unicodes=characters())
        subsetter.subset(font)
        # Cut first, then pin the axes: the instancer trips on glyphs the cut removed.
        if axes:
            font = instancer.instantiateVariableFont(font, axes)
        if axes is DISPLAY:
            class_kerning(font)
            set_widths(font)
            rename(font, "Glint Serif")
        font.flavor = "woff2"
        # The same sources give the same bytes: no "modified" timestamp of today.
        font.recalcTimestamp = False
        font.save(FONTS_DIR / out)
        print(f"app/fonts/{out}: {(FONTS_DIR / out).stat().st_size} bytes")
    for out, source in LICENSES.items():
        path = source if isinstance(source, Path) else font_source(source)
        shutil.copyfile(path, FONTS_DIR / out)


# ----------------------------------------------------------------- link preview source


def render_preview():
    """The link preview uses a light render of the app. The page uses HTML."""
    shots = CACHE / "shots"
    shots.mkdir(parents=True, exist_ok=True)
    image = shots / f"{PREVIEW_SCENE}-light.png"
    if not image.exists():
        (CACHE / "sandbox").mkdir(exist_ok=True)
        env = dict(os.environ, GLINT_SHOT_SANDBOX=str(CACHE / "sandbox"))
        subprocess.run(
            ["cargo", "run", "-q", "--release", "-p", "glint-shot", "--", str(shots), PREVIEW_SCENE],
            cwd=REPO, env=env, check=True,
        )
        if not image.exists():
            raise SystemExit(f"glint-shot made no {image.name}")
    return image


# ----------------------------------------------------------------- brand, icons, previews


def make_brand():
    from PIL import Image

    BRAND_DIR.mkdir(exist_ok=True)
    brand = REPO / "assets" / "brand"
    for name in ("logo-on-dark.svg", "logo-on-light.svg"):
        shutil.copyfile(brand / name, BRAND_DIR / name)
    shutil.copyfile(brand / "mark-small.svg", BRAND_DIR / "favicon.svg")
    for name in ("claude-spark.svg", "openai-blossom-black.svg", "openai-blossom-white.svg",
                 "cursor-cube-light.svg", "cursor-cube-dark.svg"):
        shutil.copyfile(REPO / "assets" / "agents" / name, BRAND_DIR / name)
    for name in ("rust.svg", "LICENSE-seti-ui.md"):
        shutil.copyfile(REPO / "crates" / "glint-ui" / "assets" / "file-types" / name, BRAND_DIR / name)
    icon = Image.open(brand / "png" / "app-icon-256.png").convert("RGBA")
    icon.resize((180, 180), Image.LANCZOS).save(BRAND_DIR / "apple-touch-icon.png", optimize=True)
    Image.open(brand / "png" / "app-icon-64.png").convert("RGBA").save(
        # 16 and 32 for a browser's tab. Google asks for more than 48 for its results.
        BRAND_DIR / "favicon.ico", sizes=[(64, 64), (48, 48), (32, 32), (16, 16)]
    )


def make_previews(image):
    """og.png and og-ru.png: the link previews, 1200×630, in V2's light look."""
    from PIL import Image, ImageDraw, ImageFont

    copy = {
        "og.png": ("Agents write.", "You decide.", "macOS · Windows · Linux", "tryglint.dev"),
        "og-ru.png": ("Агенты пишут.", "Решаете вы.", "macOS · Windows · Linux", "tryglint.dev/ru"),
    }
    from fontTools.ttLib import TTFont

    with tempfile.TemporaryDirectory() as tmp:
        # The headings' own cut, unpacked: Pillow reads no WOFF2.
        serif = Path(tmp) / "serif.ttf"
        font = TTFont(FONTS_DIR / "glint-serif-cyrillic.woff2")
        font.flavor = None
        font.save(serif)
        logo = Path(tmp) / "logo.png"
        rasterize(REPO / "assets" / "brand" / "logo-on-light.svg", 52, logo)
        mark = Image.open(logo).convert("RGBA")
        shot = Image.open(image).convert("RGB")
        mono = str(REPO / "assets" / "fonts" / "JetBrainsMono-Regular.ttf")
        for name, (line1, line2, systems, address) in copy.items():
            canvas = Image.new("RGB", (1200, 630), (250, 250, 250))
            draw = ImageDraw.Draw(canvas)
            for x in (40, 1160):
                draw.line((x, 0, x, 630), fill=(229, 229, 229), width=1)
            canvas.paste(mark, (72, 64), mark)
            # The headline stays clear of the window, which starts at 560.
            size = 84
            title = ImageFont.truetype(str(serif), size)
            while max(title.getlength(line1), title.getlength(line2)) > 560 - 72 - 24:
                size -= 1
                title = ImageFont.truetype(str(serif), size)
            draw.text((72, 168), line1, font=title, fill=(10, 10, 10))
            draw.text((72, 258), line2, font=title, fill=(115, 115, 115))
            small = ImageFont.truetype(mono, 22)
            draw.text((72, 380), systems, font=small, fill=(82, 82, 82))
            draw.text((72, 540), address, font=small, fill=(0, 122, 85))
            window = shot.resize((760, 475), Image.LANCZOS)
            mask = Image.new("L", window.size, 0)
            ImageDraw.Draw(mask).rounded_rectangle((0, 0, *window.size), radius=14, fill=255)
            canvas.paste(window, (560, 230), mask)
            ImageDraw.Draw(canvas).rounded_rectangle((560, 230, 560 + 760, 230 + 475), radius=14, outline=(212, 212, 212), width=2)
            canvas = canvas.quantize(colors=256, method=Image.Quantize.MEDIANCUT)
            canvas.save(SITE / "app" / name, optimize=True)
            print(f"app/{name}: {(SITE / 'app' / name).stat().st_size} bytes")


def rasterize(svg, height, path):
    """A PNG of an SVG at `height` px through macOS's own renderer (sips)."""
    text = Path(svg).read_text(encoding="utf-8")
    box = [float(v) for v in re.search(r'viewBox="([^"]+)"', text).group(1).split()]
    width = round(box[2] / box[3] * height)
    text = re.sub(r'width="[^"]+" height="[^"]+"', f'width="{width}" height="{height}"', text, count=1)
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "in.svg"
        src.write_text(text, encoding="utf-8")
        subprocess.run(["sips", "-s", "format", "png", str(src), "--out", str(path)],
                       check=True, capture_output=True)


def make_look():
    subprocess.run(["node", str(SITE / "scripts" / "look.ts"), str(REPO)], check=True)


# ----------------------------------------------------------------- the catalog's themes

# The scopes that VS Code's TypeScript grammar gives the parts of the preview, by the class that colors them.
SCOPES = {"k": "keyword.control.flow.ts", "s": "string.quoted.double.ts", "f": "entity.name.function.ts",
          "t": "entity.name.type.ts", "n": "constant.numeric.decimal.ts", "c": "comment.line.double-slash.ts"}


def loose_json(text):
    """JSON as VS Code reads its files: with comments and a comma after the last item."""
    parts = re.findall(r'"(?:[^"\\]|\\.)*"|//[^\n]*|/\*.*?\*/|[^"/]+|/', text, re.S)
    bare = "".join(part for part in parts if not part.startswith(("//", "/*")))
    parts = re.findall(r'"(?:[^"\\]|\\.)*"|[^"]+', bare)
    return json.loads("".join(part if part[0] == '"' else re.sub(r",(\s*[\]}])", r"\1", part) for part in parts))


def over(color, ground):
    """`color` as `#rrggbb`, its transparency laid over `ground`."""
    digits = color.lstrip("#")
    if len(digits) in (3, 4):
        digits = "".join(digit * 2 for digit in digits)
    parts, alpha = bytes.fromhex(digits[:6]), int(digits[6:8] or "ff", 16) / 255
    under = bytes.fromhex(ground.lstrip("#")) if alpha < 1 else parts
    return "#" + "".join(f"{round(a * alpha + b * (1 - alpha)):02x}" for a, b in zip(parts, under))


def color_of(scope, rules):
    """The color of `scope` by a theme's rules: the most exact one, and of two alike the later."""
    best, found = (0,), None
    for rule in rules:
        color = rule.get("settings", {}).get("foreground")
        scopes = rule.get("scope", [])
        for selector in scopes.split(",") if isinstance(scopes, str) else scopes:
            *around, last = selector.split() or [""]
            fits = (scope + ".").startswith(last + ".") and all("source.ts.".startswith(it + ".") for it in around)
            if color and last and fits and (rank := (last.count(".") + 1, len(around))) >= best:
                best, found = rank, color
    return found


def theme_colors(files, path, light):
    """The preview's eight colors from the theme file at `path`, and what it includes."""
    def read(name):
        theme = loose_json(files.read(name).decode("utf-8-sig"))
        base = read(posixpath.normpath(posixpath.join(posixpath.dirname(name), theme["include"]))) if "include" in theme else {}
        return {"colors": {**base.get("colors", {}), **theme.get("colors", {})},
                "tokenColors": base.get("tokenColors", []) + theme.get("tokenColors", [])}

    theme = read(path)
    rules = theme["tokenColors"]
    plain = next((rule["settings"]["foreground"] for rule in rules
                  if not rule.get("scope") and rule.get("settings", {}).get("foreground")), None)
    ground = over(theme["colors"]["editor.background"], "#000000")
    text = over(theme["colors"].get("editor.foreground") or plain or ("#333333" if light else "#bbbbbb"), ground)
    return {"b": ground, "x": text, **{name: over(color_of(scope, rules) or text, ground) for name, scope in SCOPES.items()}}


def open_vsx(url):
    request = urllib.request.Request(url, headers={"User-Agent": "glint-site-build"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def write_themes():
    """content/themes.json's colors from each extension on Open VSX, and app/themes.css. Stops at a theme that Glint
    does not find by its `search`: the page tells people to type it there."""
    source = SITE / "content" / "themes.json"
    themes = json.loads(source.read_text(encoding="utf-8"))
    (CACHE / "themes").mkdir(parents=True, exist_ok=True)
    for theme in themes:
        file = CACHE / "themes" / f"{theme['id']}-{theme['version']}.vsix"
        if not file.exists():
            url = f"https://open-vsx.org/api/{theme['id'].replace('.', '/', 1)}/{urllib.parse.quote(theme['version'])}"
            file.write_bytes(open_vsx(json.loads(open_vsx(url))["files"]["download"]))
        # As Glint asks (crates/glint-extensions/src/openvsx.rs, `search_url`).
        asked = urllib.parse.urlencode({"query": theme["search"], "size": 30, "sortBy": "downloadCount", "sortOrder": "desc"})
        found = json.loads(open_vsx(f"https://open-vsx.org/api/-/search?{asked}"))["extensions"]
        ids = [f"{it['namespace']}.{it['name']}".lower() for it in found if not it.get("deprecated")]
        if theme["id"].lower() not in ids[:10]:
            sys.exit(f"{theme['id']} is not among the first ten that Glint finds for {theme['search']!r}")
        with zipfile.ZipFile(file) as files:
            listed = loose_json(files.read("extension/package.json").decode("utf-8-sig"))["contributes"]["themes"]
            # VS Code's own themes keep their labels in another file.
            named = "extension/package.nls.json"
            words = loose_json(files.read(named).decode("utf-8-sig")) if named in files.namelist() else {}
            [entry] = [it for it in listed if words.get(it["label"].strip("%"), it["label"]) == theme["theme"]]
            theme["light"] = entry["uiTheme"] in ("vs", "hc-light")
            theme["colors"] = theme_colors(files, posixpath.normpath(posixpath.join("extension", entry["path"])), theme["light"])
    source.write_text(json.dumps(themes, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    write_theme_sheet(themes)


def theme_sheet(themes):
    """A class for each theme with its colors: the pages' policy allows no style on an element."""
    rules = [f".th-{i}{{color-scheme:{'light' if theme['light'] else 'dark'};"
             + ";".join(f"--{name}:{color}" for name, color in theme["colors"].items()) + "}"
             for i, theme in enumerate(themes, 1)]
    return "/* Generated by site/build.py themes. Do not edit. */\n" + "\n".join(rules) + "\n"


def write_theme_sheet(themes):
    (SITE / "app" / "themes.css").write_text(theme_sheet(themes), encoding="utf-8")
    print(f"app/themes.css: {len(themes)} themes")


def assets():
    make_fonts()
    write_languages()
    # The brand first: the accents' icons are made from the favicon it copies.
    make_brand()
    make_look()
    make_previews(render_preview())


if __name__ == "__main__":
    command = sys.argv[1] if len(sys.argv) > 1 else ""
    if command == "assets":
        assets()
    elif command == "previews":
        make_previews(render_preview())
    elif command == "themes":
        write_themes()
    else:
        sys.exit(__doc__)
