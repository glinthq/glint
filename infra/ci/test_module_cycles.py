"""Keep the module cycles inside each crate from growing back."""

import json
from pathlib import Path
import tempfile
import unittest

import module_cycles

BASELINE = Path(__file__).resolve().parent / "module_cycles.json"

# What `a.rs` says, beside a `b.rs` that uses `a`: does it use `b`, so that the two are a cycle?
USES_B = [
    "use crate::{c, b::{Y, Z}};",
    "use super::b;",
    "fn f() { super::b::go() }",
    "fn f() { crate::b::go() }",
    "mod i { use super::super::b; }",
    "mod i { fn f() {} } use super::b;",
    "#[cfg(all(unix, not(test)))]\nfn f() { crate::b::go() }",
    "#[cfg(any(test, unix))]\nfn f() { crate::b::go() }",
    # Only the field is test code, not what follows it.
    "struct S { #[cfg(test)] x: u8, y: crate::b::Y }",
]
USES_NOTHING = [
    "pub struct X;",
    "//! [`crate::b`]\n",
    "/* crate::b /* x */ crate::b */",
    'const T: &str = "crate::b";',
    "const Q: char = '\"'; // crate::b",
    'const R: &str = r#"" crate::b"#;',
    "mod i { use super::b; }",
    "#[cfg(test)]\nmod tests { use crate::b::go; }",
    "#[cfg(test)]\nuse crate::b::{go, stay};",
    "#[cfg(all(test, unix))]\nmod tests { use crate::b::go; }",
    '#[cfg(any(test, feature = "test-support"))]\n#[allow(dead_code)]\nfn f(x: u8) { crate::b::go() }',
]
# The same question where the names or the folders are part of it: the files of a crate.
BACK = "use crate::a::X;"
MORE = [
    ({"lib.rs": "pub use b::Y;", "a.rs": "use crate::Y;", "b.rs": BACK}, True),
    ({"lib.rs": "pub use b::*;", "a.rs": "use crate::Y;", "b.rs": BACK + "\npub struct Y;"}, True),
    ({"lib.rs": "pub use b as c;", "a.rs": "use crate::c::Y as Z;", "b.rs": BACK}, True),
    ({"a/mod.rs": "use super::b;", "b/x.rs": "use super::super::a;"}, True),
    ({"a/c.rs": "use super::b;", "b.rs": BACK}, False),
]


def in_crate(files):
    with tempfile.TemporaryDirectory() as folder:
        src = Path(folder)
        for name, text in files.items():
            (src / name).parent.mkdir(parents=True, exist_ok=True)
            (src / name).write_text(text, encoding="utf8")
        return module_cycles.cycles(*module_cycles.graph(src))


class ModuleCycles(unittest.TestCase):
    def test_module_cycles_only_go_down(self):
        recorded = json.loads(BASELINE.read_text(encoding="utf8"))
        for crate in module_cycles.crates():
            with self.subTest(crate=crate):
                found = module_cycles.cycles(
                    *module_cycles.graph(module_cycles.CRATES / crate / "src"))
                self.assertEqual(found, recorded.get(crate, []),
                                 "Module cycles changed. A new or larger one has to go: what holds it together is "
                                 f"in python3 infra/ci/module_cycles.py {crate}. A smaller one is recorded in "
                                 f"{BASELINE.name}.")

    def test_what_makes_a_cycle(self):
        rows = [({"a.rs": text, "b.rs": BACK}, True) for text in USES_B]
        rows += [({"a.rs": text, "b.rs": BACK}, False) for text in USES_NOTHING]
        for files, cycle in rows + MORE:
            with self.subTest(files=files):
                self.assertEqual(in_crate(files), [["a", "b"]] if cycle else [])


if __name__ == "__main__":
    unittest.main()
