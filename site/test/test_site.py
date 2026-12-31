#!/usr/bin/env python3
"""Tests of tryglint.dev: python3 site/test/test_site.py (not -m unittest site/…: Python has a module
`site`). They all run, or only the parts that are named, with unittest's own flags (-k, -v,
--durations 9):

    pages     what the server sends, read without a browser (test_pages.py)
    look      the pages as Chrome draws them, at rest (test_look.py)
    stats     what the stats are told, and the checks of a live site (test_stats.py)
    motion    the landing page's motion, which a deploy tests last, with the site live (test_motion.py)

They build the Next.js app in place (`npm run build`), start its standalone server on a free port with a stand-in for
the releases and one for Umami (harness.py), and ask it for what a visitor gets.

    GLINT_SITE_SKIP_BUILD=1   test the build already in .next/ (deploy.sh builds first)
    GLINT_SITE_NO_SKIP=1      a skipped test fails the run (deploy.sh sets it)
    GLINT_SITE_SLOWER=12      every page runs so many times slower (README.md says when)
    CHROME=<path>             the Chrome to drive (found on its own on macOS)
"""

import os
import sys
import unittest

import harness

PARTS = ("pages", "look", "stats", "motion")


def exit_code(result):
    """The exit code of a run. With GLINT_SITE_NO_SKIP=1, the way deploy.sh runs these tests, a
    skipped test fails the run: a test skipped for want of Chrome would let a deploy pass with less
    checked."""
    if not result.wasSuccessful():
        return 1
    if not result.testsRun:
        print("no test has such a name", file=sys.stderr)
        return 1
    if os.environ.get("GLINT_SITE_NO_SKIP") == "1" and result.skipped:
        for test, reason in result.skipped:
            print(f"skipped: {test.id()}: {reason}", file=sys.stderr)
        print("GLINT_SITE_NO_SKIP=1: a deploy runs every test, so a skipped one fails it", file=sys.stderr)
        return 1
    return 0


def main(arguments):
    parts, flags = [], []
    for before, name in zip(["", *arguments], arguments):
        # `-k stats` names tests, not the part.
        (parts if name in PARTS and before not in ("-k", "--durations") else flags).append(name)
    argv = ["test_site.py", *flags, *(f"test_{name}" for name in parts or PARTS)]
    # A deploy names each test as it runs: one cut off by the time limit then says how far it got.
    names = 2 if os.environ.get("GLINT_SITE_NO_SKIP") == "1" else 1
    result = unittest.main(module=None, argv=argv, exit=False, verbosity=names).result
    # Here and not at the interpreter's exit, which would forgive a server that does not stop.
    harness.close_the_site()
    return exit_code(result)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
