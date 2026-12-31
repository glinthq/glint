#!/usr/bin/env python3
"""Checks the live tryglint.dev after a deploy:

    python3 site/scripts/check_live.py https://tryglint.dev

One CSP with a fresh nonce on every page, the right button for each system, the old download
page's redirect to the install page, the release the update worker names, install.sh byte for
byte, the caching headers, hello@tryglint.dev readable in the footer, and no script Cloudflare
added. Exits non-zero on the first failure; deploy.sh rolls back then.

The stats are not checked here: an Umami outage never rolls the site back. Their live checks are
infra/stats/check_stats.py's.
"""

import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

from page import CSP, SECURITY, UA, Page

SITE = Path(__file__).resolve().parent.parent

DL = "https://dl.tryglint.dev"
# Where the site reads its release; a local run against a test server points it elsewhere.
RELEASE = os.environ.get("GLINT_RELEASE_SOURCE", DL).rstrip("/")
# And the store's index of extensions.
STORE = os.environ.get("GLINT_STORE_SOURCE", "https://extensions.tryglint.dev").rstrip("/")
# Cloudflare's Browser Integrity Check refuses Python's default User-Agent (error 1010).
AGENT = "glint-site-check"


# The kinds of extensions that have a page of their own.
PAGED = ("themes", "icons", "connectors", "languages")


class Failed(Exception):
    pass


class Stay(urllib.request.HTTPRedirectHandler):
    """Answers a redirect with the redirect itself, so its status and Location can be read."""

    def redirect_request(self, *args, **kwargs):
        return None


def fetch(url, agent=AGENT, method="GET", follow=True):
    request = urllib.request.Request(url, method=method, headers={"User-Agent": agent, "Accept-Encoding": "identity"})
    opener = urllib.request.build_opener() if follow else urllib.request.build_opener(Stay)
    try:
        with opener.open(request, timeout=30) as response:
            return response.status, response.headers, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read()


def check(condition, message):
    if not condition:
        raise Failed(message)
    print(f"ok  {message}")


def store_kinds():
    """The extensions of the store's index that the site has to list, and the kind of each, by the site's own rules
    (lib/store.ts): its signature, its day, and what is withdrawn. Raises ValueError for an index that the site has to
    refuse."""
    script = """
        import { readFileSync } from "node:fs";
        import { parseIndex, storeKey } from "./lib/store.ts";
        try {
          const { extensions } = parseIndex(readFileSync(0, "utf8"), storeKey());
          console.log(JSON.stringify(extensions.map(({ id, category }) => [id, category])));
        } catch (error) {
          console.error(error.message);
          process.exitCode = 1;
        }"""
    status, _, body = fetch(STORE + "/index.json")
    if status != 200:
        raise ValueError(f"{STORE}/index.json answers {status}")
    read = subprocess.run(["node", "--input-type=module", "-e", script], cwd=SITE, input=body, capture_output=True, timeout=60)
    if read.returncode:
        raise ValueError(read.stderr.decode().strip())
    return dict(json.loads(read.stdout))


def check_catalog(origin):
    """The catalog names what the store's index has. A store that does not answer, or whose index
    cannot be trusted, is not this deploy's fault: the pages say so themselves, and nothing is
    rolled back for it. Nor for a ready set that the store does not have whole, or a pack whose
    picture has not come: they are named."""
    if fetch(origin + "/extensions/", UA["mac"])[0] == 404:
        print("--  no catalog of extensions: a release from before it")
        return
    try:
        kinds = store_kinds()
    except (OSError, ValueError) as error:
        print(f"--  the store has no index to compare the catalog with: {error}")
        return

    def lists(home, path, names, what):
        """The page, which has to lead to each of `names`."""
        status, _, body = fetch(origin + path, UA["mac"])
        check(status == 200, f"{path} answers 200")
        text = body.decode()
        # The site reads the index every few minutes, so one published just now may not be there yet.
        missing = sorted(names - set(re.findall(rf'href="{home}([a-z0-9-]+)/"', text)))
        check(len(missing) <= 1, f"{path} lists the store's {len(names)} {what}")
        if missing:
            print(f"--  {path} does not have {missing[0]} yet")
        return text

    # A release from before the kinds has everything on one page, and going back to it is checked too.
    by_kind = "tryglint.dev/extensions/connectors/<" in fetch(origin + "/sitemap.xml")[2].decode()
    bare = set()
    for home in ("/extensions/", "/ru/extensions/"):
        if not by_kind:
            lists(home, home, set(kinds), "extensions")
            continue
        text = lists(home, home, {name for name, kind in kinds.items() if kind not in PAGED}, "other extensions")
        for sheet in re.findall(r'href="(/a/wear/[^"]+)"', text):
            check(fetch(origin + sheet)[0] == 200, f"{sheet} answers 200")
        for kind in PAGED:
            names = {name for name, of in kinds.items() if of == kind}
            # The themes of Open VSX that the site knows by itself are there without the store.
            if names or kind == "themes":
                text = lists(home, f"{home}{kind}/", names, kind)
                bare |= {tag.group(1) for tag in re.finditer(r'<li [^>]*data-pack="([^"]+)"[^>]*>', text) if "data-bare" in tag.group()}
    if by_kind:
        sets = json.loads((SITE / "content" / "catalog.json").read_text(encoding="utf-8"))["sets"]
        for each in sets:
            if lacks := [name for name in (each["theme"], each["icons"]) if name not in kinds]:
                print(f"--  the set {each['name']} is not shown: the store has no {' and no '.join(lacks)}")
        for name in sorted(bare):
            print(f"--  {name} has no picture yet")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    origin = sys.argv[1].rstrip("/")
    try:
        nonces = set()
        pages = ("/", "/ru/", "/zh/", "/ar/", "/install/", "/hi/install/", "/changelog/", "/numbers/")
        # A rollback may bring back a release from before the guides: its sitemap has none.
        sitemap = fetch(origin + "/sitemap.xml")[2].decode()
        pages += tuple(p for p in ("/claude-code-gui/", "/ru/compare/cursor/") if f"tryglint.dev{p}<" in sitemap)
        for path in pages:
            for _ in range(2):
                status, headers, body = fetch(origin + path, UA["mac"])
                check(status == 200, f"{path} answers 200")
                policies = headers.get_all("Content-Security-Policy") or []
                check(len(policies) == 1, f"{path} has one CSP")
                nonce = re.search(r"'nonce-([^']+)'", policies[0]).group(1)
                check(policies[0] == CSP.format(nonce=nonce), f"{path}: the CSP is the site's own")
                nonces.add(nonce)
                page = Page(body.decode())
                check(all(s.attrs.get("nonce") == nonce for s in page.scripts), f"{path}: every script carries it")
                text = body.decode()
                check("email-decode" not in text and "rocket-loader" not in text and "/cdn-cgi/l/email-protection" not in text,
                      f"{path}: no script Cloudflare added")
                check('<!--email_off--><a href="mailto:hello@tryglint.dev">hello@tryglint.dev</a><!--/email_off-->' in text
                      or "hello@tryglint.dev</a>" in text, f"{path}: hello@tryglint.dev is readable")
                for name, value in SECURITY.items():
                    check(headers.get(name) == value, f"{path}: {name}")
                check(headers.get("X-Powered-By") is None, f"{path}: no X-Powered-By")
                # An older release adds `no-store`, and a rollback to it is checked here too.
                check((headers.get("Cache-Control") or "").startswith("private, no-cache"), f"{path}: asked for again")
                vary = {v.strip().lower() for v in (headers.get("Vary") or "").split(",")}
                check({"sec-ch-ua-platform", "user-agent", "cookie"} <= vary, f"{path}: Vary")
        check(len(nonces) == 2 * len(pages), "a fresh nonce on every request")

        buttons = {
            "mac": ("Download for macOS", f"{DL}/download/mac?from=menu"),
            "windows": ("Download for Windows", f"{DL}/download/windows?from=menu"),
            "linux": ("Install on Linux", "#install-linux"),
            "iphone": ("Download Glint", "/install/"),
        }
        for system, (label, href) in buttons.items():
            _, _, body = fetch(origin + "/", UA[system])
            page = Page(body.decode())
            menu = page.find(".navpill")
            button = menu.find(lambda n: n.tag == "a" and "pill" in n.classes())
            check(" ".join(button.text().split()) == label and button.attrs.get("href") == href,
                  f"{system}: the button is {label}")

        check_catalog(origin)

        # The old download page sends its visitors to the install page.
        for path, end in (("/download/", "/install/"), ("/ru/download/", "/ru/install/"), ("/ar/download/", "/ar/install/")):
            status, headers, _ = fetch(origin + path, follow=False)
            check(status == 308 and headers.get("Location") == end, f"{path} answers 308 to {end}")

        status, _, body = fetch(RELEASE + "/release.json")
        check(status == 200, "the worker answers /release.json")
        release = json.loads(body)
        _, _, body = fetch(origin + "/", UA["mac"])
        text = Page(body.decode()).text()
        dmg = release.get("mac")
        if dmg:
            check(f"v{dmg['version']}" in text, f"the page names {dmg['version']}")
            check(dmg["file"] in text, f"the page names {dmg['file']}")
            if dmg.get("sha256"):
                check(dmg["sha256"] in text, "the page names its SHA-256")
        windows = release.get("windows")
        if windows:
            check(windows["file"] in text, f"the page names {windows['file']}")

        status, headers, body = fetch(origin + "/install.sh")
        check(status == 200 and body == (SITE / "app" / "install.sh" / "install.sh").read_bytes(), "install.sh byte for byte")
        check(headers.get("Content-Type") == "text/plain; charset=utf-8", "install.sh is text")
        check(headers.get("Cache-Control") == "public, max-age=300", "install.sh: five minutes")
        for path in ("/robots.txt", "/sitemap.xml", "/llms.txt", "/index.md", "/ru/index.md", "/zh/index.md"):
            status, headers, _ = fetch(origin + path)
            check(status == 200 and headers.get("Cache-Control") == "public, max-age=300", f"{path}: five minutes")
        page = Page(fetch(origin + "/", UA["mac"])[2].decode())
        css = page.find(lambda n: n.tag == "link" and n.attrs.get("rel") == "stylesheet").attrs["href"]
        status, headers, _ = fetch(origin + css)
        check(status == 200 and headers.get("Cache-Control") == "public, max-age=31536000, immutable", "/_next/static: a year")
        status, headers, _ = fetch(origin + "/nope/")
        check(status == 404 and "no-store" in (headers.get("Cache-Control") or ""), "an unknown path: 404, not stored")
    except Failed as failure:
        print(f"FAILED  {failure}")
        sys.exit(1)
    print("the live site is as it should be")


if __name__ == "__main__":
    main()
