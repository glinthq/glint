#!/usr/bin/env python3
"""The motion of the landing page. It does not hold back a deploy: deploy.sh runs these tests last,
with the new site live.

    python3 site/test/test_site.py motion        # or one test: python3 site/test/test_motion.py Motion.test_speed_loop
"""

import json
import unittest

from harness import HANG_GUARD, SITE, UA, SiteTest

# The entrances last a second or two and play once. On a busy machine a command can reach the page later than
# that: the entrance is over, and the test that waits for it fails on a page that is fine. So an animation that
# runs once has next to no speed (it stays "running", and the page can still cancel, pause or seek it) except
# while a promise that a test awaits is pending. Not the rate 0: getAnimations() leaves out an animation that
# would never get past its delay. Loops and transitions are left alone, and so is whatever the page draws frame
# by frame.
HOLD_MOTION = """{
  const still = 1e-6;
  let awaited = 0;
  const once = a => !(a instanceof CSSTransition) && a.effect?.getTiming().iterations === 1;
  const pace = rate => {
    for (const a of document.getAnimations()) if (once(a) && a.playbackRate !== rate) a.playbackRate = rate;
  };
  const {animate} = Element.prototype;
  Element.prototype.animate = function (...args) {
    const animation = animate.apply(this, args);
    if (!awaited && once(animation)) animation.playbackRate = still;
    return animation;
  };
  window.whilePlaying = async look => {
    if (!awaited++) pace(1);
    try { return await look(); } finally { if (!--awaited) pace(still); }
  };
}"""

# What the tests' expressions are made of. `played` are the effects of an element that run once, `put` scrolls its
# top to a place in the window, `show` a part of it into the window: from below, or with a minus from above. `told`
# waits until the page knows that an element is in view or out of it: its own observers hear of that when this one does,
# on a busy machine some frames after the scroll.
HELPERS = """
  window.one = selector => document.querySelector(selector);
  window.box = selector => one(selector).getBoundingClientRect();
  window.style = (selector, name) => getComputedStyle(one(selector))[name];
  window.once = a => !(a instanceof CSSTransition) && a.effect.getTiming().iterations === 1;
  window.played = selector => (one(selector)?.getAnimations({subtree: true}) ?? []).filter(once);
  window.plays = selector => played(selector).length > 0;
  window.frames = async (count = 3) => { while (count--) await new Promise(requestAnimationFrame); };
  window.jump = selector => one(selector).scrollIntoView({behavior: 'instant', block: 'center'});
  window.put = async (selector, top) => {
    scrollBy({top: box(selector).top - top, behavior: 'instant'});
    await frames();
  };
  window.show = (selector, part) => {
    const {height} = box(selector);
    return put(selector, part > 0 ? innerHeight - part * height : -(1 + part) * height);
  };
  window.told = async (selector, seen) => {
    await new Promise(done => new IntersectionObserver((entries, observer) => {
      if (entries.at(-1).isIntersecting !== seen) return;
      observer.disconnect();
      done();
    }).observe(one(selector)));
    await frames();
  };
"""


class Motion(SiteTest):

    def play(self, browser, path="/", **options):
        """A tab with motion on, whose animations stand still but for the time a test awaits something in the page
        (`HOLD_MOTION`)."""
        tab = browser.tab(motion="no-preference", **options)
        tab.send("Page.addScriptToEvaluateOnNewDocument", source=HOLD_MOTION)
        tab.held = True
        tab.go(self.origin + path, hydrated=True, settle=0)
        tab.eval(HELPERS)
        return tab

    def frame(self, tab, holds, act=""):
        """Waits for a frame in which `holds`. `act` runs in the page right before: what it sets off may last a
        moment, and on a busy machine be over by the time a second call reaches the page."""
        self.assertTrue(tab.eval(f"""new Promise(done => {{
            const end = performance.now() + {HANG_GUARD * 500};
            {act};
            (function look() {{
                if ({holds}) done(true);
                else if (performance.now() > end) done(false);
                else requestAnimationFrame(look);
            }})();
        }})""", wait=True), holds)

    def rests(self, tab, count):
        """Whether `count` stays what it is for longer than the sign ever takes from one frame to the next."""
        return tab.eval(f"""(async () => {{
            const before = {count}, end = performance.now() + 300;
            while (performance.now() < end) await frames(1);
            return {count} === before;
        }})()""", wait=True)

    # ----------------------------------------------------------------- the entrances

    # What plays when the first of a row is in the middle of the window.
    EXAMPLES = (
        (".stage .cur",), (".board .cols", ".board .alt"), (".chats", ".task .alt", ".task .changes"),
        (".git .added .cl",), (".picker .mk", ".agents2 .chat", ".agents2 .perm"), (".language .ci",), (".chips .hot",),
        (".palette .row",), (".twocol .pair .steps",), (".dots-a .dot", ".spm .code"), (".spec .state",), (".bigword",),
    )
    # What some of them put on the page for as long as they play.
    LAYERS = ".stage .cur [aria-hidden], .chips li span, .keycaps, .swatch-flight, .bigword span"

    def test_every_example_plays_when_scrolled_to(self):
        """An example plays when it comes into view, and its words stay readable. Then nothing of it is left, a small
        scroll starts nothing, and the next visit plays it again."""
        with self.chrome() as browser:
            tab = self.play(browser)
            for examples in self.EXAMPLES:
                with self.subTest(examples):
                    self.frame(tab, f"{list(examples)}.every(plays)", act=f"jump('{examples[0]}')")
                    # The first window types at its caret, and the palette folds into its keys.
                    faded, painted = tab.eval(f"""(() => {{
                        const effects = document.getAnimations().filter(a => once(a)
                            && !a.effect.target.closest('{self.LAYERS}, .page > span, .palette'));
                        const steps = a => a.effect.getKeyframes();
                        return [effects.filter(a => !a.effect.target.closest('.stage')
                                && steps(a).some(step => step.opacity < .7)),
                            effects.filter(a => ['boxShadow', 'backgroundColor', 'borderColor']
                                .some(name => new Set(steps(a).map(step => step[name])).size > 1))]
                            .map(list => list.map(a => a.effect.target.className));
                    }})()""")
                    self.assertEqual((faded, painted), ([], []))
                    self.assertEqual(tab.eval(f"""(async () => {{
                        for (const a of document.getAnimations()) if (once(a)) a.finish();
                        await frames();
                        scrollBy({{top: -15, behavior: 'instant'}});
                        await frames();
                        return [{list(examples)}.filter(plays), document.querySelectorAll('{self.LAYERS}').length];
                    }})()""", wait=True), [[], 0], "it is over")
            for examples in self.EXAMPLES:
                with self.subTest(examples, visit=2):
                    self.frame(tab, f"{list(examples)}.every(plays)", act=f"jump('{examples[0]}')")

    # A window, an example, how much of it is seen when it still waits and when it plays (with a minus it comes from
    # above), and what plays.
    ENTRANCES = (
        ((1440, 900), ".stage", .6, .66, ".stage .cur"),
        ((1440, 900), ".board .cols", .1, .2, ".board .cols"),
        ((1440, 900), ".frame:has(.git)", .14, .22, ".git .added .cl"),
        ((1440, 900), ".agents2 .chat", .1, .2, ".agents2 .chat"),
        ((1440, 900), ".language", .5, .6, ".alt-completion"),
        ((1440, 900), ".language", -.5, -.6, ".alt-completion"),
        ((1440, 900), ".chips", .05, .12, ".chips"),
        ((1440, 900), ".palette", -.85, -.95, ".keycaps"),
        ((1440, 900), ".bigword", .4, .5, ".bigword"),
        # A phone shows one pane at a time, and each has its own turn.
        ((390, 844), ".task-glide .changes", .1, .2, ".task-glide .changes"),
        ((390, 844), ".language", .5, .6, ".alt-completion"),
        ((390, 844), ".palette", .55, .65, ".keycaps"),
        # A window lower than the example never shows it whole.
        ((1440, 380), ".stage", .38, .46, ".stage .cur"),
        ((1440, 260), ".palette", -.6, -.91, ".keycaps"),
    )

    def test_an_entrance_waits_until_it_is_seen(self):
        tabs = {}
        with self.chrome() as browser:
            for size, example, early, seen, what in self.ENTRANCES:
                with self.subTest(example, window=size, seen=seen):
                    if size not in tabs:
                        tabs[size] = self.play(browser, width=size[0], height=size[1])
                        # The first scroll asks for the code of the entrances: without it nothing would play.
                        self.frame(tabs[size], "plays('.spec .state')", act="jump('.spec')")
                    tab = tabs[size]
                    self.assertFalse(tab.eval(f"""(async () => {{
                        scrollTo({{top: 0, behavior: 'instant'}});
                        await frames();
                        await show('{example}', {early});
                        return plays('{what}');
                    }})()""", wait=True), "it is not seen yet")
                    self.frame(tab, f"plays('{what}')", act=f"show('{example}', {seen})")
                    if what == ".keycaps":
                        top, bottom, keys = tab.eval("""[box('.navpill').bottom, innerHeight,
                            [...one('.keycaps').children].map(key => key.getBoundingClientRect().toJSON())]""")
                        self.assertGreaterEqual(min(key["top"] for key in keys), top, "under the menu")
                        self.assertLessEqual(max(key["bottom"] for key in keys), bottom)

    def test_a_pick_wins_over_the_entrance(self):
        """A pick shows its view at once, whatever plays, and it stays picked."""
        with self.chrome() as browser:
            tab = self.play(browser, width=390, height=844, user_agent=UA["windows"])
            # The first pick comes before the code of the entrances, which only a scroll asks for. A pick is answered
            # without the keys: the next visit shows them.
            self.frame(tab, "plays('.alt-search')", act="one('#pop-search').click(); jump('.palette')")
            self.assertFalse(tab.eval("!!one('.keycaps')"))
            again = "(async () => { jump('.spec'); await frames(); jump('.palette'); })()"
            self.frame(tab, "one('.keycaps')?.textContent === 'CtrlShiftF' && one('#pop-search').checked", act=again)
            self.frame(tab, "!one('.keycaps') && plays('.alt-all')", act="one('#pop-all').click()")
            self.frame(tab, "one('.keycaps')?.textContent === 'CtrlP'", act=again)
            self.frame(tab, "plays('.alt-actions')", act="""(async () => {
                jump('.spec');
                await frames();
                await show('.palette', .5);
                one('#pop-actions').click();
                await show('.palette', .65);
            })()""")
            self.assertFalse(tab.eval("!!one('.keycaps')"), "picked while it still waited")

            self.frame(tab, "plays('.alt-completion')", act="jump('.language')")
            self.frame(tab, """plays('label:has(#lsp-rename) b') && plays('.alt-rename .ci.sel')
                && !plays('.alt-completion')""", act="one('#lsp-rename').click()")
            self.assertEqual(tab.eval("""played('.alt-rename').flatMap(a => a.effect.getKeyframes())
                .filter(frame => frame.opacity < .7)"""), [], "its rows stay readable")
            self.frame(tab, "!plays('.alt-rename')", act="jump('.spec')")
            self.frame(tab, "plays('.alt-rename')", act="jump('.language')")

            self.frame(tab, "plays('.task-glide .alt')", act="jump('.task-glide .alt')")
            self.frame(tab, "plays('.task-wrap .alt')", act="one('#task-wrap').click()")
            self.frame(tab, "one('.task-wrap .alt-island').getAnimations().length",
                       act="one('#agents-island').click()")
            tab.media(prefers_reduced_motion="reduce")
            self.frame(tab, "!document.getAnimations().length")
            self.assertEqual(tab.eval("""['.alt-actions', '.alt-rename', '.task-wrap .alt-island']
                .map(view => one(view).offsetWidth > 0)"""), [True] * 3)

    def test_tour_scroll(self):
        """The cards and the Git window tilt with the scroll, the same on the way back, and lie flat when they are
        read."""
        with self.chrome() as browser:
            for width, height, example in ((1440, 960, ".bento .b"), (1440, 960, ".win:has(.git)"),
                                           (390, 844, ".bento .b")):
                with self.subTest(example, width=width):
                    tab = self.play(browser, width=width, height=height)
                    tab.eval(f"""window.tilt = async top => {{
                        scrollBy({{top: one('{example}').parentElement.getBoundingClientRect().top - top * innerHeight,
                            behavior: 'instant'}});
                        await frames();
                        return style('{example}', 'transform');
                    }}""")
                    # It tilts from the frame in which the browser tells the page that it is near.
                    self.frame(tab, f"style('{example}', 'transform') !== 'none'", act="tilt(.76)")
                    first, near, back = tab.eval("(async () => [await tilt(.76), await tilt(.15), await tilt(.76)])()",
                                                 wait=True)
                    self.assertEqual((near, back), ("none", first))
                    tab.media(prefers_reduced_motion="reduce")
                    self.frame(tab, f"style('{example}', 'transform') === 'none'")

    def test_motion_repaints_little(self):
        """What moves is drawn once: no shadow follows the scroll, no layout the flying colors, and a streak that
        waits its turn costs nothing."""
        with self.chrome() as browser:
            tab = self.play(browser, "/ru/", width=1512, height=880)
            first, second = tab.eval("""(async () => {
                const looks = [];
                for (const y of [160, 300]) {
                    scrollTo({top: y, behavior: 'instant'});
                    await frames();
                    looks.push(['transform', 'boxShadow'].map(name => style('.stage .w-files', name)));
                }
                return looks;
            })()""", wait=True)
            self.assertNotEqual(first[0], second[0])
            self.assertEqual(first[1], second[1])
            self.frame(tab, "style('.stage .win', 'willChange') === 'transform'")
            self.frame(tab, "style('.stage .win', 'willChange') === 'auto'", act="jump('.spec')")

            self.frame(tab, "plays('.chips .hot')", act="jump('.chips')")
            names = len(json.loads((SITE / "content" / "languages.json").read_text(encoding="utf-8"))["highlighted"])
            flights, starts, states = tab.eval("""(() => {
                const flights = played('.chips').filter(a => a.effect.target.matches('li > span'));
                const streak = flights.find(a => a.effect.getTiming().delay > 0);
                const {delay, duration} = streak.effect.getTiming();
                return [flights.length, new Set(flights.map(a => a.effect.getTiming().delay)).size,
                    [0, delay + duration / 2, delay + duration].map(time => {
                        streak.currentTime = time;
                        const {opacity, transform, boxShadow} = getComputedStyle(streak.effect.target);
                        return [opacity > 0, transform !== 'none', boxShadow !== 'none'];
                    })];
            })()""")
            self.assertEqual(flights, names, "one for each language")
            self.assertGreater(starts, names / 2, "not all at once")
            self.assertEqual(states, [[False] * 3, [True] * 3, [False] * 3], "before, during and after")
            tab.media(prefers_reduced_motion="reduce")
            self.frame(tab, "!plays('.chips') && !one('.chips li span')")

            tab = self.play(browser, width=390, height=844)
            tab.send("Performance.enable")

            def layouts():
                return next(metric["value"] for metric in tab.send("Performance.getMetrics")["metrics"]
                            if metric["name"] == "LayoutCount")

            before = layouts()
            self.frame(tab, "document.querySelectorAll('.swatch-flight').length === 17", act="jump('.dots-a')")
            self.assertLess(layouts() - before, 10)
            self.assertEqual(tab.eval("['zIndex', 'pointerEvents'].map(name => style('.swatch-flight', name))"),
                             ["0", "none"], "they fly under the names")

    # ----------------------------------------------------------------- the speed figure

    def count_the_sign(self, tab):
        """Counts the frames of the figure's sign: `drawn` all of them, `alone` those in a row that did not draw the
        ruler, and the ruler's own as `ruled`. The entrance draws the ruler, then the sign, on every frame. After it
        the sign moves alone."""
        tab.eval("""{
            window.drawn = window.alone = window.ruled = 0;
            window.art = one('.pace canvas');
            const ruler = art.getContext('2d'), sign = one('.pace .glyph').getContext('2d');
            const wipe = ruler.clearRect.bind(ruler), clear = sign.clearRect.bind(sign);
            ruler.clearRect = (...args) => { alone = 0; ruled++; return wipe(...args); };
            sign.clearRect = (...args) => { drawn++; alone++; return clear(...args); };
        }""")

    def test_speed_frame_work(self):
        """The ruler is drawn for its entrance alone, the sign goes on by itself, and nothing is drawn out of sight.
        The next visit ends in the same picture."""
        with self.chrome() as browser:
            tab = self.play(browser, width=1512, height=880)
            tab.send("Emulation.setDeviceMetricsOverride", width=1512, height=880, deviceScaleFactor=2, mobile=False)
            # From before the entrance: a slow machine is told of it when it is over.
            self.count_the_sign(tab)
            tab.eval("""
                window.strokes = 0;
                // Whichever canvas of the sign it is drawn on.
                const brush = CanvasRenderingContext2D.prototype, {stroke} = brush;
                brush.stroke = function (...args) { strokes++; return stroke.apply(this, args); };
            """)
            self.frame(tab, "ruled > 3 && art.width >= 2 * art.clientWidth", act="put('.pace canvas', 680)")
            self.frame(tab, "alone > 1")
            ruled = tab.eval("window.final = art.toDataURL(), ruled")
            tab.eval("""(async () => {
                for (const top of [560, 440, 320, 200, 120, 50]) await put('.pace canvas', top);
            })()""", wait=True)
            # A ruler drawn now and then would slip past a look at two or three frames.
            self.frame(tab, f"alone > 12 || ruled > {ruled}")
            now, drawn, strokes = tab.eval("[ruled, drawn, strokes]")
            self.assertEqual(now, ruled)
            self.assertGreaterEqual(strokes, drawn, "the front face is a path")
            self.assertLessEqual(strokes, drawn + 1, "the slices behind it are a picture, drawn once")
            tab.eval("(jump('.spec'), told('.pace .glyph', false))", wait=True)
            self.assertTrue(self.rests(tab, "ruled + drawn"))
            self.frame(tab, f"ruled > {ruled + 2} && art.toDataURL() !== final", act="put('.pace canvas', 620)")
            self.frame(tab, "alone > 1")
            self.assertTrue(tab.eval("art.toDataURL() === final"))

    def test_speed_loop(self):
        """On a phone the sign rests as soon as it is off the screen, though the ruler is still on it. For a visitor
        who asks for less motion the figure stands still, and takes a new accent."""
        with self.chrome() as browser:
            tab = self.play(browser, width=390, height=844)
            tab.eval("""
                window.swapped = 0;
                new MutationObserver(() => {
                    if (one('.pace em').hidden) swapped = one('.pace canvas').width;
                }).observe(one('.pace em'), {attributes: true, attributeFilter: ['hidden']});
            """)
            self.count_the_sign(tab)
            self.frame(tab, "swapped", act="jump('.pace')")
            self.assertGreaterEqual(tab.eval("swapped"), tab.eval("art.clientWidth"),
                                    "the number stays until the drawing is there")
            self.frame(tab, "alone > 1")
            above, cut = tab.eval("""(sign => [sign.getBoundingClientRect().top < box('.pace canvas').top,
                sign.getContext('2d').getImageData(0, 0, sign.width, 1).data.some(value => value)])
                (one('.pace .glyph'))""")
            self.assertEqual((above, cut), (True, False), "its halo has room above the ruler")
            tab.eval("put('.pace canvas', -250).then(() => told('.pace .glyph', false))", wait=True)
            self.assertEqual(tab.eval("[box('.pace .glyph').bottom < 0, box('.pace canvas').bottom > 0]"), [True, True])
            self.assertTrue(self.rests(tab, "drawn"))
            self.frame(tab, "drawn > before + 2", act="window.before = drawn; put('.pace canvas', 100)")
            tab.media(prefers_reduced_motion="reduce")
            self.frame(tab, "!document.getAnimations().length && !one('.handoff')")
            tab.eval("frames()", wait=True)
            tab.eval("""(window.still = art.toDataURL(), put('.pace canvas', 200)
                .then(() => told('.pace .glyph', true)))""", wait=True)
            self.assertTrue(self.rests(tab, "drawn"))
            self.frame(tab, "art.toDataURL() !== still", act="one('#a-amber').click()")

    def test_the_sign_gives_way(self):
        """A graphics card draws a frame of the sign in about a millisecond. On a machine without
        one the sign takes fewer steps and leaves the page its time: here every frame is held up."""
        with self.chrome() as browser:
            tab = self.play(browser, width=1512, height=880)
            self.count_the_sign(tab)
            self.frame(tab, "alone > 1", act="jump('.pace')")
            drawn, busy, elapsed = tab.eval("""(async () => {
                const sign = one('.pace .glyph').getContext('2d'), {clearRect} = sign;
                let draws = 0, busy = 0;
                sign.clearRect = (...args) => {
                    const start = performance.now();
                    while (performance.now() - start < 40);
                    busy += performance.now() - start;
                    draws++;
                    return clearRect.apply(sign, args);
                };
                // The first of them sets the pace of the next.
                while (!draws) await frames(1);
                draws = busy = 0;
                const start = performance.now();
                while (performance.now() - start < 1200) await frames(1);
                return [draws, busy, performance.now() - start];
            })()""", wait=True)
            self.assertGreater(drawn, 1, "it still moves")
            self.assertLess(busy / elapsed, .4)

    def test_a_jump_shifts_nothing(self):
        """The sign's canvas is empty until the drawing code has given it its place."""
        with self.chrome() as browser:
            for path, width in (("/", 1440), ("/ar/", 1440), ("/ar/", 390)):
                tab = self.play(browser, path, width=width)
                self.frame(tab, "one('.pace em').hidden", act="""
                    window.shifts = [];
                    new PerformanceObserver(list => list.getEntries().forEach(entry => shifts.push(
                        entry.sources.map(source => source.node?.className ?? '')))).observe({type: 'layout-shift'});
                    jump('.pace')""")
                tab.eval("frames()", wait=True)
                self.assertEqual(tab.eval("shifts"), [], f"{path} at {width}")

    def test_story_sign(self):
        """The sign flies from the end of the edited line to the figure below it, as the scroll goes, and there is
        never more than one."""
        with self.chrome() as browser:
            for width in (390, 1920, 1440):
                tab = self.play(browser, width=width)
                for tool in ("completion", "rename"):
                    across, down = tab.eval(f"""(async () => {{
                        one('#lsp-{tool}').click();
                        await put('.pace canvas', innerHeight + Math.min(innerHeight * .09, 94) - 12);
                        const end = [...document.querySelectorAll('.language :is(.partial .caret, .complete)')]
                            .map(el => el.getBoundingClientRect()).find(box => box.width);
                        return [box('.handoff path').left - end.right, box('.handoff path').bottom - end.top];
                    }})()""", wait=True)
                    self.assertLess(max(abs(across), abs(down)), 60, (width, tool))
            for height, places in ((900, [835, 710, 835, 400]), (380, [250, 160, 250, 10])):
                tab.size(1440, height)
                flying, late, again, landed = tab.eval(f"""(async () => {{
                    const looks = [];
                    for (const top of {places}) {{
                        await put('.pace canvas', top);
                        looks.push([box('.handoff').top,
                            ...['.handoff', '.pace canvas'].map(sign => Number(style(sign, 'opacity')))]);
                    }}
                    return looks;
                }})()""", wait=True)
                with self.subTest(height=height, looks=(flying, late, landed)):
                    self.assertEqual((flying[1:], landed[1:]), ([1, 0], [0, 1]))
                    self.assertTrue(0 < late[1] < 1)
                    self.assertAlmostEqual(sum(late[1:]), 1, delta=.01, msg="one goes as the other comes")
                    self.assertNotEqual(late[0], flying[0])
                    self.assertEqual(again, flying, "the same on the way back")
            self.frame(tab, "lines.has(one('.language').dataset.code.slice(3))", act="""
                window.lines = new Set();
                const ink = one('.pace canvas').getContext('2d'), {fillText} = ink;
                ink.fillText = (text, ...args) => { lines.add(text); return fillText.call(ink, text, ...args); };
                jump('.spec');
                frames().then(() => jump('.pace'))""")
            self.assertTrue(tab.eval("""one('#lsp-hover').click(),
                one('.language').innerText.includes(one('.language').dataset.code + ';')"""), "the editor's line")
            tab.eval("put('.pace canvas', 200)", wait=True)
            tab.media(prefers_reduced_motion="reduce")
            self.frame(tab, "!one('.handoff') && style('.pace canvas', 'opacity') === '1'")

    # ----------------------------------------------------------------- the first screen and the last

    def test_landing_light(self):
        """Light passes once over the heading, and over the last word when it is seen. It adds no letters, takes no
        click, and leaves the ink as it was, also under the pointer."""
        with self.chrome() as browser:
            for path, width in (("/ru/", 2560), ("/", 390)):
                with self.subTest(path):
                    tab = self.play(browser, path, width=width, scheme="dark")
                    title = self.page(path).find("#hero-title").text()
                    self.frame(tab, "style('#hero-title', 'backgroundImage').includes('gradient')")
                    words, link = tab.eval("""(() => {
                        const {x, y, width, height} = box('.cta .pill');
                        return [one('#hero-title').textContent,
                            one('.cta .pill').contains(document.elementFromPoint(x + width / 2, y + height / 2))];
                    })()""")
                    self.assertEqual((" ".join(words.split()), link), (title, True))
                    # The first frame without it: a transition of the ink would show there.
                    self.frame(tab, """style('#hero-title', 'backgroundImage') === 'none'
                        && (window.inks = ['#hero-title', '#hero-title em'].map(part => style(part, 'color')))""",
                               act="played('#hero-title').forEach(a => a.finish())")
                    text, italic = tab.eval("inks")
                    self.assertEqual(text, italic)
                    x, y, inside = tab.eval("""(({x, y, width, height}) => [x + width / 2, y + height / 2, width > 0])
                        (box('#hero-title em'))""")
                    self.assertTrue(inside)
                    tab.send("Input.dispatchMouseEvent", type="mouseMoved", x=x, y=y)
                    self.assertEqual(tab.eval("""frames().then(() => [one('#hero-title').matches(':hover'),
                        plays('#hero-title'), style('#hero-title', 'backgroundImage'),
                        style('#hero-title em', 'color')])""", wait=True), [True, False, "none", text])
                    self.frame(tab, "style('.bigword', 'backgroundImage').includes('gradient')", act="jump('.bigword')")
                    self.assertEqual(tab.eval("one('.bigword').textContent"), "glint")

    def test_landing_islands(self):
        """The first window comes apart with the scroll and closes up at its caret, where the line is typed whole. Its
        reply types too, and at the end everything stands as it was."""
        with self.chrome() as browser:
            for width in (1440, 981, 390, 375):
                with self.subTest(width=width):
                    tab = self.play(browser, width=width)
                    self.frame(tab, "one('.stage .cur').textContent.includes('line_height;')",
                               act="jump('.stage .win')")
                    # The last frame before the typed name goes back, and the reply in the middle.
                    fits, column, reply = tab.eval("""(() => {
                        for (const a of played('.stage')) {
                            const {duration, delay} = a.effect.getTiming();
                            a.currentTime = delay + duration * (a.effect.target.matches('.typing') ? .5 : .79);
                        }
                        const status = one('.stage .status .end');
                        return [box('.stage .caret').right
                                <= one('.stage .code').parentElement.getBoundingClientRect().right
                                && document.documentElement.scrollWidth === innerWidth,
                            status.textContent.endsWith('43') || getComputedStyle(status).opacity === '0',
                            style('.typing', 'clipPath')];
                    })()""")
                    self.assertTrue(fits, "the caret stays in the editor")
                    self.assertTrue(column, "the old column is not shown")
                    self.assertEqual(reply, "inset(0px 50% 0px 0px)")
                    self.frame(tab, "style('.w-files', 'transform') === 'none' && !plays('.stage')",
                               act="played('.stage').forEach(a => a.finish())")
                    # Last: the line types from the moment the window is in view, and on a slow machine it is over
                    # before these frames are drawn.
                    if width == 1440:
                        apart, *zoom = tab.eval("""(async () => {
                            await put('.stage', 370);
                            const looks = [style('.w-files', 'transform')];
                            for (const top of [128, 54, 128]) {
                                await put('.stage', top);
                                looks.push(getComputedStyle(one('.stage .code').parentElement).transform);
                            }
                            return looks;
                        })()""", wait=True)
                        self.assertNotEqual(apart, "none")
                        self.assertNotIn(zoom[0], ("none", zoom[1]))
                        self.assertEqual(zoom[0], zoom[2], "the same on the way back")
            self.frame(tab, "plays('.stage [data-project=wrap] .cur')", act="one('#hero-wrap').click()")

    def test_landing_motion_preference(self):
        """Whoever asks for less motion, or for their own colors, has the still page at once. Whoever changes their
        mind does not get the opening again."""
        with self.chrome() as browser:
            tab = self.play(browser)
            self.frame(tab, "plays('#hero-title')")
            # The figure's drawing code asks for the same wish when it arrives, and a change in that very frame is lost.
            self.frame(tab, "one('.pace em').hidden", act="jump('.pace')")
            for wish in ({"prefers_reduced_motion": "reduce"},
                         {"prefers_reduced_motion": "no-preference", "forced_colors": "active"}):
                with self.subTest(**wish):
                    tab.media(**wish)
                    self.frame(tab, "!document.getAnimations().length")
                    self.assertEqual(tab.eval("""jump('.lk'), one('#ap-dark').click(), one('#lsp-rename').click(),
                        [one('#ap-dark').checked, one('#lsp-rename').checked, document.getAnimations().length]"""),
                                     [True, True, 0])
                    if "forced_colors" in wish:
                        height, words, link = tab.eval("""[box('.pace').height, one('.pace').innerText,
                            one('.pace').closest('a').hash]""")
                        self.assertLess(height, 300, "no room is kept for a picture that is not drawn")
                        self.assertIn("120 Hz", words)
                        self.assertEqual(link, "#keystroke")
                    tab.media(prefers_reduced_motion="no-preference", forced_colors="none")
                    self.frame(tab, "plays('.bigword')", act="jump('.bigword')")
                    self.assertFalse(tab.eval("""(async () => {
                        scrollTo({top: 0, behavior: 'instant'});
                        await frames();
                        return plays('#hero-title');
                    })()""", wait=True))

    def test_a_switch_of_appearance(self):
        """The new colors open from the pick. The old ones hold whole for the browser's picture of
        the page, which then changes once and does not move. A second pick goes through that
        picture."""
        with self.chrome() as browser:
            tab = self.play(browser, width=390, height=844)
            self.frame(tab, "style('.pill', 'transitionDuration') !== '0s'", act="jump('.lk')")
            self.assertLess(tab.eval("""[...document.querySelectorAll('.page *')]
                .filter(el => getComputedStyle(el).transitionDuration !== '0s').length"""), 200)
            held, place = tab.eval("""(() => {
                window.schemes = () => [document.documentElement, one('.page')]
                    .map(el => getComputedStyle(el).colorScheme).join();
                window.place = () => [scrollY, document.documentElement.scrollHeight].join();
                const before = place();
                one('#ap-dark').click();
                return [schemes(), before];
            })()""")
            self.assertEqual(held, "light dark,light dark")
            self.frame(tab, """schemes() === 'dark,dark' && document.getAnimations().some(({effect}) =>
                effect.pseudoElement === '::view-transition-new(root)' && effect.getKeyframes()[0].clipPath)""")
            self.assertEqual(tab.eval("""[place(),
                ...[document.documentElement, one('.page')].map(el => el.style.colorScheme)]"""), [place, "", ""])
            tab.click("label:has(#ap-light) .ring")
            self.assertTrue(tab.eval("one('#ap-light').checked && document.cookie.includes('glint-look=light.')"))
            self.frame(tab, """schemes() === 'light,light'
                && !document.documentElement.matches(':active-view-transition')""")

    def test_crystal_signature(self):
        """The gem beside the last word turns while it is seen, stands for a visitor who asks for less motion, and
        takes a new accent. Before the scripts it is a picture, whole on the narrowest screen."""
        with self.chrome() as browser:
            gem, word, width = self.open(browser, "/ru/", width=320).eval("""(() => {
                one('.foot .crystal').scrollIntoView({behavior: 'instant'});
                return [one('.foot .crystal svg use'), one('.bigword')].map(el => el.getBoundingClientRect().toJSON())
                    .concat(innerWidth);
            })()""")
            self.assertGreaterEqual(gem["height"], 70)
            self.assertGreaterEqual(gem["left"], word["right"])
            self.assertLessEqual(gem["right"], width)
            tab = self.play(browser)
            tab.eval("""{
                window.turns = 0;
                const brush = CanvasRenderingContext2D.prototype, {clearRect} = brush;
                brush.clearRect = function (...args) {
                    if (this.canvas.closest('.crystal')) turns++;
                    return clearRect.apply(this, args);
                };
                window.gem = () => one('.crystal canvas').toDataURL();
            }""")
            self.frame(tab, "turns > 3", act="jump('.bigword')")
            self.frame(tab, "gem() !== before", act="window.before = gem()")
            self.frame(tab, "box('.crystal').top > innerHeight", act="scrollTo({top: 0, behavior: 'instant'})")
            tab.eval("told('.crystal', false)", wait=True)
            self.assertTrue(self.rests(tab, "turns"))
            self.frame(tab, "turns > before + 3", act="window.before = turns; jump('.bigword')")
            tab.media(prefers_reduced_motion="reduce")
            tab.eval("frames()", wait=True)
            self.assertTrue(self.rests(tab, "turns"))
            self.frame(tab, "gem() !== before", act="window.before = gem(); one('#a-amber').click()")

    # ----------------------------------------------------------------- the page around it

    def test_initial_tour_layout(self):
        """The page a visitor jumps through has its height in the first commit, before any animation
        frame, and motion reserves no extra room in it."""
        with self.chrome() as browser:
            height = self.open(browser, "/ru/", width=1512, height=880).eval("document.documentElement.scrollHeight")
            tab = browser.tab(motion="no-preference", width=1512, height=880)
            tab.send("Page.addScriptToEvaluateOnNewDocument", source="""
                const hook = window.__REACT_DEVTOOLS_GLOBAL_HOOK__;
                const committed = hook.onPostCommitFiberRoot;
                hook.onPostCommitFiberRoot = (...args) => {
                    committed(...args);
                    if (!document.querySelector('.language') || window.firstLayout) return;
                    window.firstLayout = [!!document.querySelector('.pace canvas'),
                        document.documentElement.scrollHeight];
                };
            """)
            tab.go(self.origin + "/ru/", hydrated=True, settle=0)
            canvas, first = tab.eval("window.firstLayout")
            self.assertTrue(canvas)
            self.assertAlmostEqual(first, height, delta=2)

    def test_landing_fragment(self):
        """A link to a part of the page ends there, on arrival and on a click, and only the click's way is smooth."""
        with self.chrome() as browser:
            tab = self.play(browser, "/#look")
            self.frame(tab, "Math.abs(box('#look').top) < 2")
            self.frame(tab, "scrollY < start && box('#features').top < -2",
                       act="window.start = scrollY; one('a[href=\"#features\"]').click()")
            self.frame(tab, "location.hash === '#features' && Math.abs(box('#features').top) < 2")
            self.assertEqual(tab.eval("getComputedStyle(document.documentElement).scrollBehavior"), "auto")


if __name__ == "__main__":
    unittest.main()
