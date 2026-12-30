"""What the tests of tryglint.dev share: the site as it is served, and a page as a visitor reads it.

The Next.js app is built in place and its standalone server started on a free port, with a stand-in
for the update worker, which names the release, one for the extension store and one for Umami: once
for all the files of tests in a run. A page is read with its <script> elements set apart, since
Next.js's inline scripts repeat the page's strings.
"""

import atexit
import base64
import contextlib
import copy
import functools
import html
import html.parser
import http.client
import http.server
import json
import os
import re
import socket
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path

import chrome

SITE = Path(__file__).resolve().parent
REPO = SITE.parent
# Where Glint's code is. Every page links it, and names no other address of GitHub's.
REPOSITORY = "https://github.com/glinthq/glint"

CSP = (
    "default-src 'none'; script-src 'self' 'nonce-{nonce}' 'strict-dynamic'; style-src 'self'; "
    "img-src 'self'; font-src 'self'; connect-src 'self' https://cloudflareinsights.com; "
    "base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
)
SECURITY = {
    "x-content-type-options": "nosniff",
    "referrer-policy": "strict-origin-when-cross-origin",
    "permissions-policy": "camera=(), microphone=(), geolocation=()",
    "strict-transport-security": "max-age=31536000",
}
UA = {
    "mac": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 "
           "Safari/605.1.15",
    "windows": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 "
               "Safari/537.36",
    "linux": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36",
    "iphone": "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148",
    "android": "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 Chrome/131 Mobile Safari/537.36",
    "none": "",
}

# ----------------------------------------------------------------- the site's addresses

# The languages: English at the root, every other under its own prefix, /ru/, /zh/ …
LANG_INFO = json.loads((SITE / "content" / "langs.json").read_text(encoding="utf-8"))
LANGS = list(LANG_INFO)
OTHER_LANGS = LANGS[1:]
TAG = {lang: info["tag"] for lang, info in LANG_INFO.items()}
PAGES = ["/", "/install/", "/changelog/", "/numbers/"]
# The pages that answer what people search for, each in its own languages.
GUIDES = {"/claude-code-gui/": ["en", "ru"], "/compare/conductor/": ["en"], "/compare/cursor/": ["en", "ru"],
          "/guides/two-accounts/": ["en"]}

# The extension store's index as the tests serve it: the live one of 2026-12-28, its hashes made up.
STORE = json.loads((SITE / "test" / "store.json").read_text(encoding="utf-8"))
CATALOG = "/extensions/"
CATALOG_LANGS = ["en", "ru"]


def prefix(lang):
    """The path every page of `lang` starts with: "" for English, "/ru" for Russian."""
    return "" if lang == "en" else f"/{lang}"


def lang_of(path):
    first = path.split("/")[1] if path.count("/") > 1 else ""
    return first if first in OTHER_LANGS else "en"


def base_of(path):
    """A page's path without its language's prefix."""
    return path[len(prefix(lang_of(path))):]


def langs_of(base):
    """The languages of the page at `base`."""
    return CATALOG_LANGS if base.startswith(CATALOG) else GUIDES.get(base, LANGS)


GUIDE_PAGES = [prefix(lang) + base for base, langs in GUIDES.items() for lang in langs]
CATALOG_PAGES = [prefix(lang) + CATALOG for lang in CATALOG_LANGS]
EXTENSION_PAGES = [prefix(lang) + f"{CATALOG}{entry['id']}/" for entry in STORE["extensions"] for lang in CATALOG_LANGS]
ALL_PAGES = [prefix(lang) + base for lang in LANGS for base in PAGES] + GUIDE_PAGES + CATALOG_PAGES + EXTENSION_PAGES
MARKDOWN = [prefix(lang) + "/index.md" for lang in LANGS]
# The file that proves to IndexNow that the site's key is the site's.
INDEXNOW_KEY = json.loads((SITE / "site.json").read_text(encoding="utf-8"))["indexnow_key"]
KEY_FILE = f"/{INDEXNOW_KEY}.txt"

# ----------------------------------------------------------------- what the site talks to


def release_of(version):
    """What the worker says of a release of `version`."""
    return {
        "mac": {"version": version, "file": f"Glint-{version}.dmg", "bytes": 56_495_954, "sha256": "a1b2c3d4" * 8},
        "windows": {"version": version, "file": f"Glint-{version}-windows-x86_64-setup.exe", "bytes": 18_263_404,
                    "sha256": "e5f6a7b8" * 8},
        "linux": {"version": version, "file": f"Glint-{version}-linux-x86_64.tar.gz", "bytes": 32_108_865,
                  "sha256": "c9d0e1f2" * 8},
    }


def notes_at(version):
    """CHANGELOG.md as the worker serves it for a release of `version`: the file at that release's tag, so
    without the sections above it."""
    text = (REPO / "CHANGELOG.md").read_text(encoding="utf-8")
    first = text.index("\n## ") + 1
    return text[:first] + text[text.index(f"## {version} — "):]


CHANGELOG = notes_at("0.4.1")
# What the site says once it has both.
RELEASED = [("/index.md", "Glint-0.4.1.dmg"), ("/changelog/", "v0.4.1"), ("/sitemap.xml", "/extensions/figma/")]
# The stats as the tests run them: a website id of their own, which stands in for site.json's, and
# the server's key for the worker's events.
STATS_ID = "00000000-0000-4000-8000-000000000007"
STATS_KEY = "test-stats-key-" + "5" * 49
# Umami's tracker stands in for itself in the browser tests: what the site relies on, and nothing
# else. It reads its tag's two attributes, sends a page view on load, and gives `umami.track`, which
# posts to the host's /api/send without holding the page (keepalive), as Umami's does. The dash is
# there so "byte for byte" covers more than ASCII.
TRACKER = """// A stand-in for Umami's tracker — site/harness.py.
(() => {
  const tag = document.currentScript;
  const website = tag.getAttribute("data-website-id");
  const endpoint = `${(tag.getAttribute("data-host-url") || "").replace(/\\/$/, "")}/api/send`;
  const base = () => ({ website, hostname: location.hostname, url: location.pathname, title: document.title,
    language: navigator.language, screen: `${screen.width}x${screen.height}`, referrer: document.referrer });
  const send = (payload) => fetch(endpoint, { method: "POST", keepalive: true, credentials: "omit",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ type: "event", payload }) }).catch(() => {});
  window.umami = { track: (name, data) => send(name === undefined ? base() : { ...base(), name, data }) };
  window.umami.track();
})();
""".encode()

# How long a test waits for something the server, the browser or a stand-in does before
# it calls it lost. A guard against a hang, not a window the event must land in: on a
# busy machine (a load of 200, memory short) a step that takes milliseconds alone can
# take seconds, and every wait below ends as soon as its event comes.
HANG_GUARD = 60


class Quiet(http.server.BaseHTTPRequestHandler):
    """A stand-in's handler, which logs nothing."""

    def answer(self, status, kind, body):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class StandIn(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self, handler):
        super().__init__(("127.0.0.1", 0), handler)
        self.url = f"http://127.0.0.1:{self.server_address[1]}"
        threading.Thread(target=self.serve_forever, args=(0.05,), daemon=True).start()

    def handle_error(self, request, client_address):
        pass  # A held request whose client gave up: nothing to report.

    def close(self):
        self.shutdown()
        self.server_close()


class FakeSource(StandIn):
    """The worker, as the site sees it: /release.json and /changelog.md. A test changes them, or takes
    them away with None."""

    def __init__(self, release=None, notes=None):
        self.release, self.notes = release, notes
        source = self

        class Handler(Quiet):
            def do_GET(self):
                if self.path == "/release.json" and source.release:
                    self.answer(200, "application/json", json.dumps(source.release).encode())
                elif self.path == "/changelog.md" and source.notes:
                    self.answer(200, "text/markdown; charset=utf-8", source.notes.encode())
                else:
                    self.answer(503, "text/plain", b"nothing yet")

        super().__init__(Handler)


# Node signs, as Python has no Ed25519 of its own. The key is made for each run and is nobody's.
SIGNER = """
const { createInterface } = require("node:readline"), { generateKeyPairSync, sign } = require("node:crypto");
const { publicKey, privateKey } = generateKeyPairSync("ed25519");
console.log(publicKey.export({ type: "spki", format: "der" }).subarray(-32).toString("base64"));
createInterface({ input: process.stdin }).on("line", line => console.log(sign(null, Buffer.from(line, "base64"), privateKey).toString("base64")));
"""


class FakeStore(StandIn):
    """The extension store, as the site sees it: /index.json, signed with the tests' key. A test changes `index`, or
    takes it away with None."""

    def __init__(self, index=STORE):
        self.index = copy.deepcopy(index)
        self.signer = subprocess.Popen(["node", "-e", SIGNER], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.key = self.signer.stdout.readline().strip()
        self.lock = threading.Lock()
        store = self

        class Handler(Quiet):
            def do_GET(self):
                if self.path == "/index.json" and store.index:
                    self.answer(200, "application/json", store.signed())
                else:
                    self.answer(503, "text/plain", b"nothing yet")

        super().__init__(Handler)

    def signed(self):
        payload = json.dumps(self.index, ensure_ascii=False)
        with self.lock:
            self.signer.stdin.write(base64.b64encode(payload.encode()).decode() + "\n")
            self.signer.stdin.flush()
            return json.dumps({"payload": payload, "signature": self.signer.stdout.readline().strip()}).encode()

    def env(self):
        """What points a server at this store."""
        return {"GLINT_STORE_SOURCE": self.url, "GLINT_STORE_KEY": self.key}

    def close(self):
        super().close()
        self.signer.stdin.close()
        self.signer.wait()
        self.signer.stdout.close()


class FakeUmami(StandIn):
    """Umami as the site sees it over the Docker network: GET /script.js and POST /api/send. It keeps every
    request it is sent, and while it is held it answers none of them (until the test lets go, at most 20 s)."""

    def __init__(self):
        self.requests = []
        self.holding = threading.Event()
        self.let_go = threading.Event()
        umami = self

        class Handler(Quiet):
            def take(self, method, body):
                umami.requests.append((method, self.path, {k.lower(): v for k, v in self.headers.items()}, body))
                if umami.holding.is_set():
                    umami.let_go.wait(20)

            def do_GET(self):
                self.take("GET", b"")
                if self.path == "/script.js":
                    self.answer(200, "application/javascript", TRACKER)
                else:
                    self.answer(404, "text/plain", b"not found")

            def do_POST(self):
                self.take("POST", self.rfile.read(int(self.headers.get("Content-Length") or 0)))
                if self.path == "/api/send":
                    self.answer(200, "application/json", b'{"cache":"c","sessionId":"s-1","visitId":"v-1"}')
                else:
                    self.answer(404, "text/plain", b"not found")

        super().__init__(Handler)

    def sent(self):
        """What reached /api/send: (headers, body) of each."""
        return [(h, b) for method, path, h, b in list(self.requests) if (method, path) == ("POST", "/api/send")]

    def payloads(self):
        return [json.loads(body)["payload"] for _, body in self.sent()]

    def events(self):
        """The named events that reached /api/send. A page view has no name."""
        return [payload for payload in self.payloads() if payload.get("name")]

    @contextlib.contextmanager
    def held(self):
        """Answers nothing for as long as this lasts."""
        self.let_go.clear()
        self.holding.set()
        try:
            yield
        finally:
            self.holding.clear()
            self.let_go.set()


# ----------------------------------------------------------------- the server


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Server:
    """The standalone build, started as the server starts it: `node server.js`. The stats are what
    `stats` says, never what this shell happens to have. Before a test asks anything, each path of
    `ready` says its words: what the server fetches itself a page waits for only so long, then goes
    without it (lib/release.ts), and on a busy machine the first answer can come later than that.
    What has come once is kept."""

    def __init__(self, source, stats=None, ready=(), store=None):
        self.port = free_port()
        self.origin = f"http://127.0.0.1:{self.port}"
        env = {name: value for name, value in os.environ.items()
               if name not in ("GLINT_STATS_URL", "GLINT_STATS_WEBSITE", "STATS_KEY")}
        # Without a store of the tests there is none, and never the live one.
        env.update(store.env() if store else {"GLINT_STORE_SOURCE": "http://127.0.0.1:9"})
        env.update(PORT=str(self.port), HOSTNAME="127.0.0.1", GLINT_RELEASE_SOURCE=source.url,
                   GLINT_RELEASE_FRESH_SECONDS="0.5", NEXT_TELEMETRY_DISABLED="1", **(stats or {}))
        self.log = tempfile.TemporaryFile()
        self.process = subprocess.Popen(["node", "server.js"], cwd=SITE / ".next" / "standalone", env=env,
                                        stdout=self.log, stderr=subprocess.STDOUT)
        # Failed once it exits.
        started = time.monotonic()
        while missing := self.missing(ready):
            if self.process.poll() is not None or time.monotonic() - started > HANG_GUARD:
                self.process.kill()
                self.process.wait()
                raise RuntimeError(f"the site did not start ({missing}, exit {self.process.returncode}): {self.said()}")
            time.sleep(0.05)

    def missing(self, ready):
        """What the server does not do yet: listen, or say the words of one of the paths."""
        try:
            with socket.create_connection(("127.0.0.1", self.port), timeout=1):
                return next((f"no {words} at {path}" for path, words in ready
                             if words not in fetch(self.port, path).text), None)
        except OSError as error:
            return str(error)

    def said(self):
        """The end of what the server wrote."""
        self.log.seek(0)
        return self.log.read()[-2000:].decode(errors="replace").strip() or "(nothing)"

    def close(self):
        """Stops the server as Docker does (SIGTERM) and waits for it to exit. Next's handler
        first waits for every open connection: a test closes its browser's before."""
        self.process.terminate()
        try:
            self.process.wait(timeout=HANG_GUARD)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
            raise RuntimeError(f"node server.js did not stop in {HANG_GUARD} s of SIGTERM: {self.said()}") from None
        finally:
            self.log.close()


class Response:
    def __init__(self, status, headers, body):
        self.status = status
        self.headers = headers  # lowercase name → list of values
        self.body = body

    def header(self, name):
        values = self.headers.get(name.lower(), [])
        return ", ".join(values) if values else None

    @property
    def text(self):
        return self.body.decode("utf-8")


def fetch(port, path, system="mac", hint=None, cookie=None, method="GET", extra=None, body=None):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=HANG_GUARD)
    headers = {"User-Agent": UA[system]} if UA[system] else {}
    headers.update(extra or {})
    if hint:
        headers["Sec-CH-UA-Platform"] = f'"{hint}"'
    if cookie:
        headers["Cookie"] = cookie
    connection.request(method, path, body=body, headers=headers)
    response = connection.getresponse()
    body = response.read()
    headers_out = {}
    for name, value in response.getheaders():
        headers_out.setdefault(name.lower(), []).append(value)
    connection.close()
    return Response(response.status, headers_out, body)


# ----------------------------------------------------------------- a page

VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}


class Node:
    def __init__(self, tag, attrs, parent):
        self.tag = tag
        self.attrs = attrs
        self.parent = parent
        self.children = []

    def classes(self):
        return (self.attrs.get("class") or "").split()

    def walk(self):
        for child in self.children:
            if isinstance(child, Node):
                yield child
                yield from child.walk()

    def find_all(self, test):
        """What `test` holds for: a tag's name, a class with its dot, an id with its #, or a function."""
        if isinstance(test, str):
            name = test
            if name[0] == ".":
                def test(node): return name[1:] in node.classes()
            elif name[0] == "#":
                def test(node): return node.attrs.get("id") == name[1:]
            else:
                def test(node): return node.tag == name
        return [node for node in self.walk() if test(node)]

    def find(self, test):
        found = self.find_all(test)
        return found[0] if found else None

    def text(self, between=""):
        """The text without scripts, its spaces as a browser draws them; `between` stands at every element's edge."""
        parts = []

        def add(node):
            for child in node.children:
                if not isinstance(child, Node):
                    parts.append(child)
                elif child.tag not in ("script", "style"):
                    parts.append(between)
                    add(child)
                    parts.append(between)

        add(self)
        return " ".join("".join(parts).split())

    def ancestors(self):
        node = self.parent
        while node is not None:
            yield node
            node = node.parent


class Page(Node):
    """A page as a tree, and apart from it its scripts and its comments."""

    def __init__(self, text):
        super().__init__("#document", {}, None)
        self.scripts = []
        self.comments = []
        reader = Reader(self)
        reader.feed(text)
        reader.close()

    def head(self):
        """The page's title, and its meta tags by name or property."""
        head = self.find("head")
        return head.find("title").text(), {n.attrs.get("property") or n.attrs.get("name"): n.attrs.get("content")
                                           for n in head.find_all("meta")}


class Reader(html.parser.HTMLParser):
    def __init__(self, page):
        super().__init__(convert_charrefs=True)
        self.page = page
        self.stack = [page]

    def handle_starttag(self, tag, attrs):
        node = Node(tag, dict(attrs), self.stack[-1])
        self.stack[-1].children.append(node)
        if tag == "script":
            self.page.scripts.append(node)
        if tag not in VOID:
            self.stack.append(node)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in VOID:
            self.stack.pop()

    def handle_endtag(self, tag):
        for i in range(len(self.stack) - 1, 0, -1):
            if self.stack[i].tag == tag:
                del self.stack[i:]
                return

    def handle_data(self, data):
        self.stack[-1].children.append(data)

    def handle_comment(self, data):
        self.page.comments.append(data)


# ----------------------------------------------------------------- what the site says


@functools.cache
def strings(lang):
    return json.loads((SITE / "content" / f"{lang}.json").read_text(encoding="utf-8"))


def plain(text, values=None):
    """A string of the site as a visitor reads it: markup gone, entities decoded, `values` filled in."""
    text = re.sub(r"\{\{(\w+)\}\}", lambda m: (values or {}).get(m.group(1), ""), text)
    return " ".join(html.unescape(re.sub(r"<[^>]+>", "", text)).split())


# ----------------------------------------------------------------- the tests' ground


class Site:
    """The site under test: built once, with its server, what the server talks to, and one Chrome."""

    def __init__(self):
        if not os.environ.get("GLINT_SITE_SKIP_BUILD"):
            subprocess.run(["npm", "run", "build"], cwd=SITE, check=True, stdout=subprocess.DEVNULL)
        self.source = FakeSource(release_of("0.4.1"), CHANGELOG)
        self.store = FakeStore()
        self.umami = FakeUmami()
        # Every page is tested as it is served with the stats on.
        self.stats = {"GLINT_STATS_URL": self.umami.url, "GLINT_STATS_WEBSITE": STATS_ID, "STATS_KEY": STATS_KEY}
        self.server = Server(self.source, self.stats, [*RELEASED, ("/a/s.js", "umami")], self.store)
        self.pages = {}
        self.chrome = None

    def close(self):
        # The browser's connections first: Next's SIGTERM handler waits for them.
        if self.chrome:
            self.chrome.close()
        self.server.close()
        self.umami.close()
        self.store.close()
        self.source.close()


@functools.cache
def site():
    made = Site()
    atexit.register(close_the_site)
    return made


def close_the_site():
    if site.cache_info().currsize:
        made = site()
        site.cache_clear()
        made.close()


class SiteTest(unittest.TestCase):
    """A test of the served site. Every file of tests shares one site."""

    @classmethod
    def setUpClass(cls):
        shared = site()
        cls.source, cls.umami, cls.stats = shared.source, shared.umami, shared.stats
        cls.port, cls.origin = shared.server.port, shared.server.origin

    def get(self, path, **kw):
        return fetch(self.port, path, **kw)

    def page(self, path, system="mac", hint=None, cookie=None):
        """The page at `path`, asked for once in a run for each kind of visitor."""
        key = (path, system, hint, cookie)
        pages = site().pages
        if key not in pages:
            response = self.get(path, system=system, hint=hint, cookie=cookie)
            self.assertEqual(response.status, 200, path)
            pages[key] = Page(response.text)
        return pages[key]

    def server(self, source=None, stats=None, store=None):
        """A second server, for a test of what this one cannot show."""
        ready = () if source or (store and not store.index) else RELEASED
        server = Server(source or self.source, stats, ready, store or site().store)
        self.addCleanup(server.close)
        return server

    def until(self, what, holds):
        """Waits until `holds()`."""
        deadline = time.monotonic() + HANG_GUARD
        while not holds():
            self.assertLess(time.monotonic(), deadline, what)
            time.sleep(0.05)

    @contextlib.contextmanager
    def chrome(self, *flags):
        """A window of this test's own in the one Chrome: nothing that another test stored is in it. With `flags` it
        is a Chrome of its own."""
        if chrome.find_chrome() is None:
            self.skipTest("no Chrome: set CHROME to its path")
        if flags:
            with chrome.Chrome(*flags) as own:
                yield own
            return
        shared = site()
        shared.chrome = shared.chrome or chrome.Chrome()
        window = chrome.Window(shared.chrome)
        try:
            yield window
        finally:
            window.close()

    def open(self, browser, path="/", scripts=False, **options):
        """A tab with the page at `path` and its fonts. Without `scripts` it is what the server sent, as every
        visitor can have it; with them, what the scripts have made of it. A test's expressions have three helpers:
        `one` element, the elements that are `seen`, and a `style` as it is drawn."""
        tab = browser.tab(javascript=scripts, origin=self.origin, **options)
        tab.go(self.origin + path, settle=0, hydrated=scripts)
        tab.eval("document.fonts.ready.then(() => 0)", wait=True)
        tab.eval("""
            window.one = selector => document.querySelector(selector);
            window.seen = selector => [...document.querySelectorAll(selector)].filter(el => el.offsetWidth);
            window.style = (selector, name) => getComputedStyle(one(selector))[name];
        """)
        return tab
