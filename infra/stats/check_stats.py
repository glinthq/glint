#!/usr/bin/env python3
"""Checks the live stats:

    python3 infra/stats/check_stats.py [<stats origin> [<site origin>]]

The stats host (https://stats.tryglint.dev): an anonymous visitor of the dashboard is sent to
Cloudflare Access's login, and Umami's collect endpoint, /api/send, answers the front door's 404
or Access's login, never Umami.

The site (https://tryglint.dev): its pages carry Umami's tracker, /a/s.js is at most 50,000 B
gzip (a bound against something that is not a tracker, not a budget), a test event to the `live check` website through /a/api/send is stored (Umami answers with
a sessionId), and a `download` without the key gets 403.

`-` for either origin leaves that part out. Exits non-zero on the first failure. deploy.sh does not
run this: an Umami outage never rolls the site back.

    GLINT_STATS_LIVE_CHECK    the live check's website id, in place of site/site.json's
"""

import gzip
import json
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

STATS = "https://stats.tryglint.dev"
SITE = "https://tryglint.dev"
SITE_JSON = Path(__file__).resolve().parent.parent.parent / "site" / "site.json"
# Cloudflare's Browser Integrity Check refuses Python's default User-Agent (error 1010).
AGENT = "glint-stats-check"
# Umami drops an event whose agent looks like a bot's, and says so with a 200: a browser's.
BROWSER = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36"
# Where Cloudflare Access sends a visitor who has not logged in: the team's own login page.
LOGIN = re.compile(r"^https://[a-z0-9-]+\.cloudflareaccess\.com/cdn-cgi/access/login(/|\?|$)")
# Not a budget: there is no size limit on the tracker. This only catches a page or an
# error served in the tracker's place; Umami 3.5.1's is 4,246 B.
TRACKER_MAX = 50_000


class Failed(Exception):
    pass


class Stay(urllib.request.HTTPRedirectHandler):
    """Answers a redirect with the redirect itself, so its status and Location can be read."""

    def redirect_request(self, *args, **kwargs):
        return None


def fetch(url, agent=AGENT, body=None):
    """(status, headers, body) of a GET, or of a POST of JSON when `body` is given."""
    headers = {"User-Agent": agent, "Accept": "text/html", "Accept-Encoding": "identity"}
    if body is not None:
        headers["Content-Type"] = "application/json"
    request = urllib.request.Request(url, headers=headers, data=body, method="POST" if body is not None else "GET")
    try:
        with urllib.request.build_opener(Stay).open(request, timeout=30) as response:
            return response.status, response.headers, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read()


def check(condition, message):
    if not condition:
        raise Failed(message)
    print(f"ok  {message}")


def is_login(status, headers):
    return status in (301, 302, 303, 307, 308) and bool(LOGIN.match(headers.get("Location") or ""))


def live_check_id():
    if "GLINT_STATS_LIVE_CHECK" in os.environ:
        return os.environ["GLINT_STATS_LIVE_CHECK"].strip()
    try:
        return json.loads(SITE_JSON.read_text()).get("stats_live_check", "").strip()
    except (OSError, ValueError):
        return ""


def event(website, name):
    payload = {"website": website, "hostname": "tryglint.dev", "url": "/", "title": "check_stats.py",
               "language": "en-US", "screen": "1440x900", "name": name}
    return json.dumps({"type": "event", "payload": payload}).encode()


def stats_host(origin):
    status, headers, _ = fetch(origin + "/")
    check(is_login(status, headers),
          f"/ sends an anonymous visitor to Access's login ({status} {headers.get('Location') or '-'})")
    status, headers, _ = fetch(origin + "/api/send")
    check(status == 404 or is_login(status, headers),
          f"/api/send answers 404 or Access's login, never Umami ({status} {headers.get('Location') or '-'})")


def site(origin):
    status, _, body = fetch(origin + "/")
    tag = re.search(r'<script\b[^>]*\bsrc="/a/s\.js"[^>]*>', body.decode("utf-8", "replace"))
    check(status == 200 and tag is not None,
          "the pages carry Umami's tracker (site.json's stats_website, GLINT_STATS_URL on the server)")
    status, headers, body = fetch(origin + "/a/s.js")
    check(status == 200 and (headers.get("Content-Type") or "").startswith("text/javascript"),
          f"/a/s.js is the tracker ({status} {headers.get('Content-Type') or '-'})")
    size = len(gzip.compress(body, 9))
    check(size <= TRACKER_MAX, f"the tracker is small ({size} B gzip, at most {TRACKER_MAX:,})")
    website = live_check_id()
    check(bool(website), "site.json names the live check's website (stats_live_check)")
    status, _, body = fetch(origin + "/a/api/send", BROWSER, event(website, "live-check"))
    try:
        stored = status == 200 and bool(json.loads(body).get("sessionId"))
    except (ValueError, AttributeError):
        stored = False
    check(stored, f"a test event to the live check website is stored: Umami gave a sessionId ({status} {body[:80]!r})")
    status, _, _ = fetch(origin + "/a/api/send", BROWSER, event(website, "download"))
    check(status == 403, f"a download without the key gets 403 ({status})")


def main():
    if len(sys.argv) > 3:
        sys.exit(__doc__)
    stats_origin = (sys.argv[1] if len(sys.argv) > 1 else STATS).rstrip("/")
    site_origin = (sys.argv[2] if len(sys.argv) > 2 else SITE).rstrip("/")
    try:
        if stats_origin != "-":
            stats_host(stats_origin)
        if site_origin != "-":
            site(site_origin)
    except (Failed, OSError) as failure:
        print(f"FAILED  {failure}")
        sys.exit(1)
    print("the stats are live as they should be")


if __name__ == "__main__":
    main()
