#!/usr/bin/env python3
"""Builds Glint's brand kit: the gem mark, the logo and the app icon.

    python3 assets/brand/build.py                       # SVGs, PNGs, app-icon.icns, app-icon.ico
    python3 assets/brand/build.py --name glint          # re-letter the wordmark
    python3 assets/brand/build.py --preview /tmp/b.png  # also a review board

Needs macOS (`sips`, `iconutil`), Python 3 with fontTools and JetBrains Mono
Bold (installed in ~/Library/Fonts, or pass --font). Every file next to this
script except README.md is generated: tune the parameters below, never edit
the outputs by hand.

The mark is the editor's block cursor cut as an emerald (step cut): it stands
in the cell after the wordmark, and its lit corner facet carries the glint.
"""

import argparse
import math
import os
import shutil
import struct
import subprocess
import tempfile

from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

HERE = os.path.dirname(os.path.abspath(__file__))
SQ2 = math.sqrt(2)

# Tailwind v4 palette, as in the shadcn preset: emerald accent, neutral grays.
E = {50: "#ECFDF5", 100: "#D0FAE5", 200: "#A4F4CF", 300: "#5EE9B5", 400: "#00D492",
     500: "#00BC7D", 600: "#009966", 700: "#007A55", 800: "#006045", 900: "#004F3B"}
N = {50: "#FAFAFA", 100: "#F5F5F5", 200: "#E5E5E5", 500: "#737373",
     800: "#262626", 900: "#171717", 950: "#0A0A0A"}

# ---------------------------------------------------------------- parameters

W, H = 60, 100        # the gem is one monospace cell: the block cursor
CHAMFER = 15          # corner cut of the step cut
STEP = 14             # crown width (outline → table)
GLINT = 12            # half-size of the glint on the table's corner
TRACK = -20           # wordmark letter-spacing (font units, 1000/em)
GAP = 60              # wordmark → cursor (font units)
OVERSHOOT = 10        # the cursor runs this far past the ascender and descender

# Light comes from the top left: brightness of each crown facet by its normal.
SIDES = ["T", "TR", "R", "BR", "B", "BL", "L", "TL"]
LIGHT = {"T": .7071, "TR": 0, "R": -.7071, "BR": -1, "B": -.7071, "BL": 0, "L": .7071, "TL": 1}
RAMP = [200, 300, 400, 500, 600, 700, 800, 900]


def tone(brightness):
    """Emerald shade for a facet: 1 (lit) → 200 … -1 (shade) → 900."""
    return E[RAMP[round((1 - brightness) / 2 * 7)]]


# ---------------------------------------------------------------- svg helpers

def num(v):
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def pt(p):
    return f"{num(p[0])},{num(p[1])}"


def polygon(points, fill, seam=None):
    stroke = f' stroke="{fill}" stroke-width="{seam}" stroke-linejoin="round"' if seam else ""
    return f'<polygon points="{" ".join(pt(p) for p in points)}" fill="{fill}"{stroke}/>'


def closed(points):
    return "M" + " L".join(pt(p) for p in points) + "Z"


def sparkle(cx, cy, a, waist=.1):
    """A four-point glint of half-size `a`; `waist` 0 is needle-sharp, .5 a diamond."""
    w = waist * a
    tips = [(cx, cy - a), (cx + a, cy), (cx, cy + a), (cx - a, cy)]
    ctrl = [(cx + w, cy - w), (cx + w, cy + w), (cx - w, cy + w), (cx - w, cy - w)]
    d = f"M{pt(tips[0])}"
    for i in range(4):
        d += f"Q{pt(ctrl[i])} {pt(tips[(i + 1) % 4])}"
    return d + "Z"


def document(box, body, width=None, height=None, title=None):
    x, y, w, h = box
    if width is None and height is not None:
        width = height * w / h
    if height is None and width is not None:
        height = width * h / w
    size = f' width="{num(width)}" height="{num(height)}"' if width else ""
    head = f"<title>{title}</title>" if title else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{num(x)} {num(y)} {num(w)} {num(h)}"'
            f'{size}>{head}{body}</svg>\n')


def place(body, box, x, y, h):
    """`body` drawn in `box`, scaled to height `h` with its top-left corner at (x, y)."""
    bx, by, _, bh = box
    s = h / bh
    return f'<g transform="translate({num(x - bx * s)},{num(y - by * s)}) scale({s:.6g})">{body}</g>'


# ---------------------------------------------------------------- the gem

def octagon(inset):
    """The step cut's outline inset by `inset` (parallel edges, 45° corners)."""
    k = CHAMFER - inset * (2 - SQ2)
    x0, y0, x1, y1 = inset, inset, W - inset, H - inset
    return [(x0 + k, y0), (x1 - k, y0), (x1, y0 + k), (x1, y1 - k),
            (x1 - k, y1), (x0 + k, y1), (x0, y1 - k), (x0, y0 + k)]


def gem(glint=GLINT):
    """The full-colour gem: the crown lit from the top left, the table, the glint.
    One drawing everywhere, the app icon included: a second crown step lit the
    other way (as a real step cut reflects its pavilion) reads as a dent in flat
    artwork."""
    outer, table = octagon(0), octagon(STEP)
    out = [polygon(outer, E[600])]
    for i, side in enumerate(SIDES):
        j = (i + 1) % 8
        out.append(polygon([outer[i], outer[j], table[j], table[i]], tone(LIGHT[side]), seam=.35))
    out.append(polygon(table, E[500]))
    if glint:
        gx, gy = (table[7][0] + table[0][0]) / 2, (table[7][1] + table[0][1]) / 2
        out.append(f'<path d="{sparkle(gx, gy, glint)}" fill="#fff"/>')
    return "".join(out), (0, 0, W, H)


def gem_small():
    """The gem drawn on a 10×16 pixel grid for 16–24 px: same light, no glint."""
    outer = [(3, 0), (7, 0), (10, 3), (10, 13), (7, 16), (3, 16), (0, 13), (0, 3)]
    table = [(3, 2), (7, 2), (8, 3), (8, 13), (7, 14), (3, 14), (2, 13), (2, 3)]
    out = [polygon(outer, E[600])]
    for i, side in enumerate(SIDES):
        j = (i + 1) % 8
        out.append(polygon([outer[i], outer[j], table[j], table[i]], tone(LIGHT[side]), seam=.12))
    out.append(polygon(table, E[500]))
    return "".join(out), (0, 0, 10, 16)


def inset(points, offsets):
    """Convex polygon with edge i (points[i] → points[i+1]) moved inwards by offsets[i]."""
    n = len(points)
    area = sum(points[i][0] * points[(i + 1) % n][1] - points[(i + 1) % n][0] * points[i][1]
               for i in range(n))
    sign = 1 if area > 0 else -1
    lines = []
    for i in range(n):
        (x0, y0), (x1, y1) = points[i], points[(i + 1) % n]
        dx, dy = x1 - x0, y1 - y0
        length = math.hypot(dx, dy)
        nx, ny = -dy / length * sign, dx / length * sign  # inward normal
        lines.append(((x0 + nx * offsets[i], y0 + ny * offsets[i]), (dx, dy)))
    out = []
    for i in range(n):
        (p, r), (q, s) = lines[i - 1], lines[i]
        cross = r[0] * s[1] - r[1] * s[0]
        t = ((q[0] - p[0]) * s[1] - (q[1] - p[1]) * s[0]) / cross
        out.append((p[0] + r[0] * t, p[1] + r[1] * t))
    return out


def gem_mono(gap=2.0):
    """One colour (currentColor): the same cut, engraved — facets apart, glint cut out."""
    outer, table = octagon(0), octagon(STEP)
    pieces = []
    for i in range(8):
        j = (i + 1) % 8
        facet = [outer[i], outer[j], table[j], table[i]]
        pieces.append(closed(inset(facet, [0, gap / 2, gap / 2, gap / 2])))
    t = inset(table, [gap / 2] * 8)
    cx, cy = t[7][0] + 7.5, t[0][1] + 7.5
    pieces.append(closed(t) + sparkle(cx, cy, 6.5))
    return f'<path d="{"".join(pieces)}" fill="currentColor" fill-rule="evenodd"/>', (0, 0, W, H)


# ---------------------------------------------------------------- wordmark & logo

class Wordmark:
    """The name set in JetBrains Mono Bold, outlined (font units, baseline y = 0)."""

    def __init__(self, font_path, name):
        tt = TTFont(font_path)
        gs, cmap = tt.getGlyphSet(), tt.getBestCmap()
        paths, x = [], 0.0
        x0 = y0 = math.inf
        x1 = y1 = -math.inf
        for ch in name:
            glyph = gs[cmap[ord(ch)]]
            pen = SVGPathPen(gs, ntos=num)
            glyph.draw(TransformPen(pen, (1, 0, 0, -1, x, 0)))
            paths.append(pen.getCommands())
            bp = BoundsPen(gs)
            glyph.draw(bp)
            if bp.bounds:
                bx0, by0, bx1, by1 = bp.bounds
                x0, x1 = min(x0, x + bx0), max(x1, x + bx1)
                y0, y1 = min(y0, -by1), max(y1, -by0)
            x += glyph.width + TRACK
        self.d = " ".join(paths)
        self.advance = x - TRACK
        self.box = (x0, y0, x1 - x0, y1 - y0)
        # the cursor spans the ascender ('l') to the descender ('g') of the font
        bp = BoundsPen(gs)
        gs[cmap[ord("l")]].draw(bp)
        self.ascender = -bp.bounds[3]
        bp = BoundsPen(gs)
        gs[cmap[ord("g")]].draw(bp)
        self.descender = -bp.bounds[1]

    def path(self, fill):
        return f'<path d="{self.d}" fill="{fill}"/>'


def logo(word):
    """(wordmark placement, cursor placement, tight box) of the horizontal logo."""
    top, bottom = word.ascender - OVERSHOOT, word.descender + OVERSHOOT
    h = bottom - top
    cursor = (word.advance + GAP, top, h * W / H, h)
    wx, wy, ww, wh = word.box
    x0, y0 = min(wx, cursor[0]), min(wy, top)
    x1, y1 = max(wx + ww, cursor[0] + cursor[2]), max(wy + wh, bottom)
    return cursor, (x0, y0, x1 - x0, y1 - y0)


def logo_svg(word, ink, show_word=True, show_gem=True, **size):
    cursor, box = logo(word)
    body = word.path(ink) if show_word else ""
    if show_gem:
        g, gbox = gem()
        body += place(g, gbox, cursor[0], cursor[1], cursor[3])
    return document(box, body, **size)


# ---------------------------------------------------------------- app icon

def squircle(cx=512, cy=512, r=412, exponent=5.0, steps=360):
    """macOS-style continuous-corner body (a superellipse on Apple's 824/1024 grid)."""
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        c, s = math.cos(t), math.sin(t)
        pts.append((cx + r * math.copysign(abs(c) ** (2 / exponent), c),
                    cy + r * math.copysign(abs(s) ** (2 / exponent), s)))
    return closed(pts)


def app_icon(small=False):
    return document((0, 0, 1024, 1024), app_icon_art(small), width=1024)


def app_icon_art(small=False):
    body = squircle()
    defs = ('<defs><linearGradient id="body" x1="0" y1="0" x2="0" y2="1">'
            '<stop offset="0" stop-color="#202020"/><stop offset="1" stop-color="#0B0B0B"/>'
            '</linearGradient>'
            f'<radialGradient id="glow" cx="512" cy="540" r="340" gradientUnits="userSpaceOnUse">'
            f'<stop offset="0" stop-color="{E[500]}" stop-opacity=".3"/>'
            f'<stop offset="1" stop-color="{E[500]}" stop-opacity="0"/></radialGradient></defs>')
    out = [defs, f'<path d="{body}" fill="url(#body)"/>']
    if small:
        g, box = gem_small()
        h = 600
    else:
        out.append(f'<path d="{body}" fill="url(#glow)"/>')
        g, box = gem()
        h = 580
    out.append(f'<path d="{body}" fill="none" stroke="#fff" stroke-opacity=".1" stroke-width="3"/>')
    w = h * box[2] / box[3]
    out.append(place(g, box, 512 - w / 2, 512 - h / 2, h))
    return "".join(out)


def avatar():
    """The profile picture (GitHub, social): the app icon's gem and glow on a
    full square. The platform crops it (rounded square or circle), so the body
    runs to the edges and the gem stays well inside the inscribed circle."""
    defs = ('<defs><linearGradient id="body" x1="0" y1="0" x2="0" y2="1">'
            '<stop offset="0" stop-color="#202020"/><stop offset="1" stop-color="#0B0B0B"/>'
            '</linearGradient>'
            f'<radialGradient id="glow" cx="512" cy="540" r="440" gradientUnits="userSpaceOnUse">'
            f'<stop offset="0" stop-color="{E[500]}" stop-opacity=".3"/>'
            f'<stop offset="1" stop-color="{E[500]}" stop-opacity="0"/></radialGradient></defs>')
    g, box = gem()
    h = 600
    w = h * box[2] / box[3]
    art = [defs, '<rect width="1024" height="1024" fill="url(#body)"/>',
           '<rect width="1024" height="1024" fill="url(#glow)"/>',
           place(g, box, 512 - w / 2, 512 - h / 2, h)]
    return document((0, 0, 1024, 1024), "".join(art), width=1024)


# ---------------------------------------------------------------- outputs

def write(rel, text):
    path = os.path.join(HERE, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)
    return path


def rasterize(svg_text, size, out_path):
    """PNG of `svg_text` at size×size px through macOS's own SVG renderer (sips)."""
    sized = svg_text.replace('width="1024" height="1024"', f'width="{size}" height="{size}"', 1)
    with tempfile.TemporaryDirectory() as tmp:
        src = os.path.join(tmp, "icon.svg")
        with open(src, "w") as f:
            f.write(sized)
        subprocess.run(["sips", "-s", "format", "png", src, "--out", out_path],
                       check=True, capture_output=True)


ICONSET = [  # (iconset name, px, small artwork)
    ("icon_16x16.png", 16, True), ("icon_16x16@2x.png", 32, True),
    ("icon_32x32.png", 32, True), ("icon_32x32@2x.png", 64, False),
    ("icon_128x128.png", 128, False), ("icon_128x128@2x.png", 256, False),
    ("icon_256x256.png", 256, False), ("icon_256x256@2x.png", 512, False),
    ("icon_512x512.png", 512, False), ("icon_512x512@2x.png", 1024, False),
]


# The sizes Windows asks an .ico for: 16–48 in lists, the taskbar and the title
# bar at 100–300% scaling, 256 for large tiles.
ICO_SIZES = (16, 24, 32, 48, 64, 256)


def ico(pngs):
    """An .ico holding `pngs` ([(px, PNG bytes)]) as they are: Windows reads PNG
    images in an icon file, so nothing is re-encoded."""
    header = struct.pack("<HHH", 0, 1, len(pngs))
    offset = len(header) + 16 * len(pngs)
    entries, images = b"", b""
    for size, data in pngs:
        side = 0 if size >= 256 else size  # a byte each: 0 stands for 256
        entries += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(data), offset)
        images += data
        offset += len(data)
    return header + entries + images


def build(font, name):
    word = Wordmark(font, name)
    g, gbox = gem()
    s, sbox = gem_small()
    m, mbox = gem_mono()
    icon, icon_small = app_icon(), app_icon(small=True)

    write("mark.svg", document(gbox, g, height=200, title=name))
    write("mark-small.svg", document(sbox, s, height=32, title=name))
    write("mark-mono.svg", document(mbox, m, height=200, title=name))
    write("wordmark.svg", document(word.box, word.path("currentColor"), height=96, title=name))
    write("logo-on-dark.svg", logo_svg(word, N[50], height=96))
    write("logo-on-light.svg", logo_svg(word, N[950], height=96))
    write("app-icon.svg", icon)
    write("app-icon-small.svg", icon_small)
    write("avatar.svg", avatar())
    # Layers of the logo for the app (same box, stacked): GPUI tints the wordmark
    # with the theme's text colour and draws the gem in full colour.
    write("ui/logo-wordmark.svg", logo_svg(word, "#000", show_gem=False, height=96))
    write("ui/logo-gem.svg", logo_svg(word, "#000", show_word=False, height=96))

    png = os.path.join(HERE, "png")
    os.makedirs(png, exist_ok=True)
    # 24 and 48 are Windows' and the Linux icon theme's; the rest are macOS's too.
    for size in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
        rasterize(icon_small if size <= 32 else icon, size, os.path.join(png, f"app-icon-{size}.png"))
    pngs = []
    for size in ICO_SIZES:
        with open(os.path.join(png, f"app-icon-{size}.png"), "rb") as f:
            pngs.append((size, f.read()))
    with open(os.path.join(HERE, "app-icon.ico"), "wb") as f:
        f.write(ico(pngs))
    rasterize(avatar(), 1024, os.path.join(png, "avatar-1024.png"))
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, "app-icon.iconset")
        os.makedirs(iconset)
        for fname, size, _ in ICONSET:
            shutil.copy(os.path.join(png, f"app-icon-{size}.png"), os.path.join(iconset, fname))
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(HERE, "app-icon.icns")],
                       check=True)
    return word


def preview(word, out_png):
    """A review board: every asset on dark and light, and the small sizes."""
    g, gbox = gem()
    s, sbox = gem_small()
    m, mbox = gem_mono()
    cursor, lbox = logo(word)
    rows = []
    for j, (bg, ink) in enumerate(((N[950], N[50]), ("#fff", N[950]))):
        y = 20 + j * 330
        rows.append(f'<rect x="20" y="{y}" width="1460" height="310" rx="14" fill="{bg}" stroke="{N[200]}"/>')
        rows.append(place(g, gbox, 60, y + 40, 200))
        rows.append(place(m.replace("currentColor", ink), mbox, 220, y + 40, 200))
        for k, sz in enumerate((64, 32, 24, 16)):
            rows.append(place(g if sz > 24 else s, gbox if sz > 24 else sbox, 380 + k * 56, y + 60, sz))
        logo_body = word.path(ink) + place(g, gbox, cursor[0], cursor[1], cursor[3])
        rows.append(place(logo_body, lbox, 640, y + 50, 96))
        rows.append(place(logo_body, lbox, 640, y + 190, 40))
        rows.append(place(logo_body, lbox, 1010, y + 198, 24))
    icon, small = app_icon_art(), app_icon_art(small=True)
    strip = []
    for k, sz in enumerate((256, 128, 64)):
        x = 30 + sum((256, 128, 64)[:k]) + k * 30
        strip.append(f'<g transform="translate({x},690) scale({sz / 1024})">{icon}</g>')
    for k, sz in enumerate((32, 16)):
        strip.append(f'<g transform="translate({560 + k * 50},700) scale({sz / 1024})">{small}</g>')
    board = document((0, 0, 1500, 970), '<rect width="1500" height="970" fill="#E9E9E9"/>'
                     + "".join(rows) + "".join(strip), width=1500)
    with tempfile.TemporaryDirectory() as tmp:
        src = os.path.join(tmp, "board.svg")
        with open(src, "w") as f:
            f.write(board)
        subprocess.run(["sips", "-s", "format", "png", src, "--out", out_png], check=True,
                       capture_output=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--name", default="glint", help="the wordmark's text")
    ap.add_argument("--font", default=os.path.expanduser("~/Library/Fonts/JetBrainsMono-Bold.ttf"),
                    help="JetBrains Mono Bold (.ttf)")
    ap.add_argument("--preview", metavar="PNG", help="also write a review board")
    args = ap.parse_args()
    word = build(args.font, args.name)
    if args.preview:
        preview(word, args.preview)
    print(f"brand kit written to {os.path.relpath(HERE)}")


if __name__ == "__main__":
    main()
