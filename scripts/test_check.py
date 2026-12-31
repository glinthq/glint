#!/usr/bin/env python3
"""scripts/check.sh: one check at a time in a checkout, the parts a change needs, what it says of a
tool that is missing, and the deny step's advisories.

    python3 scripts/test_check.py

Each test copies check.sh into a scratch git repository with a small workspace. Stand-ins for cargo,
npm and python3 write down how they were called, so nothing is built, fetched or tested. Run by
check.sh's ci part.
"""

import os
import re
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHECK = ROOT / "scripts" / "check.sh"
REAL_CARGO = shutil.which("cargo")

# The stand-in for cargo, npm and python3: writes each call down when it starts and when it ends, with
# the folder when that is not the repository's root. $TOOLS names the commands cargo has beside its own.
# `cargo tree` is the real cargo's, which reads the scratch workspace.
STAND_IN = """#!/usr/bin/env bash
if [[ "$1" == tree ]]; then
  PATH="$REAL_PATH" exec "$REAL_CARGO" "$@"
fi
if [[ "$1" =~ ^(nextest|deny|fuzz)$ ]]; then
  [[ " $TOOLS " == *" $1 "* ]] || { echo "error: no such command: $1" >&2; exit 101; }
  [[ "$2" == --version ]] && { echo "cargo-$1 ${VERSION:-99.0.0} (abc 2026-12-14)"; exit 0; }
fi
folder="${PWD##*/}: "
[[ "$folder" == "repo: " || "$folder" == "link: " ]] && folder=""
echo "start $folder${ITERATIONS:+ITERATIONS=$ITERATIONS }${0##*/} $*" >>"$CALLS"
sleep "${SLEEP:-0}"
echo "end" >>"$CALLS"
[[ "$1 $2" == "deny fetch" && -n "${NO_NETWORK:-}" ]] && exit 1
if [[ "$1" == deny && "$*" == *" check "* && -n "${FINDING:-}" ]]; then
  echo "error[banned]: crate 'x = 1.0.0' is explicitly banned" >&2
  exit 2
fi
exit 0
"""

# The workspace: uses depends on base, and glint-app on uses; tested has base as a dev-dependency;
# apart depends on none and has the body of the one fuzz target.
CRATES = {"base": "", "uses": '[dependencies]\nbase = { path = "../base" }\n',
          "tested": '[dev-dependencies]\nbase = { path = "../base" }\n',
          "glint-app": '[dependencies]\nuses = { path = "../uses" }\n', "apart": ""}
FILES = {
    "Cargo.toml": '[workspace]\nresolver = "2"\nmembers = ["crates/*"]\n',
    "Cargo.lock": "",
    **{f"crates/{name}/Cargo.toml": f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n{dependencies}'
       for name, dependencies in CRATES.items()},
    **{f"crates/{name}/src/lib.rs": "" for name in CRATES},
    "crates/apart/src/fuzzing.rs": "", "fuzz/Cargo.toml": "", "fuzz/regressions/one/input": "",
    "tooling/lints/Cargo.toml": "", "deny.toml": "", "infra/ci/test_test_layout.py": "",
    # As in the repository: the build, and the scope file, which is the checkout's own.
    ".gitignore": "/target\n/fuzz/Cargo.lock\n/.claude/scope.local\n",
}

# What the whole check asks of cargo, in this order.
FULL = [
    "cargo fmt --all --check",
    "cargo clippy --workspace --all-targets --locked -- -D warnings",
    "cargo dylint --all -- --workspace --all-targets --locked",
    "lints: cargo test --locked",
    "cargo shear --locked",
    "cargo nextest run --workspace --locked --no-fail-fast --no-tests=warn",
    "cargo test --doc --workspace --locked --no-fail-fast",
    # The random tests again. ITERATIONS would multiply every other test too.
    "ITERATIONS=100 cargo nextest run --workspace --locked --no-fail-fast --no-tests=warn -E test(/(^|::)random_/)",
    "cargo check -p glint-app --bin Glint --release --locked",
    "cargo deny --offline --locked check advisories licenses bans sources",
    "fuzz: cargo fuzz build",
]
TESTS = FULL[5:8]


class Check(unittest.TestCase):
    def setUp(self):
        self.fresh()

    def fresh(self):
        """A new scratch repository with one commit on main, and what check.sh finds around it."""
        self.scratch = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.scratch, ignore_errors=True)
        self.repo, self.bin = self.scratch / "repo", self.scratch / "bin"
        for path, text in FILES.items():
            self.write(path, text)
        for path in ("scripts/check.sh", ".config/nextest.toml", "fuzz/run.sh"):
            (self.repo / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / path, self.repo / path)
        self.bin.mkdir()
        for name in ("cargo", "npm", "python3"):
            self.program(name, STAND_IN)
        self.log = self.scratch / "calls.log"
        self.lock = self.repo / ".git" / "glint-check.lock"
        self.fetched = self.scratch / "cargo-home" / "advisory-dbs" / "glint-fetched"
        self.fetched.parent.mkdir(parents=True)
        self.fetched.touch()
        # The system's own tools beside the stand-ins, and none of this machine's cargo-dylint.
        self.env = {name: value for name, value in os.environ.items() if not name.startswith(("GIT_", "CARGO_"))}
        self.env.update(PATH=f"{self.bin}:/usr/bin:/bin", CALLS=str(self.log), TOOLS="nextest",
                        CARGO_HOME=str(self.scratch / "cargo-home"), REAL_CARGO=REAL_CARGO or "",
                        REAL_PATH=os.environ["PATH"])
        self.git("init", "-q", "-b", "main")
        self.commit()

    def write(self, path, text):
        file = self.repo / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def program(self, name, text="#!/bin/sh\nexit 0\n"):
        (self.bin / name).write_text(text)
        (self.bin / name).chmod(0o755)

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True, capture_output=True)

    def commit(self):
        self.git("add", "-A")
        self.git("-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false",
                 "commit", "-qm", "change")

    def start(self, *args, repo=None, **env):
        """Starts check.sh, in a process group of its own."""
        check = subprocess.Popen([str((repo or self.repo) / "scripts" / "check.sh"), *args], cwd=repo or self.repo,
                                 env={**self.env, **env}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                                 start_new_session=True)
        self.addCleanup(lambda: check.poll() is None and os.killpg(check.pid, signal.SIGKILL))
        return check

    def finish(self, check):
        out, _ = check.communicate(timeout=60)
        return check.returncode, out

    def check(self, *args, **env):
        return self.finish(self.start(*args, **env))

    def calls(self):
        """The calls since the last look."""
        lines = self.log.read_text().splitlines() if self.log.exists() else []
        self.log.unlink(missing_ok=True)
        # Never two calls at once.
        self.assertEqual([line.split()[0] for line in lines], ["start", "end"] * (len(lines) // 2))
        return [line[len("start "):] for line in lines[::2]]

    # ------------------------------------------------------------------ one check at a time

    def holds(self, check):
        """Waits until `check` has the lock."""
        deadline = time.monotonic() + 10
        while not ((self.lock / "pid").exists() and (self.lock / "pid").read_text().strip() == str(check.pid)):
            self.assertLess(time.monotonic(), deadline, "the check never took the lock")
            time.sleep(0.02)
        return check

    def test_a_second_check_waits_for_the_first(self):
        """Two at once share target/ and site/.next, and one broke the other's `next build`
        (docs/harness/LESSONS.md, 2026-11-29)."""
        first = self.holds(self.start("rust", SLEEP="0.2"))
        second = self.start("rust")
        (code, out), (second_code, second_out) = self.finish(first), self.finish(second)
        self.assertEqual((code, second_code), (0, 0), out + second_out)
        self.assertIn(f"waiting for the check already running in this checkout (pid {first.pid})", second_out)
        calls = self.calls()
        self.assertEqual(calls, calls[:len(calls) // 2] * 2, "one after the other, and each the whole of it")
        self.assertFalse(self.lock.exists(), "the lock outlived both checks")

        # It does not wait for ever, and a check that is stopped lets go.
        first = self.holds(self.start("rust", SLEEP="60"))
        code, out = self.check("rust", CHECK_LOCK_WAIT="1")
        self.assertEqual(code, 75, out)
        self.assertIn(f"not run: the check in this checkout (pid {first.pid}) has held it for 2s", out)
        os.killpg(first.pid, signal.SIGTERM)
        self.assertEqual(self.finish(first)[0], 143)
        self.assertFalse(self.lock.exists(), "a stopped check kept the lock")

    def test_a_lock_nobody_holds_is_taken_over(self):
        gone = subprocess.Popen(["true"])
        gone.wait()
        other = subprocess.Popen(["sleep", "60"])
        self.addCleanup(other.wait)
        self.addCleanup(other.kill)
        for left, pid, age, code in [
            ("by a check that is gone", gone.pid, 0, 0),
            ("a pid that is another program's now", other.pid, 0, 0),
            ("without a pid, two minutes ago", None, 120, 0),
            # A check that has not written its pid yet.
            ("without a pid, just now", None, 0, 75),
        ]:
            with self.subTest(left=left):
                self.lock.mkdir()
                if pid:
                    (self.lock / "pid").write_text(f"{pid}\n")
                os.utime(self.lock, (time.time() - age,) * 2)
                self.assertEqual(self.check("deny", CHECK_LOCK_WAIT="0")[0], code)
                self.assertEqual(self.lock.exists(), code == 75)

    # ------------------------------------------------------------------ what it checks

    def test_its_arguments(self):
        for part in ("rust", "deny", "fuzz", "site", "worker", "ci"):
            with self.subTest(part=part):
                code, out = self.check(part, TOOLS="nextest deny fuzz")
                self.assertEqual(code, 0, out)
                self.assertRegex(out.splitlines()[-1], rf"^CHECK PASSED: {part}(\(workspace\))?$", out)
                self.assertRegex(out, rf"(?m)^ok     {part}\b")
                self.assertEqual(self.check(part, "--changed"), (0, "check: nothing to check\n"))
        # Its help is the comment at its top, to the last line.
        comment = CHECK.read_text().split("\nset -", 1)[0].split("\n", 1)[1]
        self.assertEqual(self.check("--help"), (0, f"{comment}\n"))
        code, out = self.check("crates")
        self.assertEqual(code, 64)
        self.assertIn("unknown argument: crates", out)

    def test_the_scope(self):
        """A checkout with .claude/scope.local changes nothing outside its paths, however a file was
        written: the write hook sees only the editor's own writes (docs/harness/LESSONS.md, 2026-11-30)."""
        for scope, changed, committed, refused in [
            ("crates/base/\n# a comment\n\n", "crates/apart/src/lib.rs", False, True),
            ("crates/base/\n", "docs/new.md", False, True),
            ("crates/base/\n", "crates/apart/src/lib.rs", True, True),
            ("crates/base/\n", "crates/base/src/lib.rs", False, False),
            (None, "crates/apart/src/lib.rs", False, False),
        ]:
            with self.subTest(scope=scope, changed=changed, committed=committed):
                self.fresh()
                self.git("switch", "-q", "-c", "work")
                self.write(changed, "// changed\n")
                if committed:
                    self.commit()
                if scope:
                    self.write(".claude/scope.local", scope)
                code, out = self.check("rust")
                self.assertEqual(code, 1 if refused else 0, out)
                self.assertEqual(f"changed outside it: {changed}" in out, refused, out)
                self.assertEqual(self.calls() == [], refused, "cargo ran before the scope was checked")

    def test_the_full_check_runs_every_test(self):
        self.program("cargo-dylint")
        self.program("cargo-shear")
        code, out = self.check(TOOLS="nextest deny fuzz")
        self.assertEqual(code, 0, out)
        self.assertNotIn("skip ", out)
        calls = self.calls()
        self.assertEqual([call for call in calls if "cargo " in call], FULL)
        # No test beside the crates is forgotten. The site's parts run in its test_site.py, and those of
        # open-source/ are run by hand, as its README says.
        scripts = {str(path.relative_to(ROOT)) for folder in ("infra", "scripts", "site")
                   for path in (ROOT / folder).rglob("test_*.py")
                   if not {"open-source", "node_modules"} & set(path.parts)}
        parts = re.search(r"^PARTS = \((.*)\)$", (ROOT / "site" / "test" / "test_site.py").read_text(), re.M)[1]
        scripts -= {f"site/test/test_{part}.py" for part in re.findall(r"\w+", parts)}
        self.assertEqual({call[len("python3 "):] for call in calls if call.startswith("python3 ")}, scripts)
        packages = [ROOT / "site", *(ROOT / "infra").glob("*-worker")]
        self.assertEqual(sorted(call for call in calls if call.startswith("npm ") and call.endswith(" test")),
                         sorted(f"npm --prefix {path.relative_to(ROOT)} test" for path in packages))
        # All of it is green, so there is nothing to look at again.
        self.assertEqual(self.check("--changed"), (0, "check: nothing to check\n"))

    def test_a_missing_tool_is_said(self):
        """A machine without one of these checks the rest: CI's Linux job has them all."""
        for part, tool, what in [
            ("rust", "cargo-dylint", "lints skipped"),
            ("rust", "cargo-shear", "unused dependencies skipped"),
            ("deny", "cargo-deny", "dependency policy skipped"),
            ("fuzz", "cargo-fuzz", "fuzz targets skipped"),
        ]:
            with self.subTest(tool=tool):
                code, out = self.check(part)
                self.assertEqual(code, 0, out)
                self.assertIn(f"{what}: {tool} is not installed, nothing was checked", out)
                if tool != "cargo-dylint":  # tooling/lints/README.md says how.
                    self.assertRegex(out, rf"cargo install {tool} --version \d+\.\d+\.\d+ --locked")
                self.assertNotIn(tool.replace("-", " "), "\n".join(self.calls()))

    def test_which_nextest_will_do(self):
        """The tests need nextest: each crate's integration tests are one program, and under
        `cargo test` they would share a process. One older than .config/nextest.toml asks for
        refuses that file."""
        for version, said in [
            ("", "cargo-nextest is not installed, and the tests need it"),
            ("0.9.99", "cargo-nextest 0.9.99 is older than"),
            ("0.10.0", None),
        ]:
            with self.subTest(version=version):
                code, out = self.check("rust", VERSION=version, TOOLS="nextest" if version else "")
                tests = [call for call in self.calls() if re.search(r"cargo (nextest|test)", call)]
                if said:
                    self.assertEqual((code, tests), (1, []), out)
                    self.assertIn(said, out)
                    self.assertIn("ERROR  rust:test", out)
                    self.assertIn("cargo install cargo-nextest --version ", out)
                else:
                    self.assertEqual((code, tests), (0, TESTS), out)

    @unittest.skipUnless(REAL_CARGO, "cargo reads the scratch workspace's dependencies")
    def test_what_a_change_checks(self):
        """`--changed`, each time since the last green check: the crates touched, the tests of those
        that depend on them, at any depth, and the other parts only when touched."""
        subprocess.run([REAL_CARGO, "generate-lockfile", "--offline"], cwd=self.repo, check=True, capture_output=True)
        self.commit()
        # Through a link, as macOS's /var is one: cargo prints the real path of a crate.
        link = self.scratch / "link"
        link.symlink_to(self.repo, target_is_directory=True)
        base, dependents = "rust(base; tests also 3 dependent crate(s))", {"base", "uses", "tested", "glint-app"}
        whole = set()
        for changed, parts, linted, tested in [
            ("crates/base/src/lib.rs", f"{base} ci", {"base"}, dependents),
            ("crates/apart/src/lib.rs", "rust(apart) ci", {"apart"}, {"apart"}),
            ("crates/base/Cargo.toml", f"{base} deny ci", {"base"}, dependents),
            # The licences of what it brings in are checked too.
            ("Cargo.lock", "rust(workspace) deny ci", whole, whole),
            ("vendor/y/Cargo.toml", "rust(workspace) deny", whole, whole),
            ("tooling/lints/Cargo.toml", "rust(workspace) deny ci", whole, whole),
            ("deny.toml", "deny ci", None, None),
            ("about.toml", "ci", None, None),
            ("THIRD-PARTY-LICENSES.md", "ci", None, None),
            # A target's body, and an input kept for it: the tests of the crate that has the body
            # replay it.
            ("crates/apart/src/fuzzing.rs", "rust(apart) fuzz ci", {"apart"}, {"apart"}),
            ("fuzz/regressions/one/crash", "rust(apart) fuzz ci", {"apart"}, {"apart"}),
            ("site/app/page.tsx", "site", None, None),
            ("infra/stats/check_stats.py", "site", None, None),
            ("infra/extensions-worker/src/index.ts", "worker", None, None),
            (".github/workflows/release.yml", "ci", None, None),
            (".github/workflows/site.yml", "site ci", None, None),
            # The helper of the workflows' tests, which those of the server and the stats use too.
            ("infra/ci/workflows.py", "site ci", None, None),
        ]:
            with self.subTest(changed=changed):
                file = self.repo / changed
                before = file.read_text() if file.exists() else ""
                self.write(changed, before + ("// changed\n" if file.suffix == ".rs" else "# changed\n"))
                code, out = self.check("--changed", repo=link, TOOLS="nextest deny fuzz")
                self.assertEqual(code, 0, out)
                self.assertEqual(out.splitlines()[-1], f"CHECK PASSED: {parts}", out)
                calls = self.calls()
                packages = [next((set(re.findall(r" -p (\S+)", call)) for call in calls if call.startswith(start)),
                                 None)
                            for start in ("cargo fmt", "cargo clippy", "cargo nextest run", "cargo test --doc")]
                self.assertEqual(packages, [linted, linted, tested, tested], calls)
                # At 100 seeds the random tests take too long for a check at the end of a turn.
                self.assertEqual(TESTS[2] in calls, linted == whole, calls)
        self.write("README.md", "changed")
        self.assertEqual(self.check("--changed", repo=link), (0, "check: nothing to check\n"))

    def test_the_advisories_are_fetched_once_a_day(self):
        """The deny step around cargo-deny."""
        fetch, online, offline = "cargo deny fetch db", FULL[9].replace(" --offline", ""), FULL[9]
        hour, now = 3600, time.time()
        first_of_december = time.mktime((2026, 12, 1, 12, 0, 0, 0, 0, -1))
        for fetched, network, calls, renewed, said in [
            (None, True, [fetch, online], True, "ok     deny"),
            (now - hour, True, [offline], False, "ok     deny"),
            (now - 25 * hour, True, [fetch, online], True, "ok     deny"),
            # Without a network the last copy will do, and the check says how old it is.
            (first_of_december, False, [fetch, offline], False,
             "note   deny  (the advisory database could not be fetched: checked against the copy from 2026-12-01"),
        ]:
            with self.subTest(fetched=fetched, network=network):
                self.fetched.unlink()
                if fetched:
                    self.fetched.touch()
                    os.utime(self.fetched, (fetched, fetched))
                code, out = self.check("deny", TOOLS="deny", **({} if network else {"NO_NETWORK": "1"}))
                self.assertEqual((code, self.calls()), (0, calls), out)
                self.assertIn(said, out)
                self.assertEqual(self.fetched.stat().st_mtime > now - 1, renewed)

        # A finding fails the check, and is said in one line.
        (self.bin / "python3").unlink()
        self.fetched.touch()
        code, out = self.check("deny", TOOLS="deny", FINDING="1")
        self.assertEqual(code, 1, out)
        self.assertIn(f"ERROR  deny  ($ {offline})\n"
                      "       error[banned]: crate 'x = 1.0.0' is explicitly banned\n", out)
        self.assertIn("CHECK FAILED: 1 step(s) in deny", out)


if __name__ == "__main__":
    unittest.main()
