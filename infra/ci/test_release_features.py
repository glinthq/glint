"""What never reaches the shipped app: the code for its tests and for the fuzz targets."""

import subprocess
import unittest
from pathlib import Path


def for_tests_only(crate):
    """The packages of a crate's normal dependency graph built with such code."""
    # Feature edges can omit forwarded features. Ask for each package's resolved features.
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "-p", crate, "-e", "normal",
         "--prefix", "none", "--format", "{p}|{f}"],
        cwd=Path(__file__).resolve().parents[2],
        encoding="utf-8",
    )
    packages = set()
    for line in tree.splitlines():
        package, features = line.removesuffix(" (*)").rsplit("|", 1)
        if {"test-support", "fuzzing"} & set(features.split(",")):
            packages.add(package.split()[0])
    return packages


class ReleaseFeatures(unittest.TestCase):
    def test_release_has_no_test_support(self):
        self.assertEqual(for_tests_only("glint-app"), set())
        # The screenshots' program has it, so the question above can be answered with something.
        self.assertIn("gpui-kit", for_tests_only("glint-shot"))


if __name__ == "__main__":
    unittest.main()
