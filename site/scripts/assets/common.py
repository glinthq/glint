"""Where the assets come from and go."""

import urllib.request
from pathlib import Path

SITE = Path(__file__).resolve().parent.parent.parent
REPO = SITE.parent
CACHE = SITE / ".cache"


def download(url):
    request = urllib.request.Request(url, headers={"User-Agent": "glint-site-build"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()
