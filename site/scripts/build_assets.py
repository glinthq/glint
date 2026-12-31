#!/usr/bin/env python3
"""The assets of tryglint.dev. The site itself is a Next.js app: `npm run build` in site/ builds it
(README.md).

    python3 site/scripts/build_assets.py assets     # everything below, then the files are committed
    python3 site/scripts/build_assets.py previews   # only the link previews (app/og*.png)
    python3 site/scripts/build_assets.py themes     # the catalog's themes, from Open VSX; Python and cargo

`assets` (each step is a module of assets/):
  - renders the one-window-chats scene for the social link previews only;
  - cuts Inter, Merriweather and JetBrains Mono down to the characters the pages use
    (app/fonts/), from sources checked by SHA-256;
  - writes content/languages.json and content/language-ids.json from glint-syntax;
  - copies the logos and the agents' marks (brand/), and draws the icons and link previews;
  - writes app/look.css and each accent's favicon (brand/icons/) from glint-theme
    (scripts/look.ts).

`themes` takes the list in content/themes.json (the extension on Open VSX, its version, the theme's label in it),
has glint-previews read the colors of each as it reads those of the store's packs, and writes them there. It also
draws the samples of Glint's own icons (brand/samples-*.png).

`assets` needs macOS (glint-shot renders through Metal), cargo, node, and Pillow and
fontTools with brotli, pinned:

    uv run --no-project --with pillow==12.3.0 --with fonttools==4.65.0 --with brotli==1.2.0 \\
        python3 site/scripts/build_assets.py assets
"""

import sys

from assets import brand, fonts, languages, themes


def assets():
    fonts.make_fonts()
    languages.write_languages()
    # The brand first: the accents' icons are made from the favicon it copies.
    brand.make_brand()
    brand.make_look()
    previews()


def previews():
    brand.make_previews(brand.render_preview())


COMMANDS = {"assets": assets, "previews": previews, "themes": themes.write_themes}

if __name__ == "__main__":
    command = COMMANDS.get(sys.argv[1] if len(sys.argv) > 1 else "")
    if not command:
        sys.exit(__doc__)
    command()
