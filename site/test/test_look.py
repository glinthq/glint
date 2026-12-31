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

from harness import CATALOG, CATALOG_LANGS, CATALOG_PAGES, GUIDE_PAGES, HANG_GUARD, LANGS, PAGES, REPOSITORY, SITE, UA, Page, SiteTest, prefix, strings

# One page of each kind.
KINDS = [*PAGES, "/compare/cursor/", CATALOG, "/extensions/figma/", "/ru/extensions/ruff/"]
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
            // Nor the pictures of the catalog's themes: their colors are their authors'.
            const words = [...document.querySelectorAll('body *')].filter(el => el.checkVisibility()
                && !el.closest('script, .vh, .card:not(.pick), pre.x-code, .x-code pre')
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
            const heights = {'.chip, .chips > li, .src > span, .opt, .tag, .copy': 32, '.badge, .state': 24};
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
                for path in [*PAGES, *GUIDE_PAGES, *CATALOG_PAGES, "/extensions/figma/", "/ru/extensions/ruff/"]:
                    off = self.open(browser, path, width=width).eval(measure)
                    self.assertEqual(off[:20], [], f"{path} at {width} px: {len(off)} off the scale")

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
            for width in (320, 1920):
                for path in [*PAGES[1:], *GUIDE_PAGES, *CATALOG_PAGES, *(LONG if width == 320 else [])]:
                    tab = self.open(browser, path, width=width)
                    wide, out, pictures = tab.eval("""[
                        document.documentElement.scrollWidth,
                        [...document.querySelectorAll('main *')].filter(el => el.getClientRects().length
                            && !el.closest('.scroll, .cmd, .x-code') && el.getBoundingClientRect().right > innerWidth + 1)
                            .map(el => `${el.tagName} ${el.className}`),
                        [...new Set(seen('main img').map(el => el.className))]]""")
                    # Left open, these pages took gigabytes, and the server's Chrome stopped answering.
                    tab.leave()
                    self.assertEqual((wide, out), (width, []), f"{path} at {width} px")
                    if path in GUIDE_PAGES:
                        self.assertEqual(pictures, ["l-only"], f"{path}: one picture of the two")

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
        motion is on no other page, and what needs a script is not shown without one."""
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
            for path in ("/install/", "/ru/changelog/", CATALOG, "/extensions/figma/"):
                self.assertLess(weight(browser, path), min(home) - 5_000, path)
            self.assertEqual(self.open(browser, "/install/").eval("""[...document.querySelectorAll('.copy')]
                .map(button => button.checkVisibility({visibilityProperty: true}))"""), [False] * 4)
        clients = {file.relative_to(SITE).as_posix() for folder in ("app", "components", "lib")
                   for file in (SITE / folder).rglob("*.ts*")
                   if re.match(r"""\s*(//.*\n\s*)*["']use client["']""", file.read_text(encoding="utf-8"))}
        self.assertEqual(clients, {"components/catalog-search.tsx", "components/copy-button.tsx", "components/look-memory.tsx"})

    # ----------------------------------------------------------------- the catalog of extensions

    SHOWN = """[...document.querySelectorAll('[data-find]')].filter(el => el.checkVisibility())
        .map(el => el.querySelector('b').textContent)"""

    def look_for(self, tab, words):
        """The names shown once the words are typed instead of what was in the field."""
        tab.eval("(() => { one('.x-find input').focus(); one('.x-find input').select(); })()")
        if words:
            tab.send("Input.insertText", text=words)
        else:
            tab.press("Backspace")
        return tab.eval(self.SHOWN)

    def test_the_catalog_search(self):
        """The field finds by the name, the words, a keyword and a file's ending, in any case. A category shows only
        its own, both work together, and twelve themes wait for a button."""
        texts = {lang: json.loads((SITE / "content" / f"catalog.{lang}.json").read_text(encoding="utf-8"))
                 for lang in CATALOG_LANGS}
        themes = json.loads((SITE / "content" / "themes.json").read_text(encoding="utf-8"))
        self.assertEqual(len(themes), 24)
        searches = {
            "en": [("FIGMA", ["Figma"]), ("issue", ["GitHub", "Linear", "Sentry", "Atlassian"]), (".py", ["Ruff"]),
                   ("dracula", ["Dracula"]),
                   ("billing", ["Stripe"]), (".tsx", ["TypeScript and JavaScript", "Prettier", "Biome"]), ("макеты", ["Figma"])],
            "ru": [("billing", ["Stripe"]), ("payments", ["Stripe"]), ("figma", ["Figma"]), ("МАКЕТЫ", ["Figma"]), (".py", ["Ruff"]), ("dracula", ["Dracula"])],
        }
        category = "one('.x-cats button:nth-child({})').click()"
        pressed = "[...document.querySelectorAll('.x-cats button')].map(el => el.getAttribute('aria-pressed') === 'true')"
        groups = "[...document.querySelectorAll('[data-group]')].filter(el => el.checkVisibility()).map(el => el.id)"
        with self.chrome() as browser:
            for lang in CATALOG_LANGS:
                t = texts[lang]
                tab = self.open(browser, prefix(lang) + CATALOG, scripts=True)
                everything = tab.eval(self.SHOWN)
                self.assertEqual(len(everything), 14 + 12)
                for words, names in searches[lang]:
                    found = self.look_for(tab, words)
                    self.assertEqual(found, names, f"{lang}: {words}")
                    self.assertEqual(tab.eval("one('.x-find [aria-live]').textContent"), f"{t['found']} {len(found)}")
                # A theme past the first twelve is found with no button pressed.
                self.assertEqual(self.look_for(tab, themes[-1]["name"]), [themes[-1]["name"]])
                self.assertIsNone(tab.eval("seen('.x-more')[0] || null"))
                # Nothing found says so.
                self.assertEqual(self.look_for(tab, "qqqq"), [])
                self.assertIn(t["empty_title"], tab.eval("one('[data-empty]').innerText"))
                self.assertEqual(self.look_for(tab, ""), everything)
                self.assertFalse(tab.eval("one('[data-empty]').checkVisibility()"))
                # A category, and the words in it.
                for number, name in enumerate(("connectors", "languages", "themes"), 2):
                    tab.eval(category.format(number))
                    self.until(name, lambda: tab.eval(pressed) == [at == number for at in range(1, 5)])
                    self.assertEqual(tab.eval(groups), [name])
                self.assertEqual(self.look_for(tab, "figma"), [])
                tab.eval(category.format(2))
                self.assertEqual(tab.eval(self.SHOWN), ["Figma"])
                self.look_for(tab, "")
                tab.eval(category.format(1))
                self.assertEqual(tab.eval(self.SHOWN), everything)
                # The rest of the themes, and the keyboard stands on the first of them.
                self.assertIn("24", tab.eval("one('.x-more').textContent"))
                tab.eval("one('.x-more').focus()")
                tab.press("Enter")
                self.until("all the themes", lambda: len(tab.eval(self.SHOWN)) == 14 + 24)
                self.assertEqual(tab.eval("document.activeElement.querySelector('b').textContent"), themes[12]["name"])
                self.assertIsNone(tab.eval("seen('.x-more')[0] || null"))
                # What the keyboard stands on has a ring.
                tab.eval("one('.x-find input').focus()")
                self.assertNotEqual(tab.eval("style('.x-find label', 'boxShadow')"), "none", "the field")
                for selector in (".x-cats button", ".x-item", ".x-card"):
                    tab.eval(f"one('{selector}').focus()")
                    tab.press("Tab")
                    self.assertNotEqual(tab.eval("getComputedStyle(document.activeElement).boxShadow"), "none", selector)
                tab.close()

    def test_the_catalog_without_a_script(self):
        """It is one long list then, with every theme and nothing that does not work."""
        with self.chrome() as browser:
            for path in CATALOG_PAGES:
                tab = self.open(browser, path)
                self.assertEqual(len(tab.eval(self.SHOWN)), 14 + 24)
                self.assertEqual(tab.eval("seen('main :is(input, button)').length"), 0)
                self.assertFalse(tab.eval("one('[data-empty]').checkVisibility()"))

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
