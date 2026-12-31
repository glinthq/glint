"""brand/: the logos, the agents' marks and the icons; app/look.css; and app/og*.png, the link previews.
Needs macOS (glint-shot renders through Metal, sips draws the SVGs), cargo, node and Pillow."""

import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

from assets.common import CACHE, REPO, SITE
from assets.fonts import FONTS_DIR

BRAND_DIR = SITE / "brand"
PREVIEW_SCENE = "one-window-chats"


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
            # Median cut alone may merge the few red and yellow points of the window's buttons into one brown;
            # two rounds of k-means move the colors to what is there.
            canvas = canvas.quantize(colors=256, method=Image.Quantize.MEDIANCUT, kmeans=2)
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
