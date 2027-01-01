#!/usr/bin/env python3
"""The pages of tryglint.dev as the server gives them, before any browser:

    python3 site/test/test_site.py pages          # or one test: python3 site/test/test_pages.py Pages.test_the_routes
"""

import copy
import getpass
import gzip
import json
import math
import re
import struct
import subprocess
import tempfile
import unicodedata
import unittest
from pathlib import Path
from unittest.mock import patch

from harness import (
    ALL_PAGES, CATALOG, CATALOG_LANGS, CATALOG_PAGES, CATALOG_TEXTS, CHANGELOG, EXTENSION_PAGES, FULL_STORE,
    GUIDE_PAGES, GUIDES, ICON_PACKS, INDEXNOW_KEY, KEY_FILE, KIND_PAGES, KINDS, LANG_INFO, LANGS, MARKDOWN,
    OTHER_LANGS, PACK_PAGES, PACKS, PAGES, PICKED, PREVIEWS, REPOSITORY, SITE, STAYS, STORE, TAG, THEME_PACKS, THEMES,
    FakeSource, FakeStore, SiteTest, base_of, fetch, lang_of, langs_of, plain, prefix, release_of, strings,
)
# harness.py puts scripts/ on the path.
from assets import brand, fonts, languages as syntax
from page import CSP, SECURITY, Page

ALLOWED_HOSTS = {"tryglint.dev", "dl.tryglint.dev", "static.cloudflareinsights.com"}
# Not on the site: other domains and accounts of GitHub's, Fleet (its IDE is gone), startup times (not
# measured the same way twice).
FORBIDDEN = [
    r"github\.com", r"glinthq", r"\bfleet\b", r"first frame",
    r"opens in a blink", r"\bstarts in\b", r"запускается за",
]
# What Glint no longer has, in the words the page used for it. A release that takes something away
# adds its name here.
RETIRED = [
    r"Agents window", r"окн\w+ агентов", r"окн\w+ Agents", r"智能体窗口", r"Agents 窗口", r"Agents विंडो",
    r"ventana (de agentes|Agents)", r"نافذة (وكلاء|الوكلاء|Agents)", r"fenêtre (d[’']agents|Agents)",
    r"Agents উইন্ডো", r"janela (de agentes|Agents)", r"jendela Agents",
    r"project window", r"окн\w+ проекта", r"项目窗口", r"प्रोजेक्ट विंडो", r"ventana del proyecto", r"نافذة المشروع",
    r"fenêtre du projet", r"প্রজেক্ট উইন্ডো", r"janela do projeto", r"jendela proyek",
]
# The scripts the site leaves to the visitor's own fonts, which <html lang> picks: Arabic,
# Devanagari, Bengali and the Chinese characters and their punctuation, with the joiners these
# scripts write with. Every other character has a glyph in the site's fonts.
SYSTEM_SCRIPTS = [(0x0600, 0x06FF), (0x0750, 0x077F), (0x08A0, 0x08FF), (0xFB50, 0xFDFF), (0xFE70, 0xFEFF),
                  (0x0900, 0x097F), (0x0980, 0x09FF), (0x2E80, 0x9FFF), (0xFF00, 0xFFEF), (0x200C, 0x200D)]
RELEASE = release_of("0.4.1")
FILE = {system: entry["file"] for system, entry in RELEASE.items()}
VALUES = {"version": "0.4.1", "dmg_name": FILE["mac"], "windows_name": FILE["windows"], "linux_name": FILE["linux"]}
COMMANDS = {"mac": "xattr -dr com.apple.quarantine /Applications/Glint.app",
            "windows": f"Get-FileHash $HOME\\Downloads\\{FILE['windows']}",
            "linux": "curl -fsSL https://tryglint.dev/install.sh | sh"}
DOWNLOAD = "https://dl.tryglint.dev/download/"
KNOWN = json.loads((SITE / "content" / "extensions.json").read_text(encoding="utf-8"))
DOTS = 8


def links(node):
    """The links in a part of a page: (where to, what they say)."""
    return [(a.attrs.get("href", ""), a.text()) for a in node.find_all("a")]


def declarations(css):
    """Every declaration of a style sheet: the at-rules around it, its name and its value."""
    around, start = [], 0
    for mark in re.finditer(r"[{};]", css):
        part = css[start:mark.start()].strip()
        start = mark.end()
        if mark.group() == "{":
            around.append(part)
            continue
        if ":" in part and not part.startswith("@"):
            name, value = part.split(":", 1)
            yield " ".join(rule for rule in around if rule.startswith("@")), name.strip().lower(), value.strip()
        if mark.group() == "}":
            around.pop()


def button(part):
    """The download button in the menu or in the hero."""
    return part.find(lambda n: n.tag == "a" and "pill" in n.classes())


def references(page):
    """Every address of the site's own that a browser fetches for the page."""
    return {part.strip().split(" ")[0] for node in page.find_all(lambda n: n.tag in ("link", "script", "img", "source"))
            for key in ("href", "src", "srcset") for part in (node.attrs.get(key) or "").split(",")
            if part.strip().startswith("/")}


def median(runs):
    ordered = sorted(runs)
    middle = len(ordered) // 2
    return ordered[middle] if len(ordered) % 2 else (ordered[middle - 1] + ordered[middle]) / 2


class Preview(unittest.TestCase):
    def test_uncached_preview_runs_the_glint_shot_crate(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(brand, "CACHE", Path(folder)):
            image = Path(folder) / "shots" / f"{brand.PREVIEW_SCENE}-light.png"

            def render(args, **kwargs):
                # Cargo only sees the arguments before the scene arguments.
                cargo = args[:args.index("--")]
                self.assertEqual(cargo[cargo.index("-p") + 1], "glint-shot")
                image.touch()

            with patch.object(brand.subprocess, "run", side_effect=render) as run:
                self.assertEqual(brand.render_preview(), image)
                self.assertEqual(brand.render_preview(), image)
                run.assert_called_once()


class Pages(SiteTest):
    # ----------------------------------------------------------------- addresses

    def test_the_routes(self):
        """Every address answers, and an old or unfinished one leads there."""
        text = "text/plain; charset=utf-8"
        kinds = {**dict.fromkeys(ALL_PAGES, "text/html; charset=utf-8"),
                 **dict.fromkeys(MARKDOWN, "text/markdown; charset=utf-8"),
                 "/install.sh": text, "/robots.txt": text, "/llms.txt": text, KEY_FILE: text,
                 "/sitemap.xml": "application/xml", "/favicon.ico": "image/vnd.microsoft.icon",
                 "/mcp/client.json": "application/json"}
        for path, kind in kinds.items():
            for method in ("GET", "HEAD"):
                response = self.get(path, method=method)
                self.assertEqual((response.status, response.header("content-type"), bool(response.body)),
                                 (200, kind, method == "GET"), f"{method} {path}")
        moved = {path[:-1]: path for path in ALL_PAGES if path != "/"}
        for lang in LANGS:
            # The old download page.
            moved.update(dict.fromkeys([prefix(lang) + "/download/", prefix(lang) + "/download"],
                                       prefix(lang) + "/install/"))
        for path, end in moved.items():
            for method in ("GET", "HEAD"):
                here = path
                for _ in range(2):
                    if here != end:
                        response = self.get(here, method=method)
                        self.assertEqual(response.status, 308, f"{method} {path}: {here}")
                        here = response.header("location")
                self.assertEqual(here, end, f"{method} {path}")

    def test_the_404_pages(self):
        """A wrong address answers 404 in its language, and nothing keeps the answer."""
        missing = dict.fromkeys([
            "/nope/", "/a/b/c/", "/en/", "/xx/", "/compare/", "/guides/",
            "/sitemap.xml.gz", "/install.sh.bak", "/index.md.old", "/robots.txt.bak", "/favicon.ico.png",
            # The folder the other languages are served from is no address of its own.
            "/lang/", "/lang/zh/", "/lang/zh/install/", "/lang/ru/", "/lang/xx/",
        ], "en")
        missing.update({"/ru/index.md.bak": "ru", "/ar/index.md.bak": "ar", "/zh/lang/zh/": "zh"})
        for lang in OTHER_LANGS:
            missing.update(dict.fromkeys([f"/{lang}/nope/", f"/{lang}/a/b/"], lang))
        # A guide exists only in the languages it was written in.
        missing.update({prefix(lang) + guide: lang for guide, langs in GUIDES.items() for lang in LANGS
                        if lang not in langs})
        # So does the catalog, and only the store's extensions have a page in it.
        missing.update({prefix(lang) + base: lang for base in (CATALOG, "/extensions/figma/") for lang in LANGS
                        if lang not in CATALOG_LANGS})
        missing.update({prefix(lang) + CATALOG + name: lang for lang in CATALOG_LANGS
                        for name in ("nope/", "Figma/", "figma/tools/", "constructor/", "a%22b/")})
        for path, lang in missing.items():
            with self.subTest(path=path):
                response = self.get(path)
                self.assertEqual(response.status, 404)
                self.assertIn("no-store", response.header("cache-control"))
                page = Page(response.text)
                self.assertEqual(page.find("html").attrs.get("lang"), TAG[lang])
                robots = page.find_all(lambda n: n.tag == "meta" and n.attrs.get("name") == "robots")
                self.assertTrue(robots and all("noindex" in n.attrs["content"] for n in robots))
                self.assertIn(plain(strings(lang)["nf_heading"]), page.text())
        self.assertEqual(self.get("/nope").status, 308)
        for path in ("/nope.txt", "/lang/zh/index.md", "/lang/xx/index.md"):
            self.assertEqual(self.get(path).status, 404, path)

    def test_images_and_links_resolve(self):
        """No link, anchor, picture, style or script of any page is dead."""
        pages, wanted = {}, {}
        for path in ALL_PAGES + ["/nope/"]:
            page = pages[path] = self.page(path) if path != "/nope/" else Page(self.get(path).text)
            for ref in references(page):
                wanted.setdefault(ref, path)
            for href, _ in links(page):
                self.assertNotIn(href, ("", "#"), path)
                if href.startswith("#"):
                    self.assertIsNotNone(page.find(href), f"{path}: {href}")
                elif href.startswith("/"):
                    wanted.setdefault(href, path)
            for image in page.find_all("img"):
                self.assertIn("alt", image.attrs, path)
                self.assertTrue(all(image.attrs.get(name) for name in ("src", "width", "height")),
                                f"{path}: {image.attrs}")
            # A screen reader says what an example shows, and what the visitor picks there.
            groups = [next((n for n in radio.ancestors() if n.attrs.get("role") == "radiogroup"), radio)
                      for radio in page.find_all(lambda n: n.attrs.get("type") == "radio")]
            for part in page.find_all(".alt") + groups + page.find_all(lambda n: n.attrs.get("role") == "region"):
                name = part.attrs.get("aria-label") or page.find("#" + part.attrs.get("aria-labelledby", ""))
                self.assertTrue(part.attrs.get("role") and name, f"{path}: {part.attrs}")
            self.assertEqual(len(page.find_all("h1")), 1, path)
        for href, path in wanted.items():
            target, _, anchor = href.partition("#")
            if target not in pages:
                self.assertEqual(self.get(target).status, 200, f"{path}: {href}")
            elif anchor:
                self.assertIsNotNone(pages[target].find("#" + anchor), f"{path}: {href}")

    # ----------------------------------------------------------------- languages

    def test_every_language_has_the_same_page(self):
        """No translation leaves something out."""
        def shape(page):
            # The links to the guides and to the catalog differ: some languages have none.
            some = GUIDE_PAGES + CATALOG_PAGES
            return [(n.tag, sorted(set(n.attrs) - {"lang", "aria-current", "nonce"}))
                    for n in page.find_all(lambda n: n.tag != "script" and n.attrs.get("href") not in some)]

        for base in PAGES:
            english = shape(self.page(base))
            for lang in LANGS:
                page = self.page(prefix(lang) + base)
                self.assertEqual(shape(page), english, f"{lang} {base}")
                self.assertEqual((page.find("html").attrs["lang"], page.find("html").attrs.get("dir")),
                                 (TAG[lang], LANG_INFO[lang]["dir"]), f"{lang} {base}")

        # The examples speak Russian on the Russian page. On the others they are in English.
        for path, there in (("/", True), ("/ru/", False)):
            for words in ("Needs you", "Unseen", "Search chats", "Working Tree"):
                self.assertEqual(words in self.page(path).text(), there, f"{path} {words}")

        def marks(text):
            return sorted(re.findall(r"</?(?:kbd|code|b|a)\b|\{\{\w+\}\}", text))

        for lang in LANGS:
            self.assertEqual(list(strings(lang)), list(strings("en")), lang)
            for key, value in strings("en").items():
                self.assertEqual(marks(strings(lang)[key]), marks(value), f"{lang}.{key}")

    # The strings of the landing page that are no text on it: names for a screen reader, the head's, those
    # that only a phone or a pressed button shows, and the other pages'.
    NAMES = ("nav_label", "lang_label", "stats_label", "langs_label", "lsp_switch", "pop_switch", "diff_switch",
             "install_tabs", "window_label", "look_window", "work_label")
    ELSEWHERE = ("title", "description", "og_title", "og_alt", "og_locale", "copied", "isl_keys_other", "desktop_note",
                 "send_link", "soon")
    OTHER_PAGES = ("dl_", "inst_", "notes_", "numbers_", "nf_", "min_")

    def test_complete_without_javascript(self):
        """The landing page says everything in the server's own HTML."""
        for lang in LANGS:
            page = self.page(prefix(lang) + "/")
            text = page.text()
            names = " ".join(" ".join(map(str, n.attrs.values())) for n in page.walk())
            for key, value in strings(lang).items():
                if key in self.ELSEWHERE or key.startswith(self.OTHER_PAGES):
                    continue
                self.assertIn(plain(value, VALUES), names if key in self.NAMES or key.startswith("alt_") else text,
                              f"{lang}.{key}")
            install = page.find("#install").text()
            for part in (COMMANDS["mac"], RELEASE["mac"]["sha256"], COMMANDS["linux"]):
                self.assertIn(part, install, lang)
            self.assertEqual(page.head()[0], plain(strings(lang)["title"]), lang)
            # What another system's visitor reads in its place.
            self.assertIn(plain(strings(lang)["isl_keys_other"]),
                          self.page(prefix(lang) + "/", system="windows").text(), lang)

    def test_every_page_leads_on_in_its_language(self):
        """The menu, the language list and the footer of every page."""
        for path in ALL_PAGES + ["/nope/", "/zh/nope/"]:
            lang, base = lang_of(path), base_of(path)
            s, home = strings(lang), prefix(lang) + "/"
            page = self.page(path) if "nope" not in path else Page(self.get(path).text)
            with self.subTest(path=path):
                languages = page.find(lambda n: n.tag == "details" and "lang" in n.classes())
                self.assertNotIn("open", languages.attrs, "the list waits for a click")
                self.assertEqual(languages.find("summary").text(), f"{s['lang_label']}: {lang.upper()}")
                # A language without this page leads to its home page.
                there = langs_of(base) if "nope" not in path else []
                self.assertEqual(
                    [(a.attrs["href"], a.attrs["hreflang"], a.attrs["lang"], a.attrs.get("aria-current"), a.text())
                     for a in languages.find_all("a")],
                    [(prefix(other) + (base if other in there else "/"), TAG[other], TAG[other],
                      "page" if other == lang else None, LANG_INFO[other]["name"]) for other in LANGS])
                menu = [a for a in page.find(".navpill").find_all("a") if "l" in a.classes()]
                # The catalog where the language has it. An extension's page is under it.
                catalog = [(home + "extensions/", CATALOG_TEXTS[lang]["nav"],
                            "page" if base == CATALOG else "true" if path in EXTENSION_PAGES + KIND_PAGES + PACK_PAGES else None)
                           for _ in (1,) if lang in CATALOG_LANGS]
                self.assertEqual([(a.attrs["href"], a.text(), a.attrs.get("aria-current")) for a in menu],
                                 [(("" if path == home else home) + "#features", s["nav_features"], None), *catalog,
                                  (home + "changelog/", s["nav_notes"], "page" if base == "/changelog/" else None),
                                  (home + "install/", s["nav_install"], "page" if base == "/install/" else None),
                                  (REPOSITORY, "GitHub", None)])
                foot = [(href, name) for href, name in links(page.find(".foot-row")) if not href.startswith("mailto:")]
                self.assertEqual([href for href, _ in foot],
                                 [home + "install/", home + "changelog/", home + "numbers/"]
                                 + [prefix(lang) + guide for guide, langs in GUIDES.items() if lang in langs]
                                 + [href for href, _, _ in catalog] + [REPOSITORY])
                self.assertTrue(all(name for _, name in foot))
                # Nothing else on the page leads out of its language.
                for a in page.find_all("a"):
                    if a.attrs["href"].startswith("/") and "hreflang" not in a.attrs:
                        self.assertEqual(lang_of(a.attrs["href"].partition("#")[0]), lang, a.attrs["href"])
        for lang in ("en", "ru"):
            self.assertIn((prefix(lang) + "/install/", plain(strings(lang)["install_more"])),
                          links(self.page(prefix(lang) + "/").find("#install")), lang)

    def test_right_to_left(self):
        """Arabic reads from the right. Glint's windows, commands, keys and code do not."""
        for path in ("/ar/", "/ar/install/", "/ar/numbers/"):
            page = self.page(path)
            fixed = page.find_all(lambda n: n.tag in ("kbd", "code") or {"win", "cmd", "json"} & set(n.classes()))
            self.assertEqual([n.text() for n in fixed if n.attrs.get("dir") != "ltr"
                              and not any(a.attrs.get("dir") == "ltr" for a in n.ancestors())], [], path)
        self.assertTrue(self.page("/ar/").find_all(".win"))
        # An arrow points the way the language reads.
        self.assertIn("←", self.page("/ar/").find("#hero-warning").text())
        self.assertIn("→", self.page("/").find("#hero-warning").text())

    def test_the_markdown_copy(self):
        """The copy for agents says what the page says, in its order and with the keys of macOS."""
        for lang in LANGS:
            path = prefix(lang) + "/"
            page = self.page(path)
            copy = self.get(path + "index.md", system="windows").text
            headings = [page.find("h1")] + page.find_all("h2")
            at = 0
            for heading in headings:
                found = copy.find(heading.text(), at)
                self.assertGreaterEqual(found, at, f"{lang}: {heading.text()}")
                at = found + 1
            s = strings(lang)
            for key in ("lede", "footer_license", "work_caption", "popup_caption", "keys_caption", "accounts_text", "machine_text",
                        "keys_step1", "install_win_intro", "install_win2"):
                self.assertIn(plain(s[key], VALUES), plain(copy.replace("`", "")), f"{lang}.{key}")
            for part in (COMMANDS["mac"], RELEASE["mac"]["sha256"], COMMANDS["linux"], RELEASE["linux"]["sha256"]):
                self.assertIn(part, copy, lang)
            self.assertIn("⌘", copy, lang)
            self.assertNotIn("{{", copy, lang)
            self.assertIn(f"https://tryglint.dev{path}install/", copy, lang)
            self.assertIn(f"[GitHub]({REPOSITORY})", copy, lang)

    # ----------------------------------------------------------------- downloads

    # The button of each visitor, named as its language names it.
    LABELS = {
        "mac": {"en": "Download for macOS", "ru": "Скачать для macOS", "ar": "تنزيل لنظام macOS"},
        "windows": {"en": "Download for Windows", "ru": "Скачать для Windows", "ar": "تنزيل لنظام Windows"},
        "linux": {"en": "Install on Linux", "ru": "Установить на Linux", "ar": "تثبيت على Linux"},
        "other": {"en": "Download Glint", "ru": "Скачать Glint", "ar": "تنزيل Glint"},
    }

    def test_the_download_button(self):
        """It leads each visitor to the file of their system. Every link to a file says where on the
        page it is, for the count of downloads."""
        names = {"mac": "macOS", "windows": "Windows", "linux": "Linux"}
        for agent, hint, system in [("mac", None, "mac"), ("windows", None, "windows"), ("linux", None, "linux"),
                                    ("iphone", None, "other"), ("mac", "Windows", "windows")]:
            for path, lang, command in [("/", "en", "#install-linux"), ("/ru/install/", "ru", "#linux"),
                                        ("/ar/numbers/", "ar", "/ar/install/#linux")]:
                with self.subTest(agent=agent, hint=hint, path=path):
                    page = self.page(path, system=agent, hint=hint)

                    def leads_to(target, place):
                        return {"linux": command, "other": prefix(lang) + "/install/"}.get(
                            target, f"{DOWNLOAD}{target}?from={place}")

                    label = self.LABELS[system][lang]
                    pill = button(page.find(".navpill"))
                    self.assertEqual((pill.attrs["href"], pill.text()), (leads_to(system, "menu"), label))
                    if path == "/":
                        main = button(page.find(".cta"))
                        self.assertEqual((main.attrs["href"], main.text()), (leads_to(system, "hero"), label))
                        others = [(leads_to(s, "others"), name) for s, name in names.items() if s != system]
                        self.assertEqual(links(page.find(".sys")), others)
                        self.assertIn("v0.4.1", page.find(".sys").text())
                    if base_of(path) == "/install/":
                        self.assertEqual({href for block in page.find_all(".dl-block") for href, _ in links(block)
                                          if href.startswith(DOWNLOAD)}, {f"{DOWNLOAD}{s}?from=install" for s in names})
                    for a in page.find_all(lambda n: n.attrs.get("href", "").startswith(DOWNLOAD)):
                        self.assertEqual(a.attrs.get("rel"), "nofollow", a.attrs["href"])
        # No language names another system than the visitor's.
        for lang in LANGS:
            for agent, name in {**names, "iphone": "Glint"}.items():
                label = button(self.page(prefix(lang) + "/", system=agent).find(".cta")).text()
                self.assertEqual([one for one in (*names.values(), "Glint") if one in label], [name], f"{lang} {label}")

    def test_an_unsigned_download_says_so(self):
        """Before the click, with the way through the system's own warning."""
        for lang in ("en", "ar"):
            s, home = strings(lang), prefix(lang) + "/"
            for system in ("mac", "windows"):
                warning, page = s["dl_warn_" + system], self.page(home, system=system)
                for area in (".cta", ".navpill"):
                    described = button(page.find(area)).attrs["aria-describedby"]
                    self.assertIn(warning, page.find("#" + described).text(), (lang, system, area))
                notice = page.find("#hero-warning")
                self.assertIn(s["first_launch"], notice.text())
                self.assertEqual(links(notice), [(f"{home}install/#{system}", s["first_launch_link"])])
                steps = self.page(home + "install/").find("#" + system).text()
                self.assertIn(warning, steps)
                self.assertIn(s["inst_first"], steps, "the link leads to the steps it promises")
                # A phone's visitor gets links to both files.
                self.assertIn(warning, self.page(home, system="iphone").find(".sys").text())
            self.assertIsNone(self.page(home, system="linux").find("#hero-warning"), lang)

    def test_the_install_page(self):
        """Each system's file, its checksum and the steps in the order they are taken; the visitor's own first."""
        for agent, first, lang, unit in (("mac", "mac", "en", "MB"), ("windows", "windows", "ru", "МБ"),
                                         ("linux", "linux", "fr", "Mo"), ("iphone", "mac", "ar", "MB")):
            s, page = strings(lang), self.page(prefix(lang) + "/install/", system=agent)
            order = [first] + [system for system in ("mac", "windows", "linux") if system != first]
            blocks = page.find_all(".dl-block")
            self.assertEqual([block.attrs["id"] for block in blocks], order, agent)
            for system, block in zip(order, blocks):
                with self.subTest(agent=agent, system=system):
                    text, size = block.text(), round(RELEASE[system]["bytes"] / 1048576)
                    for part in (FILE[system], RELEASE[system]["sha256"], f"{size} {unit}", plain(s[f"min_{system}"]),
                                 COMMANDS[system]):
                        self.assertIn(part, text)
                    # Under "First launch", what the system asks.
                    heading = block.find("h3")
                    self.assertEqual(heading.text(), s["inst_first"])
                    under, at = heading.parent.text(), len(heading.text())
                    for step in {"mac": ["install_intro", "install1", "install2", "install3", "install_terminal",
                                         "install_checksum"],
                                 "windows": ["inst_win_why", "install_win1", "install_win2", "inst_win_checksum"],
                                 "linux": ["install_linux_after"]}[system]:
                        found = under.find(plain(s[step], VALUES), at)
                        self.assertGreaterEqual(found, at, step)
                        at = found + 1
            linux = page.find("#linux").text()
            self.assertLess(linux.index(f"sha256sum {FILE['linux']}"), linux.index(COMMANDS["linux"]),
                            "checked before it is run")
            self.assertIn(f"shasum -a 256 ~/Downloads/{FILE['mac']}", page.find("#mac").text())
            self.assertIn(plain(s["install_after"]), page.find("main").text())
        for system in ("windows", "linux"):
            panel = self.page("/").find(f"#install-{system}")
            self.assertIn(f"/install/#{system}", [href for href, _ in links(panel)])

    def test_without_a_release(self):
        """Before the release arrives, and for what it leaves out, nothing is made up."""
        source = FakeSource()
        self.addCleanup(source.close)
        port = self.server(source, self.stats).port
        texts = {}
        for path in ("/", "/ru/", "/install/", "/ru/install/", "/index.md", "/ru/index.md"):
            response = fetch(port, path)
            self.assertEqual(response.status, 200, path)
            page = Page(response.text)
            texts[path] = response.text if path.endswith(".md") else page.text()
            self.assertNotRegex(
                texts[path], r"\bv\d+\.\d+\.\d+|Glint-\d|\b[0-9a-f]{64}\b|shasum|sha256sum|Get-FileHash", path)
            if not path.endswith(".md"):
                self.assertEqual(button(page.find(".navpill")).attrs["href"], f"{DOWNLOAD}mac?from=menu", path)
                self.assertEqual(page.find_all(".chip") + page.find_all(".facts"), [], path)
        for path, said in (("/", "Open the disk image and drag Glint to Applications."), ("/", "Run the installer."),
                           ("/ru/", "Откройте образ диска"),
                           ("/index.md", "the disk image"), ("/ru/index.md", "образ диска")):
            self.assertIn(said, texts[path], path)
        self.assertNotIn("softwareVersion", self.structured(Page(fetch(port, "/").text), "SoftwareApplication")[0])
        for lang in ("en", "ru"):
            response = fetch(port, prefix(lang) + "/changelog/")
            self.assertEqual(response.status, 503, lang)
            self.assertIn("no-store", response.header("cache-control"), lang)
            self.assertIn(prefix(lang) + "/", [href for href, _ in links(Page(response.text).find(".head"))])

        # A release that names no checksum for one file.
        source.release = release_of("0.7.4")
        source.release["linux"]["sha256"] = None
        self.until("the release", lambda: "v0.7.4" in Page(fetch(port, "/ru/").text).text())
        self.assertNotIn("SHA-256", Page(fetch(port, "/ru/").text).find("#install-linux").text())
        linux = Page(fetch(port, "/ru/install/").text).find("#linux").text()
        self.assertIn("Glint-0.7.4-linux-x86_64.tar.gz", linux)
        self.assertNotIn("sha256sum", linux)
        self.assertNotIn("sha256sum", fetch(port, "/ru/index.md").text)

    # ----------------------------------------------------------------- what the pages say

    def test_whats_new(self):
        """The landing page names the newest version and leaves its notes to their page. A new release reaches
        both without a deploy."""
        for lang in ("en", "ru"):
            home = prefix(lang) + "/"
            chip = self.page(home).find(".chip")
            self.assertIn("0.4.1", chip.text())
            self.assertEqual(chip.attrs["href"], home + "changelog/#v0.4.1")
        self.assertNotIn("Updates are signed with a new release key", self.page("/").text())
        self.assertIn("Updates are signed with a new release key", self.page("/changelog/").text())
        self.source.release = release_of("0.5.0")
        notes = "## 0.5.0 — 2026-12-01\n\n- **Editor:** Glides the caret.\n\n"
        self.source.notes = CHANGELOG.replace("## 0.4.1", notes + "## 0.4.1", 1)
        try:
            self.until("the new version", lambda: 'href="/changelog/#v0.5.0"' in self.get("/").text)
            self.until("its notes", lambda: "Glides the caret" in self.get("/changelog/").text)
        finally:
            self.source.release, self.source.notes = release_of("0.4.1"), CHANGELOG
            self.until("the old version", lambda: "0.5.0" not in self.get("/").text + self.get("/changelog/").text)

    def test_the_changelog(self):
        """Every version with its date and its details. The notes are English on every page, and say so."""
        for path, date in (("/changelog/", "26 Nov 2026"), ("/ar/changelog/", "26 نوفمبر 2026")):
            page = self.page(path)
            entries = page.find_all(".entry")
            self.assertEqual([entry.attrs["id"] for entry in entries],
                             ["v" + version for version in re.findall(r"^## (\S+) — ", CHANGELOG, re.M)], path)
            self.assertEqual((entries[0].find("h2").text(), entries[0].find(".date").text()), ("0.4.1", date), path)
            self.assertEqual(len([h for entry in entries for h in entry.find_all("h3")]),
                             len(re.findall(r"^### ", CHANGELOG, re.M)), path)
            for entry in entries:
                self.assertTrue(entry.find_all(".chip"), entry.attrs["id"])
                for part in entry.find_all(lambda n: {"sum", "intro", "detail"} & set(n.classes())):
                    self.assertEqual((part.attrs.get("lang"), part.attrs.get("dir")), ("en", "ltr"), entry.attrs["id"])
                for a in entry.find_all("a"):
                    self.assertEqual(a.attrs.get("rel"), "nofollow noopener", a.attrs["href"])
            self.assertNotIn("how a section is written", page.text())
        for lang, word in {"ru": "на английском", "zh": "英文", "hi": "अंग्रेज़ी", "es": "inglés", "ar": "بالإنجليزية",
                           "fr": "anglais", "bn": "ইংরেজি", "pt": "inglês", "id": "Inggris"}.items():
            self.assertIn(word, self.page(f"/{lang}/changelog/").find(".head").text(), lang)

    def test_keys_follow_the_system(self):
        """A visitor sees their own system's keys, window and pictures."""
        guides = {}
        for agent, hint, keys in (("mac", None, "mac"), ("iphone", None, "mac"), ("windows", None, "windows"),
                                  ("linux", None, "linux"), ("mac", "Windows", "windows")):
            with self.subTest(agent=agent, hint=hint):
                page = self.page("/", system=agent, hint=hint)
                text = page.text() + " ".join(n.attrs.get("title") or "" for n in page.walk())
                notes = self.page("/changelog/", system=agent, hint=hint).find("main").text()
                mac = keys == "mac"
                windows = page.find_all(".win")
                self.assertEqual(len(windows), 9, "the window at the top and the examples")
                for window in windows:
                    self.assertEqual([bool(window.find(name)) for name in (".w-dots", ".wb", ".lucide-menu")],
                                     [mac, not mac, not mac])
                for chord in ("⌘L", "⇧⌘P", "⌘K ⌘T") if mac else ("Ctrl+L", "Ctrl+Shift+P", "Ctrl+K Ctrl+T"):
                    self.assertIn(chord, text)
                for chord in ("⇧⌘V", "⌘K V", "⌥⌘B") if mac else ("Ctrl+Shift+V", "Ctrl+K V", "Ctrl+Alt+B"):
                    self.assertIn(chord, notes)
                if not mac:
                    self.assertNotRegex(text + notes, r"[⌘⇧⌥⌃]")
                others, swap = (("On Windows and Linux", "Ctrl in place of ⌘.") if mac
                                else ("On macOS", "Cmd in place of Ctrl."))
                self.assertIn(f"{others} the keys are VS Code’s for that system: {swap}", page.text())
                # The palette's keys, one <kbd> each.
                search = [key.text() for key in page.find("#pop-search").parent.find_all("kbd")]
                self.assertEqual(search, ["⇧", "⌘", "F"] if mac else ["Ctrl", "Shift", "F"])
                self.assertIn("agent.exe" if keys == "windows" else "cursor-agent", page.find(".picker").text())
                for path in ("/claude-code-gui/", "/ru/claude-code-gui/", "/compare/conductor/"):
                    picture = self.page(path, system=agent, hint=hint).find("main").find("img").attrs["src"]
                    guides.setdefault(path, {}).setdefault(keys, set()).add(picture)
        for path, pictures in guides.items():
            self.assertEqual([len(srcs) for srcs in pictures.values()], [1, 1, 1], path)
            self.assertEqual(len(set.union(*pictures.values())), 3, f"{path}: a picture for each system")

    def test_the_numbers(self):
        """Every time the site shows was measured, and says with what (content/numbers.json)."""
        numbers = json.loads((SITE / "content" / "numbers.json").read_text())
        for lang, comma in (("en", "."), ("ru", ",")):
            home, page = prefix(lang) + "/", self.page(prefix(lang) + "/numbers/")

            def ms(value):
                return f"{value:.2f}".replace(".", comma)

            keystroke = median(numbers["keystroke"]["runs_ms"])
            seconds = f"{round(median(numbers['open_100_mb']['runs_ms']) / 100) / 10:.1f}".replace(".", comma)
            pace = self.page(home).find(".pace")
            self.assertAlmostEqual(float(pace.attrs["data-ms"]), keystroke)
            for text in (pace.text(), pace.attrs["aria-label"], self.get(home + "index.md").text):
                for part in (ms(keystroke), ms(1000 / 120), "120", "Rust", numbers["machine"]["chip"], numbers["glint"],
                             *(["keyboard", "display"] if lang == "en" else ["клавиатуры", "экрана"])):
                    self.assertIn(part, text, lang)
            # A voice control user says what they see (WCAG 2.5.3).
            self.assertEqual(pace.attrs["aria-label"], pace.text(" "))
            shown = {href: text for href, text in links(self.page(home).find(".nums"))}
            self.assertIn(f"~{seconds} {LANG_INFO[lang]['s']}", shown[home + "numbers/#open-100-mb"])
            self.assertEqual(pace.attrs["href"], home + "numbers/#keystroke")
            for ident, key in (("open-100-mb", "open_100_mb"), ("keystroke", "keystroke")):
                section = page.find("#" + ident).text()
                machine = numbers["machine"]
                for part in (*map(ms, numbers[key]["runs_ms"]), numbers["command"], numbers["glint"], machine["chip"],
                             machine["model"], machine["os"], numbers["date"][:4]):
                    self.assertIn(part, section, f"{lang}: {ident}")
            self.assertIn("100 нажат" if lang == "ru" else "100 keystrokes", page.find("#keystroke").text())

    def test_the_copy_is_current(self):
        """No page names what Glint no longer has, and the languages are those that it highlights."""
        for path in ALL_PAGES + MARKDOWN:
            if not path.endswith("/changelog/"):  # The notes keep the words of their time.
                body = self.get(path).text
                for pattern in RETIRED:
                    self.assertIsNone(re.search(pattern, body, re.IGNORECASE), f"{path}: {pattern}")
        names, highlighted = syntax.languages()
        languages = json.loads((SITE / "content" / "languages.json").read_text())
        self.assertEqual(languages, {"recognized": len(names), "highlighted": highlighted}, "run build_assets.py assets")
        self.assertEqual([chip.text() for chip in self.page("/").find(".chips").find_all("li")], highlighted)
        for lang in LANGS:
            self.assertEqual(strings(lang)["stat3_value"], str(len(highlighted)))
            self.assertTrue(strings(lang)["langs_fig"].startswith(str(len(highlighted))), lang)

    def test_landing_order(self):
        """The sections in the order the owner chose, agents first, and their figures one to nine."""
        page = self.page("/")
        self.assertEqual([n.attrs["id"] for n in page.find_all(lambda n: n.tag in ("h1", "h2") and "id" in n.attrs)],
                         ["hero-title", "b-work", "b-workspace", "b-git", "b-agent", "b-lsp", "b-isl", "b-keys",
                          "b-look", "b-status", "install-title"])
        # The speed figure belongs to the editor: after its tools, before the palette.
        parts = page.find_all(lambda n: n.attrs.get("id") in ("b-lsp", "b-isl") or {"pace", "chips"} & set(n.classes()))
        self.assertEqual([n.attrs.get("id") or n.classes()[-1] for n in parts][:4], ["b-lsp", "pace", "chips", "b-isl"])
        captions = [re.match(r"FIG\. (\d)", n.text()) for n in page.find_all(".figl")]
        # The first one has a caption for a wide screen and one for a phone.
        self.assertEqual("".join(found[1] for found in captions if found), "1123456789")

    def test_the_hero_window(self):
        """One picture with a name for a screen reader, and no command that waits has run already."""
        for system in ("mac", "windows", "linux"):
            page = self.page("/", system=system)
            [window] = page.find(".stage").find_all(lambda n: n.attrs.get("role") == "img")
            self.assertEqual(window.attrs["aria-label"], strings("en")["window_label"])
            self.assertIn("claude-spark", window.find("img").attrs["src"])
            for command in window.find_all(".perm-cmd"):
                self.assertTrue(command.text())
                self.assertNotIn(command.text(), window.find(".w-term").text(), system)

    # ----------------------------------------------------------------- the guides

    def test_a_guide_answers_first(self):
        """It names the day it was checked, links out only to its sources, and promises nothing untrue."""
        checked = {"en": r"Checked on \d{1,2} [A-Z][a-z]+ 20\d\d", "ru": r"Проверено \d{1,2} [а-я]+ 20\d\d"}
        for path in GUIDE_PAGES:
            with self.subTest(path=path):
                page = self.page(path)
                main = page.find("main")
                parts = ("h1", "h2", "h3", "p", "img", "table", "ul", "ol", "a")
                first, answer = main.find_all(lambda n: n.tag in parts)[:2]
                self.assertEqual((first.tag, answer.tag), ("h1", "p"))
                self.assertGreater(len(answer.text()), 150, "the answer")
                self.assertRegex(main.find(".head").text(), checked[lang_of(path)])
                questions = main.find_all("h3")
                self.assertTrue(questions and all(question.parent.find("p").text() for question in questions))
                tables = main.find_all("table")
                self.assertTrue(tables)
                for table in tables:
                    cells = {len(row.find_all(lambda n: n.tag in ("th", "td"))) for row in table.find_all("tr")}
                    self.assertEqual(len(cells), 1, "every row has a cell for each column")
                    self.assertEqual({n.attrs["scope"] for n in table.find_all("th")}, {"col", "row"})
                light, dark = main.find_all(".l-only"), main.find_all(".d-only")
                self.assertTrue(light)
                for a, b in zip(light, dark, strict=True):
                    self.assertNotEqual(self.get(a.attrs["src"]).body, self.get(b.attrs["src"]).body)
                    self.assertGreater(len(a.attrs["alt"]), 20)
                    self.assertEqual({**a.attrs, "src": "", "class": ""}, {**b.attrs, "src": "", "class": ""})
                    self.assertEqual(a.attrs["loading"], "lazy")
                out = [a for a in main.find_all("a") if a.attrs["href"].startswith("http")]
                self.assertGreaterEqual(len(out), 2)
                self.assertEqual(out, main.find(".sources").find_all("a"), "a link out is a source")
                for a in out:
                    self.assertTrue(a.attrs["href"].startswith("https://"))
                    self.assertEqual(a.attrs["rel"], "nofollow noopener")
                title, metas = page.head()
                text = f"{title} {metas['description']} {main.text(' ')}"
                # What Glint costs, and that anybody may read its code.
                self.assertRegex(text, r"Apache License 2\.0")
                for pattern in (r"[$€₽]\s?\d", r"\d\s?(ms|мс)\b", r"\bfast(er|est)?\b", r"быстре[ей]", r"\bbest\b", r"лучш"):
                    self.assertIsNone(re.search(pattern, text, re.IGNORECASE), pattern)
                if "two-accounts" not in path:
                    # What Glint lacks beside the other maker's.
                    self.assertRegex(text, r"(?i)debugger|отладчик")
                    self.assertRegex(text, r"(?i)not signed|не подписан")

    # ----------------------------------------------------------------- what search engines and agents read

    def structured(self, page, kind):
        """The things of one type in a page's structured data: one script, with one thing or a graph."""
        found = []
        for script in page.scripts:
            if script.attrs.get("type") == "application/ld+json":
                data = json.loads("".join(script.children))
                self.assertEqual(data["@context"], "https://schema.org")
                found += [thing for thing in data.get("@graph", [data]) if thing["@type"] == kind]
        return found

    # "Code editor", as the titles of each language say it.
    EDITOR = {"en": "code editor", "ru": "редактор кода", "zh": "代码编辑器", "hi": "कोड एडिटर", "es": "editor de código",
              "ar": "محرر (ال)?شيفرة", "fr": "éditeur de code", "bn": "কোড এডিটর", "pt": "editor de código",
              "id": "editor kode"}

    def test_meta_and_previews(self):
        """Every page's head: its title, its address, its languages, its preview and one name for the site."""
        origin, titles = "https://tryglint.dev", {}
        for path in ALL_PAGES:
            lang, base, page = lang_of(path), base_of(path), self.page(path)
            title, metas = page.head()
            with self.subTest(path=path):
                heads = page.find("head").find_all("link")
                self.assertEqual([n.attrs["href"] for n in heads if n.attrs.get("rel") == "canonical"], [origin + path])
                self.assertEqual({n.attrs["hreflang"]: n.attrs["href"] for n in heads if n.attrs.get("hreflang")},
                                 {**{TAG[other]: origin + prefix(other) + base for other in langs_of(base)},
                                  "x-default": origin + base})
                self.assertNotIn(title, titles, f"the title of {titles.get(title)}")
                titles[title] = path
                self.assertLessEqual(len(title), 65, "cut in the results")
                for name in ("Glint", *{"/": ("Claude Code", "Codex", "Cursor"),
                                        "/install/": ("macOS", "Windows", "Linux")}.get(base, ())):
                    self.assertIn(name, title)
                if path not in GUIDE_PAGES + CATALOG_PAGES + EXTENSION_PAGES:  # Their titles name what they answer.
                    self.assertRegex(title, self.EDITOR[lang])
                self.assertEqual((metas["og:title"], metas["og:url"], metas["og:site_name"], metas["twitter:card"]),
                                 (title, origin + path, "Glint Code Editor", "summary_large_image"))
                self.assertTrue(metas["description"] and metas["og:description"])
                self.assertTrue(metas["og:image"].startswith(origin + "/_next/static/"))
                image = self.get(metas["og:image"].removeprefix(origin)).body
                self.assertEqual(struct.unpack(">II", image[16:24]), (1200, 630))
                self.assertLess(len(image), 300_000)
                # Google takes a site's name from the domain's own home page alone.
                named = [(it["name"], it["alternateName"], it["url"]) for it in self.structured(page, "WebSite")]
                name = ("Glint Code Editor", ["Glint", "Glint Editor", "tryglint.dev"], origin + "/")
                self.assertEqual(named, [name] if path == "/" else [])
                if base == "/":
                    copy = prefix(lang) + "/index.md"
                    [link] = [n for n in heads if n.attrs.get("type") == "text/markdown"]
                    self.assertEqual(link.attrs["href"], origin + copy)
                    self.assertIn(f'<{copy}>; rel="alternate"; type="text/markdown"', self.get(path).headers["link"])
                    self.assertIn("Claude Code", metas["description"])
                    [app] = self.structured(page, "SoftwareApplication")
                    said = {"name": "Glint", "softwareVersion": "0.4.1", "url": origin + path,
                            "description": strings(lang)["description"], "inLanguage": TAG[lang],
                            "operatingSystem": "macOS 11, Windows 10, Linux", "sameAs": [REPOSITORY],
                            "license": "https://www.apache.org/licenses/LICENSE-2.0",
                            "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"}}
                    self.assertEqual({key: app[key] for key in said}, said)
                    self.assertNotIn("aggregateRating", app, "nobody rated it here")

    def test_robots_and_sitemap(self):
        """The files made for crawlers name every page, and only pages that answer."""
        self.assertEqual(self.get("/robots.txt").text,
                         "User-agent: *\nDisallow: /cdn-cgi/\nSitemap: https://tryglint.dev/sitemap.xml\n")
        packs = [f"{prefix(lang)}{CATALOG}{pack}/" for pack in PACKS for lang in CATALOG_LANGS]
        entries = {}
        for block in re.findall(r"<url>.*?</url>", self.get("/sitemap.xml").text, re.S):
            path = re.search(r"<loc>https://tryglint\.dev([^<]+)</loc>", block)[1]
            entries[path] = re.findall(r'hreflang="([^"]+)" href="https://tryglint\.dev([^"]+)"', block)
        self.assertEqual(entries, {path: [(TAG[lang], prefix(lang) + base_of(path)) for lang in langs_of(base_of(path))]
                                   + [("x-default", base_of(path))] for path in {*ALL_PAGES, *packs}})
        self.assertRegex(INDEXNOW_KEY, r"^[0-9a-f]{32}$")
        self.assertEqual(self.get(KEY_FILE).text, INDEXNOW_KEY)
        llms = self.get("/llms.txt").text
        self.assertTrue(llms.startswith("# Glint\n\n> "))
        self.assertIn(strings("en")["description"], llms)
        named = re.findall(r"\]\(https://tryglint\.dev([^)]+)\)", llms)
        self.assertEqual(len(named), len(set(named)))
        self.assertIn(f"]({REPOSITORY})", llms)
        self.assertEqual(len(named) + 1, llms.count("]("), "only the site's own pages and the repository")
        self.assertLessEqual(set(MARKDOWN + PAGES[1:]), set(named))
        for path in named:
            self.assertEqual(self.get(path).status, 200, path)

    def test_the_mcp_client_document(self):
        """An MCP server that reads another document refuses Glint's sign-in."""
        document = json.loads(self.get("/mcp/client.json").body)
        self.assertEqual(document["client_id"], "https://tryglint.dev/mcp/client.json")
        self.assertEqual(document["client_name"], "Glint")
        # No port: a loopback port is ignored (RFC 8252).
        self.assertEqual(document["redirect_uris"], ["http://127.0.0.1/callback", "http://localhost/callback"])
        self.assertEqual(document["grant_types"], ["authorization_code", "refresh_token"])
        self.assertEqual((document["token_endpoint_auth_method"], document["application_type"]), ("none", "native"))
        self.assertNotIn("client_secret", document)

    def test_the_install_script(self):
        """Linux's install command gets the script whole; one cut short on its way runs nothing."""
        served = self.get("/install.sh").text
        self.assertEqual(served, (SITE / "app" / "install.sh" / "install.sh").read_text())
        self.assertTrue(served.startswith("#!/usr/bin/env sh\n"))
        # It says where its download comes from.
        self.assertIn('url="${GLINT_DOWNLOAD_URL:-https://dl.tryglint.dev/download/linux?from=script}"', served)
        self.assertEqual(served.rstrip().splitlines()[-1], 'main "$@"')
        self.assertLessEqual(set(re.findall(r"https?://([^/\s\"':]+)", served)), ALLOWED_HOSTS)
        checked = subprocess.run(["sh", "-n"], input=served, capture_output=True, text=True)
        self.assertEqual(checked.returncode, 0, checked.stderr)

    # ----------------------------------------------------------------- headers, the policy and what must not be there

    def test_headers_and_caching(self):
        """Every answer has the security headers and its own caching."""
        kinds = {
            "private, no-cache": ALL_PAGES,
            "public, max-age=31536000, immutable": sorted({ref for path in ("/", "/extensions/", "/extensions/icons-intellij/")
                                                           for ref in references(self.page(path))} - {"/favicon.ico", "/a/s.js"})
                                                   + [f"/a/wear/{name}.png" for name in PREVIEWS["pictures"]],
            "public, max-age=300": ["/llms.txt", "/install.sh", "/robots.txt", "/sitemap.xml", KEY_FILE] + MARKDOWN,
            "no-store": ["/nope/", "/lang/zh/"] + [f"/{lang}/nope/" for lang in OTHER_LANGS],
            None: ["/download/", "/install", "/ru", "/changelog", "/ru/download/"],
        }
        for cache, paths in kinds.items():
            for path in paths:
                response = self.get(path)
                self.assertEqual({name: response.header(name) for name in SECURITY}, SECURITY, path)
                self.assertIsNone(response.header("x-powered-by"), path)
                if cache is None:
                    self.assertEqual(response.status, 308, path)
                elif cache == "no-store":
                    self.assertIn(cache, response.header("cache-control"), path)
                else:
                    self.assertEqual(response.header("cache-control"), cache, path)
                if paths is ALL_PAGES:
                    # The system, the keys and the look are the visitor's own.
                    vary = {name.strip().lower() for name in response.header("vary").split(",")}
                    self.assertLessEqual({"sec-ch-ua-platform", "user-agent", "cookie"}, vary, path)
        # What a page needs is under a name with its hash, so that it can be kept for a year.
        for path in ALL_PAGES:
            for ref in references(self.page(path)) - {"/favicon.ico", "/a/s.js"}:
                self.assertRegex(ref, r"^/_next/static/.*(^|[.\-_/])[0-9a-z_\-]{8,}\.[a-z0-9]+$|^/a/wear/[0-9a-f]{12}[./]", path)
        # What dresses the window is made by the server. A page that was open while the store changed asks by the old hash:
        # it gets the colors of now, and nobody keeps them. A name that is nobody's is a 404.
        [now] = {re.match(r"/a/wear/([0-9a-f]{12})", ref)[1] for ref in references(self.page(CATALOG)) if ref.startswith("/a/wear/")}
        kinds = {".css": "text/css; charset=utf-8", "/theme-flexoki.css": "text/css; charset=utf-8",
                 "/theme-flexoki.1.css": "text/css; charset=utf-8", "/icons-intellij.0.css": "text/css; charset=utf-8", ".json": "application/json"}
        for rest, kind in kinds.items():
            for name, cache in ((now, "public, max-age=31536000, immutable"), ("0" * 12, "no-store")):
                response = self.get(f"/a/wear/{name}{rest}")
                self.assertEqual((response.status, response.header("content-type"), response.header("cache-control")), (200, kind, cache), rest)
                self.assertEqual({name: response.header(name) for name in SECURITY}, SECURITY, rest)
            self.assertEqual(self.get(f"/a/wear/{now}{rest}").body, response.body, rest)
        for name in (f"{now}/theme-flexoki.2.css", f"{now}/nope.css", f"{now}/theme-flexoki.css.json", f"{now}.txt", f"{now}/", "0" * 16 + ".png",
                     "nope.css"):
            response = self.get(f"/a/wear/{name}")
            self.assertEqual(response.status, 404, name)
            self.assertNotIn("immutable", response.header("cache-control") or "", name)

    def test_the_client_sets_no_status(self):
        """The marks that the proxy gives the server are the proxy's alone."""
        css = next(ref for ref in references(self.page("/")) if ref.endswith(".css"))
        for path in ("/", "/ru/", css, "/install.sh", "/favicon.ico", "/index.md"):
            for status in ("404", "503"):
                self.assertEqual(self.get(path, extra={"x-glint-status": status}).status, 200, f"{path}: {status}")
        self.assertEqual(self.get("/nope/", extra={"x-glint-status": "200"}).status, 404)
        response = self.get("/", extra={"x-nonce": "forged", "x-glint-lang": "ru"})
        self.assertNotIn("forged", response.text)
        self.assertEqual(Page(response.text).find("html").attrs["lang"], "en")

    def test_the_nonce(self):
        """One policy a page, with a nonce of its own that its scripts carry, and nothing that it blocks."""
        token = json.loads((SITE / "site.json").read_text()).get("analytics_token")
        nonces = set()
        for path in ALL_PAGES + ["/nope/"]:
            with self.subTest(path=path):
                response = self.get(path)
                [policy] = response.headers["content-security-policy"]
                nonce = re.search(r"'nonce-([A-Za-z0-9+/]{22}==)'", policy)[1]
                self.assertEqual(policy, CSP.format(nonce=nonce))
                nonces.add(nonce)
                page = Page(response.text)
                self.assertEqual({script.attrs.get("nonce") for script in page.scripts}, {nonce})
                for node in page.walk():
                    self.assertNotEqual(node.tag, "style")
                    for name, value in node.attrs.items():
                        self.assertFalse(name == "style" or name.startswith("on"), f"{node.tag} {name}")
                        self.assertFalse((value or "").strip().startswith("data:"), f"{node.tag} {name}")
                counters = {}
                for script in page.scripts:
                    src = script.attrs.get("src")
                    if src:
                        # Next.js's noModule polyfill is neither: a browser that runs modules (every
                        # browser the page's :has() needs) never fetches it.
                        self.assertTrue({"async", "defer", "nomodule"} & set(script.attrs), src)
                        if not src.startswith("/_next/static/"):
                            counters[src] = script.attrs.get("data-cf-beacon")
                beacon = {"https://static.cloudflareinsights.com/beacon.min.js": json.dumps({"token": token})}
                self.assertEqual(counters, {"/a/s.js": None, **(beacon if token else {})})
        self.assertEqual(len(nonces), len(ALL_PAGES) + 1, "a fresh nonce for every request")
        for file in (SITE / ".next" / "static").rglob("*.css"):
            self.assertNotRegex(file.read_text(), r"data:|@import", file.name)

    def test_only_our_addresses(self):
        """Beside Glint's own repository nothing names another site, or who built it and on what machine."""
        words = {getpass.getuser(), Path.home().name}
        for key in ("user.name", "user.email"):
            value = subprocess.run(["git", "config", key], capture_output=True, text=True).stdout
            words.update(re.split(r"[\s@<>+]+", value))
        # The last three are the user of a machine in the cloud: an agent's, and GitHub's runner.
        nobody = {"glint", "users", "github", "root", "claude", "runner"}
        personal = [word.lower().encode() for word in words if len(word) >= 4 and word.lower() not in nobody]
        for path in ALL_PAGES + MARKDOWN + ["/nope/", "/llms.txt", "/install.sh", "/mcp/client.json", "/sitemap.xml"]:
            text = self.get(path).text
            if path in EXTENSION_PAGES:
                # Where Glint says it downloads a program from. Nothing else there may name the
                # host.
                text = re.sub(r"(from|с) github\.com(, SHA-256 checked| и проверяет по SHA-256)", "", text)
            for pattern in FORBIDDEN:
                self.assertIsNone(re.search(pattern, re.sub(re.escape(REPOSITORY) + r"(?![\w/-])", "", text), re.IGNORECASE),
                                  f"{path}: {pattern}")
            said = text.lower().encode()
            self.assertFalse(any(word in said for word in personal), f"{path} names something personal")
            if not path.endswith("/"):
                continue
            page = Page(text)
            # The release notes, a guide's sources and the catalog's themes may link anywhere, and say so with rel.
            marked = {a.attrs["href"] for a in page.find_all("a") if a.attrs.get("rel") == "nofollow noopener"}
            if path.startswith(prefix(lang_of(path)) + CATALOG):
                themes = {f"https://open-vsx.org/extension/{theme['id'].replace('.', '/')}" for theme in STAYS}
                self.assertEqual(marked, themes if path in KIND_PAGES[:2] else set(), path)
            plain_text = {"https://schema.org", "https://www.apache.org/licenses/LICENSE-2.0", REPOSITORY}
            for url in set(re.findall(r"https?://[^\s\"'<>)\\]+", text)) - marked - plain_text:
                self.assertIn(re.match(r"https?://([^/:]+)", url)[1], ALLOWED_HOSTS | {"www.w3.org"}, f"{path}: {url}")
            shown = page.text(" ") + " ".join(str(value) for n in page.walk() if n.tag != "script"
                                              for value in n.attrs.values())
            self.assertEqual(set(re.findall(r"[\w.+-]+@[\w-]+\.[a-z][\w.]*", shown)), {"hello@tryglint.dev"}, path)
            # Cloudflare would swap a bare address for a script that the policy blocks.
            address = '<a href="mailto:hello@tryglint.dev">hello@tryglint.dev</a>'
            self.assertIn(f"<!--email_off-->{address}<!--/email_off-->", text, path)
        for file in (SITE / ".next" / "static").rglob("*"):
            if file.is_file():
                data = file.read_bytes().lower()
                self.assertFalse(any(word in data for word in personal), f"{file.name} names something personal")

    # ----------------------------------------------------------------- the catalog of extensions

    def cards(self, page, group):
        """The extensions of a group of the catalog that are no packs, by where they lead."""
        parts = page.find_all(lambda n: n.attrs.get("data-group") == group)
        return {a.attrs["href"]: a for part in parts for a in part.find_all(lambda n: n.tag == "a" and "data-find" in n.attrs)}

    def packs(self, page, group):
        """The cards of the packs of a kind, in their order, by the pack's id."""
        parts = page.find_all(lambda n: n.attrs.get("data-group") == group)
        return {li.attrs["data-pack"]: li for part in parts for li in part.find_all(lambda n: "data-pack" in n.attrs)}

    def bar(self, page):
        """The kinds in the bar: where each leads, what it says, and whether it is this page."""
        return [(a.attrs["href"], a.text(), "aria-current" in a.attrs) for a in page.find(".x-kinds").find_all("a")]

    def beside(self, page):
        """What is offered beside the window of the first page."""
        return [a.text() for a in page.find(".x-kits").find_all("a")]

    def in_order(self, group, names):
        """The packs of a kind as the catalog lists them: the picked ones first, then by name."""
        first = [name for name in PICKED[group] if name in names]
        rest = sorted(set(names) - set(first), key=lambda name: self.sorted_by(names[name]))
        return first + rest

    def sorted_by(self, name):
        """A name as a reader looks for it: accents and case aside."""
        return unicodedata.normalize("NFKD", name).encode("ascii", "ignore").decode().casefold()

    def test_the_kinds(self):
        """Every kind that has something has its page, in both languages. The rest is a 404."""
        for lang in CATALOG_LANGS:
            home, t = prefix(lang) + CATALOG, CATALOG_TEXTS[lang]
            counts = {"themes": sum(map(len, THEME_PACKS.values())) + len(STAYS), "icons": len(ICON_PACKS), "connectors": 10, "languages": 4}
            for kind in (None, *KINDS):
                page = self.page(home + (f"{kind}/" if kind else ""))
                self.assertEqual(self.bar(page), [(home, t["all"], not kind)] + [
                    (f"{home}{name}/", f"{t[name]} {counts[name]}", name == kind) for name in KINDS], kind)
                if not kind:
                    continue
                self.assertEqual(page.find("h1").text(), t[f"heading_{kind}"])
                title, metas = page.head()
                self.assertEqual((title, metas["description"]), (t[f"title_{kind}"], t[f"description_{kind}"]))
            for kind in ("connectors", "languages"):
                page = self.page(f"{home}{kind}/")
                self.assertEqual([a.text() for a in self.cards(page, kind).values()],
                                 [a.text() for a in self.cards(self.page(home), kind).values()], "as on the first page")
                self.assertEqual(len(page.find_all(lambda n: "data-find" in n.attrs)), counts[kind], "and nothing else")
                self.assertIsNone(page.find(".x-win"))
            for path in ("nope/", "other/", "themes/nope/"):
                response = self.get(home + path)
                self.assertEqual((response.status, "no-store" in response.header("cache-control")), (404, True), path)

    def test_the_catalog(self):
        """The first page has the sets, a shelf of themes and one of icons, and every connector and language with its name,
        what it does, its logo and how it is signed in to."""
        connectors = [e["id"] for e in STORE["extensions"] if "mcpServers" in e["versions"][0]["manifest"]["contributes"]]
        others = [e["id"] for e in STORE["extensions"] if e["id"] not in connectors]
        self.assertEqual((len(connectors), len(others)), (10, 4))
        for lang in CATALOG_LANGS:
            page, t, home = self.page(prefix(lang) + CATALOG), CATALOG_TEXTS[lang], prefix(lang) + CATALOG
            self.assertEqual(self.beside(page), [each["name"] for each in PICKED["sets"]])
            self.assertEqual(page.find(".x-kits").find("h2").text(), t["sets_title"])
            window = t["window"].replace("{theme}", "Catppuccin Mocha").replace("{icons}", "Catppuccin Icons")
            self.assertEqual([(n.attrs["role"], n.attrs["aria-label"]) for n in page.find_all(".x-win")], [("img", window)])
            for group, count in (("themes", sum(map(len, THEME_PACKS.values())) + len(STAYS)), ("icons", len(ICON_PACKS))):
                self.assertEqual(list(self.packs(page, group)), PICKED[group][:6])
                [more] = page.find_all(lambda n: "data-more" in n.attrs and n.attrs["href"] == f"{home}{group}/")
                self.assertEqual(more.text(), t[f"all_{group}"].replace("{count}", str(count)))
            shown = {group: self.cards(page, group) for group in ("connectors", "languages", "other")}
            self.assertEqual(set(shown["connectors"]), {f"{home}{name}/" for name in connectors})
            self.assertEqual(set(shown["languages"]), {f"{home}{name}/" for name in others})
            self.assertEqual(shown["other"], {})
            listed = page.find_all(lambda n: "data-find" in n.attrs)
            self.assertEqual(len(listed), 14 + 6 + 6, "each once")
            for entry in STORE["extensions"]:
                manifest, own = entry["versions"][0]["manifest"], KNOWN[entry["id"]]
                card = {**shown["connectors"], **shown["languages"]}[f"{home}{entry['id']}/"]
                name, text = manifest["name"], manifest["description"]
                if lang == "ru":
                    name, text = own["ru"].get("name", name), own["ru"]["text"]
                self.assertEqual((card.find("b").text(), card.find("small").text()), (name, text))
                self.assertTrue(card.find_all("img"), f"{entry['id']} has a logo")
                self.assertEqual(card.find_all(lambda n: "lang" in n.attrs), [], "nothing is in another language")
                for ending in own.get("files", []):
                    self.assertIn(ending, card.find(".x-foot").text().split())
            badges = {href.split("/")[-2]: card.find(".badge").text() for href, card in shown["connectors"].items()}
            self.assertEqual(badges, {**dict.fromkeys(connectors, t["badge_oauth"]), "github": t["badge_token"],
                                      **dict.fromkeys(("context7", "playwright", "chrome-devtools"), t["badge_none"])})
            self.assertIn(t["owners"], page.text())
            self.assertEqual("⇧⌘X", page.find(".keys").text())
        self.assertEqual("Ctrl+Shift+X", self.page(CATALOG, system="windows").find(".keys").text())
        ids = json.loads((SITE / "content" / "language-ids.json").read_text(encoding="utf-8"))
        self.assertEqual(ids, syntax.language_ids(), "run build_assets.py assets")
        self.assertEqual(list(CATALOG_TEXTS["en"]), list(CATALOG_TEXTS["ru"]))
        for key, value in CATALOG_TEXTS["en"].items():
            # A number's forms are parted by |, two in English and three in Russian.
            self.assertEqual(value.count("|") * 2, CATALOG_TEXTS["ru"][key].count("|"), key)
            marks = r"</?(?:kbd|b|code)>|\{\w+\}"
            for form in CATALOG_TEXTS["ru"][key].split("|"):
                self.assertEqual(sorted(re.findall(marks, form)), sorted(re.findall(marks, value.split("|")[0])), key)
        # What is picked by hand names what there is.
        packs = {**THEME_PACKS, **ICON_PACKS}
        named = {*PICKED["themes"], *PICKED["icons"], *PICKED["pairs"], *PICKED["pairs"].values(),
                 *(each[part] for each in PICKED["sets"] for part in ("theme", "icons")), *(theme["instead"] for theme in THEMES if "instead" in theme)}
        self.assertEqual(named - set(packs), set())

    def test_the_lists_of_packs(self):
        """A card for each pack, in the order of the catalog: its name, its variants, a dot for each up to eight."""
        for lang in CATALOG_LANGS:
            home, t = prefix(lang) + CATALOG, CATALOG_TEXTS[lang]
            page = self.page(f"{home}themes/")
            cards = self.packs(page, "themes")
            names = {**{name: PACKS[name]["name"] for name in THEME_PACKS}, **{card: li.find("a").text() for card, li in cards.items() if card not in PACKS}}
            self.assertEqual(sorted(li.find("a").text() for card, li in cards.items() if card not in PACKS), sorted(theme["name"] for theme in STAYS))
            self.assertEqual(list(cards), self.in_order("themes", names))
            for name, themes in THEME_PACKS.items():
                card, light = cards[name], [str(int(theme["light"])) for theme in themes]
                with self.subTest(lang=lang, pack=name):
                    self.assertEqual((card.find("a").text(), card.find("a").attrs["href"]), (names[name], f"{home}{name}/"))
                    self.assertEqual(card.attrs["data-names"], "\n".join(theme["label"].removesuffix(" (Glint)") for theme in themes))
                    self.assertEqual(card.attrs["data-lights"], "".join(light))
                    self.assertNotIn("hidden", card.attrs)
                    dots = card.find(".dots")
                    if len(themes) == 1:
                        self.assertIsNone(dots)
                        self.assertEqual(card.find("small").text(), t["light_theme" if light == ["1"] else "dark_theme"])
                    else:
                        self.assertEqual(len(dots.find_all("i")), min(len(themes), DOTS))
                        self.assertEqual(dots.find("small").text(), f"+{len(themes) - DOTS}" if len(themes) > DOTS else "")
                        self.assertTrue(dots.attrs["aria-label"].startswith(f"{len(themes)} "))
            self.assertEqual(max(map(len, THEME_PACKS.values())), 24, "one has more than eight")
            for theme in STAYS:
                [card] = [li for card, li in cards.items() if card not in PACKS and li.find("a").text() == theme["name"]]
                self.assertEqual((card.find(".badge").text(), card.attrs["data-word"]), ("Open VSX", theme["search"]))
            page = self.page(f"{home}icons/")
            cards = self.packs(page, "icons")
            self.assertEqual(list(cards), self.in_order("icons", {name: PACKS[name]["name"] for name in ICON_PACKS}))
            for name, variants in ICON_PACKS.items():
                size = cards[name].find("small").text()
                self.assertEqual(int(size.split()[0]), len(variants) if len(variants) > 1 else variants[0]["count"], name)
                self.assertEqual(len(cards[name].find(".x-cells").find_all("i")), 18, name)
            # Beside the filters is how much there is.
            total = sum(map(len, THEME_PACKS.values())) + len(STAYS)
            for kind, said in (("themes", {"en": f"{total} themes in {len(THEME_PACKS) + len(STAYS)} packs", "ru": f"{total} тем в {len(THEME_PACKS) + len(STAYS)} наборах"}),
                               ("icons", {"en": f"{len(ICON_PACKS)} packs", "ru": f"{len(ICON_PACKS)} наборов"})):
                self.assertEqual(self.page(f"{home}{kind}/").find(lambda n: "data-listed" in n.attrs).text(), said[lang])
            # The window has the first set on, and beside it is where that stands in the list.
            for kind, name, place in (("themes", "Catppuccin", f"1 # {len(THEME_PACKS) + len(STAYS)}"), ("icons", "Catppuccin Icons", f"2 # {len(ICON_PACKS)}")):
                stage = self.page(f"{home}{kind}/").find(".x-stage")
                self.assertEqual(stage.find("h2").text(), name)
                self.assertEqual(stage.find(lambda n: "data-place" in n.attrs).text(), place.replace("#", t["place"].split()[1]))
                self.assertEqual(len(stage.find_all(lambda n: "data-chip" in n.attrs)), 4 if kind == "themes" else 1)
                self.assertEqual(stage.find("code").text(), "theme-catppuccin" if kind == "themes" else "icons-catppuccin")
            self.assertEqual(len(self.page(f"{home}icons/").find(".x-samples").find_all("i")), 30)

    def a_store(self, index=STORE, previews=None):
        """A store of a test's own, and a site that reads it."""
        store = FakeStore(index, previews)
        self.addCleanup(store.close)
        return store, self.server(store=store).port

    def test_the_open_vsx_themes_give_way(self):
        """A theme of Open VSX is there until the store's own can be tried on. No build stands between."""
        store, port = self.a_store()
        t = CATALOG_TEXTS["en"]
        everything = {theme["name"] for theme in THEMES}

        def tried(page):
            """The themes that can be tried on, by name."""
            return [li.find("a").text() for li in self.packs(page, "themes").values() if "data-bare" not in li.attrs]

        themes, page = Page(fetch(port, f"{CATALOG}themes/").text), Page(fetch(port, CATALOG).text)
        self.assertEqual(set(tried(themes)), everything)
        self.assertEqual([href for href, _, _ in self.bar(page)], [f"{CATALOG}{kind}" for kind in ("", "themes/", "connectors/", "languages/")])
        self.assertEqual(fetch(port, f"{CATALOG}icons/").status, 404)
        # No set is whole, so themes stand there, with Glint's own icons.
        self.assertEqual(page.find(".x-kits").find("h2").text(), t["tries_title"])
        self.assertEqual(self.beside(page), tried(themes)[:7])
        self.assertIn(t["own_icons"], page.find(".x-win").attrs["aria-label"])
        # The packs without their pictures: a letter for each, and nothing of the 24 is gone.
        store.index = copy.deepcopy(FULL_STORE)
        self.until("the packs", lambda: "/extensions/icons/" in fetch(port, "/sitemap.xml").text)
        for kind, packs in (("themes", THEME_PACKS), ("icons", ICON_PACKS)):
            page = Page(fetch(port, f"{CATALOG}{kind}/").text)
            bare = {name: li for name, li in self.packs(page, kind).items() if "data-bare" in li.attrs}
            self.assertEqual(set(bare), set(packs))
            self.assertEqual({li.find(".x-bare").text() for li in bare.values()}, {PACKS[name]["name"][0].upper() for name in packs})
            self.assertEqual(set(tried(page)), everything if kind == "themes" else set())
            self.assertEqual(len(page.find_all(".x-cells") + page.find_all(".x-code")), len(tried(page)), "nothing is invented")
        page = Page(fetch(port, f"{CATALOG}theme-flexoki/").text)
        self.assertEqual((page.find("h1").text(), page.find(".x-win")), ("Flexoki", None))
        # And with them.
        store.previews = copy.deepcopy(PREVIEWS)
        self.until("the pictures", lambda: "vsx_dracula" not in fetch(port, f"{CATALOG}themes/").text)
        page = Page(fetch(port, f"{CATALOG}themes/").text)
        still = [li.find("a").text() for name, li in self.packs(page, "themes").items() if name not in PACKS]
        self.assertEqual(set(still), {theme["name"] for theme in STAYS})
        self.assertEqual((len(still), len(tried(page))), (5, len(THEME_PACKS) + 5))
        self.assertEqual(self.beside(Page(fetch(port, CATALOG).text)), [each["name"] for each in PICKED["sets"]])

    def test_the_catalog_follows_the_store(self):
        """What is published or withdrawn is on the site with no new build, and its picture when that comes."""
        store, port = self.a_store(previews=PREVIEWS)
        index = copy.deepcopy(STORE)
        added = copy.deepcopy(next(e for e in index["extensions"] if e["id"] == "linear"))
        added["id"] = added["versions"][0]["manifest"]["id"] = "newcomer"
        added["versions"][0]["manifest"]["name"] = "Newcomer"
        pack = copy.deepcopy(next(e for e in FULL_STORE["extensions"] if e["id"] == "theme-nord"))
        pack["id"] = pack["versions"][0]["manifest"]["id"] = "theme-new"
        pack["versions"][0]["manifest"]["name"] = "New Colors"
        index["extensions"] += [added, pack]
        index["withdrawn"] = [{"id": "figma", "versions": ["*"], "reason": "A test.", "date": "2026-12-29"}]
        self.assertEqual((fetch(port, "/extensions/newcomer/").status, fetch(port, "/extensions/figma/").status), (404, 200))
        store.index = index
        self.until("the new index", lambda: "/extensions/newcomer/" in fetch(port, "/sitemap.xml").text)
        for lang in CATALOG_LANGS:
            home = prefix(lang) + CATALOG
            page = Page(fetch(port, home).text)
            cards = self.cards(page, "connectors")
            self.assertIn(f"{home}newcomer/", cards)
            self.assertNotIn(f"{home}figma/", cards)
            self.assertEqual(len(cards), 10)
            card = self.packs(Page(fetch(port, f"{home}themes/").text), "themes")["theme-new"]
            self.assertEqual((card.find(".x-bare").text(), card.find("a").text()), ("N", "New Colors"))
            response = fetch(port, f"{home}newcomer/")
            self.assertEqual((response.status, Page(response.text).find("h1").text()), (200, "Newcomer"))
            response = fetch(port, f"{home}figma/")
            page = Page(response.text)
            self.assertEqual((response.status, page.find("html").attrs["lang"]), (404, lang))
            self.assertIn(plain(strings(lang)["nf_heading"]), page.text())
        self.assertNotIn("/extensions/figma/", fetch(port, "/sitemap.xml").text)
        store.previews["extensions"]["theme-new"] = PREVIEWS["extensions"]["theme-nord"]
        self.until("its picture", lambda: "wear-theme-new" in fetch(port, "/extensions/themes/").text)
        self.assertIsNotNone(Page(fetch(port, "/extensions/theme-new/").text).find(".x-win"))
        # A file that goes bad, or away, takes no picture with it.
        for bad in ({**PREVIEWS, "format": 2}, None):
            store.previews, before = bad, store.asked.count("/previews.json")
            index["extensions"][-1]["versions"][0]["manifest"]["version"] = "1.0.1"
            self.until("another look at the file", lambda: fetch(port, CATALOG).status == 200 and store.asked.count("/previews.json") > before + 1)
            self.assertIn("wear-theme-new", fetch(port, "/extensions/themes/").text)

    def test_without_the_store(self):
        """With no index the pages say so, and list nothing."""
        store, port = self.a_store(None)
        for lang in CATALOG_LANGS:
            for path in (CATALOG, "/extensions/themes/", "/extensions/connectors/", "/extensions/figma/", "/extensions/nope/"):
                response = fetch(port, prefix(lang) + path)
                page = Page(response.text)
                self.assertEqual(response.status, 503, path)
                self.assertIn("no-store", response.header("cache-control"))
                self.assertIn(plain(CATALOG_TEXTS[lang]["unavailable"]), page.text())
                self.assertEqual(page.find_all(lambda n: "data-find" in n.attrs), [])
                self.assertNotIn("Dracula", response.text)
        self.assertNotIn("/extensions/", fetch(port, "/sitemap.xml").text)
        self.assertEqual(fetch(port, "/").status, 200, "the other pages do without it")
        # One signed with another key is no index.
        stranger = FakeStore()
        self.addCleanup(stranger.close)
        stranger.key = store.key
        self.assertEqual(fetch(self.server(self.source, store=stranger).port, CATALOG).status, 503)

    def test_an_unknown_extension(self):
        """One the site has no words, logo or category for is shown by what the store says, in English."""
        index = copy.deepcopy(STORE)
        entry = copy.deepcopy(index["extensions"][0])
        entry.update(id="zeta", byGlint=False, publisher={"name": "ada", "github": "ada"})
        entry["versions"][0]["manifest"].update(
            id="zeta", name="zeta <b>", description="Holograms & more.", glint="^0.9", keywords=["beam"],
            contributes={"holograms": [{"id": "z"}]})
        index["extensions"].append(entry)
        _, port = self.a_store(index)
        for lang in CATALOG_LANGS:
            t = CATALOG_TEXTS[lang]
            page = Page(fetch(port, prefix(lang) + CATALOG).text)
            [card] = self.cards(page, "other").values()
            self.assertEqual((card.find(".mk").text(), card.find("b").text(), card.find("small").text()),
                             ("Z", "zeta <b>", "Holograms & more."))
            self.assertEqual([href for href, _, _ in self.bar(page)][-1], f"{prefix(lang)}/extensions/languages/", "a shelf without an address")
            self.assertIn(t["other_lead"], page.find("#other").find("h2").text())
            foreign = [n.text() for n in card.find_all(lambda n: n.attrs.get("lang") == "en")]
            self.assertEqual(foreign, ["Holograms & more."] if lang == "ru" else [])
            page = Page(fetch(port, prefix(lang) + "/extensions/zeta/").text)
            self.assertEqual([li.text() for li in page.find(".x-may").find_all("li")], [t["may_more"]])
            self.assertEqual([n.text() for n in page.find(".lede").find_all(lambda n: n.attrs.get("lang") == "en")], foreign)
            self.assertEqual([dd.text() for dd in page.find(".facts").find_all("dd")][::2], ["ada", "^0.9"])
            self.assertIsNone(page.find(".x-tools"))

    def test_an_extensions_page(self):
        """How to install it, what it gives an agent, what it may do, and whose it is."""
        for path in EXTENSION_PAGES:
            lang, name = lang_of(path), path.split("/")[-2]
            t, page = CATALOG_TEXTS[lang], self.page(path)
            version = next(e for e in STORE["extensions"] if e["id"] == name)["versions"][0]
            manifest = version["manifest"]
            [server] = manifest["contributes"].get("mcpServers", [{}])
            sign_in, own = server.get("signIn", {}), KNOWN[name]["ru"]
            shown = own.get("name", manifest["name"]) if lang == "ru" else manifest["name"]
            with self.subTest(path=path):
                self.assertEqual(page.find("h1").text(), shown)
                self.assertEqual(page.find(".lede").text(), own["about"] if lang == "ru" else manifest["description"])
                steps = [li.text() for li in page.find(".numbered").find_all("li")]
                expected = [plain(t["step_open"]), plain(t["step_install"].replace("{id}", name))]
                if sign_in.get("oauth"):
                    expected.append(t["step_oauth"].replace("{name}", shown))
                elif sign_in:
                    expected.append(t["step_token"].replace("{token}", sign_in["token"]["label"]))
                self.assertEqual(steps, expected)
                tools = page.find(".x-tools")
                self.assertEqual([(li.find("code").text(), li.find("span").text()) for li in tools.find_all("li")] if tools else [],
                                 [(tool["name"], own["tools"][tool["name"]] if lang == "ru" else tool["description"])
                                  for tool in server.get("tools", [])])
                self.assertEqual(page.find("main").find_all(lambda n: n.attrs.get("lang") == "en" and "small" != n.tag), [])
                facts = [dd.text() for dd in page.find(".facts").find_all("dd")]
                self.assertEqual(facts[0], "Glint")
                self.assertTrue(facts[1].startswith(manifest["version"]) and version["published"][:4] in facts[1], facts[1])
                needs = ["Node.js"] if "npx" in server.get("local", {}) else []
                self.assertEqual(facts[2:], [t["fact_newer"].replace("{version}", manifest["glint"][2:]), *needs, manifest["license"]])
                self.assertEqual(bool(needs), name in ("playwright", "chrome-devtools"))
                panel = page.find(".x-panel")
                self.assertIn(manifest["description"], panel.text())
                self.assertEqual(panel.attrs["aria-label"], t["panel_label"].replace("{name}", manifest["name"]))
                others = [a.attrs["href"] for a in page.find_all(".x-item")]
                category = "connectors" if server else "languages"
                self.assertEqual(len(others), 4 if server else 3)
                self.assertNotIn(path, others)
                self.assertLessEqual(set(others), set(self.cards(self.page(prefix(lang) + CATALOG), category)))
        may = {name: [li.text() for li in self.page(path).find(".x-may").find_all("li")]
               for name, path in (("figma", "/extensions/figma/"), ("typescript", "/ru/extensions/typescript/"))}
        self.assertEqual(may["figma"], ["Connects your agents to mcp.figma.com",
                                        "Signs in through Glint (OAuth), once for every agent."])
        self.assertEqual(may["typescript"][0],
                         "Скачивает typescript-darwin-arm64 7.0.2 (9,3 МБ) с registry.npmjs.org и проверяет по SHA-512")
        # The keys and the downloads are those of the visitor's system.
        page = self.page("/extensions/ruff/", system="windows")
        self.assertIn("Ctrl+Shift+X", page.find(".numbered").text())
        self.assertEqual(page.find(".x-may").find("li").text(),
                         "Downloads ruff-x86_64-pc-windows-msvc.zip 0.17.6 (10.3 MB) from github.com, SHA-256 checked")
        self.assertIn("Windows (x86-64)", page.find("main").text())

    def test_a_packs_page(self):
        """A pack of themes or icons: the window that wears it, a card for each variant, how to install it, whose it is and
        what is like it."""
        for path in PACK_PAGES:
            lang, name = lang_of(path), path.split("/")[-2]
            page, t, home = self.page(path), CATALOG_TEXTS[lang], prefix(lang) + CATALOG
            says, themes, variants = PACKS[name], THEME_PACKS.get(name), THEME_PACKS.get(name) or ICON_PACKS[name]
            kind, first = "themes" if themes else "icons", variants[0]["label"].removesuffix(" (Glint)")
            with self.subTest(path=path):
                self.assertEqual([(a.attrs["href"], a.text()) for a in page.find(".x-path").find_all("a")],
                                 [(home, t["nav"]), (f"{home}{kind}/", t[kind])])
                self.assertEqual((page.find("h1").text(), page.find(".x-path").find("span").text()), (says["name"], says["name"]))
                line = page.find(".lede").text()
                if themes and len(themes) == 1:
                    self.assertEqual(line, t["pack_themes_light" if themes[0]["light"] else "pack_themes_one"])
                else:
                    many, said = (len(variants), "pack_themes" if themes else "pack_icon_sets") if len(variants) > 1 else (variants[0]["count"], "pack_icons")
                    self.assertIn(line, [form.replace("{count}", str(many)) for form in t[said].split("|")])
                title, metas = page.head()
                self.assertEqual(title, t[f"pack_title_{kind}"].replace("{name}", says["name"]))
                self.assertIn(line, metas["description"])
                [window] = page.find_all(".x-win")
                self.assertIn(first if themes or len(variants) > 1 else says["name"], window.attrs["aria-label"])
                # It wears the pack's first variant: the last of its sheets that has a place for it.
                sheets = [n.attrs["href"] for n in page.find("head").find_all(lambda n: n.attrs.get("rel") == "stylesheet") if "/a/wear/" in n.attrs["href"]]
                self.assertIn(f"{name}.0.css", {sheet.split("/")[-1] for sheet in sheets})
                tries = page.find_all(lambda n: "data-try" in n.attrs)
                cards = [card for card in page.find_all(".x-pack") if card.find("button")]
                self.assertEqual([(card.find("b").text(), card.find("button").attrs["aria-pressed"]) for card in cards],
                                 [(each["label"].removesuffix(" (Glint)"), "true" if not n else "false") for n, each in enumerate(variants)])
                self.assertTrue(all("scripted" in each.classes() for each in tries), "a button needs a script")
                self.assertEqual([li.text() for li in page.find(".numbered").find_all("li")],
                                 [plain(t["step_open"]), plain(t["step_install"].replace("{id}", name)), plain(t["step_theme" if themes else "step_icons"])])
                facts = [dd.text() for dd in page.find(".facts").find_all("dd")]
                self.assertTrue(facts[1].startswith("1.0.0") and "2026" in facts[1], facts[1])
                self.assertEqual([facts[0], *facts[2:]], ["Glint", t["fact_newer"].replace("{version}", "0.5.0"), says["license"],
                                                          t["fact_colors" if themes else "fact_pictures"]])
                self.assertIn(says["description"], page.text())
                like = [a.attrs["href"].split("/")[-2] for card in page.find_all(".x-pack") for a in card.find_all("a")]
                order = [pack for pack in self.packs(self.page(f"{home}{kind}/"), kind) if pack in PACKS]
                self.assertEqual(like, self.nearest(name) if themes else order[order.index(name) + 1:][:3])
                self.assertEqual(page.find_all(lambda n: "data-find" in n.attrs), [], "nothing to search here")

    def nearest(self, name):
        """The three packs with the theme nearest to the first one of `name`, by the editor's ground, three times as
        heavy, and its keywords, strings and functions."""
        def far(one, other):
            total = 0
            for color, weight in (("editor", 3), ("keyword", 1), ("string", 1), ("function", 1)):
                at = PREVIEWS["colors"].index(color) * 6
                (a, b) = ([int(theme["colors"][at + i:at + i + 2], 16) for i in (0, 2, 4)] for theme in (one, other))
                total += weight * math.dist(a, b)
            return total
        return sorted((pack for pack in THEME_PACKS if pack != name),
                      key=lambda pack: min(far(THEME_PACKS[name][0], theme) for theme in THEME_PACKS[pack]))[:3]

    # ----------------------------------------------------------------- fonts, weight and motion in the CSS

    def test_a_glyph_for_every_character(self):
        """No letter of the site falls back to another font."""
        from fontTools.ttLib import TTFont

        def missing(face, text):
            return sorted({c for c in text if ord(c) > 32 and ord(c) not in glyphs[face]
                           and not any(low <= ord(c) <= high for low, high in SYSTEM_SCRIPTS)})

        glyphs = {file.name: set(TTFont(file).getBestCmap()) for file in (SITE / "app" / "fonts").glob("*.woff2")}
        self.assertEqual(sorted(glyphs), sorted(face for face, _, _, _ in fonts.FONTS))
        content = "".join(file.read_text(encoding="utf-8") for file in (SITE / "content").rglob("*.json"))
        for face in ("jetbrains-mono-400.woff2", "jetbrains-mono-500.woff2", "inter.woff2"):
            self.assertEqual(missing(face, content), [], face)
        # Russian has a cut of the serif with its letters. Every other language sets its Latin in the cut
        # without them. The italic carries only what is set in it (assets/fonts.py, italic_unicodes).
        for path in ALL_PAGES:
            page = self.page(path)
            face = "glint-serif-cyrillic.woff2" if lang_of(path) == "ru" else "glint-serif-latin.woff2"
            serif = [n for name in (".serif", ".lead", ".sub", ".title") for n in page.find_all(name)]
            self.assertTrue(serif, path)
            self.assertEqual(missing(face, "".join(n.text() for n in serif)), [], path)
            italic = "".join(em.text() for n in serif for em in n.find_all("em"))
            self.assertEqual(missing("glint-serif-italic.woff2", italic), [], path)
            self.assertEqual(bool(italic), base_of(path) == "/", path)

    def test_changed_fonts_drop_a_reserved_name(self):
        """Our cuts are modified fonts, and the OFL keeps a reserved name for the original."""
        from fontTools.ttLib import TTFont

        for path in (SITE / "app" / "fonts").glob("*.woff2"):
            names = {n.nameID: str(n) for n in TTFont(path)["name"].names}
            for reserved in re.findall(r'Reserved Font Name "([^"]+)"', names[0]):
                for name_id in (1, 3, 4, 6):
                    self.assertNotIn(reserved.lower(), names[name_id].lower(), path.name)

    def test_weights_stay_small(self):
        """The HTML and CSS of every page, the fonts and the pictures stay within their budgets."""
        for path in ALL_PAGES + ["/nope/"]:
            response = self.get(path)
            # The changelog page grows with every release, so it has no HTML budget (the
            # owner removed it on 2026-12-18).
            if not path.endswith("/changelog/"):
                # Each system's visitor gets other buttons, keys and commands.
                for system in ("mac", "windows", "linux", "iphone"):
                    self.assertLessEqual(len(gzip.compress(self.get(path, system=system).body, 9)), 40_000,
                                         f"{path}: HTML for {system}")
            page = Page(response.text)
            sheets = {link.attrs["href"]: len(gzip.compress(self.get(link.attrs["href"]).body, 9))
                      for link in page.find_all(lambda n: n.attrs.get("rel") == "stylesheet")}
            worn = sum(size for href, size in sheets.items() if href.startswith("/a/wear/"))
            self.assertGreater(len(sheets), 1 if worn else 0)
            # The pages with a window have its rules too, and beside them the colors of what is tried on.
            self.assertLessEqual(sum(sheets.values()) - worn, 14_000 if page.find(".x-win") else 12_000, f"{path}: CSS")
            self.assertLessEqual(worn, 9_000, f"{path}: the colors")
        [table] = {re.search(r"/a/wear/[0-9a-f]{12}\.json", self.get(CATALOG).text)[0]}
        self.assertLessEqual(len(gzip.compress(self.get(table).body, 9)), 30_000, "the colors for the script")
        self.assertLess(sum(file.stat().st_size for file in (SITE / "app" / "fonts").glob("*.woff2")), 120_000, "fonts")
        pictures = [file.stat().st_size for file in (SITE / ".next" / "static").rglob("*")
                    if file.suffix in (".webp", ".avif", ".png", ".svg", ".jpg")]
        self.assertTrue(pictures)
        self.assertLess(max(pictures), 400_000)

    def test_motion_waits_for_no_preference(self):
        """Nothing moves by itself for a visitor who asked for less motion, and what a press changes
        takes 150 ms at most."""
        moves = re.compile(r"animation(-[a-z]+)?|[a-z-]*timeline[a-z-]*|scroll-behavior")
        sheets = list((SITE / ".next" / "static").rglob("*.css"))
        self.assertTrue(sheets)
        for sheet in sheets:
            for around, name, value in declarations(sheet.read_text(encoding="utf-8")):
                where = f"{sheet.name}: {name}: {value}"
                if moves.fullmatch(name):
                    self.assertRegex(around, r"prefers-reduced-motion:\s*no-preference", where)
                if name in ("transition", "transition-duration"):
                    for number, unit in re.findall(r"(\d*\.?\d+)(ms|s)\b", value):
                        self.assertLessEqual(float(number) * (1000 if unit == "s" else 1), 150, where)

    def test_has_names_what_it_changes(self):
        """Chromium keeps one list of all that the page's `:has()` rules can change. A bare tag at
        the end of such a rule puts every one of its elements there: a hover anywhere restyled 560
        of them."""
        for sheet in (SITE / "app").glob("*.css"):
            css = re.sub(r"/\*.*?\*/", "", sheet.read_text(encoding="utf-8"), flags=re.S)
            for rule in re.findall(r"([^{};]*:has\([^{};]*)\{", css):
                for selector in re.split(r",(?![^()]*\))", rule):
                    changed = re.split(r"[\s>~+]+", selector.strip())[-1]
                    if ":has(" in selector:
                        self.assertNotRegex(changed, r"^[a-z][a-z0-9]*(::?[a-z-]+)*$", (sheet.name, selector))


if __name__ == "__main__":
    unittest.main()
