#!/usr/bin/env python3
"""The pages of tryglint.dev as a browser draws them, at rest:

    python3 site/test/test_site.py look          # or one test: python3 site/test/test_look.py Look.test_one_scale
"""

import gzip
import json
import re
import struct
import time
import unittest
import urllib.parse
from statistics import median

from harness import (
    CATALOG, CATALOG_LANGS, CATALOG_PAGES, CATALOG_TEXTS, FULL_STORE, GUIDE_PAGES, HANG_GUARD, HELPERS, ICON_PACKS, KIND_PAGES, LANGS, PACK_PAGES, PAGES,
    PICKED, PREVIEWS, REPOSITORY, SITE, STAYS, THEME_PACKS, THEMES, UA, FakeStore, Page, SiteTest, prefix, strings,
)

# One page of each kind.
KINDS = [*PAGES, "/compare/cursor/", CATALOG, "/extensions/themes/", "/ru/extensions/icons/", "/ru/extensions/connectors/", "/extensions/figma/",
         "/ru/extensions/ruff/", "/extensions/theme-ascii-colors/", "/ru/extensions/icons-intellij/"]
# The extensions' pages with the longest words, names and lists, in both languages. The others are the same page.
LONG = [prefix(lang) + f"/extensions/{name}/" for lang in CATALOG_LANGS for name in ("chrome-devtools", "typescript")]
# The three tasks of the examples: the file, the branch, the agent, and a line of the change.
TASKS = {
    "glide": ("element.rs", "caret-glide", "Claude Code", "let t = caret.glide.progress(now);"),
    "wrap": ("wrap.rs", "word-wrap", "Codex", "assert_eq!(rows.len(), 2);"),
    "config": ("config.rs", "config-loader", "Cursor", "pub fn load(path: &Path) -> io::Result<Self> {"),
}


def shades(part, name):
    """What a pick of "Make it yours" sets: `a600` → `#009966`, `r-card` → `18px` …, from the sheet that is made
    of glint-theme's palette and styles."""
    css = (SITE / "app" / "look.css").read_text(encoding="utf-8")
    rule = re.search(rf'\.page\[data-{part}="{name}"\][^{{]*{{([^}}]*)}}', css).group(1)
    return dict(re.findall(r"--([a-z0-9-]+):([^;]+)", rule))


def rgb(color):
    """A color of the sheets in the browser's words."""
    return "rgb({}, {}, {})".format(*bytes.fromhex(color[1:]))


def ground(appearance, gray):
    return rgb(shades("gray", gray)["g50" if appearance == "light" else "g950"])


class Look(SiteTest):

    # ----------------------------------------------------------------- the menu

    def test_the_menus_open_and_close(self):
        """They open by keyboard, also without scripts, and their lists stay on the screen. With scripts Escape or a
        click elsewhere closes them, and another language keeps the visitor's place on the page."""
        on_screen = """(selector => seen(selector).length > 0 && seen(selector).every(el => {
            const box = el.getBoundingClientRect();
            return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight;
        }))"""
        opened = "seen('.nav details[open]').map(el => el.className)"
        with self.chrome() as browser:
            # The narrowest and the widest screen that have the menu of sections.
            for path, width, scripts in (("/ru/", 320, False), ("/ar/", 880, True)):
                with self.subTest(path=path):
                    tab = self.open(browser, path + "#install-linux", scripts, width=width, height=600)
                    self.assertTrue(tab.eval("one('.sections summary svg').getBoundingClientRect().width > 0"))
                    tab.eval("one('.sections summary').focus()")
                    tab.press("Enter")
                    tab.press("Tab")
                    self.assertTrue(tab.eval("document.activeElement.matches('.sections a:first-child')"))
                    self.assertEqual(tab.eval("seen('.sections a').map(a => a.getAttribute('href'))"),
                                     ["#features", *([path + "extensions/"] if path in ("/", "/ru/") else []),
                                  path + "changelog/", path + "install/", REPOSITORY])
                    self.assertTrue(tab.eval(on_screen + "('.sections a')"))
                    tab.click(".lang summary")
                    self.assertEqual(tab.eval(opened), ["lang"], "one list at a time")
                    self.assertTrue(tab.eval(on_screen + "('.lang ul')"))
                    if scripts:
                        self.assertTrue(tab.eval("seen('.lang a').every(a => a.hash === '#install-linux')"))
                        tab.press("Tab")
                        tab.press("Escape")
                        self.assertEqual(tab.eval(opened), [])
                        self.assertTrue(tab.eval("document.activeElement.matches('.lang summary')"))
                        tab.click(".sections summary")
                        self.assertEqual(tab.eval(opened), ["sections"])
                        tab.click(".fine")
                        self.assertEqual(tab.eval(opened), [], "a click elsewhere")

    def test_the_menus_download_button(self):
        """On a phone it is one word, and a reader hears the whole name. The notice that a download is not signed
        stays on the screen."""
        with self.chrome() as browser:
            for system, path, width, word, name in (
                ("windows", "/ru/numbers/", 320, "Скачать", "Скачать для Windows"),
                ("linux", "/ru/", 320, "Установить", "Установить на Linux"),
                ("iphone", "/ru/", 390, "Скачать", "Скачать Glint"),
                ("mac", "/changelog/", 430, "Download", "Download for macOS"),
                ("windows", "/changelog/", 1280, "Download for Windows", "Download for Windows"),
            ):
                with self.subTest(system=system, width=width):
                    tab = self.open(browser, path, width=width, user_agent=UA[system])
                    said, label, whole, notice = tab.eval("""(() => {
                        const link = one('.navpill .pill'), box = link.getBoundingClientRect();
                        const notice = one('#menu-warning')?.getBoundingClientRect();
                        return [link.innerText.trim(), link.ariaLabel,
                            box.left >= 0 && box.right <= innerWidth && link.scrollWidth <= link.clientWidth,
                            notice && notice.height >= 16 && notice.left >= 0 && notice.right <= innerWidth];
                    })()""")
                    self.assertEqual((said, label, whole), (word, name, True))
                    if path != "/ru/":  # The landing page says it under its own button.
                        self.assertTrue(notice)

    # ----------------------------------------------------------------- what is read

    def test_colors_read(self):
        """Every word on every kind of page has a contrast of 4.5:1 with what is behind it, in light and in dark."""
        measure = """(() => {
            const pixel = document.createElement('canvas').getContext('2d', {willReadFrequently: true});
            const paint = color => { pixel.fillStyle = color; pixel.fillRect(0, 0, 1, 1); };
            const light = () => {
                const [r, g, b] = [...pixel.getImageData(0, 0, 1, 1).data].map(c => c / 255)
                    .map(c => c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4);
                return .2126 * r + .7152 * g + .0722 * b + .05;
            };
            // Not the words for readers alone, nor the cards of the drawn board that cannot be picked: they are faded.
            // Nor the window and the cards of the catalog: their colors are the themes' authors'.
            const words = [...document.querySelectorAll('body *')].filter(el => el.checkVisibility()
                && !el.closest('script, .vh, .card:not(.pick), .x-code, .x-win, .x-samples')
                && [...el.childNodes].some(node => node.nodeType === Node.TEXT_NODE && node.data.trim()));
            const poor = words.flatMap(el => {
                const around = [];
                for (let node = el; node; node = node.parentElement) around.unshift(getComputedStyle(node));
                for (const {backgroundColor} of around) paint(backgroundColor);
                const behind = light();
                pixel.globalAlpha = around.reduce((all, {opacity}) => all * opacity, 1);
                paint(getComputedStyle(el).color);
                pixel.globalAlpha = 1;
                const ratio = Math.max(light() / behind, behind / light());
                return ratio < 4.5 ? [`${el.tagName} ${el.className} ${el.textContent.trim()}: ${ratio}`] : [];
            });
            return [words.length, poor];
        })()"""
        with self.chrome() as browser:
            for scheme in ("light", "dark"):
                for path in [*KINDS, "/nope/"]:
                    count, poor = self.open(browser, path, scheme=scheme).eval(measure)
                    self.assertGreater(count, 15, path)
                    self.assertEqual(poor, [], f"{path} in {scheme}")

    def test_font_swap_geometry(self):
        """A font that comes late does not move the text of a phone's page: the stand-ins have its measures."""
        # A stand-in whose local font this machine lacks is an error on every load, so it does not count.
        failed = "[...document.fonts].some(f => f.status === 'error' && !f.family.includes('fallback'))"
        with self.chrome() as browser:
            for path, font, selector, width in (
                ("/numbers/", "inter", ".measures", 390),
                ("/numbers/", "glint_serif_latin", ".measures", 320),
                ("/ru/changelog/", "glint_serif_cyrillic", ".ver", 390),
                ("/fr/changelog/", "glint_serif_latin", ".ver", 390),
                ("/pt/changelog/", "glint_serif_latin", ".ver", 412),
            ):
                with self.subTest(path=path, font=font):
                    tops = []
                    for blocked in ([f"*/{font}.*.woff2"], []):
                        tab = browser.tab(width=width, height=844, user_agent=UA["android"], javascript=False)
                        tab.send("Network.setBlockedURLs", urls=blocked)
                        tab.go(self.origin + path, settle=0)
                        tops.append(tab.eval(f"""document.fonts.ready.then(() =>
                            document.querySelector('{selector}').getBoundingClientRect().top)""", wait=True))
                        self.assertEqual(tab.eval(failed), bool(blocked))
                    self.assertAlmostEqual(*tops, delta=2)

    def test_only_two_lines_are_italic(self):
        """The italic face has the letters of the headline's second line and of the keystroke's time, so nothing else
        in the serif is set in it. A script without an italic stays upright: a slanted copy reads as an error."""
        slanted = """[...document.querySelectorAll('.serif-scope *')].filter(el => {
            const {fontFamily, fontStyle} = getComputedStyle(el);
            return fontFamily.startsWith('headings') && fontStyle !== 'normal'
                && [...el.childNodes].some(node => node.nodeType === Node.TEXT_NODE && node.data.trim());
        }).map(el => el.parentElement.className)"""
        with self.chrome() as browser:
            for lang in LANGS:
                italic = [] if lang in ("ar", "bn", "hi", "zh") else ["h1 serif", "serif"]
                self.assertEqual(self.open(browser, prefix(lang) + "/").eval(slanted), italic, lang)
            for path in KINDS[1:]:
                self.assertEqual(self.open(browser, path).eval(slanted), [], path)

    def test_one_scale(self):
        """Every size of text and every space is on the design's scale, and chips and badges have one height."""
        measure = """(() => {
            const sizes = [12, 13, 14, 16, 18, 20, 24, 30, 32, 40, 46, 48, 64, 88];
            const spaces = [0, 4, 8, 12, 16, 20, 24, 32, 48, 72, 96, 144];
            const heights = {'.chip, .chips > li, .src > span, .opt, .copy': 32, '.badge, .state': 24};
            const off = [];
            for (const el of document.querySelectorAll('body *')) {
                if (el.closest('[data-picture], script, svg')) continue;
                const on = (scale, name, value) => {
                    const size = parseFloat(value);
                    if (!/^[\\d.-]+(px)?$/.test(value) || !scale.includes(Math.round(size * 100) / 100))
                        off.push(`${el.tagName} ${el.className}: ${name} ${value}`);
                };
                const drawn = getComputedStyle(el), asked = el.computedStyleMap();
                on(sizes, 'font-size', drawn.fontSize);
                for (const box of ['padding', 'margin']) for (const side of ['top', 'right', 'bottom', 'left']) {
                    const value = String(asked.get(`${box}-${side}`));
                    if (value !== 'auto') on(spaces, `${box}-${side}`, value);
                }
                for (const gap of ['rowGap', 'columnGap']) if (drawn[gap] !== 'normal') on(spaces, gap, drawn[gap]);
                for (const [names, height] of Object.entries(heights))
                    if (el.matches(names) && el.getClientRects().length)
                        on([height], 'height', String(Math.round(el.getBoundingClientRect().height * 10) / 10));
            }
            return off;
        })()"""
        with self.chrome() as browser:
            for width in (1440, 390):
                for path in [*PAGES, *GUIDE_PAGES, *CATALOG_PAGES, *KIND_PAGES, *PACK_PAGES, "/extensions/figma/", "/ru/extensions/ruff/"]:
                    off = self.open(browser, path, width=width).eval(measure)
                    self.assertEqual(off[:20], [], f"{path} at {width} px: {len(off)} off the scale")

    def test_one_set_of_parts(self):
        """A part that several pages have, as app/parts.css and app/window.css draw it, looks the same on each of them:
        on a large screen, on a phone and in another picked style. On the landing page's band the colors are the other
        appearance's, and the rest is the same. The landing page is the model: it has each part but what only a page inside needs."""
        text = ["fontFamily", "fontSize", "fontWeight", "lineHeight", "letterSpacing", "color"]
        frame = ["borderTopWidth", "borderTopStyle", "borderTopColor", "borderTopLeftRadius", "backgroundColor", "boxShadow"]
        room = ["height", "paddingLeft", "paddingRight"]
        rows = ["paddingTop", "paddingBottom", "paddingInlineStart", "borderTopWidth", "borderTopColor"]
        picked = ":is([aria-current], [aria-pressed=true], :has(:checked))"
        parts = {
            ".title": text, ".lede": text, ".sub": text, ".lead": text, ".label": text, ".note": ["fontSize", "color"], ".figl": text,
            ".figl > b": text, ".numbered > li": rows, ".dashed > li": rows, ".facts .label": text, "kbd": ["fontFamily", "fontSize", *frame, "paddingLeft"],
            ".pill:not(.line, .sm, .xs)": [*text, *frame, *room], ".pill.sm:not(.line)": [*text, *frame, *room],
            ".pill.xs": [*text, *frame, *room], ".seg": [*frame, "height", "paddingLeft"],
            f".seg > {picked}": ["fontSize", *frame, *room], f".seg > :not({picked})": ["fontSize", *frame, *room],
            ":is(.chip, .opt):not([aria-pressed=true], :has(:checked))": ["fontSize", *frame, "height", "paddingRight"],
            ":is(.chip, .opt):is([aria-pressed=true], :has(:checked))": ["fontSize", *frame, "height", "paddingRight"],
            ".chips > li": ["fontSize", *frame, "height", "paddingRight"],
            ".badge:not(.latest)": [*text, *frame, *room], ".box": frame, ".box.pad": ["paddingTop", "paddingLeft"],
            ".mk": [*frame, "height", "width"], ".cmd": [*text, *frame, "paddingLeft"], ".download-warning": [*text, "marginTop"],
            ".win": ["borderTopWidth", "borderTopLeftRadius", "boxShadow", "fontFamily"], ".win > .w-title": ["height"],
        }
        inside = {".title", ".facts .label", ".badge:not(.latest)"}
        # What a page has of its own: the hero's glow, the drawn keys, the field without a logo, the logo beside a title and
        # the one in a picture, the name over the window, which has one line, the marked chip, and on a phone the menu and
        # the row under the window, which are narrow.
        own = [".stage .win", "[data-picture] *:not(.w-title)", ".mk.dash", ".head .mk", "[data-name]", ".hot"]
        phone = [".navpill *", ".x-below", ".x-below *"]
        measure = """((parts, own) => Object.fromEntries(Object.entries(parts).map(([part, names]) => {
            const drawn = (els, names) => [...new Set(els.map(el => {
                const style = getComputedStyle(el);
                return names.map(name => `${name}: ${style[name]}`).join('; ');
            }))];
            const all = seen(part).filter(el => !el.matches(own));
            return [part, [drawn(all, names.filter(name => !/color/i.test(name))), drawn(all.filter(el => !el.closest('.band')), names)]];
        })))"""
        with self.chrome() as browser:
            for width, look in ((1440, None), (390, None), (1440, "light.violet.slate.lyra")):
                found = {part: ({}, {}) for part in parts}
                without = ", ".join([*own, *phone] if width < 600 else own)
                for path in [*KINDS, "/nope/"]:
                    # A variant to pick needs a script, and a warning before a download has a Mac or Windows.
                    tab = self.open(browser, path, scripts="/themes/" in path, width=width, user_agent=UA["mac"],
                                    cookies={"glint-look": look} if look else {})
                    for part, both in tab.eval(f"{measure}({json.dumps(parts)}, {json.dumps(without)})").items():
                        for drawn, at in zip(both, found[part]):
                            for one in drawn:
                                at.setdefault(one, []).append(path)
                    tab.leave()
                for part, both in found.items():
                    with self.subTest(part=part, width=width, look=look):
                        for drawn in both:
                            self.assertLessEqual(len(drawn), 1, json.dumps(drawn, indent=1))
                        if width > 600:
                            [pages] = both[0].values()
                            self.assertGreater(len(pages), 1, "only here")
                            self.assertEqual("/" in pages, part not in inside)

    # ----------------------------------------------------------------- how wide

    def test_fluid_page(self):
        """The landing page keeps its margins at every width and does not scroll sideways or grow past its length. A
        large screen makes the examples larger, and a chat always fits it."""
        lines = {}
        with self.chrome() as browser:
            for width, height, margin, path in ((390, 844, 16, "/"), (768, 1024, 32, "/ru/"), (1440, 900, 48, "/"),
                                                (1920, 1080, 48, "/ru/"), (2560, 1440, 48, "/ru/")):
                with self.subTest(width=width):
                    system = "iphone" if width == 390 else "mac"
                    tab = self.open(browser, path, width=width, height=height, user_agent=UA[system])
                    margins, scroll, sizes = tab.eval("""(() => {
                        const box = selector => one(selector).getBoundingClientRect();
                        const parts = ['.stage .win', '.agents2', '.showcase', '.look', '.bento', '.band .spec',
                            '.foot-row'];
                        const text = document.createRange();
                        text.selectNodeContents(one('.twocol .demo .mini'));
                        return [parts.flatMap(part => [box(part).left, innerWidth - box(part).right]),
                            document.documentElement.scrollWidth,
                            [box('.stage .cl'), text.getBoundingClientRect(), box('.agents2 .frame'),
                                box('.stage .cap-wide b'), box('.agents2 .figl b')].map(({height}) => height)];
                    })()""")
                    self.assertEqual(set(margins), {margin})
                    self.assertEqual(scroll, width)
                    if width >= 1440:
                        *lines[width], chat, first, second = sizes
                        self.assertLess(chat, height)
                        self.assertEqual(first, second, "every figure's label has one size")
            # The length of the page, which has other buttons and words for each system.
            for width, height, longest in ((1440, 900, 11_500), (390, 844, 16_000)):
                for system in ("mac", "windows", "linux", "iphone", "android"):
                    with self.subTest(width=width, system=system):
                        tab = self.open(browser, "/", scripts=False, width=width, height=height, user_agent=UA[system])
                        self.assertLess(tab.eval("document.documentElement.scrollHeight"), longest)
                        tab.close()
        for wide in (1920, 2560):
            self.assertGreater(lines[wide][0], lines[1440][0], "the code")
        self.assertGreater(lines[2560][1], lines[1440][1], "the settings")

    def test_nothing_is_cut_on_narrow_screens(self):
        """No row of an example is cut, no page scrolls sideways, and the completion list stays under its line."""
        rows, board = ".row, .status, .w-title", ".tabs, .card, .chipt, .perm, .role"
        with self.chrome() as browser:
            # 881 is the narrowest screen whose menu shows its links, and the Russian menu is the widest.
            for width, path, parts in ((320, "/ru/", f"{rows}, {board}"), (360, "/ru/", rows),
                                       (390, "/ru/", f"{rows}, {board}"), (561, "/ru/", rows), (640, "/ru/", rows),
                                       (820, "/ru/", f"{rows}, {board}"), (881, "/ru/", rows), (1440, "/", board)):
                with self.subTest(width=width):
                    tab = self.open(browser, path, width=width, user_agent=UA["windows"])
                    for task in TASKS:
                        tab.click(f"label:has(#work-{task})")
                        self.assertEqual(tab.eval(f"""seen('.demo :is({parts})')
                            .filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.innerText)"""), [], task)
                        self.assertEqual(tab.eval("""seen('.board .card .chipt').filter(el =>
                            el.getBoundingClientRect().right > el.closest('.card').getBoundingClientRect().right)
                            .map(el => el.innerText)"""), [], f"{task}: a pill over the edge of its card")
                    self.assertEqual(tab.eval("""seen('.lk *').filter(el =>
                        el.getBoundingClientRect().right > innerWidth).map(el => el.className)"""), [])
                    gap, menu, languages, choices, numbers, sections = tab.eval("""(() => {
                        const box = selector => one(selector).getBoundingClientRect();
                        return [box('.language .alt-completion').top - box('.language .caret').bottom,
                            box('.navpill').width, box('.lang').height, box('.seg:has(#pop-search)').right,
                            seen('.git .added .ln').map(el => el.offsetHeight),
                            seen('.navpill .l').map(el => el.offsetHeight)];
                    })()""")
                    self.assertGreaterEqual(gap, 0)
                    self.assertLessEqual(max(menu, choices), width)
                    self.assertEqual(bool(sections), width > 880, "the menu shows its links")
                    self.assertLess(max(languages, *numbers, *sections), 30, "one line each")
            for width in (320, 390, 600, 768, 1024, 1440, 1920):
                # The catalog lays itself out anew at each of these widths, the other pages at the ends.
                others = [*PAGES[1:], *GUIDE_PAGES, *(LONG if width == 320 else [])] if width in (320, 1920) else []
                for path in [*others, *CATALOG_PAGES, *KIND_PAGES, *PACK_PAGES]:
                    tab = self.open(browser, path, width=width)
                    wide, kinds, out, pictures = tab.eval("""[
                        document.documentElement.scrollWidth,
                        seen('.x-kinds').every(el => el.scrollWidth <= el.clientWidth),
                        [...document.querySelectorAll('main *')].filter(el => el.getClientRects().length
                            && !el.closest('.scroll, .cmd, .x-code, .x-win') && el.getBoundingClientRect().right > innerWidth + 1)
                            .map(el => `${el.tagName} ${el.className}`),
                        [...new Set(seen('main img').map(el => el.className))]]""")
                    # Left open, these pages took gigabytes, and the server's Chrome stopped answering.
                    tab.leave()
                    self.assertEqual((wide, out), (width, []), f"{path} at {width} px")
                    if width > 560:
                        self.assertTrue(kinds, f"{path} at {width} px: only a finger can slide the kinds")
                    if path in GUIDE_PAGES:
                        self.assertEqual(pictures, ["l-only"], f"{path}: one picture of the two")
            # Each pack's name fits above the window, what is under it is inside the screen, in as many rows for each pack,
            # and the names of the samples fit beside their icons, inside their sheet.
            cut = """(async () => {
                const cut = el => el.scrollWidth > el.clientWidth || el.scrollHeight > el.clientHeight + 2;
                const names = new Set(seen('.x-samples u').filter(cut).map(el => el.textContent));
                const sheet = seen('.x-samples')[0]?.getBoundingClientRect();
                if (sheet && seen('.x-samples u').some(el => el.getBoundingClientRect().right > sheet.right)) names.add('out of the sheet');
                const below = one('.x-below'), high = below.offsetHeight;
                const next = one('[data-step="1"]'), all = document.querySelectorAll('[data-pack]').length;
                for (let step = 0; step < all; step++) {
                    next.click();
                    await new Promise(done => setTimeout(done));
                    if (cut(one('[data-name]'))) names.add(one('[data-name]').textContent);
                    if (below.offsetHeight !== high) names.add(`${one('[data-name]').textContent}: ${below.offsetHeight}, not ${high}`);
                    const {left, right, top, bottom} = below.getBoundingClientRect();
                    for (const el of seen('.x-below :is(.pill, p)')) {
                        const at = el.getBoundingClientRect();
                        if (cut(el) || at.left < left - 1 || at.right > right + 1 || at.top < top - 1 || at.bottom > bottom + 1)
                            names.add(`${one('[data-name]').textContent}: ${el.textContent}`);
                    }
                }
                return [...names];
            })()"""
            # The names of Windows' keys are the longer. Sera has the widest buttons and capitals.
            sera = {"glint-look": "light.emerald.neutral.sera"}
            for width, cookies in (*((width, {}) for width in (320, 360, 375, 390, 861, 1024, 1181, 1440)), (390, sera)):
                for path in KIND_PAGES[:4]:
                    tab = self.open(browser, path, scripts=True, width=width, user_agent=UA["windows"], cookies=cookies)
                    self.until("the colors", lambda: tab.eval("document.adoptedStyleSheets.at(-1).cssRules.length > 0"))
                    self.assertEqual(tab.eval(cut, wait=True), [], f"{path} at {width} px {cookies}")
                    tab.leave()

    def test_the_window_narrows_to_the_editor(self):
        with self.chrome() as browser:
            for width, panels in ((981, 3), (980, 0)):
                tab = self.open(browser, width=width)
                self.assertEqual(tab.eval("seen('.stage :is(.w-files, .w-agent, .w-term)').length"), panels, width)
                self.assertEqual(tab.eval("seen('.stage .w-body > .isl:nth-child(2)').length"), 1, width)

    def test_story_fold(self):
        """A phone's first screen shows both tasks to pick, large enough for a finger, in every language. A pick needs
        no script."""
        with self.chrome() as browser:
            for lang in LANGS:
                tab = self.open(browser, prefix(lang) + "/", width=390, height=844, user_agent=UA["iphone"])
                rows = tab.eval("""seen('.stage label')
                    .map(el => [el.innerText, el.getBoundingClientRect().bottom, el.offsetHeight])""")
                self.assertEqual(len(rows), 2, lang)
                for (text, bottom, height), agent in zip(rows, ("Claude Code", "Codex")):
                    self.assertIn(agent, text)
                    self.assertLessEqual(bottom, 844, lang)
                    self.assertGreaterEqual(height, 44, lang)
                tab.click("label:has(#hero-wrap)")
                self.assertIn("wrap.rs", tab.eval("one('.stage .win').innerText"), lang)

    def test_small_defects(self):
        with self.chrome() as browser:
            tab = self.open(browser, width=390)
            dots = tab.eval("""seen('.nums .dotstrip i').map(el => {
                const box = el.getBoundingClientRect();
                return [box.width - box.height, box.right];
            })""")
            self.assertEqual(len(dots), 17)
            for oval, right in dots:
                self.assertAlmostEqual(oval, 0, delta=.1)
                self.assertLessEqual(right, 390)
            # The window's shadow lies under the captions, not over them.
            self.assertEqual(self.open(browser).eval("""seen('.figl').map(el => getComputedStyle(el))
                .filter(({position, zIndex}) => position !== 'relative' || !(zIndex > 0)).length"""), 0)

    # ----------------------------------------------------------------- the scripts

    def test_the_javascript_budget(self):
        """What a browser downloads by the time the page moves, imports too, is within the budget. The landing page's
        motion is on no other page, and what needs a script is not shown without one. A pack's icons are downloaded when
        its card comes near the screen."""
        def weight(browser, path, **size):
            tab = self.open(browser, path, scripts=True, motion="no-preference", **size)
            if path == "/":
                # The sheet of the optional motion is the last. A tall screen can ask for the speed figure too.
                self.until("the motion", lambda: tab.eval("style('.pill', 'transitionDuration')") != "0s")
            tab.eval("new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(0))))",
                     wait=True)
            files = tab.eval("""performance.getEntriesByType('resource').map(entry => new URL(entry.name).pathname)
                .filter(path => path.startsWith('/_next/static/') && path.endsWith('.js'))""")
            return sum(len(gzip.compress(self.get(file).body, 9)) for file in files)

        with self.chrome() as browser:
            home = [weight(browser, "/", width=width, height=height)
                    for width, height in ((390, 844), (1024, 1366), (1440, 1300), (1512, 880))]
            self.assertLessEqual(max(home), 150_000)
            for path in ("/install/", "/ru/changelog/", "/extensions/figma/"):
                self.assertLess(weight(browser, path), min(home) - 5_000, path)
            for path in (CATALOG, "/extensions/themes/", "/ru/extensions/icons/", "/extensions/theme-flexoki/"):
                self.assertLessEqual(weight(browser, path), 150_000, path)
            tab = self.open(browser, "/extensions/icons/", scripts=True)
            pictures = """[...new Set(performance.getEntriesByType('resource').map(entry => new URL(entry.name).pathname)
                .filter(path => path.startsWith('/a/wear/') && path.endsWith('.png')))]"""
            last = f"/a/wear/{ICON_PACKS['icons-wireframe'][0]['dark']}.png"
            self.assertEqual(tab.eval("[...document.querySelectorAll('[data-pack]')].at(-1).dataset.pack"), "icons-wireframe")
            self.assertGreater(len(tab.eval(pictures)), 1)
            self.assertNotIn(last, tab.eval(pictures))
            tab.eval("one('[data-pack=icons-wireframe]').scrollIntoView({behavior: 'instant'})")
            self.until("the last pack's icons", lambda: last in tab.eval(pictures))
            self.assertEqual(len(tab.eval(pictures)), len({pack[0]["dark"] for pack in ICON_PACKS.values()}), "no light one on a dark theme")
            self.assertLessEqual(sum(len(self.get(file).body) for file in tab.eval(pictures)), 600_000)
            self.assertEqual(self.open(browser, "/install/").eval("""[...document.querySelectorAll('.copy')]
                .map(button => button.checkVisibility({visibilityProperty: true}))"""), [False] * 5)
        clients = {file.relative_to(SITE).as_posix() for folder in ("app", "components", "lib")
                   for file in (SITE / folder).rglob("*.ts*")
                   if re.match(r"""\s*(//.*\n\s*)*["']use client["']""", file.read_text(encoding="utf-8"))}
        self.assertEqual(clients, {"components/copy-button.tsx", "components/fitting-room.tsx", "components/look-memory.tsx"})

    # ----------------------------------------------------------------- the catalog of extensions

    # The names of what a page of the catalog lists now.
    SHOWN = """[...document.querySelectorAll('[data-find]')].filter(el => el.checkVisibility())
        .map(el => el.querySelector('.hit, b').textContent)"""
    # What the window is drawn in: the theme's colors one after another, and the picture of the icons.
    WORN = """(names => {
        const box = document.querySelector('[data-window]'), drawn = getComputedStyle(box);
        const picture = getComputedStyle(box.querySelector('.ic0')).backgroundImage;
        return [names.map(name => drawn.getPropertyValue(`--c-${name}`).trim().slice(1)).join(''),
            new URL(picture.slice(5, -2)).pathname];
    })(%s)""" % json.dumps(PREVIEWS["colors"])

    # The themes of Open VSX, by the ids that their cards have.
    VSX = {f"vsx_{re.sub('[^a-z0-9]+', '-', theme['name'].lower()).strip('-')}": theme for theme in THEMES}

    def wears(self, tab, theme, icons):
        """Waits until the window wears these variants of two packs, "theme-nord.0" with "icons-retro-98.0"."""
        (pack, at), (drawn, variant) = (name.rsplit(".", 1) for name in (theme, icons))
        shown = THEME_PACKS[pack][int(at)] if pack in THEME_PACKS else self.VSX[pack]
        picture = ICON_PACKS[drawn][int(variant)]["light" if shown["light"] else "dark"]
        wanted = [shown["colors"], f"/a/wear/{picture}.png"]
        self.until(f"{theme} with {icons}", lambda: tab.eval(self.WORN) == wanted)

    def leads(self, tab, act):
        """Where the browser goes when `act` is done."""
        tab.events.clear()
        act()
        tab.wait_for("Page.loadEventFired")
        tab.eval(HELPERS)
        return tab.eval("location.pathname + location.search")

    def visit(self, tab, path):
        """Another page in the same tab, with its script."""
        tab.go(self.origin + path, hydrated=True)
        tab.eval(HELPERS)

    def test_trying_on(self):
        """All that puts something on: a card, a dot, a chip, the keys, the buttons, a filter, the pack that goes with
        this one, a set. The window has the very colors and the picture of what was asked for, and the page says it."""
        t = CATALOG_TEXTS["en"]
        card = lambda pack: f'[data-pack="{pack}"] :is(.x-code, .x-cells)'
        says = """['name', 'lightness', 'place', 'with', 'put'].flatMap(part => seen(`[data-${part}]`)).map(el => el.textContent)"""
        on = "[...document.querySelectorAll('[data-pack] [aria-current]')].map(el => el.closest('li').dataset.pack)"
        chips = "seen('[data-chip]').map(el => [el.textContent, el.ariaPressed === 'true'])"
        light = {pack: [at for at, theme in enumerate(themes) if theme["light"]] for pack, themes in THEME_PACKS.items()}
        much = "one('[data-listed]').textContent"
        with self.chrome() as browser:
            tab = self.open(browser, "/extensions/themes/", scripts=True)
            order = tab.eval("[...document.querySelectorAll('[data-pack]')].map(el => el.dataset.pack)")
            total = len(THEME_PACKS) + len(STAYS)
            place = lambda pack: t["place"].format(at=order.index(pack) + 1, all=total)
            with_icons = lambda name: t["worn_icons"].format(name=name)
            self.wears(tab, "theme-catppuccin.0", "icons-catppuccin.0")
            self.assertEqual(tab.eval(says), ["Catppuccin", t["dark"], place("theme-catppuccin"), with_icons("Catppuccin Icons")])
            tab.click(card("theme-nord"))
            self.wears(tab, "theme-nord.0", "icons-catppuccin.0")
            self.assertEqual(tab.eval(says), ["Nord", t["dark"], place("theme-nord"), with_icons("Catppuccin Icons")])
            self.assertEqual((tab.eval(on), tab.eval("one('[data-how] code').textContent")), (["theme-nord"], "theme-nord"))
            self.assertEqual(tab.eval("one('[data-window]').ariaLabel"), t["window"].format(theme="Nord", icons="Catppuccin Icons"))
            # The colors are not only there: they are what the parts of the window are drawn in.
            nord = dict(zip(PREVIEWS["colors"], re.findall("." * 6, THEME_PACKS["theme-nord"][0]["colors"])))
            for selector, name, color in ((".x-win", "backgroundColor", "canvas"), (".x-win .x-editor", "backgroundColor", "editor"),
                                          (".x-win .k", "color", "keyword"), (".x-win .sel", "backgroundColor", "selection"),
                                          (".x-win .x-term", "color", "terminalText")):
                self.assertEqual(tab.eval(f"style('{selector}', '{name}')"), rgb("#" + nord[color]), color)
            # A dot, then the icons of the same style, then a chip.
            tab.click('[data-pack="theme-flexoki"] .dots i:nth-child(2)')
            self.wears(tab, "theme-flexoki.1", "icons-catppuccin.0")
            self.assertEqual(tab.eval(says), ["Flexoki", t["dark"], place("theme-flexoki"), t["put_on"].format(name="Flexoki Icons")])
            self.assertEqual(tab.eval(chips), [["Light", False], ["Dark", True]])
            # The keys go through a long list: the page is at each card at once.
            self.assertEqual(tab.eval("getComputedStyle(document.documentElement).scrollBehavior"), "auto")
            tab.click("[data-put]")
            self.wears(tab, "theme-flexoki.1", "icons-flexoki.0")
            self.assertEqual(tab.eval(says)[3:], [with_icons("Flexoki Icons")])
            tab.click('[data-chip="0"]')
            self.wears(tab, "theme-flexoki.0", "icons-flexoki.0")
            # The buttons go round the list, and the keys do not leave it.
            tab.click('[data-step="1"]')
            self.wears(tab, f"{order[order.index('theme-flexoki') + 1]}.0", "icons-flexoki.0")
            tab.click('[data-step="-1"]')
            self.wears(tab, "theme-flexoki.0", "icons-flexoki.0")
            tab.eval("one('[data-pack] [aria-current]').focus()")
            at = order.index("theme-flexoki")
            for key, to in (("ArrowRight", at + 1), ("ArrowDown", at + 3), ("ArrowLeft", at + 2), ("ArrowUp", at),
                            ("End", total - 1), ("ArrowRight", total - 1), ("Home", 0), ("ArrowUp", 0), ("ArrowLeft", 0)):
                tab.press(key)
                self.wears(tab, f"{order[to]}.0", "icons-flexoki.0")
                self.assertEqual(tab.eval("document.activeElement.closest('li').dataset.pack"), order[to], key)
                box = tab.eval("(({top, bottom}) => [top, bottom])(document.activeElement.closest('li').getBoundingClientRect())")
                self.assertTrue(76 <= box[0] and box[1] <= 900, f"{key}: {box}")
            tab.click('[data-step="-1"]')
            self.wears(tab, f"{order[-1]}.0", "icons-flexoki.0")
            # On the pack that is on, the keys change nothing: it stays in its variant.
            tab.click(f'[data-pack="{order[0]}"] .dots i:nth-child(3)')
            self.wears(tab, f"{order[0]}.2", "icons-flexoki.0")
            tab.eval("one('[data-pack] [aria-current]').focus()")
            tab.press("Home")
            time.sleep(0.1)  # Not a hang guard: a change would be seen by now.
            self.wears(tab, f"{order[0]}.2", "icons-flexoki.0")
            # One of Open VSX leads there.
            name, stays = next((name, theme) for name, theme in self.VSX.items() if theme in STAYS)
            tab.click(card(name))
            self.wears(tab, f"{name}.0", "icons-flexoki.0")
            self.assertEqual(tab.eval("[one('[data-to]').textContent, one('[data-to]').href, one('[data-how] code').textContent]"),
                             [t["to_vsx"], f"https://open-vsx.org/extension/{stays['id'].replace('.', '/')}", stays["search"]])
            # A filter puts on what it asks for: another variant of the same pack, else the first of the list. All brings back
            # what was picked.
            for picked, fits in (("theme-catppuccin", "theme-catppuccin"), ("theme-nord", next(pack for pack in order if light.get(pack)))):
                tab.click(card(picked))
                self.wears(tab, f"{picked}.0", "icons-flexoki.0")
                tab.click('[data-ground="1"]')
                self.wears(tab, f"{fits}.{light[fits][0]}", "icons-flexoki.0")
                fit = [pack for pack in order if light.get(pack) or self.VSX.get(pack, {}).get("light")]
                self.assertEqual(tab.eval("[...document.querySelectorAll('[data-pack]')].filter(el => !el.hidden).map(el => el.dataset.pack)"), fit)
                # How much there is, is told anew.
                self.assertEqual(tab.eval(much), f"{sum(len(light.get(pack, [0])) for pack in fit)} themes in {len(fit)} packs")
                tab.click('[data-ground=""]')
                self.wears(tab, f"{picked}.0", "icons-flexoki.0")
                self.assertEqual(tab.eval(much), f"{sum(map(len, THEME_PACKS.values())) + len(STAYS)} themes in {total} packs")
            # The keyboard opens a pack's page, and so does the button.
            tab.eval("one('[data-pack=theme-nord] .hit').focus()")
            self.assertEqual(self.leads(tab, lambda: tab.press("Enter")), "/extensions/theme-nord/")

            # File icons, on a theme of either ground.
            tab = self.open(browser, "/extensions/icons/", scripts=True)
            self.wears(tab, "theme-nord.0", "icons-flexoki.0")
            tab.click(card("icons-intellij"))
            self.wears(tab, "theme-nord.0", "icons-intellij.0")
            self.assertEqual(tab.eval(says), ["IntelliJ New UI Icons", t["place"].format(at=PICKED["icons"].index("icons-intellij") + 1, all=len(ICON_PACKS)),
                                              t["put_on"].format(name="IntelliJ New UI (unofficial)")])
            named = lambda at: t["window"].format(theme="Nord", icons=ICON_PACKS["icons-intellij"][at]["label"])
            self.assertEqual(tab.eval("one('[data-window]').ariaLabel"), named(0))
            tab.click('[data-chip="1"]')
            self.wears(tab, "theme-nord.0", "icons-intellij.1")
            self.assertEqual(tab.eval("one('[data-window]').ariaLabel"), named(1), "of a pack with two sets of icons it says which")
            drawn = """(at => [one('.x-samples .ic0'), one('[data-pack="icons-reef"] .ic0')]
                .map(el => new URL(getComputedStyle(el).backgroundImage.slice(5, -2)).pathname))()"""
            for ground, theme, look in (("1", f"theme-catppuccin.{light['theme-catppuccin'][0]}", "light"), ("0", "theme-nord.0", "dark")):
                tab.click(f'[data-ground="{ground}"]')
                self.wears(tab, theme, "icons-intellij.1")
                # Every card stands on that ground too, with its picture for it.
                self.assertEqual(tab.eval(drawn), [f"/a/wear/{ICON_PACKS[pack][at][look]}.png" for pack, at in (("icons-intellij", 1), ("icons-reef", 0))])
            tab.click("[data-put]")
            self.wears(tab, "theme-intellij-new-ui.0", "icons-intellij.1")
            self.assertEqual(self.leads(tab, lambda: tab.click("[data-to]")), "/extensions/icons-intellij/")

            # On a pack's own page a card is a variant, and the first page has the sets.
            tab.wait_hydrated()
            tab.click('[data-try="0"]')
            self.wears(tab, "theme-intellij-new-ui.0", "icons-intellij.0")
            # A pack of one theme is put on from its page too.
            self.visit(tab, "/extensions/theme-nord/")
            tab.click('[data-try="0"]')
            self.until("it is remembered", lambda: "theme-nord.0" in tab.eval("document.cookie"))
            self.visit(tab, "/extensions/icons/")
            self.wears(tab, "theme-nord.0", "icons-intellij.0")
            tab = self.open(browser, CATALOG, scripts=True)
            for at, each in enumerate(PICKED["sets"]):
                labels = [theme["label"].removesuffix(" (Glint)") for theme in THEME_PACKS[each["theme"]]]
                tab.click(f".x-kits li:nth-child({at + 1}) a")
                self.wears(tab, f"{each['theme']}.{labels.index(each['themeVariant']) if 'themeVariant' in each else 0}", f"{each['icons']}.0")
                self.assertEqual(tab.eval("[...document.querySelectorAll('[data-set]')].map(el => el.ariaPressed === 'true')"),
                                 [other == at for other in range(len(PICKED["sets"]))])

            # With ⌘, Ctrl or Shift a card is a link like any other: its click is left to the browser.
            tab = self.open(browser, "/extensions/themes/", scripts=True)
            before = tab.eval(self.WORN)
            self.assertEqual(tab.eval("""(() => {
                const left = [];
                document.addEventListener('click', event => { left.push(!event.defaultPrevented); event.preventDefault(); });
                for (const key of ['metaKey', 'ctrlKey', 'shiftKey'])
                    one('[data-pack="theme-ayu"] .hit').dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true, detail: 1, [key]: true}));
                return left;
            })()"""), [True] * 3)
            self.assertEqual(tab.eval(self.WORN), before)

            # A pack whose picture has not arrived is passed over, and its card opens its page.
            waits = "theme-solarized-light"
            there = {name: pack for name, pack in PREVIEWS["extensions"].items() if name != waits}
            nord = there["theme-nord"]
            there["theme-nord"] = {**nord, "themes": [{**nord["themes"][0], "label": "Night | Blue"}]}
            store = FakeStore(FULL_STORE, {**PREVIEWS, "extensions": there})
            self.addCleanup(store.close)
            self.origin = self.server(store=store).origin
            tab = self.open(browser, "/extensions/themes/", scripts=True)
            first, bare, after = tab.eval("[...document.querySelectorAll('[data-pack]')].slice(0, 3).map(el => el.dataset.pack)")
            self.assertEqual(bare, waits)
            tab.click(card(first))
            tab.eval(f"one('[data-pack={first}] .hit').focus()")
            for act, to in ((lambda: tab.press("ArrowRight"), after), (lambda: tab.press("ArrowLeft"), first),
                            (lambda: tab.click('[data-step="1"]'), after), (lambda: tab.click('[data-step="-1"]'), first)):
                act()
                self.wears(tab, f"{to}.0", f"{PICKED['sets'][-1]['icons']}.0")
            # A name can have any sign in it.
            self.assertEqual(self.look_for(tab, "| blue"), ["Nord"])
            self.assertEqual(self.leads(tab, lambda: self.look_for(tab, "") and tab.click(f'[data-pack="{waits}"] .x-bare')), f"/extensions/{waits}/")
            # What was picked of it stays picked while another part is.
            tab = self.open(browser, "/extensions/icons/", scripts=True, cookies={"glint-wear": f"{waits}.0~"})
            self.wears(tab, "theme-catppuccin.0", "icons-catppuccin.0")
            tab.click(card("icons-reef"))
            self.wears(tab, "theme-catppuccin.0", "icons-reef.0")
            self.assertIn(f"glint-wear={waits}.0~icons-reef.0", tab.eval("document.cookie"))

    def test_the_window_stays_in_sight(self):
        """Once the bar is at the top, the pack's name, the window and the line under it are inside the screen for as long
        as the list scrolls, and nothing covers them or the bar. On a phone what stays leaves half of the screen to the
        list, and it is the samples that are seen on File icons."""
        look = """((parts, from) => {
            const list = one('.x-packs').getBoundingClientRect(), top = one(from).getBoundingClientRect().top + scrollY;
            const last = Math.max(top, list.bottom + scrollY - innerHeight), wrong = [], stood = new Set();
            for (let step = 0; step <= 40; step++) {
                scrollTo({top: top + (last - top) * step / 40, behavior: 'instant'});
                for (const part of parts) {
                    const el = one(part), {left, top, right, bottom} = el.getBoundingClientRect();
                    const seen = [[left + 20, top + 6], [right - 20, bottom - 6], [(left + right) / 2, (top + bottom) / 2]]
                        .every(([x, y]) => el.contains(document.elementFromPoint(x, y)));
                    if (top < 0 || bottom > innerHeight || !seen) wrong.push(`${part} at ${scrollY}: ${top} to ${bottom}, ${seen}`);
                }
                // It comes to its place with the first of the steps.
                if (step) stood.add(Math.round(one('.x-stage').getBoundingClientRect().bottom));
            }
            return [wrong.slice(0, 5), last - top, [...stood]];
        })"""
        with self.chrome() as browser:
            for width, height in ((1440, 900), (1280, 720), (1000, 860), (1920, 1080), (390, 844), (1366, 650), (1024, 690), (1024, 768),
                                  (1366, 580), (1920, 700), (2560, 900)):
                for kind in ("themes", "icons"):
                    with self.subTest(width=width, kind=kind):
                        # The Russian words are the longer. A pack with a variant or two has its chips.
                        tab = self.open(browser, f"/ru/extensions/{kind}/", scripts=True, width=width, height=height)
                        # On a phone and on a low screen File icons have the samples alone.
                        # The page's contents are the larger on a wide screen, so that there more of them are low.
                        phone, limit = width < 600, next(limit for least, limit in ((2400, 950), (2000, 880), (1700, 780), (0, 700)) if width >= least)
                        low = height <= limit or (width <= 1180 and height <= 813)
                        parts = [".x-worn h2", ".x-below", *([".x-samples"] if kind == "icons" else []),
                                 *([".x-stage .x-win"] if kind == "themes" or not (phone or low) else [])]
                        self.assertEqual(tab.eval("seen('.x-stage .x-win').length"), ".x-stage .x-win" in parts)
                        parts, start = (parts, ".x-stage") if phone else ([*parts, ".x-find", ".x-kinds a:last-child"], "[data-top]")
                        wrong, scrolled, stood = tab.eval(f"{look}({json.dumps(parts)}, '{start}')")
                        self.assertEqual(wrong, [])
                        self.assertGreater(scrolled, height)
                        self.assertLessEqual(max(stood) - min(stood), 1, "it stands still")
                        if ".x-stage .x-win" in parts and not phone:
                            self.assertGreater(tab.eval("one('.x-stage .x-win').offsetHeight"), 190, "there is something to see in it")
                        if phone:
                            self.assertLessEqual(max(stood), height / 2)

    def test_trying_on_moves_nothing(self):
        """The boxes of the list and of the window are where they were after a card, a dot or a chip, for a pack of one
        theme, of two and of twenty-four."""
        boxes = """(() => [scrollY, ...['.x-packs', '.x-stage', '.x-worn', '.x-chips', '.x-stage .x-win', '.x-below', '.x-pack:not([hidden])']
            .flatMap(part => seen(part)).map(el => { const {x, y, width, height} = el.getBoundingClientRect(); return [x, y, width, height].map(Math.round).join(); })])()"""
        packs = [("theme-nord", 1), ("theme-flexoki", 2), ("theme-ascii-colors", 24)]
        with self.chrome() as browser:
            for width, height in ((1440, 900), (1000, 800), (390, 844)):
                tab = self.open(browser, "/extensions/themes/", scripts=True, width=width, height=height)
                tab.eval("one('.x-stage').scrollIntoView({block: 'start', behavior: 'instant'})")
                for pack, count in packs:
                    self.assertEqual(len(THEME_PACKS[pack]), count)
                    acts = [(f'[data-pack="{pack}"] .x-code', 0), (f'[data-pack="{pack}"] .dots i:nth-child(2)', 1), ('[data-chip="1"]', 1), ('[data-chip="0"]', 0)]
                    for selector, at in acts if count > 1 else acts[:1]:
                        with self.subTest(width=width, act=selector):
                            # On a phone the window is over the upper half: the card is in the lower one.
                            tab.eval(f"""(el => {{ if (el.closest('.x-packs')) scrollBy({{top: el.getBoundingClientRect().top - innerHeight * .7, behavior: 'instant'}}); }})(one('{selector}'))""")
                            before = tab.eval(boxes)
                            tab.click(selector, scroll=False)
                            self.wears(tab, f"{pack}.{at}", "icons-catppuccin.0")
                            self.assertEqual(tab.eval(boxes), before)

    def test_what_was_tried_is_remembered(self):
        """A pick is on the window in the first bytes of every page of the catalog, but for the part that a pack's own page
        shows. A filter is no pick, nor is opening a page. What the store does not have gives the first set."""
        def dressed(path, cookie):
            """The variants whose sheets come last in a page: what its window wears."""
            page = Page(self.get(path, cookie=cookie).text)
            sheets = [link.attrs["href"] for link in page.find_all("link") if "/a/wear/" in link.attrs.get("href", "")]
            return [re.fullmatch(r"/a/wear/[0-9a-f]+/(.+\.\d+)\.css", sheet).group(1) for sheet in sheets[-2:]], page.find(".x-win").attrs["aria-label"]

        window = CATALOG_TEXTS["en"]["window"]
        with self.chrome() as browser:
            tab = self.open(browser, "/extensions/themes/", scripts=True)

            def kept():
                cookies = tab.send("Network.getCookies", urls=[self.origin + "/"])["cookies"]
                return {cookie["name"]: cookie for cookie in cookies}

            tab.click('[data-ground="1"]')
            light = [at for at, theme in enumerate(THEME_PACKS["theme-catppuccin"]) if theme["light"]][0]
            self.wears(tab, f"theme-catppuccin.{light}", "icons-catppuccin.0")
            self.assertEqual(kept(), {}, "a filter is no pick")
            tab.click('[data-pack="theme-flexoki"] .dots i:not([hidden])')
            self.wears(tab, "theme-flexoki.0", "icons-catppuccin.0")
            self.assertEqual(list(kept()), ["glint-wear"])
            cookie = kept()["glint-wear"]
            self.assertEqual([cookie[key] for key in ("value", "path", "sameSite", "secure")], ["theme-flexoki.0~", "/", "Lax", True])
            self.assertAlmostEqual(cookie["expires"] - time.time(), 365 * 24 * 60 * 60, delta=120)
            tab.click("[data-put]")
            self.wears(tab, "theme-flexoki.0", "icons-flexoki.0")
            value = kept()["glint-wear"]["value"]
            for path in ("/extensions/theme-nord/", "/extensions/icons-reef/"):
                tab.go(self.origin + path, hydrated=True)
            self.assertEqual((kept()["glint-wear"]["value"], value), ("theme-flexoki.0~icons-flexoki.0",) * 2, "opening a page is no pick")
            # Back brings the first page as the browser kept it, and its window wears what was picked there.
            self.visit(tab, CATALOG)
            self.wears(tab, "theme-flexoki.0", "icons-flexoki.0")
            tab.eval("window.kept = true")
            self.assertEqual(self.leads(tab, lambda: tab.click('[data-pack="theme-gruvbox"] .x-code')), "/extensions/themes/")
            tab.wait_hydrated()
            tab.eval("setTimeout(() => history.back())")
            self.until("Back", lambda: tab.eval("location.pathname + !!window.kept") == f"{CATALOG}true")
            self.wears(tab, "theme-gruvbox.0", "icons-flexoki.0")
        wear = f"glint-wear={value}"
        flexoki = window.format(theme="Flexoki Light", icons="Flexoki Icons")
        for path in (CATALOG, "/extensions/themes/", "/extensions/icons/", "/extensions/theme-flexoki/", "/extensions/icons-flexoki/"):
            self.assertEqual(dressed(path, wear), (["theme-flexoki.0", "icons-flexoki.0"], flexoki), path)
        self.assertEqual(dressed("/extensions/theme-nord/", wear)[0], ["theme-nord.0", "icons-flexoki.0"])
        self.assertEqual(dressed("/extensions/icons-reef/", wear)[0], ["theme-flexoki.0", "icons-reef.0"])
        first = ["theme-catppuccin.0", "icons-catppuccin.0"]
        for broken in ("", "~", "theme-flexoki.1", "theme-flexoki.9~icons-gone.0", "../../x.0~<b>.0", "theme-flexoki.1~icons-flexoki.0~"):
            self.assertEqual(dressed("/extensions/themes/", f"glint-wear={broken}")[0], first, broken)
        self.assertEqual(dressed("/extensions/themes/", "glint-wear=theme-flexoki.9~icons-reef.0")[0], [first[0], "icons-reef.0"])

    def look_for(self, tab, words):
        """The names shown once the words are typed instead of what was in the field."""
        tab.eval("(() => { one('.x-find input').focus(); one('.x-find input').select(); })()")
        if words:
            tab.send("Input.insertText", text=words)
        else:
            tab.press("Backspace")
        return tab.eval(self.SHOWN)

    def test_the_catalog_search(self):
        """The field finds by the name, the words, a keyword, a file's ending and the name of a variant, in any case and
        either language. On the page with every kind it looks in all of each kind, and what it found is right under the bar.
        The words go along to another kind, and nobody is told them."""
        searches = {
            "en": [("FIGMA", ["Figma"]), ("issue", ["GitHub", "Linear", "Sentry", "Atlassian"]), (".py", ["Ruff"]), ("billing", ["Stripe"]),
                   (".tsx", ["TypeScript and JavaScript", "Prettier", "Biome"]), ("макеты", ["Figma"]), ("rose moon", ["Rosé Pine", "Rosé Pine Alternate"]),
                   ("retro", ["Retro 98", "Retro 98 Icons"]), ("Frappe", ["Catppuccin", "Catppuccin Alternate"])],
            "ru": [("billing", ["Stripe"]), ("payments", ["Stripe"]), ("МАКЕТЫ", ["Figma"]), (".py", ["Ruff"]), ("темы retro", ["Retro 98"]),
                   ("иконки retro", ["Retro 98 Icons"]), ("soft gruvbox", ["Gruvbox Material Collection"])],
        }
        latte = next(theme for theme in THEME_PACKS["theme-catppuccin"] if "Latte" in theme["label"])["colors"]
        ground = rgb("#" + latte[PREVIEWS["colors"].index("editor") * 6:][:6])
        said = "one('[data-said]').textContent"
        for lang in CATALOG_LANGS:
            with self.chrome() as browser:
                t, home = CATALOG_TEXTS[lang], prefix(lang) + CATALOG
                tab = self.open(browser, home, scripts=True)
                everything = tab.eval(self.SHOWN)
                self.assertEqual(len(everything), 6 + 6 + 14)
                views = len(self.umami.sent())
                for words, names in searches[lang]:
                    self.look_for(tab, words)
                    # The packs that a shelf does not show come from the page of their kind.
                    self.until(f"{lang}: {words}", lambda: tab.eval(f"[{self.SHOWN}, {said}]") == [names, f"{t['found']} {len(names)}"])
                    top, bottom, card = tab.eval("""[one('.x-bar').getBoundingClientRect().top, one('.x-bar').getBoundingClientRect().bottom,
                        seen('[data-find]')[0].getBoundingClientRect().top]""")
                    self.assertTrue(top == 0 and bottom < card < 450, f"{words}: {top}, {bottom}, {card}")
                # A shelf has six of what was found, and says how many there are.
                self.look_for(tab, "icons")
                self.until("more than a shelf has", lambda: tab.eval("one('[data-group=icons] [data-more]').textContent")
                           == t["all_found"].format(count=len(ICON_PACKS)))
                self.assertEqual(len(tab.eval(self.SHOWN)), 6)
                # The card of a theme is in the variant that was found.
                self.look_for(tab, "latte")
                self.assertEqual(tab.eval("style('[data-pack=theme-catppuccin] .x-code', 'backgroundColor')"), ground)
                self.assertEqual(self.look_for(tab, "qqqq"), [])
                self.assertIn(t["empty_title"], tab.eval("one('[data-empty]').innerText"))
                tab.click("[data-clear]")
                self.assertEqual(tab.eval("[one('.x-find input').value, document.activeElement === one('.x-find input')]"), ["", True])
                self.assertEqual(tab.eval(self.SHOWN), everything)
                self.assertFalse(tab.eval("one('[data-empty]').checkVisibility()"))
                # A kind's page looks in its own, and says where else there is something.
                self.look_for(tab, "Figma ")
                where = self.leads(tab, lambda: tab.click(".x-kinds [data-kind=themes]"))
                self.assertEqual(where, f"{home}themes/?q=Figma")
                tab.wait_hydrated()
                self.until("where else", lambda: tab.eval("one('[data-elsewhere]')?.checkVisibility()"))
                self.assertEqual(tab.eval("[one('.x-find input').value, one('[data-elsewhere]').textContent]"),
                                 ["Figma", f"{t['empty_elsewhere']} {t['connectors']} 1"])
                self.assertEqual(self.leads(tab, lambda: tab.click("[data-elsewhere] a")), f"{home}connectors/?q=Figma")
                tab.wait_hydrated()
                self.until("the words went along", lambda: tab.eval(self.SHOWN) == ["Figma"])
                # Umami heard of three pages and of no word.
                self.until("the page views", lambda: len(self.umami.sent()) >= views + 2)
                time.sleep(0.2)  # Not a hang guard: a view for typing would come in this time.
                self.assertEqual([payload["url"] for payload in self.umami.payloads()[views:]], [f"{home}themes/", f"{home}connectors/"])
                # Nor does a page of another sort say where its visitor came from with them.
                self.leads(tab, lambda: tab.eval("one('.nav a[href$=\"/changelog/\"]').click()"))
                self.until("its page view", lambda: len(self.umami.sent()) >= views + 3)
                self.assertNotIn("figma", json.dumps(self.umami.payloads()[views:]).lower())
                # The words change nothing on the window, and the worn pack has no place in a list without it.
                self.visit(tab, f"{home}themes/")
                self.wears(tab, "theme-catppuccin.0", "icons-catppuccin.0")
                self.assertEqual(self.look_for(tab, "rose moon"), ["Rosé Pine", "Rosé Pine Alternate"])
                self.assertEqual(tab.eval("[one('[data-name]').textContent, one('[data-place]').textContent]"), ["Catppuccin", ""])
                self.assertEqual(tab.eval("seen('[data-pack] .hit').map(el => el.tabIndex)"), [0, -1], "the first is the Tab key's")
                self.wears(tab, "theme-catppuccin.0", "icons-catppuccin.0")
                self.assertRegex(tab.eval("one('[data-listed]').textContent"), "^[0-9]+ .+ 2 ")
                tab.click('[data-step="1"]')
                self.wears(tab, "theme-rose-pine.1", "icons-catppuccin.0")
                # The pack that is on shows the variant that was found as any other does, and a click puts it on. While the
                # words are of its own variant too, it stays in that.
                on = "one('[data-pack=theme-catppuccin] .hit').ariaCurrent"
                drawn = "style('[data-pack=theme-catppuccin] .x-code', 'backgroundColor')"
                self.look_for(tab, "")
                tab.click("[data-pack=theme-catppuccin] .x-code")
                self.wears(tab, "theme-catppuccin.0", "icons-catppuccin.0")
                found = self.look_for(tab, "latte")
                place = lambda at: t["place"].format(at=at, all=len(found))
                # The pack has its place in the list, whichever of its variants the card shows.
                self.assertEqual(tab.eval(f"[{drawn}, {on}, one('[data-place]').textContent]"), [ground, None, place(1)])
                self.wears(tab, "theme-catppuccin.0", "icons-catppuccin.0")
                # What was found of it is before the next pack.
                tab.click('[data-step="1"]')
                self.wears(tab, "theme-catppuccin.3", "icons-catppuccin.0")
                tab.click('[data-step="1"]')
                self.until("the next pack", lambda: tab.eval("one('[data-place]').textContent") == place(2))
                self.look_for(tab, "")
                tab.click("[data-pack=theme-catppuccin] .dots i:nth-child(1)")
                self.wears(tab, "theme-catppuccin.0", "icons-catppuccin.0")
                self.look_for(tab, "latte")
                tab.click("[data-pack=theme-catppuccin] .x-code")
                self.wears(tab, "theme-catppuccin.3", "icons-catppuccin.0")
                self.look_for(tab, "catppuccin")
                self.assertEqual(tab.eval(f"[{drawn}, {on}]"), [ground, "true"])
                tab.click("[data-pack=theme-catppuccin] .x-code")
                self.look_for(tab, "nord midnight")
                tab.click('[data-step="1"]')
                self.wears(tab, "theme-nord-midnight.0", "icons-catppuccin.0")
                tab.click('[data-chip="1"]')
                self.wears(tab, "theme-nord-midnight.1", "icons-catppuccin.0")
                tab.click('[data-step="1"]')
                time.sleep(0.1)  # Not a hang guard: a change would be seen by now.
                self.wears(tab, "theme-nord-midnight.1", "icons-catppuccin.0")
                # Another variant of a found pack, by its chip or its dot, keeps the pack's place, and the next is its neighbor.
                self.look_for(tab, "light")
                shown = tab.eval("seen('[data-pack]').map(el => el.dataset.pack)")
                at = shown.index("theme-gruvbox")
                dark = next(n for n, theme in enumerate(THEME_PACKS["theme-gruvbox"]) if not theme["light"])
                place = t["place"].format(at=at + 1, all=len(shown))
                for other in (f'[data-chip="{dark}"]', f'[data-pack="theme-gruvbox"] .dots i:nth-child({dark + 1})'):
                    for by in (1, -1):
                        with self.subTest(lang=lang, act=other, by=by):
                            tab.click('[data-pack="theme-gruvbox"] .x-code')
                            self.until("the light one", lambda: tab.eval("one('[data-pack=theme-gruvbox] .hit').ariaCurrent") == "true")
                            tab.click(other)
                            self.wears(tab, f"theme-gruvbox.{dark}", "icons-catppuccin.0")
                            self.assertEqual(tab.eval("one('[data-place]').textContent"), place)
                            self.assertEqual(tab.eval("seen('[data-pack]').filter(el => el.querySelector('.hit').tabIndex === 0).map(el => el.dataset.pack)"),
                                             ["theme-gruvbox"], "it is the Tab key's stop")
                            tab.click(f'[data-step="{by}"]')
                            self.until("its neighbor", lambda: tab.eval("one('[data-pack] [aria-current]')?.closest('li').dataset.pack") == shown[at + by])
                # A filter that leaves nothing of what was found says where else the words are, and of no words that were before.
                self.look_for(tab, "figma")
                self.until("where else", lambda: tab.eval("one('[data-elsewhere]').checkVisibility()"))
                self.assertEqual(self.look_for(tab, "christmas aurora")[:1], ["Christmas Aurora"])
                self.assertFalse(tab.eval("one('[data-elsewhere]').checkVisibility()"))
                tab.click('[data-ground="1"]')
                self.assertEqual(tab.eval(self.SHOWN), [])
                self.assertEqual(tab.eval("one('[data-listed]').textContent"), "")
                self.until("where else", lambda: tab.eval("one('[data-elsewhere]').checkVisibility()"))
                self.assertEqual(tab.eval("one('[data-elsewhere]').textContent"), f"{t['empty_elsewhere']} {t['icons']} 1")
                tab.click('[data-ground="0"]')
                self.assertEqual(tab.eval(self.SHOWN)[:1], ["Christmas Aurora"])
                self.assertFalse(tab.eval("one('[data-empty]').checkVisibility()"))

        with self.chrome() as browser:
            # The card of a shelf, and a dot on it, open the page of their kind with that pack on.
            for selector, path, theme, icons in (
                ('[data-pack="theme-gruvbox"] .x-code', "themes", "theme-gruvbox.0", "icons-catppuccin.0"),
                ('[data-pack="theme-gruvbox"] .dots i:nth-child(2)', "themes", "theme-gruvbox.1", "icons-catppuccin.0"),
                ('[data-pack="icons-symbols"] .x-cells', "icons", "theme-gruvbox.1", "icons-symbols.0"),
            ):
                tab = self.open(browser, CATALOG, scripts=True)
                self.assertEqual(self.leads(tab, lambda: tab.click(selector)), f"{CATALOG}{path}/")
                self.wears(tab, theme, icons)
                self.assertEqual(tab.eval("[...document.querySelectorAll('[data-pack] [aria-current]')].map(el => el.closest('li').dataset.pack)"),
                                 [(icons if path == "icons" else theme).rsplit(".", 1)[0]])

            # On a phone the list is right under the bar while something is looked for, and the window is back with a pick.
            for kind, words, pack in (("themes", "nord", "theme-nord"), ("icons", "reef", "icons-reef")):
                tab = self.open(browser, f"/extensions/{kind}/", scripts=True, width=390, height=844)
                self.look_for(tab, words)
                self.assertLess(tab.eval("seen('[data-pack]')[0].getBoundingClientRect().bottom"), 844 / 2)
                self.assertFalse(tab.eval("one('.x-stage').checkVisibility()"))
                before = tab.eval("seen('[data-pack]')[0].getBoundingClientRect().top")
                tab.click(f'[data-pack="{pack}"] :is(.x-code, .x-cells)', scroll=False)
                self.until("the window is back", lambda: tab.eval("one('.x-stage').checkVisibility()"))
                stage, card = tab.eval("[one('.x-stage').getBoundingClientRect().bottom, seen('[data-pack]')[0].getBoundingClientRect().top]")
                self.assertGreaterEqual(card, stage, "it is not under the window")
                self.assertTrue(card - before < 1 or card - stage < 24, f"{before} became {card}, under {stage}")

            # With the field empty too: what is pressed stays under the finger until it is on.
            seen_stage = "one('.x-stage').checkVisibility()"
            for touch in (False, True):
                for kind, pack, theme, icons in (("themes", "theme-gruvbox", "theme-gruvbox.0", "icons-reef.0"),
                                                 ("icons", "icons-symbols", "theme-nord.0", "icons-symbols.0")):
                    tab = self.open(browser, f"/extensions/{kind}/", scripts=True, width=390, height=844,
                                    cookies={"glint-wear": "theme-nord.0~icons-reef.0"})
                    tab.click(".x-find input", touch=touch)
                    self.until("the window is away", lambda: not tab.eval(seen_stage))
                    tab.click(f'[data-pack="{pack}"] :is(.x-code, .x-cells)', scroll=False, touch=touch)
                    self.wears(tab, theme, icons)
                    self.until("the window is back", lambda: tab.eval(seen_stage))
            tab = self.open(browser, "/extensions/themes/", scripts=True, width=390, height=844)
            tab.click(".x-find input")
            tab.click('[data-ground="1"]', scroll=False)
            self.until("a filter is pressed", lambda: tab.eval("one('[data-ground=\"1\"]').ariaPressed") == "true")
            self.until("the window is back", lambda: tab.eval(seen_stage))
            # The magnifier is a part of the field.
            tab.click(".x-find input")
            tab.click(".x-find svg", scroll=False)
            time.sleep(0.1)  # Not a hang guard: a change would be seen by now.
            self.assertFalse(tab.eval(seen_stage))
            self.assertTrue(tab.eval("document.activeElement === one('.x-find input')"))
            # So does the field when it loses the focus with no press at all.
            for leave in (lambda: tab.eval("document.activeElement.blur()"), lambda: tab.press("Tab")):
                self.look_for(tab, "")
                tab.click(".x-find input")
                self.assertFalse(tab.eval(seen_stage))
                leave()
                self.until("the window is back", lambda: tab.eval(seen_stage))
            # A press beside everything brings it back, and so does "Clear the search".
            tab.click(".x-find input")
            self.assertFalse(tab.eval(seen_stage))
            tab.click(".x-note")
            self.until("the window is back", lambda: tab.eval(seen_stage))
            self.look_for(tab, "qqqq")
            tab.click("[data-clear]")
            self.until("the window is back", lambda: tab.eval(seen_stage))
            self.every_control(browser)

    def every_control(self, browser):
        """What the Tab key comes to on each page of the catalog has a ring then, and is 24 px high and wide at least."""
        for width in (1440, 390):
            for path in (CATALOG, *(f"/extensions/{name}/" for name in ("themes", "icons", "connectors", "theme-flexoki"))):
                with self.subTest(path=path, width=width):
                    tab = self.open(browser, path, scripts=True, width=width)
                    self.until("the colors", lambda: tab.eval("!one('[data-window]') || document.adoptedStyleSheets.at(-1).cssRules.length > 0"))
                    tab.eval("one('.x-room a, .x-room input').focus()")
                    poor, stops = [], 0
                    while tab.eval("!!document.activeElement.closest('.x-room')"):
                        stops += 1
                        ring, width_of, height_of, name = tab.eval("""(el => {
                            const area = el.matches('.hit') ? el.closest('li') : el.matches('input') ? el.closest('label') : el;
                            // What is on has a ring of its own around the card.
                            const rings = [...new Set([area, el])].map(el => getComputedStyle(el)).concat(getComputedStyle(el, '::after'))
                                .slice(el.matches('.hit') ? 1 : 0).filter(drawn =>
                                    drawn.boxShadow !== 'none' || (drawn.outlineStyle !== 'none' && parseFloat(drawn.outlineWidth) > 0));
                            const ring = rings.length === 1;
                            const {width, height} = area.getBoundingClientRect();
                            return [ring, width, height, `${el.tagName} ${el.className} ${el.textContent.slice(0, 40)}`];
                        })(document.activeElement)""")
                        if not ring or min(width_of, height_of) < 24:
                            poor.append((name, ring, width_of, height_of))
                        tab.press("Tab")
                    self.assertEqual(poor, [], f"{path} at {width} px")
                    self.assertGreater(stops, 5)

    def test_the_catalog_without_a_script(self):
        """Everything is listed then, the window has the colors of what was picked, and nothing is shown that does not
        work: each card leads to its page."""
        listed = "[...document.querySelectorAll('[data-pack], .x-lists [data-find]')].filter(el => el.checkVisibility()).length"
        many = len(THEME_PACKS) + len(STAYS)
        with self.chrome() as browser:
            for path, count in ((CATALOG, 6 + 6 + 14), ("themes/", many), ("icons/", len(ICON_PACKS)), ("connectors/", 10), ("languages/", 4)):
                for lang in CATALOG_LANGS:
                    at = prefix(lang) + (path if path == CATALOG else CATALOG + path)
                    tab = self.open(browser, at, cookies={"glint-wear": "theme-flexoki.0~icons-reef.0"})
                    self.assertEqual(tab.eval(listed), count, at)
                    self.assertEqual(tab.eval("seen('main :is(input, button)').map(el => el.outerHTML)"), [], at)
                    self.assertFalse(tab.eval("one('[data-empty]').checkVisibility()"), at)
                    self.assertEqual(tab.eval("[...document.querySelectorAll('[data-pack] a')].filter(el => !el.href).length"), 0, at)
                    if path in (CATALOG, "themes/", "icons/"):
                        self.wears(tab, "theme-flexoki.0", "icons-reef.0")
                    tab.leave()
            # There is air under the pack's name, also where the chips are not.
            for path, under in (("themes/", ".x-stage .x-win"), ("icons/", ".x-samples")):
                for width in (1440, 390):
                    tab = self.open(browser, CATALOG + path, width=width)
                    gap = tab.eval(f"one('{under}').getBoundingClientRect().top - one('.x-worn').getBoundingClientRect().bottom")
                    self.assertGreaterEqual(gap, 8, f"{path} at {width} px")
            # A long name is small on a phone before any script.
            for width in (320, 390):
                tab = self.open(browser, CATALOG + "themes/", width=width, cookies={"glint-wear": "theme-gruvbox-material-collection.0~"})
                self.assertTrue(tab.eval("(el => el.scrollWidth <= el.clientWidth)(one('.x-worn h2'))"), f"at {width} px")
            # A card is a link then, dots and all, and so is a set.
            tab = self.open(browser, "/extensions/themes/")
            for selector, path in (('[data-pack="theme-nord"] .x-code', "/extensions/theme-nord/"),
                                   ('[data-pack="theme-gruvbox"] .dots i:nth-child(2)', "/extensions/theme-gruvbox/")):
                self.assertEqual(self.leads(tab, lambda: tab.click(selector)), path)
                self.assertEqual(tab.eval("[...document.querySelectorAll('main :is(input, button)')].filter(el => el.offsetWidth).length"), 0)
                tab.go(self.origin + "/extensions/themes/")
            tab.go(self.origin + CATALOG)
            self.assertEqual(self.leads(tab, lambda: tab.click(".x-kits li:first-child a")), "/extensions/theme-catppuccin/")

    def test_a_guides_commands_are_copied(self):
        with self.chrome() as browser:
            tab = self.open(browser, "/guides/two-accounts/", scripts=True)
            commands, copied, sent = tab.eval("""(() => {
                const copied = [], sent = [];
                navigator.clipboard.writeText = text => { copied.push(text); return Promise.resolve(); };
                umami.track = (name, data) => sent.push(`${name} ${data.command}`);
                const commands = seen('main .cmd').map(box => {
                    box.querySelector('button').click();
                    return box.querySelector('pre').textContent;
                });
                return Promise.resolve().then(() => [commands, copied, sent]);
            })()""", wait=True)
            self.assertGreater(len(commands), 5)
            self.assertEqual(copied, commands)
            self.assertTrue(all(event.startswith("copy ") for event in sent))
            self.assertEqual(len(set(sent)), len(commands), "each has a name of its own for the stats")

    def test_send_to_yourself(self):
        """Glint does not run on a phone: its visitor sends the page to their computer, by the phone's own sheet or by
        mail."""
        for lang in LANGS:
            home, copy = prefix(lang) + "/", strings(lang)
            hero = self.page(home, system="iphone").find(".hero")
            self.assertIn(copy["desktop_note"], hero.text(), lang)
            [mail] = hero.find_all(lambda n: (n.attrs.get("href") or "").startswith("mailto:?"))
            self.assertIn(copy["send_link"], mail.text(), lang)
            self.assertIn("https://tryglint.dev" + home, urllib.parse.unquote(mail.attrs["href"]), lang)
        self.assertTrue(self.page("/", system="android").find(".hero").find_all(
            lambda n: (n.attrs.get("href") or "").startswith("mailto:?")))
        self.assertNotIn(strings("en")["desktop_note"], self.page("/").text())
        with self.chrome() as browser:
            tab = self.open(browser, "/ru/", scripts=True, width=390, height=844, user_agent=UA["iphone"])
            tab.eval("""
                window.shared = [];
                window.mails = 0;
                document.addEventListener('click', event => {
                    if (event.defaultPrevented) return;
                    event.preventDefault();
                    mails++;
                });
                window.send = answer => {
                    Object.defineProperty(navigator, 'share', {configurable: true,
                        value: data => { shared.push(data.url); return answer(); }});
                    one('.hero a[href^=mailto]').click();
                };
                const fails = name => () => Promise.reject(new DOMException('', name));
                send(() => Promise.resolve());
                send(fails('AbortError'));       // The visitor closed the sheet: that is their answer.
                send(fails('NotAllowedError'));  // It would not open: the mail is left.
            """)
            self.until("the mail", lambda: tab.eval("mails") > 0)
            self.assertEqual(tab.eval("[mails, shared]"), [1, ["https://tryglint.dev/ru/"] * 3])

    # ----------------------------------------------------------------- Make it yours

    def test_make_it_yours(self):
        """Without scripts a pick changes the whole page, whatever the system and the cookie of the last visit say:
        the appearance with its marks and the canvas behind the page, the accent, the grays and the corners."""
        with self.chrome() as browser:
            for system, remembered in (("light", "dark"), ("dark", "light")):
                tab = self.open(browser, scheme=system, cookies={"glint-look": f"{remembered}.violet.slate.lyra"})
                accent = {"light": "a700", "dark": "a300"}[remembered]

                def wears(appearance, gray):
                    self.assertEqual(tab.eval("['.page', 'html'].map(part => style(part, 'backgroundColor'))"),
                                     [ground(appearance, gray)] * 2, f"{appearance} in a {system} system")
                    self.assertEqual(tab.eval("['.l-only', '.d-only'].map(mark => seen('.page ' + mark).length > 0)"),
                                     [appearance == "light", appearance == "dark"])
                    return tab.eval("""seen('.demo .w-title')
                        .map(el => getComputedStyle(el.parentElement).backgroundColor)""")

                def corners(name):
                    self.assertEqual(
                        tab.eval("""['.picker', '.lk', '.cta a.pill', '.hero a.chip']
                            .map(part => style(part, 'borderTopLeftRadius'))"""),
                        [shades("style", name)[corner] for corner in ("r-card", "r-card", "r-btn", "r-chip")])

                windows = wears(remembered, "slate")
                self.assertEqual(tab.eval("style('.figl > b', 'color')"), rgb(shades("accent", "violet")[accent]))
                corners("lyra")
                tab.click("label.apc:has(#ap-system)")
                others = wears(system, "slate")
                self.assertEqual(len(windows), 7)
                self.assertTrue(all(a != b for a, b in zip(windows, others)), "every example follows")
                tab.click(f"label.apc:has(#ap-{remembered})")
                self.assertEqual(wears(remembered, "slate"), windows)
                tab.click(f"label.apc:has(#ap-{system})")
                wears(system, "slate")
                tab.click(f"label.apc:has(#ap-{remembered})")
                tab.click("label.dot.sw-rose")
                self.assertEqual(tab.eval("style('.figl > b', 'color')"), rgb(shades("accent", "rose")[accent]))
                tab.click("label.opt:has(#g-neutral)")
                wears(remembered, "neutral")
                tab.click("label.opt:has(#st-rhea)")
                corners("rhea")

    def test_the_look_is_remembered(self):
        """A pick is kept for a year and every page wears it. A value that the site does not know is ignored."""
        for value, worn in (("dark.violet.slate.lyra", ["dark", "violet", "slate", "lyra"]),
                            ("dusk.violet.slate.lyra", ["system", "emerald", "neutral", "maia"])):
            for path in [*KINDS, "/ru/", "/nope/"]:
                page = Page(self.get(path, cookie=f"glint-look={value}").text)
                self.assertEqual([page.find(".page").attrs.get(f"data-{part}")
                                  for part in ("look", "accent", "gray", "style")], worn, path)
                if picker := page.find(".lk"):
                    self.assertEqual([n.attrs["id"].split("-")[1] for n in picker.find_all("input")
                                      if "checked" in n.attrs], worn, path)
        with self.chrome() as browser:
            tab = self.open(browser, scripts=True)
            tab.click("label.dot.sw-rose")
            tab.click("label.opt:has(#st-sera)")
            [cookie] = [c for c in tab.send("Network.getCookies", urls=[self.origin + "/"])["cookies"]
                        if c["name"] == "glint-look"]
            self.assertEqual([cookie[key] for key in ("value", "path", "sameSite", "secure")],
                             ["system.rose.neutral.sera", "/", "Lax", True])
            self.assertAlmostEqual(cookie["expires"] - time.time(), 365 * 24 * 60 * 60, delta=120)
            tab.go(self.origin + "/numbers/")
            self.assertEqual(tab.eval("document.querySelector('.page').dataset.accent"), "rose")

    def test_the_first_bytes_wear_the_look(self):
        """A browser paints the landing page before its pickers arrive: no reload shows another look first."""
        text = self.get("/", cookie="glint-look=dark.violet.slate.lyra").text
        with self.chrome() as browser:
            tab = browser.tab(javascript=False)
            tab.go(self.origin + "/nope/", settle=0)
            tab.send("Page.setDocumentContent", frameId=tab.send("Page.getFrameTree")["frameTree"]["frame"]["id"],
                     html=text[:re.search(r'<input[^>]*type="radio"', text).start()])
            self.until("its sheets", lambda: tab.eval(
                """[...document.querySelectorAll('link[rel="stylesheet"]')].every(link => link.sheet)
                    && getComputedStyle(document.querySelector('.page')).colorScheme === 'dark'"""))
            self.assertEqual(tab.eval("""(() => {
                const style = selector => getComputedStyle(document.querySelector(selector));
                return [document.querySelectorAll('input').length, style('.page').backgroundColor,
                    style('.cta a.pill').borderTopLeftRadius, style('.logo .gem-600').fill];
            })()"""), [0, ground("dark", "slate"), "0px", rgb(shades("accent", "violet")["a600"])])

    def test_the_logo_and_the_icon_wear_the_accent(self):
        """The logo is the brand's own drawing with the gem in the accent and the name in the appearance's ink. The
        tab's icon is the accent's."""
        shades_of = {"#004f3b": "900", "#006045": "800", "#009966": "600", "#00bc7d": "500", "#5ee9b5": "300",
                     "#a4f4cf": "200"}
        drawing = [(re.search(r'(?:\bd|points)="([^"]+)"', attrs).group(1),
                    shades_of.get(re.search(r'fill="([^"]+)"', attrs).group(1).lower()))
                   for attrs in re.findall(r"<(?:path|polygon)\b([^>]*)>",
                                           (SITE / "brand" / "logo-on-light.svg").read_text(encoding="utf-8"))]
        self.assertGreater(len([shade for _, shade in drawing if shade]), 8)

        def icon(page):
            """The icon of the look's accent. The file for search engines is named by its largest size alone: with all
            four named, Chrome takes it for its tab in place of this one."""
            links = {n.attrs["href"]: n.attrs for n in page.find_all(lambda n: n.attrs.get("rel") == "icon")}
            self.assertEqual(links.pop("/favicon.ico")["sizes"], "64x64")
            [(href, attrs)] = links.items()
            self.assertEqual(attrs["type"], "image/svg+xml")
            return href

        icons = {}
        for accent, cookie in (("emerald", None), ("rose", "glint-look=light.rose.neutral.maia")):
            for path in [*KINDS, "/ru/", "/nope/"]:
                page = Page(self.get(path, cookie=cookie).text)
                self.assertEqual([(n.attrs.get("d") or n.attrs.get("points"),
                                   next((c[4:] for c in n.classes() if c.startswith("gem-")), None))
                                  for n in page.find(".logo").find_all(lambda n: n.tag in ("path", "polygon"))],
                                 drawing, path)
                self.assertEqual(icon(page), icons.setdefault(accent, icon(page)), path)
        for file in (SITE / "brand" / "icons").glob("*.svg"):
            page = self.page("/", cookie=f"glint-look=light.{file.stem}.neutral.maia")
            self.assertEqual(self.get(icon(page)).body, file.read_bytes(), file.stem)
        ico = self.get("/favicon.ico").body
        self.assertEqual({tuple(ico[6 + 16 * i:8 + 16 * i]) for i in range(struct.unpack("<H", ico[4:6])[0])},
                         {(16, 16), (32, 32), (48, 48), (64, 64)})

        gem = """[...document.querySelectorAll('.navpill .logo [class*="gem-"]')].map(facet => {
            const {fill, stroke} = getComputedStyle(facet);
            return [facet.getAttribute('class').slice(4), fill, stroke === 'none' ? fill : stroke];
        })"""

        def in_accent(tab, accent):
            scale = shades("accent", accent)
            for shade, fill, stroke in tab.eval(gem):
                self.assertEqual((fill, stroke), (rgb(scale["a" + shade]),) * 2, f"{accent} {shade}")

        with self.chrome() as browser:
            tab = self.open(browser, scripts=True, scheme="dark")
            in_accent(tab, "emerald")
            tab.click("label.dot.sw-rose")
            in_accent(tab, "rose")
            self.assertEqual(tab.eval("""one('link[rel="icon"][type="image/svg+xml"]').getAttribute('href')"""),
                             icons["rose"])
            tab.click("label.apc:has(#ap-light)")
            self.assertEqual(tab.eval("style('.logo .wm', 'fill')"), rgb("#0a0a0a"))
            tab.click("label.apc:has(#ap-dark)")
            self.assertEqual(tab.eval("style('.logo .wm', 'fill')"), rgb("#fafafa"))
            tab = self.open(browser, "/install/", scheme="dark", cookies={"glint-look": "light.violet.neutral.maia"})
            in_accent(tab, "violet")
            self.assertEqual(tab.eval("style('.logo .wm', 'fill')"), rgb("#0a0a0a"))

    def leave(self, tab, path):
        """Goes on to `path` as a visitor does, from the page itself: a browser keeps it for Back."""
        tab.eval("window.kept = true")
        tab.events.clear()
        tab.eval(f"setTimeout(() => {{ location.href = '{path}' }})")
        tab.wait_for("Page.loadEventFired")
        tab.wait_hydrated()

    def back(self, tab, path, appearance):
        """Goes back, until the page is `path` in `appearance`."""
        tab.eval("setTimeout(() => history.back())")
        state = """(page => [location.pathname, document.readyState, page && getComputedStyle(page).colorScheme]
            .join(' '))(document.querySelector('.page'))"""
        deadline = time.monotonic() + HANG_GUARD
        seen = None
        while seen != f"{path} complete {appearance}":
            self.assertLess(time.monotonic(), deadline, f"Back to {path} in {appearance}: {seen}")
            time.sleep(0.05)
            try:
                seen = tab.eval(state)
            except RuntimeError as error:
                seen = str(error)  # The page was on its way out as it was asked.
        tab.wait_hydrated()

    def test_back_keeps_the_page(self):
        """Back shows the page as it was left, and in the look picked since, on another page or in another tab."""
        pick = "document.getElementById('%s').click()"
        picked = "document.getElementById('%s').checked"
        with self.chrome() as browser:
            tab = self.open(browser, scripts=True)
            tab.eval(pick % "lsp-rename")
            tab.eval(pick % "ap-light")
            self.leave(tab, "/install/")
            self.back(tab, "/", "light")
            self.assertTrue(tab.eval("window.kept"), "the page itself comes back, not a new load of it")
            self.assertTrue(tab.eval(picked % "lsp-rename"))
            self.leave(tab, "/ru/")
            tab.eval(pick % "ap-dark")
            self.back(tab, "/", "dark")
            self.assertTrue(tab.eval(picked % "ap-dark"))
            # The look was picked in another tab before the visitor went on.
            tab.go(self.origin + "/install/", hydrated=True)
            tab.send("Network.setCookie", name="glint-look", value="light.emerald.neutral.maia", url=self.origin,
                     path="/")
            self.leave(tab, "/")
            self.back(tab, "/install/", "light")

    def test_back_without_a_kept_page(self):
        """A browser that did not keep the page loads it. The picks it remembers for the page's pickers are older than
        the cookie, and must not take over from it."""
        with self.chrome("--disable-features=BackForwardCache") as browser:
            tab = self.open(browser, scripts=True)
            self.leave(tab, "/ru/")
            tab.eval("document.getElementById('ap-dark').click()")
            self.back(tab, "/", "dark")
            self.assertEqual(tab.eval("[!!window.kept, document.getElementById('ap-dark').checked]"), [False, True])

    # ----------------------------------------------------------------- the examples

    # A picker, what it is picked by, and what its example then shows: in English and in Russian.
    VIEWS = (
        ("work-wrap", ("Codex is building · 6m", "Stop"), ("Codex делает задачу · 6 мин", "Остановить")),
        ("work-config", ("Your turn: merge", "Merge into main"), ("Ваш ход: влейте", "Влить в main")),
        ("work-glide", ("Your turn: Claude asks you", "Open Chat"), ("Ваш ход: Claude спрашивает вас", "Открыть чат")),
        ("agents-file", ("fn paint_carets",), ("fn paint_carets",)),
        ("agents-island", ("Run this command?",), ("Выполнить команду?",)),
        ("diff-side", ("Side by side",), ("Рядом",)),
        ("diff-inline", ("Inline",), ("В строке",)),
        ("lsp-completion", ("ease_out_cubic",), ("ease_out_cubic",)),
        ("lsp-hover", ("Returns the current point",), ("Возвращает текущую позицию",)),
        ("lsp-references", ("2 references",), ("2 ссылки",)),
        ("lsp-rename", ("Rename",), ("Переименовать",)),
        ("lsp-quick-fix", ("unused",), ("неиспользуемый",)),
        ("pop-all", ("Recent",), ("Недавние",)),
        ("pop-search", ("2 matches",), ("2 совпадения",)),
        ("pop-actions", ("Open Agent Chat",), ("Открыть чат",)),
    )

    def test_demo_views(self):
        """Every choice in every example shows its own view and hides the others, without scripts."""
        with self.chrome() as browser:
            for path, column in (("/", 1), ("/ru/", 2)):
                tab = self.open(browser, path)
                self.assertEqual(tab.eval("seen('.demo').length"), 7)
                for row in self.VIEWS:
                    with self.subTest(path=path, pick=row[0]):
                        tab.click(f"label:has(#{row[0]})")
                        [view] = tab.eval(f"""seen('.demo .alt').map(el => el.innerText)
                            .filter((_, i) => seen('.demo .alt')[i].closest('section').querySelector('#{row[0]}'))""")
                        for words in row[column]:
                            self.assertIn(words, view)
                        if row[0].startswith("work-"):
                            card = tab.eval(f"one('label:has(#{row[0]})').innerText")
                            self.assertEqual(re.search("You:|Вы:", card) is None,
                                             re.search("Your turn|Ваш ход", view) is None, f"whose turn: {card}")
                        if row[0].startswith("lsp-") and row[0] != "lsp-completion":
                            # The half-typed word is the completion's alone.
                            self.assertNotRegex(tab.eval("one('.language .code').innerText"), r"let t = ea(?:\s|$)")
                        self.assertLessEqual(tab.eval("seen('.language .caret').length"), 1)
                self.assertIn("Visual Studio Code", tab.eval("one('.twocol .demo').innerText"))
                for task, (file, _, _, line) in TASKS.items():
                    with self.subTest(path=path, task=task):
                        tab.click(f"label:has(#task-{task})")
                        [changes] = tab.eval("seen('#agents-tour .changes').map(el => el.innerText)")
                        self.assertIn(file, changes)
                        for view, words in (("island", self.CHATS[path][task]), ("file", line)):
                            tab.click(f"label:has(#agents-{view})")
                            [shown] = tab.eval("seen('#agents-tour .alt').map(el => el.innerText)")
                            self.assertIn(words, shown)

    # What the three chats are about.
    CHATS = {"/": {"glide": "caret glide", "wrap": "word wrap", "config": "config loader"},
             "/ru/": {"glide": "ход курсора", "wrap": "тест переноса слов", "config": "загрузчик настроек"}}

    def test_the_speed_ruler(self):
        """The ruler's mark stands at the measured time, in every width, and its ink is the page's."""
        numbers = json.loads((SITE / "content" / "numbers.json").read_text(encoding="utf-8"))
        keystroke = median(numbers["keystroke"]["runs_ms"])
        with self.chrome() as browser:
            for width in (390, 1440):
                with self.subTest(width=width):
                    tab = self.open(browser, "/ru/", scripts=True, width=width, scheme="dark")
                    tab.eval("""
                        window.art = one('.pace canvas');
                        // The bright mark above the axis, whose length is one frame of 120 Hz.
                        window.mark = () => {
                            const y = art.height - Math.round(74 * art.height / art.clientHeight);
                            const row = art.getContext('2d').getImageData(0, y, art.width, 1).data;
                            return row.findIndex((value, i) => i % 4 === 3 && value > 195) / row.length;
                        };
                        art.scrollIntoView();""")
                    self.until("the ruler", lambda: tab.eval("one('.pace em').hidden && mark() > 0"))
                    mark, sharp, right = tab.eval(
                        "[mark(), art.width >= art.clientWidth, art.getBoundingClientRect().right]")
                    self.assertAlmostEqual(mark, keystroke * 120 / 1000, delta=.01)
                    self.assertTrue(sharp)
                    self.assertLessEqual(right, width)
            tab.media(prefers_color_scheme="light", prefers_reduced_motion="reduce")
            # An opaque part of the figures, away from the sign.
            self.until("the ink", lambda: tab.eval("""style('.pace canvas', 'color') === 'rgb(10, 10, 10)' &&
                (ink => ink.some((value, i) => i % 4 === 3 && value === 255 && ink[i - 3] === 10))(
                    art.getContext('2d').getImageData(0, 0, art.width * .5, art.height * .55).data)"""))

    def test_demo_fidelity(self):
        """The examples look like Glint's own window: a change is a line of the file beside it, a changed line reads
        as code, and the chat that waits for the visitor stands first."""
        with self.chrome() as browser:
            for width in (1440, 390):
                tab = self.open(browser, width=width)
                for view in ("inline", "side"):
                    with self.subTest(width=width, view=view):
                        tab.click(f"label:has(#diff-{view})")
                        signs, indents, colors, text, wrapped = tab.eval("""(() => {
                            const lines = seen('.git .cl').filter(el => el.querySelector('.ln'));
                            const line = text => lines.find(el => el.textContent.includes(text));
                            const code = el => el.textContent.slice(el.querySelector('.ln').textContent.length);
                            const sign = text => getComputedStyle(line(text).querySelector('.ln'), '::after').content;
                            const added = line('caret.glide.progress');
                            return [[sign('caret.glide.progress'), sign('let at = caret.to')],
                                [added, line('for caret in')].map(el => code(el).search(/\\S/)),
                                new Set([...added.querySelectorAll('span')].map(el => getComputedStyle(el).color)).size,
                                code(added),
                                // A line that wraps still starts beside its number.
                                lines.filter(el => {
                                    const texts = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
                                    const number = el.querySelector('.ln');
                                    let text;
                                    while ((text = texts.nextNode()) && (number.contains(text) || !text.data.trim()));
                                    if (!text) return false;
                                    const first = document.createRange(), at = text.data.search(/\\S/);
                                    first.setStart(text, at);
                                    first.setEnd(text, at + 1);
                                    return first.getBoundingClientRect().top - number.getBoundingClientRect().top > 8;
                                }).map(el => el.textContent)];
                        })()""")
                        self.assertEqual(signs, ['"+"', '"−"'])
                        self.assertEqual(indents[0] - indents[1], 4, "a line in the loop is one step deeper")
                        self.assertGreaterEqual(colors, 3, "a changed line is highlighted")
                        self.assertNotIn("+", text)
                        self.assertEqual(wrapped, [])
            tab = self.open(browser)
            self.assertNotIn("+1", tab.eval("one('.git .row.sel').innerText"))
            for task in ("wrap", "config"):  # The first task shows a change to Cargo.toml beside element.rs.
                tab.click(f"label:has(#task-{task})")
                tab.click("label:has(#agents-file)")
                file, changes = tab.eval("""['.code', '.changes'].map(part =>
                    seen(`#agents-tour ${part} .cl`).map(el => {
                        const number = el.firstChild.textContent;
                        return [Number(number), el.innerText.slice(number.length).replace(/^\\s*\\+/, '').trim()];
                    }))""")
                self.assertTrue(changes, task)
                for number, text in changes:
                    self.assertEqual(dict(file)[number], text, task)
            tab.click("label:has(#task-glide)")
            name, tools, first, status, changes = tab.eval("""['.w-name', '.chats .tabs', '.chats label', '.status',
                '.changes'].map(part => seen('#agents-tour .demo ' + part)[0].innerText)""")
            self.assertEqual(name.strip(), "glint")
            for text, part in (("Work", tools), ("Chats", tools), ("!", first), ("Rust", status),
                               ("Merge into main", changes)):
                self.assertIn(text, part)
            for view in ("file", "island"):
                tab.click(f"label:has(#agents-{view})")
                tabs = tab.eval("""seen('#agents-tour .task .alt .tab')
                    .map(el => [el.innerText.trim(), el.classList.contains('on')])""")
                self.assertEqual(tabs[1][0], "element.rs", "the chat and its file are neighbours")
                self.assertEqual([on for _, on in tabs[:2]], [view == "island", view == "file"])

    def test_story_choice(self):
        """One task is picked in all three examples at once, whichever it is picked in, and also
        when it was picked before the scripts started."""
        with self.chrome() as browser:
            tab = browser.tab()
            tab.send("Page.addScriptToEvaluateOnNewDocument", source="""
                const early = new MutationObserver(() => {
                    const pick = document.querySelector('#hero-wrap');
                    if (pick) { early.disconnect(); pick.click(); }
                });
                early.observe(document, {childList: true, subtree: true});
            """)
            tab.go(self.origin + "/", settle=0, hydrated=True)
            for example, task in ((None, "wrap"), ("work", "config"), ("task", "glide"), ("hero", "wrap")):
                file, branch, agent, line = TASKS[task]
                with self.subTest(example=example, task=task):
                    if example:
                        tab.click(f"label:has(#{example}-{task})")
                    self.assertTrue(tab.eval(f"""['hero', 'work', 'task']
                        .every(group => document.getElementById(`${{group}}-{task}`).checked)"""))
                    parts = {".stage .win": (file, branch), "#work .demo": (branch,),
                             "#agents-tour .desk": (file, line), ".agents2 .win": (file, agent)}
                    for view in ("side", "inline"):
                        tab.click(f"label:has(#diff-{view})")
                        parts[".git"] = (file, branch, line) + ((f"Send to {agent}",) if view == "inline" else ())
                        for part, words in parts.items():
                            text = tab.eval(f"document.querySelector('{part}').innerText")
                            for word in words:
                                self.assertIn(word, text, part)
                    chat = tab.eval("document.querySelector('.agent-example').innerText")
                    self.assertEqual("Run this command?" in chat, task == "glide")

    def test_the_language_tools(self):
        """A tool is picked by a press or by the arrow keys, with a ring on its name. A narrow screen has all five
        names and one explanation. The block scrolls with the page, and only the visitor changes the pick."""
        with self.chrome() as browser:
            for width, height in ((320, 736), (390, 720), (820, 900), (1440, 900)):
                with self.subTest(width=width):
                    tab = self.open(browser, "/ru/", scripts=True, motion="no-preference", width=width, height=height)
                    before, after = tab.eval("""(async () => {
                        const place = () => ['.lsp', '.language'].map(part => one(part).getBoundingClientRect().top);
                        const scroll = by => new Promise(done => {
                            scrollBy({top: by, behavior: 'instant'});
                            requestAnimationFrame(() => requestAnimationFrame(done));
                        });
                        await scroll(place()[0] - 120);
                        const before = place();
                        for (const by of [150, 150, 150]) await scroll(by);
                        return [before, place()];
                    })()""", wait=True)
                    for was, now in zip(before, after):
                        self.assertAlmostEqual(was - now, 450, delta=2)
                    self.assertTrue(tab.eval("one('#lsp-completion').checked"))

                    tab.eval("""one('.vt').scrollIntoView({behavior: 'instant', block: 'center'});
                        one('#lsp-completion').focus({preventScroll: true}); window.y = scrollY""")
                    tab.press("ArrowRight")
                    self.assertTrue(tab.eval("""document.activeElement === one('#lsp-hover')
                        && seen('.alt-hover').length === 1 && Math.abs(scrollY - y) < 4"""))
                    shown, ring = tab.eval("""(() => {
                        const label = one('#lsp-hover').parentElement, name = label.querySelector('b');
                        const box = name.getBoundingClientRect();
                        return [box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight,
                            [label, name].some(el => getComputedStyle(el).outlineStyle === 'solid')];
                    })()""")
                    self.assertTrue(shown and ring)

                    for tool in ("references", "completion"):
                        # A press moves the name alone: its text is in its place from the first frame.
                        pressed, still = tab.eval(f"""(() => {{
                            const label = one('#lsp-{tool}').parentElement, text = label.querySelector('span');
                            const place = () => {{
                                const row = one('.vt').getBoundingClientRect(), box = text.getBoundingClientRect();
                                return [box.left - row.left, box.top - row.top, box.width].map(Math.round);
                            }};
                            one('#lsp-{tool}').click();
                            const [press] = label.getAnimations({{subtree: true}})
                                .filter(a => !(a instanceof CSSTransition));
                            press.pause();
                            press.currentTime = 0;
                            const pressed = place();
                            press.finish();
                            return [pressed, place()];
                        }})()""")
                        self.assertEqual(pressed, still, tool)
                        if width < 820:
                            names, texts = tab.eval("""['b', 'span']
                                .map(part => seen('.vt ' + part).map(el => el.innerText))""")
                            self.assertEqual((len(names), texts), (5, [strings("ru")[f"lsp_{tool}_text"]]))
                            self.assertEqual(tab.eval("""seen('.vt label').map(el => el.getBoundingClientRect())
                                .filter(box => box.left < 0 || box.right > innerWidth || box.height < 40).length"""), 0)
                            self.assertTrue(tab.eval(f"""(view => view.offsetTop + view.offsetHeight
                                <= one('.language').clientHeight)(one('.alt-{tool}'))"""), "the view is whole")


if __name__ == "__main__":
    unittest.main()
