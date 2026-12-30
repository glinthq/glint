#!/usr/bin/env python3
"""The dependency policy: deny.toml, and the one list of UI-independent crates.

    python3 infra/ci/test_deny.py

What the policy refuses is tried on a scratch copy of the workspace (its manifests, lock, crates,
vendor/ and the policy) with the copy's `scripts/check.sh deny` and the real cargo-deny, so what the
test reads is what an agent reads. Without cargo-deny it is skipped, and says so. The deny step around
the tool is tested in scripts/test_check.py.
"""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
CHECK = ROOT / "scripts" / "check.sh"
DENY_TOML = ROOT / "deny.toml"
ARCHITECTURE = ROOT / "docs" / "ARCHITECTURE.md"

# What a scratch copy of the workspace needs for cargo to read it.
WORKSPACE = ["Cargo.toml", "Cargo.lock", "deny.toml", "rust-toolchain.toml", "crates", "vendor", "tooling", ".cargo"]


def have_deny():
    """Whether `cargo deny` runs here. cargo finds its subcommands in $CARGO_HOME/bin as well as on
    PATH, so a cargo-deny there counts even when that folder is not on PATH."""
    try:
        return subprocess.run(["cargo", "deny", "--version"], capture_output=True, timeout=60).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


def wrappers(text, crate):
    """The `wrappers` of `crate`'s ban in deny.toml's text (Python 3.9 has no TOML reader)."""
    for entry in re.finditer(r'\{\s*crate\s*=\s*"([^"]+)"([^{}]*)\}', text, re.S):
        if entry.group(1) == crate:
            listed = re.search(r"wrappers\s*=\s*\[([^\]]*)\]", entry.group(2), re.S)
            return set(re.findall(r'"([^"]+)"', listed.group(1))) if listed else set()
    raise AssertionError(f"deny.toml has no ban of {crate}")


# The crates that may depend on GPUI. ARCHITECTURE.md's list is compared with it below.
UI_CRATES = wrappers(DENY_TOML.read_text(), "gpui-kit")


class Policy(unittest.TestCase):
    @unittest.skipUnless(have_deny(), "cargo-deny is not installed: the policy itself is unchecked")
    def test_what_the_policy_refuses(self):
        """A dependency that breaks the policy fails `check.sh deny`, and one line says which crate
        brought it."""
        with tempfile.TemporaryDirectory(prefix="glint-deny-") as tmp:
            copy = Path(tmp) / "glint"
            for name in WORKSPACE:
                if (ROOT / name).is_dir():
                    shutil.copytree(ROOT / name, copy / name, symlinks=True,
                                    ignore=shutil.ignore_patterns("target", "node_modules"))
                else:
                    copy.mkdir(exist_ok=True)
                    shutil.copy2(ROOT / name, copy / name)
            (copy / "scripts").mkdir()
            shutil.copy2(CHECK, copy / "scripts" / "check.sh")
            (copy / "probe" / "src").mkdir(parents=True)
            (copy / "probe" / "src" / "lib.rs").write_text("")
            (copy / "probe" / "Cargo.toml").write_text('[package]\nname = "licence-probe"\nversion = "0.1.0"\n'
                                                       'edition = "2021"\nlicense = "GPL-3.0-only"\n')
            banned = "error[banned]: crate '{}' is explicitly banned; depended on by {}"
            for crate, dependency, error in [
                ("glint-text", "", None),
                ("glint-text", "gpui-kit.workspace = true", banned.format("gpui-kit", "glint-text")),
                # A ban looks only at direct parents, and through a UI crate GPUI is reached as well: the
                # UI crate's own ban says so.
                ("glint-lint", "glint-theme.workspace = true", banned.format("glint-theme", "glint-lint")),
                # No crate of ours may name tokio, a UI crate neither.
                ("glint-text", 'tokio = "1"', banned.format("tokio", "glint-text")),
                ("glint-app", 'tokio = "1"', banned.format("tokio", "glint-app")),
                ("glint-text", 'licence-probe = { path = "../../probe" }',
                 "error[rejected]: failed to satisfy license requirements; licence-probe 0.1.0 (GPL-3.0-only)"),
            ]:
                with self.subTest(crate=crate, dependency=dependency):
                    manifest = copy / "crates" / crate / "Cargo.toml"
                    before = manifest.read_text()
                    self.assertIn("\n[dependencies]\n", before)
                    manifest.write_text(before.replace("\n[dependencies]\n", f"\n[dependencies]\n{dependency}\n", 1))
                    code, output = self.deny(copy)
                    manifest.write_text(before)
                    self.assertEqual(code, 1 if error else 0, output)
                    self.assertIn("ERROR  deny" if error else "ok     deny", output)
                    errors = [line.strip() for line in output.splitlines() if line.strip().startswith("error[")]
                    # The banned crate's version is the lock's.
                    self.assertEqual([re.sub(r" = [0-9.]+'", "'", line) for line in errors],
                                     [error] if error else [], output)

    def deny(self, copy):
        """Brings the copy's lock up to date with its manifests (offline: what the rows add is in the
        lock already, or a path), then runs its `check.sh deny`."""
        env = {name: value for name, value in os.environ.items() if not name.startswith("GIT_")}
        lock = subprocess.run(["cargo", "metadata", "--offline", "--format-version", "1"], cwd=copy, env=env,
                              capture_output=True, text=True, timeout=600)
        self.assertEqual(lock.returncode, 0, lock.stderr[-2000:])
        run = subprocess.run([str(copy / "scripts" / "check.sh"), "deny"], cwd=copy, env=env,
                             capture_output=True, text=True, timeout=600)
        return run.returncode, run.stdout + run.stderr

    def test_layer_list_matches_deny(self):
        """The UI-independent crates are listed once, in ARCHITECTURE.md, and are what deny.toml
        keeps from GPUI."""
        text = DENY_TOML.read_text()
        crates = set()
        for manifest in (ROOT / "crates").glob("*/Cargo.toml"):
            crates.add(manifest.parent.name)
            self.assertIn(f'\nname = "{manifest.parent.name}"\n', manifest.read_text(),
                          "a crate's folder is its package's name")

        section = ARCHITECTURE.read_text().split("\n## Crates and layering\n", 1)[1].split("\n## ", 1)[0]
        for start, listed in (("**UI-independent crates**", crates - UI_CRATES), ("The UI crates are ", UI_CRATES)):
            paragraph = section.split("\n" + start, 1)[1].split("\n\n", 1)[0]
            self.assertEqual(set(re.findall(r"`(glint-[a-z0-9-]+)`", paragraph)), listed, start)

        # A ban looks only at the crates that depend on the banned one directly. So GPUI is not
        # reached through a UI crate: each has the same ban.
        for crate in sorted(UI_CRATES):
            self.assertEqual(wrappers(text, crate), UI_CRATES, crate)
        # Nor through its own parts: each crate that brings gpui-pre along has its ban too.
        for crate in sorted(wrappers(text, "gpui-pre") - UI_CRATES):
            self.assertLessEqual({name for name in wrappers(text, crate) if name.startswith("glint-")},
                                 UI_CRATES, crate)
        # And no crate may name tokio.
        self.assertEqual(wrappers(text, "tokio"), set())


if __name__ == "__main__":
    unittest.main()
