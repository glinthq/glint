#!/usr/bin/env python3
"""The fuzz targets of fuzz/: each has its body, its seeds, its kept inputs and the test that
replays them; and what fuzz/run.sh calls a finding.

    python3 infra/ci/test_fuzz.py
"""

import os
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
FUZZ = ROOT / "fuzz"


class Fuzz(unittest.TestCase):
    def test_every_target_is_whole(self):
        manifest = tomllib.loads((FUZZ / "Cargo.toml").read_text())
        targets = {target["name"] for target in manifest["bin"]}
        self.assertEqual({path.stem for path in (FUZZ / "fuzz_targets").glob("*.rs")}, targets)
        for folder in ("seeds", "regressions"):
            self.assertEqual({path.name for path in (FUZZ / folder).iterdir()}, targets, folder)
        for target in sorted(targets):
            with self.subTest(target=target):
                for folder in ("seeds", "regressions"):
                    self.assertTrue(any(path.is_file() for path in (FUZZ / folder / target).iterdir()),
                                    f"fuzz/{folder}/{target} holds no inputs")
                body = re.search(rf"\bglint_(\w+)::fuzzing::{target}\(data\)",
                                 (FUZZ / "fuzz_targets" / f"{target}.rs").read_text())
                self.assertIsNotNone(body, "the target calls its crate's body")
                crate = ROOT / "crates" / f"glint-{body[1]}"
                self.assertRegex((crate / "src" / "fuzzing.rs").read_text(),
                                 rf'replay::replay\([^;]*"{target}",\s*super::{target},?\s*\)',
                                 "the crate's test replays the kept inputs")
        # run.sh builds them with a copy of the repository's lock: a crate missing there would be unpinned.
        locked = {package["name"] for package in tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]}
        self.assertLessEqual({*manifest["dependencies"], "arbitrary"}, locked)

    def test_what_a_run_calls_a_finding(self):
        """run.sh against a stand-in cargo. libFuzzer's second is the wall clock's: when the machine
        stalls, it blames the input it was at (the first night: 0.9 ms, called a hang)."""
        # `$n` counts the runs of a kind: over the corpus, or of one kept input alone.
        for name, seconds, corpus, alone, code, runs, found, kept in [
            ("nothing found", 300, "exit 0", "", 0, (1, 0), [], []),
            # In time only at the second try: the machine stalled again. Then the target gets the rest of its time.
            ("a stall", 300, "[[ $n == 2 ]] && exit 0; sleep 1; echo x >$found/timeout-1; exit 70",
             "[[ $n == 2 ]]; exit", 0, (2, 2), [], ["timeout-1"]),
            # No time is left, and libFuzzer reads -max_total_time=0 as forever.
            ("a stall at the end", 1, "sleep 1; echo x >$found/timeout-1; exit 70", "exit 0",
             0, (1, 1), [], ["timeout-1"]),
            ("a hang", 300, "echo x >$found/timeout-1; exit 70", "exit 70", 70, (1, 3), ["timeout-1"], []),
            ("a crash", 300, "echo x >$found/crash-1; exit 77", "exit 0", 77, (1, 0), ["crash-1"], []),
            ("no input to blame", 300, "exit 77", "exit 0", 77, (1, 0), [], []),
        ]:
            with self.subTest(name), tempfile.TemporaryDirectory() as scratch:
                scratch = Path(scratch)
                fuzz = scratch / "fuzz"
                # A hang kept from an earlier run is not this run's.
                (fuzz / "artifacts" / "one").mkdir(parents=True)
                (fuzz / "artifacts" / "one" / "timeout-old").touch()
                (scratch / "Cargo.lock").touch()
                shutil.copy(FUZZ / "run.sh", fuzz)
                cargo = scratch / "bin" / "cargo"
                cargo.parent.mkdir()
                cargo.write_text(f"""#!/usr/bin/env bash
found=artifacts/one
[[ "$4" == $found/* ]] && kind=alone || kind=corpus
echo "$*" >>"{scratch}/$kind"
n=$(wc -l <"{scratch}/$kind")
if [[ $kind == alone ]]; then {alone or "exit 0"}; else {corpus}; fi
""")
                cargo.chmod(0o755)
                env = dict(os.environ, PATH=f"{cargo.parent}{os.pathsep}{os.environ['PATH']}")
                env.pop("FUZZ_CORPUS", None)
                run = subprocess.run([fuzz / "run.sh", "one", str(seconds)], env=env, capture_output=True,
                                     text=True, timeout=60)
                said = run.stdout + run.stderr
                calls = [(scratch / kind).read_text().splitlines() if (scratch / kind).exists() else []
                         for kind in ("corpus", "alone")]
                self.assertEqual((run.returncode, tuple(map(len, calls))), (code, runs), said)
                self.assertEqual(sorted(path.name for path in (fuzz / "artifacts" / "one").iterdir()),
                                 [*found, "timeout-old"])
                # Out of the findings, and tried again by every later run.
                self.assertEqual([path.name for path in (fuzz / "corpus" / "one").iterdir()], kept)
                self.assertEqual("the machine stalled" in said, bool(kept), said)
                for call in calls[0] + calls[1]:
                    self.assertIn(" -timeout=1 -malloc_limit_mb=257 ", call)
                left = [int(re.search(r"-max_total_time=(\d+) ", call)[1]) for call in calls[0]]
                self.assertEqual(left[0], seconds)
                self.assertTrue(all(0 < time < seconds for time in left[1:]), left)


if __name__ == "__main__":
    unittest.main()
