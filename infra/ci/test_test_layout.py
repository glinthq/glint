#!/usr/bin/env python3
"""One integration-test program per crate.

    python3 infra/ci/test_test_layout.py

Cargo would link every file in a crate's `tests/` into a program of its own. Each crate says
`autotests = false` instead and names one `[[test]]`, `tests/main.rs`, which declares the other
files as modules. With `autotests = false` a file left out of `tests/main.rs` is never built, so
its tests would silently never run: this check fails on it. A file a crate names in a `[[test]]`
of its own (a `harness = false` program, for example) stays a program of its own.
"""

import re
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MOD = re.compile(r"^mod (\w+);$", re.M)


def problems(crate: Path) -> list[str]:
    """What is wrong with one crate's test layout, as sentences; empty when nothing is."""
    tests = crate / "tests"
    if not tests.is_dir():
        return []
    manifest = tomllib.loads((crate / "Cargo.toml").read_text())
    targets = manifest.get("test", [])
    # Files of a `[[test]]` of their own: named by path, or by name when the path is left out.
    own = {Path(t.get("path", f"tests/{t['name']}.rs")).as_posix() for t in targets}
    files = sorted(
        p.stem
        for p in tests.glob("*.rs")
        if p.name != "main.rs" and f"tests/{p.name}" not in own
    )
    if not files and not (tests / "main.rs").exists():
        return []
    name = crate.name
    found = []
    if manifest.get("package", {}).get("autotests") is not False:
        found.append(f"{name}: Cargo.toml says no `autotests = false` under [package]")
    if "tests/main.rs" not in own:
        found.append(f'{name}: Cargo.toml names no [[test]] with path = "tests/main.rs"')
    main = tests / "main.rs"
    if not main.exists():
        found.append(f"{name}: tests/main.rs is missing")
        return found
    declared = set(MOD.findall(main.read_text()))
    for stem in files:
        if stem not in declared:
            found.append(f"{name}: tests/{stem}.rs is not a `mod {stem};` in tests/main.rs, so it never runs")
    return found


class Layout(unittest.TestCase):
    def test_every_crate_has_one_test_program(self):
        found = [p for crate in sorted((ROOT / "crates").iterdir()) for p in problems(crate)]
        self.assertEqual(found, [], "\n".join(found))

    def test_what_is_wrong_with_a_layout(self):
        one_program = '[package]\nautotests = false\n[[test]]\nname = "tests"\npath = "tests/main.rs"\n'
        for manifest, files, says in [
            (one_program + '[[test]]\nname = "alone"\nharness = false\n',
             {"main.rs": "mod listed;\n", "listed.rs": "", "forgotten.rs": "", "alone.rs": ""},
             ["demo: tests/forgotten.rs is not a `mod forgotten;` in tests/main.rs, so it never runs"]),
            ("[package]\n", {"one.rs": ""},
             ["demo: Cargo.toml says no `autotests = false` under [package]",
              'demo: Cargo.toml names no [[test]] with path = "tests/main.rs"',
              "demo: tests/main.rs is missing"]),
        ]:
            with self.subTest(files=files), tempfile.TemporaryDirectory() as scratch:
                crate = Path(scratch) / "demo"
                (crate / "tests").mkdir(parents=True)
                (crate / "Cargo.toml").write_text(manifest)
                for name, text in files.items():
                    (crate / "tests" / name).write_text(text)
                self.assertEqual(problems(crate), says)


if __name__ == "__main__":
    unittest.main()
