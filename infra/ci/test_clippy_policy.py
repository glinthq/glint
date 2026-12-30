#!/usr/bin/env python3
"""The clippy policy and the unsafe policy.

    python3 infra/ci/test_clippy_policy.py

Every crate takes the lints of the root Cargo.toml. A UI-independent crate refuses `unwrap()` outside
its tests as well, a crate with no unsafe forbids it, and a cast or an `expect` that is allowed says
why on the line above. The last test asks clippy itself, in a scratch crate with those lints and
clippy.toml; the others read the crates' sources.
"""

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_deny import UI_CRATES

ROOT = Path(__file__).resolve().parents[2]
PACKAGES = sorted(manifest.parent for manifest in (ROOT / "crates").glob("*/Cargo.toml"))
# Every Rust file of the crates (build output is not under crates/).
SOURCES = {path: path.read_text(encoding="utf-8") for path in sorted((ROOT / "crates").rglob("*.rs"))}

# What every root of a UI-independent crate says. cargo does not let a crate add lints of its own to
# `[lints] workspace = true`, so they are not in its Cargo.toml.
NO_UNWRAP = "#![warn(clippy::unwrap_used, clippy::expect_used)]"
NO_UNSAFE = "#![forbid(unsafe_code)]"
# The crates that call a system's own API or a C library. One that gains unsafe code comes here, where a
# review sees it.
WITH_UNSAFE = {"glint-app", "glint-base", "glint-extension-host", "glint-media", "glint-platform", "glint-shot",
               "glint-terminal", "glint-video"}

# An `allow` or `expect` attribute, on one line or several, that names a lint which needs a reason.
ALLOWS = re.compile(
    r"^[ \t]*#!?\[(?:cfg_attr\([^\]]*?)?(?:allow|expect)\([^\]]*?"
    r"\bclippy::(?:cast_\w+|expect_used|unwrap_used)\b", re.M)
# Code that `unsafe_code` refuses: a block, a function, an impl, a trait, an extern block and an
# unsafe attribute such as `#[unsafe(no_mangle)]`. Comments are taken out first; a word in a string
# ("no-unsafe-return") is not followed by any of these.
UNSAFE = re.compile(r"\bunsafe\s*(\{|\(|fn\b|impl\b|trait\b|extern\b)")
COMMENT = re.compile(r"/\*.*?\*/|//[^\n]*", re.S)

# The scratch crate's code. What clippy refuses in it ends with `// refused`.
SCRATCH = NO_UNWRAP + """

pub fn unwraps(of: &[u8]) -> u8 {
    *of.first().unwrap() // refused
}

pub fn expects(of: &[u8]) -> u8 {
    *of.first().expect("one") // refused
}

pub fn says_nothing() -> u8 {
    let x = 1u8;
    let p = &raw const x;
    unsafe { *p } // refused
}

pub fn says_why() -> u8 {
    let x = 1u8;
    let p = &raw const x;
    // SAFETY: `p` points to `x`, which is alive and initialised.
    unsafe { *p }
}

#[cfg(test)]
mod tests {
    #[test]
    fn one() {
        assert_eq!(super::unwraps(&[1]), *[1u8].first().unwrap());
        assert_eq!(super::says_why(), "1".parse::<u8>().expect("a number"));
    }
}
"""


def workspace_lints():
    """The `[workspace.lints.*]` tables of the root Cargo.toml, as `[lints.*]` tables."""
    tables = re.split(r"(?m)^(?=\[)", (ROOT / "Cargo.toml").read_text())
    return "".join(table.replace("[workspace.", "[", 1) for table in tables if table.startswith("[workspace.lints."))


def roots(package: Path):
    """The crate roots under src/: the library, the main binary and the other binaries."""
    src = package / "src"
    return [path for path in SOURCES if path in (src / "lib.rs", src / "main.rs") or path.parent == src / "bin"]


def without_reason(text: str):
    """The line numbers of the attributes in `text` that have no `//` comment right above them."""
    lines = text.splitlines()
    found = []
    for match in ALLOWS.finditer(text):
        at = text.count("\n", 0, match.start())
        above = lines[at - 1].strip() if at else ""
        # A `///` comment says what the item does, not why the lint is wrong here.
        if not above.startswith("//") or above.startswith(("///", "//!")) or not above.strip("/ "):
            found.append(at + 1)
    return found


class ClippyPolicy(unittest.TestCase):
    def test_every_crate_takes_the_lints(self):
        lints = workspace_lints()
        for lint in ("cast_possible_truncation", "cast_possible_wrap", "cast_sign_loss",
                     "checked_conversions", "declare_interior_mutable_const",
                     "significant_drop_in_scrutinee", "assertions_on_result_states",
                     "tests_outside_test_module", "mod_module_files",
                     # `multiple_unsafe_ops_per_block` was left out: it split 60 blocks, one of them
                     # of 31 Objective-C calls, into one block a call.
                     "undocumented_unsafe_blocks", "unsafe_op_in_unsafe_fn", "missing_unsafe_on_extern"):
            self.assertRegex(lints, rf'(?m)^{lint} = "(warn|deny|forbid)"', f"[workspace.lints] is without {lint}")
        for package in PACKAGES:
            self.assertRegex((package / "Cargo.toml").read_text(), r"(?m)^\[lints\]\s*\nworkspace = true\s*$",
                             f"{package.name}: its Cargo.toml must say `[lints] workspace = true`")
        # `mod_module_files` passes over the tests' folders and what is compiled on another system only.
        self.assertEqual([str(path.relative_to(ROOT)) for path in SOURCES if path.name == "mod.rs"], [],
                         "a module's file is named after it: name.rs, not name/mod.rs")

    def test_core_crates_refuse_unwrap(self):
        for package in PACKAGES:
            for root in roots(package):
                if package.name not in UI_CRATES:
                    self.assertIn(NO_UNWRAP, SOURCES[root].splitlines(),
                                  f"{root.relative_to(ROOT)}: a UI-independent crate says {NO_UNWRAP}")

    def test_crates_without_unsafe_forbid_it(self):
        for package in PACKAGES:
            unsafe = any(UNSAFE.search(COMMENT.sub("", text)) for path, text in SOURCES.items()
                         if package / "src" in path.parents)
            self.assertEqual(unsafe, package.name in WITH_UNSAFE, f"{package.name} has unsafe code: {unsafe}")
            for root in roots(package) if not unsafe else []:
                self.assertIn(NO_UNSAFE, SOURCES[root].splitlines(),
                              f"{root.relative_to(ROOT)}: {package.name} has no unsafe, so it says {NO_UNSAFE}")

    def test_allows_say_why(self):
        allow = "#[allow(clippy::cast_possible_truncation)]\n"
        for text, lines in [
            ("// It is below 256.\n" + allow, []),
            (allow, [1]),
            ("/// Its low byte.\n" + allow, [2]),
            ("let x = 1;\n    #[expect(clippy::expect_used)]\n", [2]),
            ("\n#[allow(\n    dead_code,\n    clippy::cast_sign_loss\n)]\n", [2]),
            ("#![allow(clippy::cast_sign_loss)]\n", [1]),
            ("#[allow(clippy::too_many_arguments)]\n", []),
        ]:
            self.assertEqual(without_reason(text), lines, text)
        found = [f"{path.relative_to(ROOT)}:{line}" for path, text in SOURCES.items() for line in without_reason(text)]
        self.assertEqual(found, [], "say why on the line above, in a // comment")

    @unittest.skipUnless(shutil.which("cargo"), "no cargo on this machine: clippy was not run")
    def test_clippy_refuses_what_the_rules_forbid(self):
        with tempfile.TemporaryDirectory(prefix="glint-clippy-policy-") as tmp:
            crate = Path(tmp)
            for name in ("rust-toolchain.toml", "clippy.toml"):
                shutil.copy(ROOT / name, crate / name)
            (crate / "Cargo.toml").write_text('[package]\nname = "scratch"\nversion = "0.0.0"\nedition = "2024"\n\n'
                                              "[workspace]\n\n" + workspace_lints())
            (crate / "src").mkdir()
            (crate / "src" / "lib.rs").write_text(SCRATCH)
            run = subprocess.run(["cargo", "clippy", "--all-targets", "--message-format=json"], cwd=crate,
                                 env=dict(os.environ, CARGO_TARGET_DIR=str(crate / "target")),
                                 capture_output=True, text=True)
        messages = [json.loads(line)["message"] for line in run.stdout.splitlines() if '"compiler-message"' in line]
        refused = {(message["spans"][0]["line_start"], message["code"]["code"])
                   for message in messages if message["code"]}
        lines = [line for line, text in enumerate(SCRATCH.splitlines(), 1) if text.endswith("// refused")]
        self.assertEqual(sorted(refused), list(zip(lines, (
            "clippy::unwrap_used", "clippy::expect_used", "clippy::undocumented_unsafe_blocks"))), run.stderr)


if __name__ == "__main__":
    unittest.main()
