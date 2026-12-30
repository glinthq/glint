#!/usr/bin/env python3
"""What the repository promises whatever its workflows are: the tools come at the pinned versions, a
release is signed only as a whole, scripts can be run, and the files of an open repository are there.

    python3 infra/ci/test_repository.py

The signing step runs with a debug glint-release, built here when it is missing.
"""

import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

import workflows
from workflows import ROOT

SIGN = ROOT / "infra" / "ci" / "sign-release.sh"
VERSION = "9.8.7"
RELEASE_FILES = {
    "release-linux": [f"Glint-{VERSION}-linux-x86_64.tar.gz", f"Glint-{VERSION}-linux-x86_64-symbols.tar.gz"],
    "release-windows": [f"Glint-{VERSION}-windows-x86_64.tar.gz", f"Glint-{VERSION}-windows-x86_64-setup.exe",
                        f"Glint-{VERSION}-windows-x86_64-symbols.tar.gz"],
    "release-macos": [f"Glint-{VERSION}-macos-universal.tar.gz", f"Glint-{VERSION}.dmg",
                      f"Glint-{VERSION}-macos-universal-symbols.tar.gz"],
}

# What gives a person away, in a file or in the text of a pull request, and what to write instead.
PERSONAL = {
    "an address at a mail service (make one up: ada@example.com)":
        r"(?i)@(?:(?:gmail|googlemail|icloud|outlook|hotmail|live|msn|yahoo|aol|proton|protonmail|fastmail|gmx|yandex"
        r"|mail|qq|163)\.[a-z]{2,3}|(?:me|mac|hey)\.com|pm\.me|ya\.ru)\b",
    "a person's home folder (write /home/me, or add a made-up name here)":
        r"(?:/Users|/home|\b[A-Za-z]:[\\/]+Users)[\\/]+(?!(?i:me|my|you|user|name|someone|t|u|ada|anna|lena|meg|tim"
        r"|runner|ubuntu|linuxbrew|public|shared|default)\b)\w",
    "the comment with the account that a Claude project works for (delete it)": r"<!--\s*claude-projects-attribution",
}


def tracked(*paths):
    """The files git has under `paths`, each with its mode. One deleted and not yet committed is none."""
    listed = subprocess.run(["git", "ls-files", "-s", "-z", "--", *paths], cwd=ROOT, capture_output=True, text=True,
                            check=True).stdout.split("\0")
    modes = {line.split("\t", 1)[1]: line.split()[0] for line in listed if line}
    return {file: mode for file, mode in modes.items() if (ROOT / file).is_file()}


def pull_request():
    """The title and the text of the pull request that commits.yml runs this for."""
    event = os.environ.get("PULL_REQUEST_EVENT")
    request = json.loads(Path(event).read_text()).get("pull_request") if event else None
    return f"{request['title']}\n{request['body'] or ''}" if request else ""


def pinned_versions():
    """The version of each tool the checks install, from the file that decides it."""
    nextest = tomllib.loads((ROOT / ".config" / "nextest.toml").read_text())["nextest-version"]["required"]
    lints = tomllib.loads((ROOT / "tooling" / "lints" / "Cargo.toml").read_text())
    check = (ROOT / "scripts" / "check.sh").read_text()
    return {"cargo-nextest": nextest, "cargo-dylint": lints["dependencies"]["dylint_linting"].lstrip("="),
            **{f"cargo-{name.lower()}": version
               for name, version in re.findall(r'^(\w+)_VERSION="([\d.]+)"$', check, re.M)}}


class Tools(unittest.TestCase):
    def test_tools_come_at_the_pinned_version(self):
        """Each step of a workflow that installs a tool, run against a stand-in cargo: it does so when
        the runner has none or another version, and leaves the pinned one alone."""
        pins = pinned_versions()
        seen = set()
        for name, workflow in workflows.load_all().items():
            env = {key: str(version) for key, version in workflow.get("env", {}).items() if key.endswith("_VERSION")}
            for job_id, job in workflow["jobs"].items():
                for step in job["steps"]:
                    tool = re.search(r"cargo install (cargo-\w+)", step.get("run", ""))
                    if not tool:
                        continue
                    tool = tool[1]
                    seen.add(tool)
                    with self.subTest(workflow=name, job=job_id, tool=tool):
                        if step.get("shell") == "pwsh":
                            # No PowerShell runs here.
                            variable = re.search(r"--version \$env:(\w+) --locked", step["run"])[1]
                            self.assertEqual(env[variable], pins[tool])
                            continue
                        # Only the install: what the step does with the tool comes after it.
                        install = re.split(r"(?<=\nesac)\n|(?<=\nfi)\n", step["run"])[0]
                        # A runner that is thrown away after its job never has the tool, and does not ask.
                        asks = "--version 2>" in install
                        pinned = f"{tool} {pins[tool]}"
                        for has, installs in [("", True), (f"{tool} 0.0.1", True), (pinned, not asks)]:
                            machine = workflows.Machine(self)
                            machine.program("cargo", f'[ "$1" = install ] || {{ echo "{has}"; exit; }}\n'
                                                     'echo "$* in ${CARGO_TARGET_DIR-a folder of its own}" >>calls')
                            run = machine.run({"run": install}, **env, **({"CARGO_TARGET_DIR": "ours"} if asks else {}))
                            self.assertEqual(run.returncode, 0, run.stderr)
                            calls = machine.lines("calls")
                            self.assertEqual(len(calls), installs, calls)
                            for call in calls:
                                self.assertRegex(call,
                                                 rf"^install {tool}( dylint-link)? --version {pins[tool]} --locked ")
                                # What the build of the tool leaves behind stays out of the build folder.
                                self.assertRegex(call, rf"in a folder of its own$|--target-dir {machine.folder}/")
        self.assertLessEqual({"cargo-nextest", "cargo-deny", "cargo-shear", "cargo-dylint"}, seen)
        # What a person is told to type names the same versions. A spec says what was true when it was written.
        told = [(file, *command) for file in tracked("*.md", "*.sh", ":!docs/specs", ":!docs/research")
                for command in re.findall(r"cargo install (cargo-\w+)[\w -]* --version ([\d.]+)",
                                          (ROOT / file).read_text(encoding="utf-8"))]
        self.assertIn("AGENTS.md", [file for file, *_ in told])
        self.assertEqual([command for command in told if command[2] != pins[command[1]]], [])

    def test_quarantine_is_one_list_and_every_test_in_it_has_its_reason(self):
        """The default profile (and so CI's) leaves out exactly the quarantine profile's tests,
        and the notes above that profile name each of them, so that none waits there forgotten."""
        text = (ROOT / ".config" / "nextest.toml").read_text()
        profiles = tomllib.loads(text)["profile"]
        quarantined = " ".join(profiles["quarantine"]["default-filter"].split())
        self.assertEqual(" ".join(profiles["default"]["default-filter"].split()), f"not ( {quarantined} )")
        self.assertNotIn("default-filter", profiles["ci"], "CI takes the default profile's filter")
        # A flaky test is fixed, not retried. One run shows all that fails, and ends when a test hangs.
        for name in ("default", "ci"):
            settings = profiles["default"] | profiles[name]
            self.assertEqual([settings[key] for key in ("retries", "fail-fast", "slow-timeout")],
                             [0, False, {"period": "60s", "terminate-after": 5}], name)
        notes = re.search(r"((?:#[^\n]*\n)+)\[profile\.quarantine\]", text).group(1)
        names = re.findall(r"test\(=([^)]+)\)", quarantined)
        if not names:
            self.assertEqual(quarantined, "none()", "the quarantine names its tests one by one")
        for name in names:
            self.assertIn(f"`{name}`", notes, f"the notes say why {name} is quarantined")


class SignRelease(unittest.TestCase):
    """infra/ci/sign-release.sh with a debug glint-release and a test key."""

    @classmethod
    def setUpClass(cls):
        target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
        subprocess.run(["cargo", "build", "--quiet", "--locked", "-p", "glint-update", "--bin", "glint-release"],
                       cwd=ROOT, check=True, timeout=1800)
        cls.tool = target / "debug" / "glint-release"

    def release(self, *command):
        run = subprocess.run([self.tool, *command], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        return run.stdout

    def sign(self, change=None):
        """Signs what the builds uploaded, after `change` did something to it. Returns the run and
        the folder of the signed release."""
        folder = Path(tempfile.mkdtemp(prefix="glint-sign-test-"))
        self.addCleanup(shutil.rmtree, folder, True)
        self.key, parts, dist = folder / "test.key", folder / "parts", folder / "dist"
        self.release("keygen", self.key)
        for part, names in RELEASE_FILES.items():
            (parts / part).mkdir(parents=True)
            for name in names:
                (parts / part / name).write_bytes(os.urandom(64) + name.encode())
        if change:
            change(parts)
        # As release.yml runs it, by its path.
        return subprocess.run([SIGN, self.tool, self.key, VERSION, parts, dist], capture_output=True, text=True,
                              timeout=120), dist

    def test_publish_signs_the_expected_archives(self):
        run, dist = self.sign()
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        files = {name for names in RELEASE_FILES.values() for name in names}
        self.assertEqual({path.name for path in dist.iterdir()},
                         files | {"latest.json", "SHA256SUMS", "CHANGELOG.md"})
        feed = json.loads((dist / "latest.json").read_text())
        self.assertEqual(feed["version"], VERSION)
        self.assertEqual({platform: entry["url"] for platform, entry in feed["platforms"].items()}, {
            "linux-x86_64": f"Glint-{VERSION}-linux-x86_64.tar.gz",
            "macos-aarch64": f"Glint-{VERSION}-macos-universal.tar.gz",
            "macos-x86_64": f"Glint-{VERSION}-macos-universal.tar.gz",
            "windows-x86_64": f"Glint-{VERSION}-windows-x86_64.tar.gz",
        })
        public = self.release("public-key", self.key).strip()
        self.release("verify", "--public-key", public, "--manifest", dist / "latest.json", "--dir", dist)
        # What dl.tryglint.dev tells tryglint.dev about the release: sums of its files alone, and its notes.
        sums = [line.split("  ") for line in (dist / "SHA256SUMS").read_text().splitlines()]
        self.assertEqual({name: sha256 for sha256, name in sums},
                         {name: hashlib.sha256((dist / name).read_bytes()).hexdigest() for name in files})
        self.assertEqual((dist / "CHANGELOG.md").read_bytes(), (ROOT / "CHANGELOG.md").read_bytes())

    def test_what_stops_the_signing(self):
        archive = Path("release-linux", RELEASE_FILES["release-linux"][0])

        def a_link(parts):
            (parts / archive).unlink()
            (parts / archive).symlink_to(self.key)

        for change, says in [
            (lambda parts: [shutil.rmtree(part) for part in parts.iterdir()], f"missing for {VERSION}"),
            (lambda parts: (parts / "release-macos" / f"Glint-{VERSION}.dmg").unlink(), f"missing for {VERSION}"),
            (lambda parts: (parts / "release-linux" / "glint-release").touch(), "not part of release"),
            (lambda parts: shutil.copy(parts / archive, parts / "release-macos"), "uploaded twice"),
            (a_link, "not regular files"),
        ]:
            with self.subTest(says):
                run, dist = self.sign(change)
                self.assertNotEqual(run.returncode, 0)
                self.assertIn(says, run.stderr)
                self.assertFalse((dist / "latest.json").exists())


class Personal(unittest.TestCase):
    """Anyone can read the repository, and what was pushed once stays readable, whatever is deleted later.
    commits.yml runs this for every pull request."""

    def test_files_that_hold_accounts_stay_out(self):
        def git(*args):
            # Without what the person who runs this ignores everywhere.
            run = subprocess.run(["git", "-c", "core.excludesFile=", *args], cwd=ROOT, capture_output=True, text=True)
            return run.stdout.splitlines()

        # Where tools and people leave secrets and names, in any folder.
        left = [".wrangler/cache/wrangler-account.json", "infra/site-server/.wrangler/state", ".env", "site/.env.local",
                "infra/stats.env", "infra/update-worker/.dev.vars", "release.key", "docs/AuthKey.p8",
                ".vscode/settings.json", "crates/.DS_Store", "site/.claude/settings.local.json",
                ".glint/tasks/001/task.json"]
        ignored = git("check-ignore", "--no-index", *left)
        self.assertEqual([file for file in left if file not in ignored], [], "a line for .gitignore")
        # Nobody added such a file by force. These two of Glint's own folder are shared on purpose.
        self.assertEqual(git("ls-files", "-ci", "--exclude-per-directory=.gitignore"),
                         [".glint/.gitignore", ".glint/tasks/README.md"])

    def test_nobody_is_named(self):
        def found(text):
            return [what for what, pattern in PERSONAL.items() if re.search(pattern, text)]

        # In two parts each, or this file would be found.
        address, folder, comment = PERSONAL
        for text, expected in [("ada@" "gmail.com", [address]), ("Ada@" "Mac.com", [address]),
                               ("/Users/" "adalovelace/glint", [folder]),
                               (r"C:\\Users\\" "adalovelace", [folder]), ("/home/" "\u0430\u0434\u0430", [folder]),
                               ("<!-- " "claude-projects-attribution: {} -->", [comment]),
                               ("ada@example.com, ada@mail.example.com, /home/me/glint, C:/Users/Me", []),
                               ("https://api.github.com/users/ada", []),
                               ("/Users/" "\u2026", [])]:
            self.assertEqual(found(text), expected, text)

        # The licences and the vendored crates name their authors.
        texts = {file: (ROOT / file).read_text(errors="replace")
                 for file in tracked(":!vendor", ":!THIRD-PARTY-LICENSES.md")}
        texts["the pull request's title and text"] = pull_request()
        # Where and not what: the log of a run is public too.
        self.assertEqual([f"{where}: {what}" for where, text in texts.items() for what in found(text)], [])


class Files(unittest.TestCase):
    def test_shell_scripts_are_executable(self):
        """A workflow, a document or the server runs them by their path, and a checkout takes the mode
        from git, not from this machine."""
        scripts = {file: mode for file, mode in tracked(":!crates", ":!vendor").items()
                   if re.match(rb"#!.*\b(ba)?sh\b", (ROOT / file).read_bytes()[:80])}
        self.assertIn("infra/ci/sign-release.sh", scripts)
        self.assertEqual([file for file, mode in scripts.items() if mode != "100755"], [],
                         "git update-index --chmod=+x <file>")

    def test_no_variable_before_a_colon(self):
        # In PowerShell "$name:" is a variable of the scope or drive "name", not $name and a colon.
        scripts = tracked("*.ps1")
        self.assertIn("scripts/release-windows.ps1", scripts)
        for file in scripts:
            with self.subTest(script=file):
                code = "\n".join(line for line in (ROOT / file).read_text().splitlines()
                                 if not line.lstrip().startswith("#"))
                self.assertEqual(re.findall(r"\$(?!env:|script:|global:|using:)[A-Za-z_]\w*:(?!:)", code), [],
                                 "write ${name}: instead")

    def test_the_files_of_an_open_repository(self):
        for file, says in [
            ("LICENSE", "Version 2.0, January 2004"),
            ("LICENSE", "END OF TERMS AND CONDITIONS"),
            ("NOTICE", "Apache License, Version 2.0"),
            ("CONTRIBUTING.md", ""),
            ("SECURITY.md", ""),
            ("CODE_OF_CONDUCT.md", ""),
            (".github/CODEOWNERS", ""),
            (".github/pull_request_template.md", ""),
            (".github/ISSUE_TEMPLATE/config.yml", ""),
            (".github/ISSUE_TEMPLATE/bug.yml", ""),
            (".github/ISSUE_TEMPLATE/feature.yml", ""),
        ]:
            with self.subTest(file=file):
                text = (ROOT / file).read_text().strip()
                self.assertTrue(text)
                self.assertIn(says, text)
                self.assertNotIn("[INSERT", text)
        # GitHub finds out the licence by its text, which has no header of ours.
        self.assertRegex((ROOT / "LICENSE").read_text(), r"^\s*Apache License\n")

    def test_the_site_words_permissions_as_glint_does(self):
        """What tryglint.dev says an extension may do is what Glint says in "What it may do", in
        both languages, and its key of the store is Glint's."""
        source = ROOT / "crates" / "glint-extensions" / "src"
        said = json.loads((ROOT / "site" / "content" / "permissions.json").read_text(encoding="utf-8"))
        text = (source / "glint" / "permissions.rs").read_text(encoding="utf-8").split("#[cfg(test)]")[0]
        # The words of `wanted` are the update dialog's, which the site does not have.
        text = re.sub(r"pub fn wanted\(.*?\n    \}\n", "", text, flags=re.S)
        tools = (source / "tools.rs").read_text(encoding="utf-8")
        call = r'tr!\(\s*\w+,\s*"((?:[^"\\]|\\.)*)"(?:,\s*in "(\w+)")?'
        glints = {words: context for words, context in re.findall(call, text)}
        roles = {words for words in said if words not in glints}
        self.assertEqual(set(glints) - set(said), set(), "Glint says it and the site cannot")
        for words in roles:
            self.assertIn(f'"{words}"', tools, "the site says it and Glint does not")
        table = (ROOT / "crates" / "glint-l10n" / "src" / "ru" / "ui.rs").read_text(encoding="utf-8")
        string = r'"((?:[^"\\]|\\.)*)"'
        russian = {(context, words): words_ru
                   for context, words, words_ru in re.findall(rf"\(\s*{string},\s*{string},\s*{string},?\s*\)", table)}
        self.assertGreater(len(said), 30)
        for words, words_ru in said.items():
            self.assertEqual(words_ru, russian.get((glints.get(words, ""), words)), words)
        key = r'PUBLIC_KEY(?:: &str)? = "([^"]+)";'
        self.assertEqual(re.findall(key, (ROOT / "site" / "lib" / "store.ts").read_text()),
                         re.findall(key, (source / "store.rs").read_text()))

    def test_no_russian_comments(self):
        """Russian is for the interface (crates/glint-l10n, the site's Russian pages): a comment
        may show a Russian example in «guillemets», and is otherwise in English."""
        code = (".rs", ".py", ".sh", ".ts", ".tsx", ".js", ".mjs", ".yml", ".yaml", ".ps1", ".toml", ".css")
        found = []
        for file in tracked(":!vendor", ":!crates/glint-l10n"):
            if not file.endswith(code):
                continue
            text = (ROOT / file).read_text(encoding="utf-8", errors="replace")
            for number, line in enumerate(text.splitlines(), 1):
                line = line.strip()
                comment = line.startswith(("//", "#", "/*", "* ", "*/"))
                if comment and re.search("[\u0400-\u04ff]", re.sub("«[^»]*»", "", line)):
                    found.append(f"{file}:{number}")
        self.assertEqual(found, [])

    def test_third_party_licences_cover_the_lock(self):
        text = (ROOT / "THIRD-PARTY-LICENSES.md").read_text(encoding="utf-8")
        # What a release links on each system it ships for, as about.toml's `targets` say: normal
        # dependencies only. The workspace's own crates print with their path and are left out.
        linked = set()
        for target in tomllib.loads((ROOT / "about.toml").read_text())["targets"]:
            tree = subprocess.run(["cargo", "tree", "--workspace", "-e", "normal", "--target", target,
                                   "--prefix", "none", "--format", "{p}", "--locked"],
                                  cwd=ROOT, capture_output=True, text=True, check=True).stdout
            linked |= {f"[{name} {version}]" for name, version in re.findall(r"^(\S+) v(\S+)$", tree, re.M)}
        self.assertGreater(len(linked), 100)
        self.assertEqual(sorted(entry for entry in linked if entry not in text), [],
                         "run scripts/third-party-licenses.sh")


if __name__ == "__main__":
    unittest.main()
