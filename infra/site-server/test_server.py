#!/usr/bin/env python3
"""Tests of the server's side of tryglint.dev's deploy:

    python3 infra/site-server/test_server.py

The scripts of this folder run on this machine, in a temporary folder, with stand-ins for sudo,
docker and the like that write down how they were called. Nothing here needs root, a server or the
network.
"""

import configparser
import hashlib
import os
import re
import shutil
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "ci"))

import workflows  # noqa: E402

COMMIT = "0123456789abcdef0123456789abcdef01234567"
OTHER_COMMIT = COMMIT[::-1]


def service_of(*files):
    """[Service] of these unit files. Its lines mean nothing without the section's name above them."""
    unit = configparser.ConfigParser(delimiters="=", interpolation=None, allow_no_value=True)
    unit.optionxform = str
    for text in files:
        unit.read_string(text)
    return dict(unit["Service"])


class Deploy(unittest.TestCase):
    """glint-site-deploy, the one thing that the CI key can run, and glint-site-start, the one thing that
    its user may run as root."""

    def setUp(self):
        self.machine = workflows.Machine(self)
        self.root = self.machine.folder / "glint-site-app"
        self.releases = self.root / "releases"
        self.releases.mkdir(parents=True)
        self.machine.program("sudo", 'echo "sudo $*" >>"$CALLS"; echo "$SUDO_SAYS" >&2; exit "${SUDO_EXIT:-0}"')
        self.machine.program("rrsync", 'echo "rrsync $* | $SSH_ORIGINAL_COMMAND" >>"$CALLS"')
        self.machine.program("docker", 'echo "docker $* | $GLINT_SITE_NODE" >>"$CALLS"; echo "$DOCKER_SAYS" >&2; '
                                       'exit "${DOCKER_EXIT:-0}"')

    def run_file(self, name, *args, **env):
        return self.machine.run({"run": f'exec "$FILE" {" ".join(args)}'}, FILE=str(HERE / name),
                                CALLS=str(self.machine.folder / "calls"), **env)

    def ask(self, request, *args, **env):
        """The wrapper as a forced command: the request is in SSH_ORIGINAL_COMMAND, and the options for
        tests are arguments, which a forced command has none of."""
        if request is not None:
            env["SSH_ORIGINAL_COMMAND"] = request
        folder = self.machine.folder
        return self.run_file("glint-site-deploy", f"--root '{self.root}' --log '{folder}/log' --bin '{folder}/bin'",
                             *args, **env)

    def ok(self, request):
        run = self.ask(f"glint-site-deploy {request}")
        self.assertEqual(run.returncode, 0, f"{request}: {run.stdout}{run.stderr}")
        return run.stdout.splitlines()

    def calls(self):
        """What ran since the last look."""
        calls = self.machine.lines("calls")
        (self.machine.folder / "calls").unlink(missing_ok=True)
        return calls

    def release(self, build_id, node="22.23.5", server=True, age=0):
        """A release's folder as rsync leaves it, `age` seconds old."""
        folder = self.releases / build_id
        folder.mkdir()
        if server:
            (folder / "server.js").touch()
        if node:
            (folder / ".node-version").write_text(f"{node}\n")
        os.utime(folder, (time.time() - age,) * 2)
        return folder

    def test_only_known_requests(self):
        self.release("0123456789ab")
        before = sorted(self.root.rglob("*"))
        refused = ["", "bash", "id", "status", "glint-site-deploy", *(f"glint-site-deploy {request}" for request in [
            "bash",
            # No syntax of a shell.
            "status; id", "status && id", "status | id", "status\nid",
            "begin $(id)", "begin `id`", "begin 'a b'", 'begin "a"',
            # The options for tests.
            "--root /tmp status", "--bin /tmp start h", "--log /tmp/x status",
            "status extra", "begin", "begin a b", f"begin {'h' * 65}", "start", "start h x", "prune", "end",
            "switch h", "switch h 0123456789ab", f"switch h 0123456789ab {COMMIT[:39]}",
            *(f"switch h {release} {COMMIT}" for release in (
                "../x", "0123456789ab/..", "0123/456789ab", "0123456789a", "0123456789abc", "0123456789AB")),
            # rsync receives and does not send, into an upload's folder and not into a release's.
            "rsync h", "rsync h -r . 0123456789ab.part/", "rsync h --server --sender -r . 0123456789ab.part/",
            *(f"rsync h --server -r . {folder}".rstrip() for folder in (
                "../0123456789ab.part/", "/etc/", "notes/", "0123456789ab/", "")),
            "seal", "seal h", "seal h ../x", "seal h 0123456789ab.part", "seal h 0123456789ab x",
        ])]
        # The last one is a login without a command.
        for request in [*refused, None]:
            with self.subTest(request=request):
                run = self.ask(request)
                self.assertEqual(run.returncode, 2, run.stdout + run.stderr)
                self.assertIn("glint-site-deploy status", run.stderr, "the usage lists the requests")
        self.assertEqual((self.calls(), sorted(self.root.rglob("*"))), ([], before), "nothing ran and nothing changed")
        self.assertEqual("\n".join(self.machine.lines("log")).count(" exit 2"), len(refused) + 1)
        # The owner's own key is a normal login, where the request is the command's arguments.
        run = self.ask(None, "status")
        self.assertEqual((run.returncode, run.stdout.splitlines()[0]), (0, f"root {self.root}"))
        self.assertRegex(self.machine.lines("log")[-1], r"^\S+Z glint-site-deploy status exit 0$")

    def test_status(self):
        self.release("aaaaaaaaaaaa", age=300)
        self.release("bbbbbbbbbbbb", age=200, node=None)
        self.release("cccccccccccc", age=100)
        # Neither is a release: an upload that is not sealed yet, and something else.
        self.release("dddddddddddd.part")
        self.release("notes")
        self.assertEqual(self.ok("status"), [
            f"root {self.root}",
            "live - -",
            "release cccccccccccc - 22.23.5",
            "release bbbbbbbbbbbb - -",
            "release aaaaaaaaaaaa - 22.23.5",
            "started -",
            "lock none",
        ])
        self.ok("begin h")
        self.ok(f"switch h aaaaaaaaaaaa {COMMIT}")
        status = self.ok("status")
        self.assertEqual(status[1], f"live aaaaaaaaaaaa {COMMIT}")
        self.assertIn(f"release aaaaaaaaaaaa {COMMIT} 22.23.5", status)
        self.assertRegex(status[-1], r"^lock h \d+$")

    def test_the_lock(self):
        self.release("0123456789ab")
        self.ok("begin actions-1")
        self.assertLessEqual(abs(int(self.ok("status")[-1].removeprefix("lock actions-1 ")) - time.time()), 5)
        changes = ["rsync {} --server -r . 0123456789ab.part/", "seal {} 0123456789ab",
                   f"switch {{}} 0123456789ab {COMMIT}", "start {}", "prune {}"]
        for request in ["begin {}", *changes]:
            with self.subTest(request=request):
                run = self.ask("glint-site-deploy " + request.format("laptop-7"))
                self.assertEqual(run.returncode, 4, run.stderr)
                self.assertIn("actions-1", run.stderr)
        self.assertEqual(self.calls(), [])
        self.assertFalse((self.root / "current").is_symlink())
        # Its own holder may begin again, and nobody else gives it back.
        self.ok("begin actions-1")
        self.ok("end laptop-7")
        self.assertIn("lock actions-1", self.ok("status")[-1])
        self.ok("end actions-1")
        self.assertEqual(self.ok("status")[-1], "lock none")
        for request in changes:
            self.assertEqual(self.ask("glint-site-deploy " + request.format("actions-1")).returncode, 4, request)

    def test_only_a_stale_or_empty_lock_is_taken_over(self):
        now = int(time.time())
        for lock, taken, logged in [
            (f"actions-1 {now - 1801}\n", True, "took over the stale lock of actions-1"),
            # Its deploy still runs.
            (f"actions-1 {now - 1700}\n", False, ""),
            # A begin that was cut off before it wrote the file (a full disk): nobody holds it.
            ("", True, "took over a lock with no holder"),
            ("\n", True, "took over a lock with no holder"),
            ("   \n", True, "took over a lock with no holder"),
        ]:
            with self.subTest(lock=lock):
                (self.machine.folder / "log").unlink(missing_ok=True)
                (self.root / ".lock").write_text(lock)
                run = self.ask("glint-site-deploy begin laptop-7")
                self.assertEqual(run.returncode, 0 if taken else 4, run.stderr)
                self.assertEqual((self.root / ".lock").read_text().split()[0], "laptop-7" if taken else "actions-1")
                self.assertIn(logged, self.machine.lines("log")[0])

    def test_an_upload_becomes_a_release_only_when_sealed(self):
        def releases():
            return [line.split()[1] for line in self.ok("status") if line.startswith("release ")]

        self.ok("begin h")
        self.assertEqual(self.ask("glint-site-deploy seal h 0123456789ab").returncode, 1, "nothing was uploaded")
        self.ok("rsync h --server -lpcre.iLsfxCIvu --delete . 0123456789ab.part/")
        # rrsync only writes, and only in this folder.
        self.assertEqual(self.calls(), [f"rrsync -wo {self.releases} | "
                                        "rsync --server -lpcre.iLsfxCIvu --delete . 0123456789ab.part/"])
        # One that was cut off part-way stays like this.
        self.release("0123456789ab.part")
        self.assertEqual(releases(), [])
        self.assertEqual(self.ask(f"glint-site-deploy switch h 0123456789ab {COMMIT}").returncode, 1)
        self.ok("seal h 0123456789ab")
        self.assertTrue((self.releases / "0123456789ab" / "server.js").is_file())

        # The same build again: the release that is there stays, and counts as the newest.
        self.release("aaaaaaaaaaaa")
        os.utime(self.releases / "0123456789ab", (time.time() - 500,) * 2)
        (self.release("0123456789ab.part") / "extra").touch()
        self.ok("seal h 0123456789ab")
        self.assertEqual(releases(), ["0123456789ab", "aaaaaaaaaaaa"])
        self.assertEqual(sorted(path.name for path in self.releases.rglob("*")),
                         [".node-version", ".node-version", "0123456789ab", "aaaaaaaaaaaa", "server.js", "server.js"])

    def test_switch_checks_the_release(self):
        self.ok("begin h")
        self.release("aaaaaaaaaaaa", server=False)
        self.release("bbbbbbbbbbbb", node=None)
        self.release("cccccccccccc", node="22")
        self.release("dddddddddddd", node="latest")
        (self.releases / "eeeeeeeeeeee").symlink_to(self.release("ffffffffffff"))
        for release in ("aaaaaaaaaaaa", "bbbbbbbbbbbb", "cccccccccccc", "dddddddddddd", "eeeeeeeeeeee", "999999999999"):
            with self.subTest(release=release):
                run = self.ask(f"glint-site-deploy switch h {release} {COMMIT}")
                self.assertEqual(run.returncode, 1, run.stderr)
                self.assertFalse((self.root / "current").is_symlink())

        self.release("0123456789ab")
        self.ok(f"switch h 0123456789ab {COMMIT}")
        self.assertEqual(os.readlink(self.root / "current"), "releases/0123456789ab")
        # Going back keeps the commit that the release was recorded with.
        self.ok(f"switch h ffffffffffff {OTHER_COMMIT}")
        self.assertIn(f"live ffffffffffff {OTHER_COMMIT}", self.ok("status"))
        self.ok("switch h 0123456789ab -")
        self.assertIn(f"live 0123456789ab {COMMIT}", self.ok("status"))

    def test_start_passes_the_releases_node(self):
        self.ok("begin h")
        self.assertEqual(self.ask("glint-site-deploy start h").returncode, 1, "no release is live")
        self.assertEqual(self.calls(), [])
        self.release("0123456789ab", node="22.24.0")
        self.ok(f"switch h 0123456789ab {COMMIT}")
        self.assertIn("started -", self.ok("status"))
        self.ok("start h")
        self.assertEqual(self.calls(), ["sudo -n /usr/local/sbin/glint-site-start 22.24.0"])
        self.assertIn("started 0123456789ab", self.ok("status"))
        # A release that does not start is not recorded: deploy.sh goes back by this record.
        self.release("bbbbbbbbbbbb")
        self.ok(f"switch h bbbbbbbbbbbb {COMMIT}")
        for said, means in [
            ("sudo: a password is required", "needs the sudoers rule"),
            ("glint-site-start: a container named glint-site that is not Glint's is running", "see the first switch"),
        ]:
            with self.subTest(said=said):
                run = self.ask("glint-site-deploy start h", SUDO_EXIT="1", SUDO_SAYS=said)
                self.assertEqual(run.returncode, 1)
                self.assertIn(means, run.stderr)
                self.assertIn("started 0123456789ab", self.ok("status"))

    def test_prune_keeps_three_and_the_live_one(self):
        ids = [digit * 12 for digit in "123456"]
        self.ok("begin h")
        for age, release in zip(range(600, 0, -100), ids):
            self.release(release, age=age)
            self.ok(f"switch h {release} {COMMIT}")
        self.ok(f"switch h {ids[0]} -")
        self.release("notes")
        # An upload that was cut off.
        self.release("999999999999.part")
        self.ok("prune h")
        kept = [ids[0], *ids[3:]]
        self.assertEqual(sorted(path.name for path in self.releases.iterdir()), [*kept, "notes"])
        self.assertEqual(sorted(path.name for path in (self.root / "commits").iterdir()), kept)
        self.assertEqual(os.readlink(self.root / "current"), f"releases/{ids[0]}")

    def test_glint_site_start_takes_one_version(self):
        for args in ["", "22.23.5 22.23.5", "--help", "-f x", "22.23", "v22.23.5", "'22.23.5;id'", "'22.23.5 '",
                     "' 22.23.5'", "../22.23.5", "$'22.23.5\\nid'", "22.x.5"]:
            with self.subTest(args=args):
                self.assertEqual(self.run_file("glint-site-start", args).returncode, 2)
        self.assertEqual(self.calls(), [])
        run = self.run_file("glint-site-start", "22.23.5")
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(self.calls(), ["docker compose --project-name glint-site --file /etc/glint-site/compose.yml "
                                        "up --detach --force-recreate --remove-orphans | 22.23.5"])
        # A container that did not start is an error: glint-site-deploy records what started, and the live check
        # cannot tell the old release from the new one.
        for said, means in [
            ("manifest for node:22.23.5-alpine not found", "not found"),
            ('The container name "/glint-site" is already in use by container "4f1c"', "docker rm -f glint-site"),
        ]:
            run = self.run_file("glint-site-start", "22.23.5", DOCKER_EXIT="1", DOCKER_SAYS=said)
            self.assertEqual(run.returncode, 1, said)
            self.assertIn(means, run.stderr)

    def test_the_container(self):
        """It gets no port, no rights and nothing to write."""
        compose = workflows.load(HERE / "compose.yml")
        self.assertEqual([*compose["services"]], ["glint-site"])
        service = compose["services"]["glint-site"]
        opened = {"ports", "privileged", "cap_add", "network_mode", "pid", "devices", "volumes_from", "user"}
        self.assertEqual(opened & set(service), set())
        self.assertRegex(service["image"], r"^node:\$\{GLINT_SITE_NODE:\?[^}]*\}-alpine$")
        self.assertEqual(service["volumes"], ["/opt/glint-site-app:/srv/glint-site-app:ro"])
        self.assertEqual(service["networks"], ["tryglint"])
        self.assertEqual(compose["networks"], {"tryglint": {"external": True, "name": "tryglint"}})
        # The key of the update worker's events is in the owner's file, and the site starts without it.
        self.assertEqual(service["env_file"], [{"path": "/etc/glint-site/stats.env", "required": False}])
        self.assertNotIn("STATS_KEY", service["environment"])
        # The server starts it again after a reboot, and its log does not fill the disk that others share.
        self.assertEqual(service["restart"], "unless-stopped")
        self.assertEqual(service["logging"], {"driver": "json-file", "options": {"max-size": "50m", "max-file": "5"}})
        # What runs is the live release, for the door too and not only for the container itself.
        self.assertEqual((service["working_dir"], service["command"]),
                         ("/srv/glint-site-app/current", ["node", "server.js"]))
        environment = service["environment"]
        self.assertEqual((environment["HOSTNAME"], environment["NODE_ENV"]), ("0.0.0.0", "production"))


# The owner's tools that setup.sh asks about a runner's user.


# Where setup.sh puts each file of the release build, and its mode.


if __name__ == "__main__":
    unittest.main()
