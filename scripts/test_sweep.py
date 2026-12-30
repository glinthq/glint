#!/usr/bin/env python3
"""scripts/sweep-target.sh removes build output nothing has used for a while, and
scripts/install-sweep-agent.sh makes a Mac run it by itself.

Cargo never deletes a crate's old builds, so target/ grew to 138 GB in the main checkout and to
17-46 GB in each worktree (docs/harness/LESSONS.md, 2026-12-01). Each test builds a target/ in a
scratch folder, ages some of it with os.utime and runs the script on it.
Run: python3 scripts/test_sweep.py
"""

import os
import plistlib
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
SWEEP = SCRIPTS / "sweep-target.sh"
AGENT = SCRIPTS / "install-sweep-agent.sh"
DAY = 24 * 60 * 60

# The units nothing used for five days, one of each kind cargo writes: (the unit, a file in it).
OLD = [
    ("debug/build/glint-app/1111111111111111", "out/integration"),
    ("debug/incremental/glint_app-2qzr5v1t9x0m", "s-abc/query-cache.bin"),
    ("debug/.fingerprint/glint-app-1111111111111111", "lib-glint_app"),
    ("debug/deps/libold-1111111111111111.rlib", ""),
    ("debug/examples/qa_ux-1111111111111111", ""),
    ("debug/glint-shot-old.d", ""),
    # The layout before cargo's build-dir: a build script's folder with its hash.
    ("release/build/ring-0123456789abcdef", "out/lib.a"),
    # A target triple's profile, as the release scripts build.
    ("aarch64-apple-darwin/release/deps/libold-2222222222222222.rlib", ""),
]
# What stays with the usual three days: (the file, the days since it was used).
STAYS = [
    ("debug/build/glint-app/3333333333333333/out/integration", 1),
    # One recent file keeps its whole unit.
    ("debug/build/glint-tools/4444444444444444/out/old-part", 5),
    ("debug/build/glint-tools/4444444444444444/out/agents", 0.5),
    ("debug/incremental/glint_app-9fresh1t9x0m/s-def/query-cache.bin", 0),
    ("debug/deps/libnew-3333333333333333.rlib", 2),
    ("debug/Glint", 0),
    # Not what a build leaves: cargo's lock, and the oracle's logs.
    ("debug/.cargo-lock", 9),
    ("check/rust_fmt.log", 9),
]
# A folder made now, for a build that has not written files yet.
JUST_MADE = "debug/build/glint-app/5555555555555555/out"


class Sweep(unittest.TestCase):
    def setUp(self):
        self.scratch = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.scratch, ignore_errors=True)
        self.checkout = self.scratch / "checkout"
        self.target = self.checkout / "target"
        self.bin = self.scratch / "bin"
        self.bin.mkdir()
        self.home = self.scratch / "home"
        self.home.mkdir()
        self.env = dict(os.environ, HOME=str(self.home), PATH=f"{self.bin}:{os.environ['PATH']}")

    def file(self, rel, age_days):
        """A file under target/, last read and written `age_days` ago, as are the folders it was
        written into."""
        path = self.target / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("x")
        when = time.time() - age_days * DAY
        for aged in [path, *path.parents]:
            if aged == self.target:
                break
            os.utime(aged, (when, when))

    def program(self, path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        path.chmod(0o755)

    def run_script(self, *command, code=0):
        run = subprocess.run([str(part) for part in command], capture_output=True, text=True, timeout=60,
                             cwd=self.scratch, env=self.env)
        self.assertEqual(run.returncode, code, run.stdout + run.stderr)
        return run.stdout

    def test_what_a_sweep_removes(self):
        self.checkout.mkdir()
        self.assertIn("nothing to sweep", self.run_script(SWEEP, self.checkout))
        for options, old_goes, said in [
            ([self.checkout], True, "freed"),
            (["--days", "10", self.checkout], False, "nothing unused for 10 days"),
            (["--dry-run", self.checkout], False, "would free"),
            # A build folder by itself, as the CI's lives outside its checkout. Then no checkout is
            # swept, this one neither.
            (["--target", self.target], True, f" in {self.target} (8 units unused for 3 days)"),
        ]:
            with self.subTest(options=options):
                for unit, file in OLD:
                    self.file(f"{unit}/{file}".rstrip("/"), 5)
                for file, age in STAYS:
                    self.file(file, age)
                (self.target / JUST_MADE).mkdir(parents=True, exist_ok=True)
                out = self.run_script(SWEEP, *options)
                self.assertIn(said, out)
                self.assertEqual(len(out.splitlines()), 1 + len(OLD) * ("--dry-run" in options), out)
                for unit, _ in OLD:
                    # A unit goes whole, not only the old file in it.
                    self.assertEqual((self.target / unit).exists(), not old_goes, f"{unit}\n{out}")
                    self.assertEqual(unit in out, "--dry-run" in options, f"{unit}\n{out}")
                for file in [file for file, _ in STAYS] + [JUST_MADE]:
                    self.assertTrue((self.target / file).exists(), f"{file} was removed\n{out}")

    def test_a_folder_over_the_limit(self):
        # A du that counts each kilobyte as a gigabyte, so a few small files stand for a large folder.
        self.program(self.bin / "du", f"#!/bin/sh\n{shutil.which('du')} \"$@\" | "
                                      "awk -F'\\t' '{printf \"%d\\t%s\\n\", $1 * 1048576, $2}'\n")
        ages = {"week": 7, "two_days": 2.5, "half_day": 0.6, "hour": 1 / 24}
        for options, stay in [
            # What a build used in the last six hours stays, whatever the limit.
            (["--max-gb", "1"], ["hour"]),
            (["--max-gb", str(10**9)], ["two_days", "half_day", "hour"]),
            (["--max-gb", "1", "--dry-run"], list(ages)),
        ]:
            with self.subTest(options=options):
                files = {name: f"debug/deps/lib{name}.rlib" for name in ages}
                for name, file in files.items():
                    self.file(file, ages[name])
                out = self.run_script(SWEEP, *options, self.checkout)
                self.assertEqual([name for name, file in files.items() if (self.target / file).exists()], stay, out)
                self.assertEqual("over 1 GB" in out and "is still" in out, options[1] == "1", out)
                if "--dry-run" in options:
                    # Each once, however many shorter ages it is older than.
                    self.assertEqual([out.count(files[name]) for name in ages], [1, 1, 1, 0], out)

    def test_numbers_are_checked(self):
        self.program(self.bin / "launchctl", "#!/bin/sh\n")
        self.file(OLD[3][0], 5)
        for command in [
            [SWEEP, "--max-gb", "lots", self.checkout],
            [SWEEP, "--days", "0", self.checkout],
            [SWEEP, "--target", "", self.checkout],
            [SWEEP, "--what", self.checkout],
            [AGENT, "--days", "0"],
            [AGENT, "--max-gb", "x"],
            [AGENT, "--every-hours", ""],
            [AGENT, "--what"],
        ]:
            with self.subTest(command=command):
                self.run_script(*command, code=64)
        self.assertTrue((self.target / OLD[3][0]).exists(), "swept with a wrong number")
        self.assertEqual(list(self.home.iterdir()), [], "an agent with a wrong number")

    def test_the_agent_is_installed_and_removed(self):
        """The launchd agent of a Mac, against a stand-in launchctl. It is installed from a worktree
        and runs the main checkout's script, since worktrees come and go; that one says here what it
        is given and sweeps every checkout."""
        calls = self.scratch / "launchctl.log"
        self.program(self.bin / "launchctl", f'#!/bin/sh\necho "$*" >>"{calls}"\n')
        main, worktree = self.scratch / "main & more", self.scratch / "worktree"
        self.program(main / "scripts" / SWEEP.name, SWEEP.read_text().replace("\n", '\necho "sweeps $*"\n', 1))
        shutil.copy2(AGENT, main / "scripts" / AGENT.name)
        for args in (["init", "-q"], ["add", "-A"],
                     ["-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false",
                      "commit", "-qm", "init"],
                     ["worktree", "add", "-q", worktree]):
            self.run_script("git", "-C", main, *args)
        install = worktree / "scripts" / AGENT.name
        plist = self.home / "Library" / "LaunchAgents" / "dev.tryglint.sweep-target.plist"
        builds = [checkout / "target" / "debug" / "deps" / "libold.rlib" for checkout in (main, worktree)]
        old = time.time() - 3.5 * DAY
        for options, hours, stay in [
            ([], 3, False),
            (["--days", "4", "--max-gb", "40", "--every-hours", "2"], 2, True),
        ]:
            calls.unlink(missing_ok=True)
            for build in builds:
                build.parent.mkdir(parents=True, exist_ok=True)
                build.touch()
                os.utime(build, (old, old))
            self.run_script(install, *options)
            agent = plistlib.loads(plist.read_bytes())
            self.assertEqual((agent["StartInterval"], agent["RunAtLoad"]), (hours * 3600, True))
            # launchd refuses an agent that is loaded already, so the old one goes first.
            session = f"gui/{os.getuid()}"
            self.assertEqual(calls.read_text().splitlines(),
                             [f"bootout {session}/{agent['Label']}", f"bootstrap {session} {plist}"])
            subprocess.run(agent["ProgramArguments"], env=agent["EnvironmentVariables"], check=True, timeout=60)
            self.assertEqual([build.exists() for build in builds], [stay, stay])
        log = (main / ".local" / "logs" / "sweep-target.log").read_text().splitlines()
        self.assertEqual([line for line in log if line.startswith("sweeps")],
                         ["sweeps --days 3 --max-gb 50", "sweeps --days 4 --max-gb 40"])
        self.run_script(install, "--uninstall")
        self.assertFalse(plist.exists())
        self.assertEqual(calls.read_text().splitlines()[-1], f"bootout {session}/{agent['Label']}")


if __name__ == "__main__":
    unittest.main()
