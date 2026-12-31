"""app/fonts/: Inter, Merriweather and JetBrains Mono, cut down to the characters the pages use, from
sources checked by SHA-256. Needs fontTools with brotli, but only to make them."""

import hashlib
import json
import shutil
from pathlib import Path

from assets.common import CACHE, REPO, SITE, download

FONTS_DIR = SITE / "app" / "fonts"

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


def font_source(name):
    """A pinned font source, downloaded once into .cache/fonts and checked."""
    path, digest = FONT_SOURCES[name]
    out = CACHE / "fonts" / name
    if not out.exists():
        out.parent.mkdir(parents=True, exist_ok=True)
        data = download(GOOGLE_FONTS + path)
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
