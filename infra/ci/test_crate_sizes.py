"""Keep the crates small enough to work on side by side."""

import json
from pathlib import Path
import re
import tempfile
import unittest

CRATES = Path(__file__).resolve().parents[2] / "crates"
# The crates over the limit, each with the size it may not pass. None is since glint-app was cut. A
# crate that comes under the limit leaves this list, and a number in it is only ever made smaller.
BASELINE = Path(__file__).resolve().parent / "crate_sizes.json"
LIMIT = 60_000


def lines(crate):
    """The lines of a crate's `src/`, tests inside it included, as `wc -l` counts them."""
    return sum(file.read_bytes().count(b"\n") for file in (crate / "src").rglob("*.rs"))


def too_big(sizes, recorded):
    """What is wrong with each crate over its limit, and with each number that is not needed."""
    wrong = []
    for name, size in sorted(sizes.items()):
        limit = recorded.get(name, LIMIT)
        if size > limit:
            wrong.append(f"{name} has {size} lines in src/, and may have {limit}: move a part of it "
                         "to a crate of its own (docs/ARCHITECTURE.md, \"Crates and layering\")")
    for name in sorted(recorded):
        if sizes.get(name, 0) <= LIMIT:
            wrong.append(f"{name} is under {LIMIT} lines: take it out of {BASELINE.name}")
    return wrong


class CrateSizes(unittest.TestCase):
    def test_crates_stay_small(self):
        sizes = {file.parent.name: lines(file.parent) for file in CRATES.glob("*/Cargo.toml")}
        self.assertIn("glint-app", sizes)
        self.assertEqual(too_big(sizes, json.loads(BASELINE.read_text(encoding="utf8"))), [])

    def test_which_crates_are_too_big(self):
        for sizes, recorded, says in [
            ({"a": LIMIT}, {}, []),
            ({"a": LIMIT + 1}, {}, ["a has 60001 lines"]),
            # A recorded crate may shrink and not grow.
            ({"a": LIMIT + 5}, {"a": LIMIT + 10}, []),
            ({"a": LIMIT + 10}, {"a": LIMIT + 10}, []),
            ({"a": LIMIT + 11}, {"a": LIMIT + 10}, ["a has 60011 lines"]),
            # A number that is not needed any more goes.
            ({"a": LIMIT}, {"a": LIMIT + 10}, ["a is under 60000 lines"]),
            ({}, {"gone": LIMIT + 10}, ["gone is under 60000 lines"]),
        ]:
            with self.subTest(sizes=sizes, recorded=recorded):
                self.assertEqual([re.match(r".* lines", wrong)[0] for wrong in too_big(sizes, recorded)], says)

    def test_the_lines_of_a_crate(self):
        with tempfile.TemporaryDirectory() as folder:
            for name in ("src/lib.rs", "src/a/b.rs", "src/x.txt", "tests/main.rs"):
                file = Path(folder, name)
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text("1\n2\n", encoding="utf8")
            self.assertEqual(lines(Path(folder)), 4)


if __name__ == "__main__":
    unittest.main()
