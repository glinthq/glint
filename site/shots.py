#!/usr/bin/env python3
"""Screenshots of tryglint.dev to judge its look by:

    python3 site/shots.py <dir outside the repository> [--no-build]

Every page in English and Russian, 1440 and 390 px wide, in dark and in light, as a macOS
visitor sees it with a release; the landing page at 820 px and in Arabic; and the landing page and the release notes as a Windows
visitor sees them, as the mockups draw them. Headless Chrome with the color scheme emulated
and motion reduced, so each picture shows the page at rest. Full pages, every lazy picture
loaded.
"""

import os
import subprocess
import sys
import time
from pathlib import Path

SITE = Path(__file__).resolve().parent
sys.path.insert(0, str(SITE))

import chrome  # noqa: E402
from harness import (  # noqa: E402
    CATALOG_PAGES, CHANGELOG, GUIDE_PAGES, RELEASED, UA, FakeSource, FakeStore, Server, release_of,
)

PAGES = ["/", "/install/", "/changelog/", "/numbers/"]


def name(path, width, scheme, system, look=None):
    page = path.strip("/").replace("/", "-") or "landing"
    if page == "ru":
        page = "ru-landing"
    accent = f"-{look.split('.')[1]}" if look else ""
    return f"{page}-{width}-{scheme}{'' if system == 'mac' else '-' + system}{accent}.png"


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        sys.exit(__doc__)
    out = Path(args[0]).resolve()
    if out == SITE.parent or SITE.parent in out.parents:
        sys.exit("put the screenshots outside the repository")
    out.mkdir(parents=True, exist_ok=True)
    if "--no-build" not in sys.argv:
        subprocess.run(["npm", "run", "build"], cwd=SITE, check=True, stdout=subprocess.DEVNULL)
    source = FakeSource(release_of("0.4.1"), CHANGELOG)
    store = FakeStore()
    server = Server(source, ready=RELEASED, store=store)
    shots = []
    for path in PAGES + ["/ru" + p for p in PAGES] + GUIDE_PAGES + CATALOG_PAGES + ["/extensions/figma/", "/ru/extensions/ruff/"]:
        for width in (1440, 390):
            for scheme in ("dark", "light"):
                shots.append((path, width, scheme, "mac"))
    # The narrow window of a desktop, and a page that reads from the right.
    for path in ("/", "/ru/", "/ar/"):
        shots.append((path, 820, "light", "mac"))
        shots.append((path, 820, "dark", "mac"))
    for width in (1440, 390):
        shots.append(("/ar/", width, "dark", "mac"))
        shots.append(("/ar/", width, "light", "mac"))
    for path in ("/", "/install/", "/changelog/"):
        shots.append((path, 1440, "dark", "windows"))
        shots.append((path, 390, "light", "linux"))
    # Another look from the cookie: the gem, the accent and the corners on every kind of page.
    shots = [(*shot, None) for shot in shots]
    for path in ("/", "/install/"):
        shots.append((path, 1440, "light", "mac", "light.violet.slate.lyra"))
        shots.append((path, 1440, "dark", "mac", "dark.rose.zinc.luma"))
    try:
        with chrome.Chrome() as browser:
            for path, width, scheme, system, look in shots:
                tab = browser.tab(width=width, height=900, scheme=scheme, user_agent=UA[system],
                                  cookies={"glint-look": look} if look else None, origin=server.origin)
                tab.go(server.origin + path, settle=0.5)
                height = tab.eval("document.documentElement.scrollHeight")
                tab.size(width, height)
                tab.eval(
                    "Promise.all([...document.images].filter((i) => i.offsetParent && !i.complete)"
                    ".map((i) => new Promise((r) => { i.onload = i.onerror = r; })))",
                    wait=True,
                )
                time.sleep(0.4)
                target = out / name(path, width, scheme, system, look)
                tab.screenshot(str(target))
                tab.close()
                print(target)
    finally:
        server.close()
        store.close()
        source.close()


if __name__ == "__main__":
    main()
