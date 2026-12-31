"""The catalog's themes: their colors from each extension on Open VSX, and app/themes.css."""

import json
import posixpath
import re
import sys
import urllib.parse
import zipfile

from assets.common import CACHE, SITE, download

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
            file.write_bytes(download(json.loads(download(url))["files"]["download"]))
        # As Glint asks (crates/glint-extensions/src/openvsx.rs, `search_url`).
        asked = urllib.parse.urlencode({"query": theme["search"], "size": 30, "sortBy": "downloadCount", "sortOrder": "desc"})
        found = json.loads(download(f"https://open-vsx.org/api/-/search?{asked}"))["extensions"]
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
    return "/* Generated by site/scripts/build_assets.py themes. Do not edit. */\n" + "\n".join(rules) + "\n"


def write_theme_sheet(themes):
    (SITE / "app" / "themes.css").write_text(theme_sheet(themes), encoding="utf-8")
    print(f"app/themes.css: {len(themes)} themes")
