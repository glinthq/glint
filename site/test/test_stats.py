#!/usr/bin/env python3
"""The stats of tryglint.dev on the served pages: Umami's tracker, the proxy that passes its events
on, and what the server's own checks say of both. test/stats.test.ts has the proxy's cases one by
one.

    python3 site/test/test_site.py stats          # or one test: python3 site/test/test_stats.py Stats.test_the_tracker
"""

import copy
import json
import os
import subprocess
import sys
import time
import unittest

from harness import (
    ALL_PAGES, CATALOG, CATALOG_LANGS, FULL_STORE, PREVIEWS, REPO, SITE, STATS_ID, STORE, STATS_KEY, TRACKER, UA, FakeStore, Quiet,
    SiteTest, StandIn, base_of, fetch, prefix, site,
)
from page import SECURITY, Page


def trackers(text):
    """The tags of Umami's tracker in a page, and anything that looks like one."""
    return [script.attrs for script in Page(text).scripts
            if {"data-website-id", "data-host-url"} & set(script.attrs)
            or script.attrs.get("src", "").startswith("/a/")]


def event(name, **data):
    """The body Umami's tracker sends for an event."""
    return json.dumps({"type": "event", "payload": {"website": STATS_ID, "hostname": "tryglint.dev", "url": "/",
                                                    "name": name, "data": data}}).encode()


class Stats(SiteTest):
    def send(self, body, port=None, **headers):
        extra = {"Content-Type": "application/json", **{name.replace("_", "-"): text for name, text in headers.items()}}
        return fetch(port or self.port, "/a/api/send", system="linux", method="POST", extra=extra, body=body)

    def test_the_tracker(self):
        """Every page carries Umami's tracker once, from the site's own address. On the catalog's it is told to leave out
        what follows an address, where the words of the search are. With the stats off there is nothing of it."""
        for path in ALL_PAGES + ["/nope/", "/ru/nope/"]:
            response = self.get(path)
            [tag] = trackers(response.text)
            self.assertIn(f"'nonce-{tag.pop('nonce')}'", response.header("content-security-policy"), path)
            silent = {"data-exclude-search": "true"} if base_of(path).startswith(CATALOG) else {}
            self.assertEqual(tag, {"defer": "", "src": "/a/s.js", "data-website-id": STATS_ID, "data-host-url": "/a", **silent}, path)
            self.assertIsNone(response.header("set-cookie"), path)
        # Umami's script byte for byte, kept for a day.
        for method, body in (("GET", TRACKER), ("HEAD", b"")):
            response = self.get("/a/s.js", method=method)
            self.assertEqual((response.status, response.body), (200, body), method)
            self.assertEqual(response.header("content-type").split(";")[0], "text/javascript", method)
            self.assertEqual(response.header("cache-control"), "public, max-age=86400", method)
            self.assertEqual({name: response.header(name) for name in SECURITY}, SECURITY, method)
            self.assertIsNone(response.header("x-powered-by"), method)
            self.assertIsNone(response.header("set-cookie"), method)

        asked = len(self.umami.requests)
        off = self.server(stats={"GLINT_STATS_WEBSITE": STATS_ID, "STATS_KEY": STATS_KEY}).port
        for path in ("/", "/nope/"):
            self.assertEqual(trackers(fetch(off, path).text), [], path)
        self.assertEqual(fetch(off, "/a/s.js").status, 404)
        self.assertEqual(self.send(event("look"), port=off).status, 404)
        self.assertEqual(len(self.umami.requests), asked, "Umami is never asked")
        # The tests' id stands in for site.json's, which the live pages carry.
        [tag] = trackers(fetch(self.server(stats={"GLINT_STATS_URL": self.umami.url}).port, "/").text)
        self.assertEqual(tag["data-website-id"], json.loads((SITE / "site.json").read_text())["stats_website"])

    def test_the_collect_proxy(self):
        """An event reaches Umami as it was sent, with its visitor's address. The update worker's needs the key."""
        visitor, install = "203.0.113.7", "198.51.100.9"
        body = event("look", part="accent", value="violet")
        # 200: the address with no slash at its end is not sent on to one with it.
        response = self.send(body, CF_Connecting_IP=visitor, X_Forwarded_For="192.0.2.50")
        self.assertEqual((response.status, json.loads(response.body)["sessionId"]), (200, "s-1"), "Umami's answer")
        self.assertIsNone(response.header("set-cookie"))
        headers, sent = self.umami.sent()[-1]
        self.assertEqual((sent, headers["user-agent"], headers["x-glint-client-ip"]), (body, UA["linux"], visitor))
        self.assertLessEqual({"cf-connecting-ip", "x-forwarded-for"} & set(headers), set())
        # Without Cloudflare's header, the connection's address: nobody can name another.
        self.send(body, X_Glint_Peer="6.6.6.6")
        self.assertIn(self.umami.sent()[-1][0]["x-glint-client-ip"], ("127.0.0.1", "::ffff:127.0.0.1"))

        body = event("download", system="mac")
        count = len(self.umami.sent())
        self.assertEqual(self.send(body, CF_Connecting_IP=visitor).status, 403)
        self.assertEqual(self.get("/a/api/send").status, 405)
        self.assertEqual(len(self.umami.sent()), count)
        response = self.send(body, X_Glint_Stats_Key=STATS_KEY, X_Glint_Visitor_IP=visitor,
                             X_Glint_Visitor_Agent=UA["windows"], User_Agent="glint-updates", CF_Connecting_IP=install)
        self.assertEqual(response.status, 200)
        headers, sent = self.umami.sent()[-1]
        self.assertEqual((sent, headers["user-agent"], headers["x-glint-client-ip"]), (body, UA["windows"], visitor))
        for secret in (STATS_KEY, install):
            self.assertNotIn(secret, " ".join(headers.values()))

    def quick(self, took, limit, tries=10):
        """What `took` measures is less than `limit` seconds, at the first try or a later one: a busy machine
        makes some tries longer, waiting for Umami makes all of them longer (glint_platform::timing's rule)."""
        times = []
        while not times or times[-1] >= limit:
            self.assertLess(len(times), tries, f"each try took longer than {limit} s: {times}")
            times.append(took())

    def test_stats_never_hold_a_page(self):
        """Umami answers nothing, and neither a page nor an event waits for it."""
        self.assertEqual(self.get("/a/s.js").status, 200)

        def answers(ask, body):
            def took():
                started = time.monotonic()
                response = ask()
                self.assertEqual((response.status, response.body), (200, body))
                return time.monotonic() - started
            self.quick(took, 0.6)

        with self.umami.held():
            answers(lambda: self.send(event("look", part="style", value="lyra")), b"{}")
            answers(lambda: self.get("/a/s.js"), TRACKER)
            for path, status in (("/", 200), ("/ru/changelog/", 200), ("/nope/", 404)):
                response = self.get(path)
                self.assertEqual((response.status, len(trackers(response.text))), (status, 1), path)
            # A server that never had the script. The browser must not keep this answer: the next page asks again.
            response = fetch(self.server(stats=self.stats).port, "/a/s.js")
            self.assertEqual((response.status, response.header("cache-control")), (503, "no-store"))

    # Every violation of the page's policy, kept where the test can read it.
    WATCH = ("window.__violations = [];"
             "document.addEventListener('securitypolicyviolation',"
             " (e) => window.__violations.push(e.violatedDirective + ' ' + e.blockedURI));")

    def test_page_events(self):
        """In a browser: a visit is counted, a pick, a copied command and another language once
        each, and nothing is stored but the look that was picked."""
        with self.chrome() as browser:
            tab = browser.tab()
            tab.send("Page.addScriptToEvaluateOnNewDocument", source=self.WATCH)

            def stored():
                cookies = tab.send("Network.getCookies", urls=[self.origin + "/"])["cookies"]
                return [cookie["name"] for cookie in cookies], tab.eval("localStorage.length")

            def sends(name, act, **data):
                """What `act` does is counted, once."""
                count = len(self.umami.events())
                act()
                self.until(f"{name} {data}", lambda: len(self.umami.events()) > count)
                time.sleep(0.2)  # Not a hang guard: a second event would come in this time.
                self.assertEqual([(sent["name"], sent["data"]) for sent in self.umami.events()[count:]], [(name, data)])

            # One page of each kind.
            for path in ("/numbers/", "/changelog/", "/claude-code-gui/", "/nope/", "/install/", "/"):
                views = len(self.umami.sent())
                tab.go(self.origin + path, hydrated=True)
                self.until(f"{path}: a page view", lambda: len(self.umami.sent()) > views)
                self.assertEqual(self.umami.payloads()[-1]["url"], path)
                self.assertEqual(stored(), ([], 0), path)
                self.assertEqual(tab.eval("window.__violations"), [], path)
                if path in ("/install/", "/"):
                    commands = tab.eval("[...document.querySelectorAll('button.copy')]"
                                        ".map((b) => b.parentElement.querySelector('span').textContent.trim())")
                    keys = {"xattr": "xattr", "shasum": "shasum", "Get-FileHash": "get-filehash",
                            "sha256sum": "sha256sum", "curl": "linux-install"}
                    self.assertEqual(len(commands), 5 if path == "/install/" else 3)
                    for i, command in enumerate(commands):
                        press = f"document.querySelectorAll('button.copy')[{i}].click()"
                        key = keys.pop(command.removeprefix("$").split()[0])
                        sends("copy", lambda: tab.eval(press), command=key)
            for selector, part, value in (("label.apc:has(#ap-dark)", "appearance", "dark"),
                                          ("label.dot.sw-violet", "accent", "violet"),
                                          ("label.opt:has(#g-slate)", "gray", "slate"),
                                          ("label.opt:has(#st-lyra)", "style", "lyra")):
                sends("look", lambda: tab.click(selector), part=part, value=value)
            self.assertEqual(stored(), (["glint-look"], 0))

            def to_chinese():
                """How long after the click the browser left for the Chinese page."""
                tab.go(self.origin + "/", hydrated=True)
                tab.click("details.lang summary")
                tab.events.clear()
                clicked = tab.eval("Date.now()")
                tab.click('.lang a[hreflang="zh-CN"]')
                tab.wait_for("Page.loadEventFired")
                self.assertEqual(tab.eval("location.pathname"), "/zh/")
                return (tab.eval("performance.timeOrigin") - clicked) / 1000

            sends("language", to_chinese, to="zh")
            with self.umami.held():
                self.quick(to_chinese, 0.3)
            self.assertEqual(tab.eval("window.__violations"), [])

    def test_the_live_check_here(self):
        """check_live.py, which rolls a bad deploy back, passes on this build whatever the stats do."""
        def run(store, *command):
            return subprocess.run([sys.executable, *command], cwd=SITE, capture_output=True, text=True, timeout=120,
                                  env=dict(os.environ, GLINT_RELEASE_SOURCE=self.source.url, **store.env()))

        def check(why, port):
            done = run(site().store, "scripts/check_live.py", f"http://127.0.0.1:{port}")
            self.assertEqual(done.returncode, 0, f"{why}\n{done.stdout}{done.stderr}")
            for home in ("/extensions/", "/ru/extensions/"):
                for kind, many in (("themes", 94), ("icons", 29), ("connectors", 10), ("languages", 4)):
                    self.assertIn(f"{home}{kind}/ lists the store's {many} {kind}\n", done.stdout, why)
            self.assertNotIn("--  ", done.stdout, why)

        def catalog(why, port, store, says, good=True):
            # Its part about the catalog alone: the rest was just checked.
            done = run(store, "-c", f"import sys; sys.path.insert(0, 'scripts'); import check_live; check_live.check_catalog('http://127.0.0.1:{port}')")
            self.assertEqual(done.returncode == 0, good, f"{why}\n{done.stdout}{done.stderr}")
            self.assertIn(says, done.stdout + done.stderr, why)

        count = len(self.umami.sent())
        check("the stats on", self.port)
        check("the stats off", self.server().port)
        with self.umami.held():
            # This server never had the tracker.
            check("Umami answers nothing", self.server(stats=self.stats).port)
        # A store that does not answer rolls nothing back, and a site that cannot read one that does
        # is broken.
        odd = copy.deepcopy(STORE)
        for name in ("early", "earlier"):
            odd["extensions"].append(copy.deepcopy(odd["extensions"][0]))
            odd["extensions"][-1]["id"] = name
            odd["extensions"][-1]["versions"][0]["manifest"].update(id=name, version="1.0.0-beta.1")
        empty, expired, early = (FakeStore(index) for index in (None, dict(STORE, expires="2026-12-01T00:00:00Z"), odd))
        for store in (empty, expired, early):
            self.addCleanup(store.close)
        alone = self.server(store=empty).port
        catalog("no store", alone, empty, "the store has no index")
        catalog("an index the site has to refuse", alone, expired, "the index expired on 2026-12-01")
        catalog("versions nobody is shown", self.port, early, "/ru/extensions/connectors/ lists the store's 10 connectors")
        catalog("a site without it", alone, site().store, "Failed: /extensions/ answers 200", good=False)
        # What the store has not finished is named, and rolls nothing back; a pack that the site does not list does.
        def a_store(*held):
            store = FakeStore(*held)
            self.addCleanup(store.close)
            return store

        lacking = a_store({**FULL_STORE, "extensions": [each for each in FULL_STORE["extensions"] if each["id"] != "icons-flexoki"]},
                          {**PREVIEWS, "extensions": {name: pack for name, pack in PREVIEWS["extensions"].items() if name != "theme-nord"}})
        port = self.server(store=lacking).port
        for says in ("the set Flexoki is not shown: the store has no icons-flexoki\n", "theme-nord has no picture yet\n",
                     "/extensions/icons/ lists the store's 28 icons\n"):
            catalog("a store not finished", port, lacking, says)
        catalog("a site that lists no packs", self.server(store=a_store()).port, site().store,
                "Failed: /extensions/themes/ lists the store's 94 themes", good=False)

        # A release from before the kinds has its one page, and going back to it is green.
        class Before(Quiet):
            def do_GET(self):
                links = "".join(f'<a href="{self.path}{each["id"]}/">' for each in STORE["extensions"])
                pages = {"/sitemap.xml": "<loc>https://tryglint.dev/extensions/figma/</loc>", **{prefix(lang) + CATALOG: links for lang in CATALOG_LANGS}}
                self.answer(200 if self.path in pages else 404, "text/html", pages.get(self.path, "").encode())

        before = StandIn(Before)
        self.addCleanup(before.close)
        catalog("a release from before the kinds", before.server_address[1], a_store(), "/ru/extensions/ lists the store's 14 extensions\n")
        self.assertEqual(len(self.umami.sent()), count, "it sends no event")

    def test_the_stats_check_here(self):
        """infra/stats/check_stats.py, the stats' own live check, understands this build's tracker and proxy."""
        script = REPO / "infra" / "stats" / "check_stats.py"
        if not script.exists():
            # deploy.sh tests a build from an archive of the site alone. In a checkout the file must be there.
            self.assertFalse((REPO / ".git").exists(), f"no {script}")
            return

        def check(port, ends_with, says):
            run = subprocess.run([sys.executable, "-I", str(script), "-", f"http://127.0.0.1:{port}"],
                                 env=dict(os.environ, GLINT_STATS_LIVE_CHECK=STATS_ID),
                                 capture_output=True, text=True, timeout=120)
            self.assertEqual(run.returncode, ends_with, run.stdout + run.stderr)
            self.assertIn(says, run.stdout)

        check(self.port, 0, "a test event to the live check website is stored")
        self.assertIn("live-check", [sent["name"] for sent in self.umami.events()])
        check(self.server().port, 1, "carry Umami's tracker")
        with self.umami.held():
            check(self.port, 1, "sessionId")


if __name__ == "__main__":
    unittest.main()
