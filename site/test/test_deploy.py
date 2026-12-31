#!/usr/bin/env python3
"""Tests of site/scripts/deploy.sh, site/scripts/indexnow.py and site/app/install.sh/install.sh:

    python3 site/test/test_deploy.py

A deploy runs in a throwaway git repository with this deploy.sh in it, and a temporary folder stands
for /opt/glint-site-app. Stubs stand in for the rest, and each records its calls:

- npm, which "builds" a fake standalone server;
- node, which names a version;
- ssh, which runs the real infra/site-server/glint-site-deploy as the forced command would;
- rsync, which copies through that wrapper;
- on the server's side, sudo and rrsync.

The site's own tests, the live check and indexnow.py are small scripts in the throwaway
repository. Nothing here reaches a server or the network, and HOME is a temporary folder, so the
owner's ~/.config/glint-release is never read. The real indexnow.py runs against a small site and a
search engine on this machine. The real install.sh installs a made-up archive into a temporary home.

These tests run before each deploy, on a machine that has Python, bash and git. What the workflow
around them does is in infra/ci/test_workflows.py.
"""

import contextlib
import http.server
import io
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

SITE = Path(__file__).resolve().parent.parent
REPO = SITE.parent
DEPLOY = SITE / "scripts" / "deploy.sh"
WORKFLOW = REPO / ".github" / "workflows" / "site.yml"
WRAPPER = REPO / "infra" / "site-server" / "glint-site-deploy"

DEST = "glint-deploy@site.test"
LIVE = "https://tryglint.dev"
SSH_OPTION = "-o Fake=1"
START = "sudo -n /usr/local/sbin/glint-site-start 22.23.5"
# The ids of the fake builds. npm's stub makes FIRST when a test names none.
FIRST, SECOND = "a" * 12, "b" * 12
RUNNER = {"GITHUB_ACTIONS": "true", "GITHUB_RUN_ID": "42"}


def archive_list():
    """The paths of deploy.sh's ARCHIVE=( … ) block, one a line."""
    text = DEPLOY.read_text()
    match = re.search(r"^ARCHIVE=\(\n(.*?)^\)", text, re.S | re.M)
    if not match:
        raise AssertionError("deploy.sh has no ARCHIVE=( … ) block")
    return [line.strip() for line in match.group(1).splitlines() if line.strip() and not line.strip().startswith("#")]


def stub(path, text):
    path.write_text(text)
    path.chmod(0o755)


class Deploy(unittest.TestCase):
    """A throwaway repository, a fake server and the stubs."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="glint-deploy-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.stubs = self.tmp / "stubs"
        self.server = self.stubs / "server"
        (self.server / "releases").mkdir(parents=True)
        self.bin = self.tmp / "bin"
        self.serverbin = self.stubs / "serverbin"
        self.home = self.tmp / "home"
        self.temp = self.tmp / "temp"
        for folder in (self.bin, self.serverbin, self.home, self.temp):
            folder.mkdir(parents=True)
        self.repo = self.tmp / "repo"
        self.make_repo()
        self.make_stubs()

    def make_repo(self):
        site = self.repo / "site"
        for folder in ("scripts", "test"):
            (site / folder).mkdir(parents=True)
        shutil.copy2(DEPLOY, site / "scripts" / "deploy.sh")
        (site / ".nvmrc").write_text("22.23.5\n")
        (site / "package.json").write_text("{}\n")
        (site / "test" / "test_site.py").write_text(
            "import os, sys\n"
            "parts = ' '.join(sys.argv[1:])\n"
            "with open(os.environ['STUB_DIR'] + '/site-tests.log', 'a') as f:\n"
            "    f.write(parts + ' NO_SKIP=' + os.environ.get('GLINT_SITE_NO_SKIP', '') + '\\n')\n"
            "print(os.environ.get('FAKE_SITE_TESTS_OUT', ''))\n"
            "sys.exit(os.environ.get('FAKE_SITE_TESTS_FAIL') == parts)\n")
        (site / "scripts" / "check_live.py").write_text(
            "import os, sys\n"
            "with open(os.environ['STUB_DIR'] + '/live.log', 'a') as f:\n"
            "    f.write(' '.join(sys.argv[1:]) + '\\n')\n"
            "sys.exit(int(os.environ.get('FAKE_LIVE_EXIT', '0')))\n")
        # It notes whether the server is still locked while the engines are told.
        (site / "scripts" / "indexnow.py").write_text(
            "import os, sys\n"
            "locked = os.path.exists(os.environ['STUB_DIR'] + '/server/.lock')\n"
            "with open(os.environ['STUB_DIR'] + '/indexnow.log', 'a') as f:\n"
            "    f.write(' '.join(sys.argv[1:]) + (' while locked' if locked else '') + '\\n')\n"
            "sys.exit(os.environ.get('FAKE_INDEXNOW_ERROR'))\n")
        for entry in archive_list():
            if entry == "site":
                continue
            path = self.repo / entry
            if (REPO / entry).is_dir():
                path.mkdir(parents=True, exist_ok=True)
                (path / "keep.txt").write_text("kept\n")
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("a file the build archives\n")
        self.git("init", "-q")
        self.commit("first")

    def git(self, *args):
        env = {"PATH": os.environ["PATH"], "HOME": str(self.home), "GIT_CONFIG_NOSYSTEM": "1",
               "GIT_AUTHOR_NAME": "a", "GIT_AUTHOR_EMAIL": "a@b.c", "GIT_COMMITTER_NAME": "a",
               "GIT_COMMITTER_EMAIL": "a@b.c"}
        return subprocess.run(["git", "-C", str(self.repo), *args], env=env, check=True,
                              capture_output=True, text=True).stdout.strip()

    def commit(self, message):
        (self.repo / "site" / "change.txt").write_text(message + "\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def make_stubs(self):
        stub(self.bin / "npm", """#!/bin/bash
printf '%s\\n' "$*" >> "$STUB_DIR/npm.log"
if [ "$*" = "${FAKE_NPM_FAILS:-}" ]; then
  echo "npm $* found a mistake"
  exit 1
fi
if [ "$1 $2" = "run build" ]; then
  mkdir -p .next/standalone .next/static
  printf '%s\\n' "${FAKE_BUILD_ID:-aaaaaaaaaaaa}" > .next/BUILD_ID
  printf 'require("next"); // %s\\n' "${FAKE_BUILD_TEXT:-}" > .next/standalone/server.js
  printf 'static\\n' > .next/static/chunk.js
fi
exit 0
""")
        stub(self.bin / "node", """#!/bin/bash
[ "$1" = --version ] && printf '%s\\n' "${FAKE_NODE:-v22.23.5}"
exit 0
""")
        stub(self.bin / "ssh", f"""#!/bin/bash
printf '%s\\n' "$*" >> "$STUB_DIR/ssh.log"
while [ $# -gt 0 ]; do
  case "$1" in
    -o|-i|-F|-p|-l) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
shift
SSH_ORIGINAL_COMMAND="$*" exec "{WRAPPER}" --root "$STUB_DIR/server" --log "$STUB_DIR/requests.log" \
  --bin "$STUB_DIR/serverbin"
""")
        stub(self.bin / "rsync", """#!/bin/bash
if [ "$1" = --version ]; then
  printf '%s\\n' "${FAKE_RSYNC_VERSION:-rsync  version 3.4.1  protocol version 32}"
  exit 0
fi
e=ssh
path=rsync
src=''
dest=''
while [ $# -gt 0 ]; do
  case "$1" in
    -e) e=$2; shift 2 ;;
    --rsync-path=*) path=${1#--rsync-path=}; shift ;;
    -*) shift ;;
    *) if [ -z "$src" ]; then src=$1; else dest=$1; fi; shift ;;
  esac
done
FAKE_RSYNC_SRC=$src $e "${dest%%:*}" "$path --server -rlpc --delete . ${dest#*:}"
""")
        stub(self.serverbin / "rrsync", """#!/bin/bash
root=${!#}
dest=${SSH_ORIGINAL_COMMAND##* }
mkdir -p "$root/$dest"
cp -R "$FAKE_RSYNC_SRC/." "$root/$dest"
""")
        # The first $FAKE_START_FAILS starts fail.
        stub(self.serverbin / "sudo", """#!/bin/bash
printf 'sudo %s\\n' "$*" >> "$STUB_DIR/starts.log"
if [ "$(wc -l < "$STUB_DIR/starts.log")" -le "${FAKE_START_FAILS:-0}" ]; then
  echo "Error response from daemon: pull access denied for node" >&2
  exit 1
fi
exit 0
""")

    def deploy(self, *args, env=None, drop=()):
        """One run of deploy.sh, with the logs of the earlier ones gone."""
        for log in self.stubs.glob("*.log"):
            log.unlink()
        full = {
            "PATH": f"{self.bin}:{os.environ['PATH']}",
            "HOME": str(self.home),
            "TMPDIR": str(self.temp),
            "LANG": "C",
            "GIT_CONFIG_NOSYSTEM": "1",
            "STUB_DIR": str(self.stubs),
            "GLINT_SITE_DEST": DEST,
            "GLINT_SITE_SSH": f"{self.bin}/ssh {SSH_OPTION}",
            # No container to wait for.
            "GLINT_SITE_START_WAIT": "0",
        }
        full.update(env or {})
        for key in drop:
            full.pop(key, None)
        return subprocess.run([str(self.repo / "site" / "scripts" / "deploy.sh"), *args], env=full, cwd=self.tmp,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=180)

    def deployed(self, *args, **kw):
        """What a run that works says."""
        result = self.deploy(*args, **kw)
        self.assertEqual(result.returncode, 0, result.stdout)
        return result.stdout

    def refused(self, *args, says=(), **kw):
        """What a run that fails says, `says` among it."""
        result = self.deploy(*args, **kw)
        self.assertEqual(result.returncode, 1, result.stdout)
        for text in says:
            self.assertIn(text, result.stdout)
        return result.stdout

    def log(self, name):
        path = self.stubs / f"{name}.log"
        return path.read_text().splitlines() if path.exists() else []

    def asked(self, host=DEST):
        """What the run asked the server for, in order. Each call, rsync's own included, goes to `host`
        with the options of GLINT_SITE_SSH and is a request to the wrapper."""
        asked = []
        for line in self.log("ssh"):
            match = re.match(rf"{re.escape(f'{SSH_OPTION} {host}')} glint-site-deploy (\w+)", line)
            self.assertIsNotNone(match, line)
            asked.append(match[1])
        return asked

    def status(self):
        """What the server says of itself: the live build, the last one it started, all of them from the
        newest, and who holds it."""
        out = subprocess.run([str(WRAPPER), "--root", str(self.server), "--log", str(self.tmp / "status"), "status"],
                             capture_output=True, text=True, check=True).stdout
        lines = [line.split() for line in out.splitlines()]
        said = {line[0]: line[1] for line in lines}
        return {"live": said["live"], "started": said["started"], "lock": said["lock"],
                "releases": [line[1] for line in lines if line[0] == "release"]}

    def release(self, build_id, age, commit=None, live=False):
        folder = self.server / "releases" / build_id
        folder.mkdir(parents=True)
        (folder / "server.js").write_text("// server\n")
        (folder / ".node-version").write_text("22.23.5\n")
        if commit:
            self.record(build_id, commit)
        stamp = time.time() - age
        os.utime(folder, (stamp, stamp))
        if live:
            (self.server / "current").symlink_to(f"releases/{build_id}")

    def record(self, build_id, commit):
        (self.server / "commits").mkdir(exist_ok=True)
        (self.server / "commits" / build_id).write_text(commit + "\n")

    # ------------------------------------------------------------------ before anything is sent

    def test_where_a_deploy_goes(self):
        file = self.home / ".config" / "glint-release" / "site-dest"
        file.parent.mkdir(parents=True)
        for first_line, variable, host in [
            # A maintainer's machine has the file, the runner the variable.
            ("glint-deploy@file.test", "glint-deploy@env.test", "glint-deploy@file.test"),
            (None, "glint-deploy@env.test", "glint-deploy@env.test"),
            (None, f"{DEST}:{self.server}/", DEST),
        ]:
            with self.subTest(file=first_line, variable=variable):
                file.unlink(missing_ok=True)
                if first_line:
                    file.write_text(f"{first_line}\nsecond line\n")
                self.deployed(env={"GLINT_SITE_DEST": variable})
                self.assertIn("begin", self.asked(host))
        self.refused(says=["site-dest", "GLINT_SITE_DEST"], drop=["GLINT_SITE_DEST"])
        self.assertEqual(self.log("npm") + self.log("ssh"), [])
        # A folder that is not the server's: another server than was meant.
        self.refused(says=["/opt/elsewhere", str(self.server)],
                     env={"GLINT_SITE_DEST": f"{DEST}:/opt/elsewhere/", "FAKE_BUILD_ID": SECOND})
        self.assertEqual(self.asked(), ["begin", "status", "end"])
        self.assertEqual(self.status(), {"live": FIRST, "started": FIRST, "releases": [FIRST], "lock": "none"})

    def test_the_workflow_runs_on_what_the_build_archives(self):
        archive = archive_list()
        expected = [f"{entry}/**" if (REPO / entry).is_dir() else entry for entry in archive]
        expected.append(".github/workflows/site.yml")
        block = re.search(r"^    paths:\n((?:      - .*\n|\s*#.*\n)+)", WORKFLOW.read_text(), re.M)
        self.assertEqual(re.findall(r'^      - "([^"]+)"', block.group(1), re.M), expected)

    def test_a_wrong_machine_is_refused_before_it_builds(self):
        self.assertRegex((SITE / ".nvmrc").read_text(), r"^\d+\.\d+\.\d+\n?$")
        openrsync = {"FAKE_RSYNC_VERSION": "openrsync: protocol version 29"}
        for env, says in [
            # The server runs the release on the Node that it was built and tested with.
            ({"FAKE_NODE": "v22.24.0"}, ["22.24.0", "22.23.5"]),
            # The words of a runner's machine are not the owner's, and a secret nobody set is empty.
            ({**RUNNER, "GLINT_SITE_PERSONAL": ""}, ["GLINT_SITE_PERSONAL"]),
            ({**RUNNER, "GLINT_SITE_PERSONAL": "  \n "}, ["GLINT_SITE_PERSONAL"]),
            # macOS's own rsync, whose --dirs the server's rrsync refuses.
            (openrsync, ["openrsync", "brew install rsync"]),
        ]:
            with self.subTest(env=env):
                self.refused(says=says, env=env)
                self.assertEqual(self.log("npm") + self.log("ssh"), [])
        # A dry run sends nothing, so it needs neither an address nor that rsync.
        self.deployed("--dry-run", env=openrsync, drop=["GLINT_SITE_DEST"])
        self.assertEqual(self.log("ssh") + self.log("live") + self.log("indexnow"), [])

    def test_a_skipped_test_fails_the_deploy(self):
        for fails in ("run lint", "run typecheck", "test"):
            self.refused(says=[f"npm {fails} found a mistake"], env={"FAKE_NPM_FAILS": fails})
            self.assertEqual(self.log("ssh"), [], fails)
        self.refused(env={"FAKE_SITE_TESTS_FAIL": "pages look stats"})
        self.assertEqual(self.log("site-tests"), ["pages look stats NO_SKIP=1"])
        self.assertEqual(self.log("ssh"), [])

        # What a dry run tests is all there is.
        import test_site
        self.deployed("--dry-run")
        self.assertEqual(self.log("site-tests"), ["pages look stats NO_SKIP=1", "motion NO_SKIP=1"])
        self.assertEqual(test_site.PARTS, ("pages", "look", "stats", "motion"))
        self.refused("--dry-run", env={"FAKE_SITE_TESTS_FAIL": "motion"})

        # In that mode test_site.py exits with 1 for a skipped test. Run by hand it passes.
        class Skips(unittest.TestCase):
            def test_skips(self):
                self.skipTest("no Chrome")

        result = unittest.TextTestRunner(stream=io.StringIO()).run(Skips("test_skips"))
        for no_skip, code in [("", 0), ("1", 1)]:
            with mock.patch.dict(os.environ, GLINT_SITE_NO_SKIP=no_skip), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(test_site.exit_code(result), code)
        # Nor does a run of no test pass, for a name that none has.
        result = unittest.TextTestRunner(stream=io.StringIO()).run(unittest.TestSuite())
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(test_site.exit_code(result), 1)

    def test_a_personal_word_fails_masked(self):
        self.git("config", "user.email", "heron@example.com")
        for env in [
            {**RUNNER, "GLINT_SITE_PERSONAL": "zebrawood\nQuokka", "FAKE_BUILD_TEXT": "made by quokka"},
            # A test that fails may print a word too.
            {**RUNNER, "GLINT_SITE_PERSONAL": "Quokka", "FAKE_SITE_TESTS_FAIL": "pages look stats",
             "FAKE_SITE_TESTS_OUT": "a quokka"},
            {"GLINT_SITE_PERSONAL": "Quokka", "FAKE_BUILD_TEXT": "made by quokka"},
            # A word is text and no pattern.
            {"GLINT_SITE_PERSONAL": "a[bcd", "FAKE_BUILD_TEXT": "x a[bcd y"},
            # The machine's own words: the name of the home folder, and git's name and address.
            {"FAKE_BUILD_TEXT": f"built in {self.home.name}"},
            {"FAKE_BUILD_TEXT": "built by Heron"},
        ]:
            with self.subTest(env=env):
                said = self.refused(says=[] if "FAKE_SITE_TESTS_FAIL" in env else ["server.js"], env=env)
                self.assertEqual(self.log("ssh"), [])
                # GitHub hides a word from its mask on, so the masks come before everything else.
                masks = [line for line in said.splitlines() if line.startswith("::add-mask::")]
                self.assertEqual(said.splitlines()[:len(masks)], masks)
                hidden = {"::add-mask::Quokka", "::add-mask::quokka"} if "GITHUB_ACTIONS" in env else set()
                self.assertEqual({mask for mask in masks if "uokka" in mask}, hidden)
        # Glint's own name and words of three letters stand in every build.
        self.deployed(env={**RUNNER, "GLINT_SITE_PERSONAL": "zebrawood Glint Ada", "FAKE_BUILD_TEXT": "glint, canada"})
        self.assertIn("begin actions-42", self.log("ssh")[0])

    def test_an_older_commit_is_refused(self):
        older = self.git("rev-parse", "HEAD")
        newer = self.commit("second")
        self.deployed()  # FIRST is of the newer commit
        self.git("checkout", "-q", older)

        self.refused(says=[older, newer, "--rollback"], env={"FAKE_BUILD_ID": SECOND})
        self.assertEqual(self.asked(), ["begin", "status", "end"])

        # A live commit this checkout does not know (a Mac deploy of an unpushed commit) passes.
        self.record(FIRST, "f" * 40)
        self.deployed(env={"FAKE_BUILD_ID": SECOND})
        self.assertEqual(self.status()["live"], SECOND)

        # --rollback is never refused this way.
        self.record(SECOND, newer)
        self.deployed("--rollback")
        self.assertEqual(self.status()["live"], FIRST)

    # ------------------------------------------------------------------ the server

    def test_a_deploy_end_to_end(self):
        copied = ["begin", "status", "rsync", "seal", "switch", "start", "prune", "end"]
        checked = ["begin", "status", "end"]
        before = ["3" * 12, "2" * 12, "1" * 12]
        for age, build_id in enumerate(before, 1):
            self.release(build_id, age=100 * age, live=age == 1)
        self.assertIn(f"deployed {FIRST}", self.deployed())
        self.assertEqual(self.asked(), copied)
        self.assertEqual(self.status(), {"live": FIRST, "started": FIRST, "releases": [FIRST, *before[:2]],
                                         "lock": "none"})
        release = self.server / "releases" / FIRST
        self.assertTrue((release / "server.js").is_file())
        self.assertEqual((release / ".node-version").read_text().strip(), "22.23.5")
        self.assertEqual((self.server / "commits" / FIRST).read_text().strip(), self.git("rev-parse", "HEAD"))
        self.assertEqual(self.log("starts"), [START])
        self.assertEqual(self.log("live"), [LIVE])
        self.assertEqual(self.log("indexnow"), [LIVE], "once, with the lock given back")

        # The same build is not copied again. The site is checked all the same, and the engines hear
        # what an earlier run could not tell them.
        self.assertIn("already live", self.deployed())
        self.assertEqual(self.asked(), checked)
        self.assertEqual((self.log("live"), self.log("indexnow")), ([LIVE], [LIVE]))
        self.refused(env={"FAKE_LIVE_EXIT": "1"})
        self.assertEqual(self.asked(), checked, "nothing changed, so nothing goes back")

        # The site is live whatever the engines answer, and before its motion is tested.
        no = "IndexNow answered 429"
        self.assertIn(no, self.deployed(env={"FAKE_BUILD_ID": SECOND, "FAKE_INDEXNOW_ERROR": no}))
        self.assertEqual(self.asked().count("switch"), 1)
        self.assertEqual(self.status()["live"], SECOND)
        third = "c" * 12
        for asked in (copied, checked):
            self.refused(says=["live all the same"], env={"FAKE_BUILD_ID": third, "FAKE_SITE_TESTS_FAIL": "motion"})
            self.assertEqual((self.asked(), self.log("indexnow")), (asked, [LIVE]))
            self.assertEqual(self.status()["live"], third)

    def test_a_failed_deploy_goes_back(self):
        self.deployed()
        for env, checked in [
            # A new Node whose image cannot be pulled, say: the new build never ran.
            ({"FAKE_START_FAILS": "1"}, []),
            ({"FAKE_LIVE_EXIT": "1"}, [LIVE]),
        ]:
            with self.subTest(env=env):
                self.refused(says=[f"back to {FIRST}"], env={"FAKE_BUILD_ID": SECOND, **env})
                self.assertEqual(self.asked(), ["begin", "status", "rsync", "seal", "switch", "start",
                                                "switch", "start", "end"])
                self.assertEqual(self.status(), {"live": FIRST, "started": FIRST, "releases": [SECOND, FIRST],
                                                 "lock": "none"})
                self.assertEqual(self.log("starts"), [START] * 2)
                self.assertEqual((self.log("live"), self.log("indexnow")), (checked, []))
        # The next run deploys it again, instead of calling it live.
        self.deployed(env={"FAKE_BUILD_ID": SECOND})
        self.assertEqual((self.status()["live"], self.status()["started"]), (SECOND, SECOND))

    def test_a_live_build_that_never_started_is_started(self):
        # The very first deploy: its start fails, and there is no release to go back to.
        self.refused(says=["no release to go back to"], env={"FAKE_START_FAILS": "1"})
        self.assertEqual(self.status(), {"live": FIRST, "started": "-", "releases": [FIRST], "lock": "none"})
        said = self.deployed()
        self.assertIn("not started", said)
        self.assertNotIn("already live", said)
        self.assertEqual(self.asked(), ["begin", "status", "start", "end"])
        self.assertEqual(self.log("live"), [LIVE])
        self.assertEqual(self.status()["started"], FIRST)

    def test_a_deploy_that_cannot_begin_says_why(self):
        stub(self.bin / "ssh-down", """#!/bin/bash
echo "ssh: connect to host site.test port 22: Connection refused" >&2
exit 255
""")
        said = self.refused(says=["Connection refused", "Nothing was changed"],
                            env={"GLINT_SITE_SSH": f"{self.bin}/ssh-down"})
        self.assertNotIn("Another deploy", said)
        (self.server / ".lock").write_text(f"actions-7 {int(time.time())}\n")
        self.refused(says=["Another deploy", "actions-7"])
        self.assertEqual(self.asked(), ["begin"])
        self.assertEqual(self.status()["lock"], "actions-7", "not this run's to give back")

    def test_rollback_goes_back_one(self):
        self.release(FIRST, age=200, commit="1" * 40)
        self.release(SECOND, age=100, commit="2" * 40, live=True)
        self.deployed("--rollback")
        self.assertEqual(self.asked(), ["begin", "status", "switch", "start", "end"])
        self.assertEqual(self.status(), {"live": FIRST, "started": FIRST, "releases": [SECOND, FIRST], "lock": "none"})
        self.assertEqual((self.server / "commits" / FIRST).read_text().strip(), "1" * 40)
        self.assertEqual((self.log("npm"), self.log("live"), self.log("indexnow")), ([], [LIVE], []))
        self.refused("--rollback", says=[f"No release before {FIRST}"])
        self.assertEqual(self.status()["live"], FIRST)


class IndexNow(unittest.TestCase):
    """indexnow.py against a small site and a search engine on this machine."""

    def setUp(self):
        self.home = Path(tempfile.mkdtemp(prefix="glint-indexnow-test-"))
        self.addCleanup(shutil.rmtree, self.home, ignore_errors=True)
        self.pages = {path: {"title": f"Glint {path}", "description": "An editor.", "text": f"The page {path}"}
                      for path in ("/", "/install/", "/ru/", "/ru/install/")}
        self.down = set()
        self.answer = 200
        self.heard = []
        test = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def reply(self, status, body=""):
                self.send_response(status)
                self.end_headers()
                self.wfile.write(body.encode())

            def do_GET(self):
                if self.path == "/sitemap.xml":
                    locs = "".join(f"<url><loc>https://tryglint.dev{path}</loc></url>" for path in test.pages)
                    self.reply(200, f"<urlset>{locs}</urlset>")
                else:
                    self.reply(503 if self.path in test.down else 200, test.html(**test.pages[self.path]))

            def do_POST(self):
                body = self.rfile.read(int(self.headers["Content-Length"]))
                test.heard.append((self.path, self.headers["Content-Type"], json.loads(body)))
                self.send_response(test.answer)
                if test.answer == 302:
                    self.send_header("Location", "/")  # a page that answers 200, and takes no list
                self.end_headers()

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        self.engine = f"{self.origin}/indexnow"

    @staticmethod
    def html(title, description, text):
        """A page as the site serves it: a nonce of its own, and scripts and styles of a new build."""
        new = secrets.token_hex(8)
        return (f'<!DOCTYPE html><html><head><title>{title}</title><meta name="description" content="{description}">'
                f'<link rel="stylesheet" href="/_next/static/{new}.css"><script nonce="{new}">build("{new}")</script>'
                f"</head><body><main>{text}</main></body></html>")

    def tell(self):
        env = {"PATH": os.environ["PATH"], "HOME": str(self.home), "LANG": "C.UTF-8", "GLINT_INDEXNOW_URL": self.engine}
        return subprocess.run([sys.executable, str(SITE / "scripts" / "indexnow.py"), self.origin], env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)

    def told(self):
        """Runs it and gives the pages the engine heard of, one list for each request."""
        self.heard.clear()
        result = self.tell()
        self.assertEqual(result.returncode, 0, result.stdout)
        return [[url.removeprefix("https://tryglint.dev") for url in body["urlList"]] for _, _, body in self.heard]

    def test_only_changed_pages_are_sent(self):
        # The first run sends every page there is. One that is down waits for a run that finds it well.
        self.down = {"/ru/"}
        self.assertEqual(self.told(), [["/", "/install/", "/ru/install/"]])
        [(path, kind, body)] = self.heard
        self.assertEqual((path, kind), ("/indexnow", "application/json; charset=utf-8"))
        self.assertEqual(body["host"], "tryglint.dev")
        self.assertEqual(body["key"], json.loads((SITE / "site.json").read_text())["indexnow_key"])
        self.assertTrue(all(url.startswith("https://tryglint.dev/") for url in body["urlList"]))
        self.assertEqual(self.told(), [], "a new nonce, script and stylesheet are no change")
        self.down = set()
        self.assertEqual(self.told(), [["/ru/"]])
        for part in ("title", "description", "text"):
            self.pages["/ru/"][part] = f"A new {part}"
            self.assertEqual(self.told(), [["/ru/"]], part)
        # Down for a while with nothing new on it: there is nothing to tell when it is back.
        for self.down in ({"/install/"}, set()):
            self.assertEqual(self.told(), [])

    def test_a_refusal_is_sent_again(self):
        for self.answer in (302, 403, 429, 500):
            result = self.tell()
            self.assertEqual(result.returncode, 1, result.stdout)
            self.assertIn(str(self.answer), result.stdout)
        engine, self.engine = self.engine, "http://127.0.0.1:1/indexnow"  # nobody listens there
        result = self.tell()
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertNotIn("Traceback", result.stdout)
        self.engine = engine
        self.answer = 202  # taken, and the key is still to be checked
        self.assertEqual(self.told(), [["/", "/install/", "/ru/", "/ru/install/"]])
        self.assertEqual(self.told(), [])


class Install(unittest.TestCase):
    """install.sh as a person on Linux runs it, over a Glint that is there already."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="glint-install-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.stubs = self.tmp / "stubs"
        self.stubs.mkdir()
        stub(self.stubs / "uname", '#!/bin/sh\n[ "$1" = -s ] && echo Linux || echo x86_64\n')
        self.local = self.tmp / "home" / ".local"
        self.app = self.local / "glint.app"
        self.glint(self.app, "old")
        self.glint(self.tmp / "new" / "glint.app", "new")
        self.archive = self.tmp / "glint.tar.gz"
        subprocess.run(["tar", "-czf", self.archive, "-C", self.tmp / "new", "glint.app"], check=True)

    def glint(self, app, version):
        (app / "bin").mkdir(parents=True)
        stub(app / "bin" / "glint", f"#!/bin/sh\necho {version}\n")
        (app / "release.json").write_text("{}")
        (app / "share" / "applications").mkdir(parents=True)
        (app / "share" / "applications" / "dev.glint.Glint.desktop").write_text("Exec=glint\nIcon=glint\n")

    def install(self, move=""):
        """Runs the script. `move` is shell code in front of the real mv, with $1 what is moved."""
        stub(self.stubs / "mv", f'#!/bin/sh\n{move}\nPATH="$REAL" exec mv "$@"\n')
        real = os.environ["PATH"]
        return subprocess.run(
            ["sh", SITE / "app" / "install.sh" / "install.sh"], text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60,
            env={"HOME": str(self.tmp / "home"), "PATH": f"{self.stubs}:{real}", "REAL": real,
                 "GLINT_DOWNLOAD_URL": self.archive.as_uri()})

    def version(self):
        return subprocess.run([self.app / "bin" / "glint"], text=True, capture_output=True, check=True).stdout.strip()

    def left(self):
        return list(self.local.glob(".glint-install.*"))

    def test_the_new_version_takes_the_place_of_the_old(self):
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.version(), self.left()), ("new", []))

    def test_a_failed_install_leaves_the_old_version(self):
        """The new version cannot be moved in, or the person presses Ctrl-C right then."""
        for name, first in [("the move fails", ""), ("Ctrl-C", "kill -INT $PPID; ")]:
            with self.subTest(name):
                result = self.install(f'case "$1" in */.glint-install.*/glint.app) {first}exit 1 ;; esac')
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertEqual((self.version(), self.left()), ("old", []))

    def test_an_old_version_that_cannot_go_back_is_kept_and_named(self):
        result = self.install('case "$1" in */.glint-install.*) exit 1 ;; esac')
        self.assertNotEqual(result.returncode, 0, result.stdout)
        [work] = self.left()
        self.assertIn(f"It is in {work}/previous", result.stdout)
        self.assertTrue((work / "previous" / "bin" / "glint").exists())


if __name__ == "__main__":
    unittest.main()
