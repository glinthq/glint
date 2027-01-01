"""The themes of Open VSX in the catalog, and the samples of Glint's own icons: both read by glint-previews, which makes
the same for the packs of the store."""

import json
import subprocess
import sys
import urllib.parse
import zipfile

from assets.common import CACHE, REPO, SITE, download

PROGRAM = ["cargo", "run", "--quiet", "-p", "glint-previews", "--"]


def previews(*args):
    subprocess.run([*PROGRAM, *map(str, args)], cwd=REPO, check=True)


def write_themes():
    """The colors in content/themes.json, from each extension on Open VSX, and brand/samples-*.png. Stops at a theme
    that Glint does not find by its `search`: the page tells people to type it there."""
    source = SITE / "content" / "themes.json"
    themes = json.loads(source.read_text(encoding="utf-8"))
    cache = CACHE / "themes"
    cache.mkdir(parents=True, exist_ok=True)
    for theme in themes:
        name = f"{theme['id']}-{theme['version']}"
        file, folder, made = cache / f"{name}.vsix", cache / name, cache / f"{name}.json"
        if not file.exists():
            url = f"https://open-vsx.org/api/{theme['id'].replace('.', '/', 1)}/{urllib.parse.quote(theme['version'])}"
            file.write_bytes(download(json.loads(download(url))["files"]["download"]))
        # As Glint asks (crates/glint-extensions/src/openvsx.rs, `search_url`).
        asked = urllib.parse.urlencode({"query": theme["search"], "size": 30, "sortBy": "downloadCount", "sortOrder": "desc"})
        found = json.loads(download(f"https://open-vsx.org/api/-/search?{asked}"))["extensions"]
        ids = [f"{it['namespace']}.{it['name']}".lower() for it in found if not it.get("deprecated")]
        if theme["id"].lower() not in ids[:10]:
            sys.exit(f"{theme['id']} is not among the first ten that Glint finds for {theme['search']!r}")
        with zipfile.ZipFile(file) as files:
            files.extractall(folder)
        previews("folder", folder / "extension", "--out", made)
        [entry] = [it for it in json.loads(made.read_text(encoding="utf-8"))["themes"] if it["label"] == theme["theme"]]
        theme.update(light=entry["light"], colors=entry["colors"])
    source.write_text(json.dumps(themes, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    previews("own", "--out", cache)
    for name in ("dark", "light"):
        (SITE / "brand" / f"samples-{name}.png").write_bytes((cache / f"{name}.png").read_bytes())
    print(f"content/themes.json: {len(themes)} themes")
