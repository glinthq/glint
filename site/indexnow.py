#!/usr/bin/env python3
"""Tells Bing and Yandex which pages of tryglint.dev changed:

    python3 site/indexnow.py https://tryglint.dev

One IndexNow request (https://www.indexnow.org/documentation) reaches them and every other engine
that takes part. Google does not. deploy.sh runs this once a release is live.

IndexNow asks for changed pages alone, so this keeps a hash of what each page said when the
engines were last told, in ~/.local/state/glint-site/indexnow.json. What they did not take is
sent again the next time, and the first run on a machine sends every page.
"""

import hashlib
import json
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

SITE = Path(__file__).resolve().parent
sys.path.insert(0, str(SITE))

from check_live import AGENT, Stay, fetch  # noqa: E402
from harness import Page  # noqa: E402

ORIGIN = "https://tryglint.dev"
# The protocol's own address. The tests point it at an engine of theirs.
ENGINE = os.environ.get("GLINT_INDEXNOW_URL", "https://api.indexnow.org/indexnow")
TOLD = Path.home() / ".local" / "state" / "glint-site" / "indexnow.json"


def said(body):
    """A hash of what a page says to a search engine: its title, description and text. The rest
    changes with every build (the names of scripts and styles) or every request (the nonce)."""
    page = Page(body.decode())
    descriptions = page.find_all(lambda n: n.tag == "meta" and n.attrs.get("name") == "description")
    words = [page.text()] + [n.attrs.get("content") or "" for n in descriptions]
    return hashlib.sha256("\n".join(words).encode()).hexdigest()


def send(urls):
    """The engine's answer to one request about these pages."""
    key = json.loads((SITE / "site.json").read_text(encoding="utf-8"))["indexnow_key"]
    body = {"host": ORIGIN.removeprefix("https://"), "key": key, "urlList": urls}
    request = urllib.request.Request(ENGINE, data=json.dumps(body).encode(), headers={
        "Content-Type": "application/json; charset=utf-8", "User-Agent": AGENT})
    try:
        # Stay: urllib would follow a redirect without the list and take that page's 200 for a yes.
        with urllib.request.build_opener(Stay).open(request, timeout=30) as response:
            return response.status
    except urllib.error.HTTPError as error:
        return error.code


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    live = sys.argv[1].rstrip("/")
    told = json.loads(TOLD.read_text()) if TOLD.exists() else {}
    changed = {}
    try:
        status, _, sitemap = fetch(live + "/sitemap.xml")
        if status != 200:
            sys.exit(f"Bing and Yandex were not told: /sitemap.xml answers {status}")
        for url in re.findall(r"<loc>([^<]+)</loc>", sitemap.decode()):
            status, _, body = fetch(live + url.removeprefix(ORIGIN))
            if status != 200:
                print(f"{url} answers {status}: left for the next time")
                continue
            now = said(body)
            if told.get(url) != now:
                changed[url] = now
        if not changed:
            print("no page says anything new since Bing and Yandex were last told")
            return
        status = send(list(changed))
    except OSError as error:
        sys.exit(f"Bing and Yandex were not told: {error}")
    if status not in (200, 202):  # 202: taken, and the key is still to be checked
        sys.exit(f"Bing and Yandex were not told: IndexNow answered {status}")
    TOLD.parent.mkdir(parents=True, exist_ok=True)
    part = TOLD.with_suffix(".part")
    part.write_text(json.dumps({**told, **changed}, indent=1))
    part.replace(TOLD)
    print("told Bing and Yandex through IndexNow:", *changed)


if __name__ == "__main__":
    main()
