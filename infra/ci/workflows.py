"""The workflows of .github/workflows/ as their tests need them: as data, as the jobs and the steps that
one kind of run starts, and as shell steps run in a folder of their own.

The YAML is read with Ruby's reader: Python's standard library has none, and macOS and GitHub's Linux
runners have Ruby. An `if:`, a `runs-on` and the like are evaluated for a run described by the names
GitHub gives it, with the part of its expression language that the workflows use.
"""

import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
# GLINT_WORKFLOWS points at another folder of workflows: a change checked before it is written
# into .github/workflows (AGENTS.md, "Hard rules").
WORKFLOWS = Path(os.environ.get("GLINT_WORKFLOWS", ROOT / ".github" / "workflows"))

REPO = "glinthq/glint"
MAIN = {"github.ref": "refs/heads/main", "github.repository": REPO}
PUSH = {**MAIN, "github.event_name": "push"}
# "Run workflow".
DISPATCH = {**MAIN, "github.event_name": "workflow_dispatch"}
SCHEDULE = {**MAIN, "github.event_name": "schedule"}
TAG = {**PUSH, "github.ref": "refs/tags/v1.2.3"}
PR = {**MAIN, "github.event_name": "pull_request", "github.ref": "refs/pull/7/merge",
      "github.event.pull_request.head.repo.full_name": REPO}
FORK_PR = {**PR, "github.event.pull_request.head.repo.full_name": "someone/glint"}


def load(path):
    """The YAML file at `path` as Python data."""
    ruby = shutil.which("ruby")
    if ruby is None:
        raise RuntimeError("ruby reads the workflows' YAML here (macOS has /usr/bin/ruby)")
    text = subprocess.run(
        [ruby, "-ryaml", "-rjson", "-e",
         "print JSON.generate(YAML.safe_load(File.read(ARGV[0]), aliases: false))", str(path)],
        capture_output=True, text=True, check=True).stdout
    data = json.loads(text)
    # YAML 1.1 reads the key `on` as the boolean true.
    if "true" in data:
        data["on"] = data.pop("true")
    return data


def load_all():
    return {path.name: load(path) for path in sorted(WORKFLOWS.glob("*.yml"))}


def expression(text, run, passed=True):
    """The value of an expression without its `${{ }}`, while every step before it `passed` or not.
    Python's `and` and `or` return one of their operands, as GitHub's `&&` and `||` do. A variable of
    the repository that is not set reads as an empty string, as it does on GitHub."""
    names = {"true": True, "false": False, "fromJSON": json.loads, "success": lambda: passed,
             "failure": lambda: not passed, "always": lambda: True, "cancelled": lambda: False,
             "format": lambda text, *values: text.format(*values)}

    def name(match):
        key = f"_{len(names)}"
        names[key] = run.get(match[0], "" if match[0].startswith("vars.") else None)
        return key

    text = re.sub(r"\b(?:github|inputs|needs|vars|steps)\.[\w.-]+", name, text)
    text = text.replace("&&", " and ").replace("||", " or ")
    text = re.sub(r"!(?!=)", " not ", text).strip()
    return eval(text, {"__builtins__": {}}, names)  # noqa: S307 - the repository's own files


def value(field, run):
    """A field such as `runs-on` or a concurrency group for `run`."""
    if not isinstance(field, str):
        return field
    if whole := re.fullmatch(r"\s*\$\{\{((?:(?!\}\}).)*)\}\}\s*", field):
        return expression(whole[1], run)
    return re.sub(r"\$\{\{(.*?)\}\}", lambda part: str(expression(part[1], run)), field)


def holds(condition, run, passed=True):
    """Whether an `if:` holds. One that asks nothing about the steps before it wants them to have passed."""
    text = str(True if condition is None else condition).strip()
    text = text.removeprefix("${{").removesuffix("}}").replace("True", "true")
    if not re.search(r"\b(?:success|failure|always|cancelled)\(\)", text):
        text = f"success() && ({text})"
    return bool(expression(text, run, passed))


def steps_that_run(job, run, fails=None):
    """The steps of `job` that run when the one with the id or the name `fails` does fail."""
    ran, passed, run = [], True, dict(run)
    for step in job["steps"]:
        if holds(step.get("if"), run, passed):
            ran.append(step)
            failed = fails is not None and fails in (step.get("id"), step.get("name"))
            passed = passed and not failed
            run[f"steps.{step.get('id')}.conclusion"] = "failure" if failed else "success"
    return ran


def jobs_that_run(workflow, run, fails=None):
    """The ids of the jobs that run when the job `fails` does fail: a job waits for those it needs, and
    runs without them only when its `if:` asks how they ended."""
    ran = set()
    for _ in workflow["jobs"]:
        for job_id, job in workflow["jobs"].items():
            needs = job.get("needs", [])
            needs = {needs} if isinstance(needs, str) else set(needs)
            if holds(job.get("if"), run, needs <= ran - {fails}):
                ran.add(job_id)
    return ran


def index(steps, text):
    """Where the one step of `steps` is that runs `text` or uses the action it names."""
    found = [i for i, step in enumerate(steps)
             if text in step.get("run", "") or step.get("uses", "").split("@")[0] == text]
    if len(found) != 1:
        raise AssertionError(f"{len(found)} steps with {text!r}: {[s.get('name') or s.get('uses') for s in steps]}")
    return found[0]


class Machine:
    """A folder in which a step's shell script runs, with stand-ins for the programs it calls."""

    def __init__(self, test):
        self.folder = Path(tempfile.mkdtemp(prefix="glint-step-")).resolve()
        test.addCleanup(shutil.rmtree, self.folder, True)
        self.home, self.bin = self.folder / "home", self.folder / "bin"
        self.home.mkdir()
        self.bin.mkdir()

    def program(self, name, script):
        (self.bin / name).write_text(f"#!/bin/sh\n{script}\n")
        (self.bin / name).chmod(0o755)

    def run(self, step, cwd=None, **env):
        """Runs `step` as GitHub does: bash, which stops at the first failure."""
        env = {"HOME": str(self.home), "PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin",
               "TMPDIR": str(self.folder), "RUNNER_TEMP": str(self.folder),
               **{name: str(self.folder / name)
                  for name in ("GITHUB_ENV", "GITHUB_PATH", "GITHUB_OUTPUT", "GITHUB_STEP_SUMMARY")}, **env}
        pipefail = ["-o", "pipefail"] if step.get("shell") == "bash" else []
        return subprocess.run(["bash", "-e", *pipefail, "-c", step["run"]], cwd=cwd or self.folder, env=env,
                              capture_output=True, text=True, timeout=60)

    def lines(self, name):
        """What the steps and the stand-ins wrote to a file of the folder, GITHUB_ENV for one."""
        file = self.folder / name
        return file.read_text().splitlines() if file.exists() else []


def check_that_no_stranger_writes_a_script(test, workflow):
    """GitHub puts the value of an expression into a script before the shell reads it, so a title or a
    branch's name of somebody else's would run there. As a variable of the step it is only text."""
    for job_id, job in workflow["jobs"].items():
        for step in job["steps"]:
            test.assertNotIn("${{", step.get("run", ""), f"{job_id}, {step.get('name')}")


def check_the_commit_messages(test, workflow):
    """commits.yml: what of a pull request and of a push reaches scripts/commitlint.sh."""
    job = workflow["jobs"]["commitlint"]
    # One that a later run cancels has checked nothing.
    test.assertFalse("concurrency" in workflow or "concurrency" in job)
    title = 'feat(git): "a file" $(exit 7) `exit 7`; exit 7'
    for run, field, given in [(PR, "github.event.pull_request.title", ["--title", title]),
                              (PUSH, "github.event.before", ["--landed", "before", "after"])]:
        [step] = [step for step in steps_that_run(job, run) if "scripts/commitlint.sh" in step.get("run", "")]
        (name, source), = step["env"].items()
        test.assertEqual(source, "${{ %s }}" % field)
        machine = Machine(test)
        machine.program("commitlint.sh", 'printf "%s\\n" "$@" >given')
        machine.bin.rename(machine.folder / "scripts")
        test.assertEqual(machine.run(step, **{name: given[1], "GITHUB_SHA": "after"}).returncode, 0)
        test.assertEqual(machine.lines("given"), given)


def check_that_nobody_is_named(test, workflow):
    """commits.yml: the title and the text of a pull request are searched for what gives a person away, beside
    the files. GitHub's log shows a step's variables, so the step gets a file and not the text."""
    [step] = [step for step in workflow["jobs"]["personal"]["steps"] if "run" in step]
    test.assertEqual(step["env"], {"PULL_REQUEST_EVENT": "${{ github.event_path }}"})
    folder = "/Users/" "adalovelace/glint"
    for event, passes in [({"pull_request": {"title": folder, "body": None}}, False),
                          ({"pull_request": {"title": "fix: x", "body": folder}}, False),
                          ({"ref": "refs/heads/main"}, True)]:
        machine = Machine(test)
        machine.program("python3", f'exec "{sys.executable}" "$@"')
        (machine.folder / "event.json").write_text(json.dumps(event))
        ran = machine.run(step, cwd=ROOT, PULL_REQUEST_EVENT=str(machine.folder / "event.json"))
        test.assertEqual(ran.returncode == 0, passes, ran.stderr)
        test.assertNotIn(folder, ran.stdout + ran.stderr)


def check_the_start_of_a_release(test, prepare):
    """The first job of release.yml: who started it, which version it is, and the public key that goes
    into the builds."""
    guard, version, key = [prepare["steps"][index(prepare["steps"], text)]
                           for text in ("OWNER_ID", "GITHUB_REF_NAME", "NEXT_PUBLIC_KEY")]
    test.assertEqual(guard, prepare["steps"][0])
    # Who runs a run again is its triggering actor and not its actor.
    test.assertEqual(guard["env"]["ACTOR"], "${{ github.triggering_actor }}")
    own, following = "A" * 43 + "=", "B" * 43 + "="
    for step, env, gives in [
        # Only the owner, by the account's id, which a renamed account keeps.
        (guard, {"ACCOUNT": "348170372"}, []),
        (guard, {"ACCOUNT": "1"}, None),
        (guard, {"ACCOUNT": ""}, None),
        # The tag names the version that the workspace builds.
        (version, {"GITHUB_REF_TYPE": "tag", "GITHUB_REF_NAME": "v1.2.3"}, ["version=1.2.3"]),
        (version, {"GITHUB_REF_TYPE": "tag", "GITHUB_REF_NAME": "v1.2.4"}, None),
        (version, {"GITHUB_REF_TYPE": "branch", "GITHUB_REF_NAME": "v1.2.3"}, None),
        # A build with a wrong key would refuse every later update. While the key changes, the builds
        # carry the next one.
        (key, {"RELEASE_KEY": "secret", "NEXT_PUBLIC_KEY": ""}, [f"public_key={own}"]),
        (key, {"RELEASE_KEY": "secret", "NEXT_PUBLIC_KEY": following}, [f"public_key={following}"]),
        (key, {"RELEASE_KEY": "secret", "NEXT_PUBLIC_KEY": following[1:]}, None),
        (key, {"RELEASE_KEY": "", "NEXT_PUBLIC_KEY": ""}, None),
    ]:
        with test.subTest(step=step.get("name") or step["id"], env=env):
            machine = Machine(test)
            machine.program("gh", '[ "$*" = "api users/someone --jq .id" ] && echo "$ACCOUNT"')
            (machine.folder / "Cargo.toml").write_text(
                '[package]\nversion = "9.9.9"\n[workspace.package]\nversion = "1.2.3"\n[profile]\nversion = "8"\n')
            (machine.folder / "target" / "release").mkdir(parents=True)
            machine.program("glint-release", f'[ "$1 $(cat "$2")" = "public-key secret" ] && echo "{own}"')
            (machine.bin / "glint-release").rename(machine.folder / "target" / "release" / "glint-release")
            run = machine.run(step, **{"OWNER_ID": guard["env"]["OWNER_ID"], "ACTOR": "someone", **env})
            test.assertEqual(run.returncode == 0, gives is not None, run.stdout + run.stderr)
            test.assertEqual(machine.lines("GITHUB_OUTPUT"), gives or [])
    test.assertEqual(prepare["outputs"], {
        "version": f"${{{{ steps.{version['id']}.outputs.version }}}}",
        "public_key": f"${{{{ steps.{key['id']}.outputs.public_key }}}}",
    })


def check_the_cache(test, vendored, key, options, keep):
    """The steps around Swatinem/rust-cache: the one that gives the vendored files a fixed time, the
    cache's key, its options, and the step that keeps the cache after a failed test."""
    # On Windows a step without a shell of its own runs in PowerShell.
    test.assertEqual([step.get("shell") for step in (vendored, key, keep)], ["bash"] * 3)
    machine = Machine(test)
    for file in ("vendor/gpui/src/lib.rs", "vendor/README.md", "crates/lib.rs"):
        (machine.folder / file).parent.mkdir(parents=True, exist_ok=True)
        (machine.folder / file).write_text("//\n")
    test.assertEqual(machine.run(vendored).returncode, 0)
    # A checkout gives every file a new time, and cargo would build vendor/ anew in each run.
    old = {file for file in ("vendor/gpui/src/lib.rs", "vendor/README.md", "crates/lib.rs")
           if (machine.folder / file).stat().st_mtime == 978307200}  # 2001-01-01T00:00:00Z
    test.assertEqual(old, {"vendor/gpui/src/lib.rs", "vendor/README.md"})

    repo = machine.folder / "repo"
    (repo / "vendor").mkdir(parents=True)
    git = ["git", "-C", repo, "-c", "user.name=test", "-c", "user.email=test@invalid", "-c", "commit.gpgsign=false"]
    subprocess.run([*git, "init", "-q"], check=True)
    keys = []
    # A key for each state of the dependencies: a new version of Glint's own crates is none.
    for app, serde, vendor in [("0.4.1", "1.0.200", "one"), ("0.4.2", "1.0.200", "one"),
                               ("0.4.2", "1.0.201", "one"), ("0.4.2", "1.0.201", "two")]:
        (repo / "Cargo.lock").write_text(
            f'version = 4\n\n[[package]]\nname = "glint-app"\nversion = "{app}"\n\n'
            f'[[package]]\nname = "serde"\nversion = "{serde}"\nsource = "registry+https://example.com"\n')
        (repo / "vendor" / "lib.rs").write_text(vendor)
        subprocess.run([*git, "add", "-A"], check=True)
        subprocess.run([*git, "commit", "-qm", "x"], check=True)
        run = machine.run(key, cwd=repo)
        test.assertEqual(run.returncode, 0, run.stderr)
        keys.append(machine.lines("GITHUB_OUTPUT")[-1])
        test.assertRegex(keys[-1], r"^key=\S+$")
    test.assertEqual([keys.index(key) for key in keys], [0, 0, 2, 3], keys)

    test.assertEqual(options["workspaces"], "crates -> ../target")
    # Of a step with another id the key is empty, and then the cache is never made anew.
    test.assertEqual(value(options["key"], {f"steps.{key.get('id')}.outputs.key": "one"}), "one")
    # Saved from main only: a pull request restores main's cache and leaves the 10 GB alone.
    topic = {**DISPATCH, "github.ref": "refs/heads/topic"}
    test.assertEqual([value(options["save-if"], run) for run in (PUSH, PR, topic)], [True, False, False])
    # rust-cache never replaces the first entry saved under a key, so a build that was cut off must not
    # be saved: the cache outlives a failed test only once everything was built.
    test.assertNotIn("cache-on-failure", options)
    test.assertEqual(machine.run(keep).returncode, 0)
    test.assertEqual(machine.lines("GITHUB_ENV"), ["CACHE_ON_FAILURE=true"])


def check_the_deploy_of_the_site(test, workflow):
    """site.yml: which runs deploy, which steps see the secrets, and how ssh reaches the server."""
    topic = {**DISPATCH, "github.ref": "refs/heads/topic"}
    test.assertEqual([jobs_that_run(workflow, run) for run in (PUSH, DISPATCH, topic)], [{"deploy"}, {"deploy"}, set()])
    # A deploy that has started is never cut off, which would leave the site unchecked. A run for another
    # branch has a group of its own: in main's it would cancel main's waiting run and then deploy nothing.
    test.assertIs(workflow["concurrency"]["cancel-in-progress"], False)
    push, by_hand, other = [value(workflow["concurrency"]["group"], run) for run in (PUSH, DISPATCH, topic)]
    test.assertEqual(push, by_hand)
    test.assertNotEqual(push, other)

    steps = workflow["jobs"]["deploy"]["steps"]
    checkout, _, key, deploy = order = [index(steps, text) for text in (
        "actions/checkout", "python3 site/test/test_deploy.py", "$KEY", "site/scripts/deploy.sh\n")]
    test.assertEqual(order, sorted(order))
    # The whole history: without it deploy.sh cannot see that a commit is older than the live one.
    test.assertEqual(steps[checkout]["with"]["fetch-depth"], 0)
    # npm runs the scripts of every package it installs, so a step has only the secrets that it needs.
    secrets = {name: "${{ secrets.%s }}" % secret for name, secret in [
        ("KEY", "GLINT_SITE_SSH_KEY"), ("KNOWN_HOSTS", "GLINT_SITE_KNOWN_HOSTS"),
        ("GLINT_SITE_DEST", "GLINT_SITE_DEST"), ("GLINT_SITE_PERSONAL", "GLINT_SITE_PERSONAL")]}
    test.assertEqual(steps[key]["env"], {name: secrets[name] for name in ("KEY", "KNOWN_HOSTS")})
    test.assertLessEqual({(name, secrets[name]) for name in ("GLINT_SITE_DEST", "GLINT_SITE_PERSONAL")},
                         set(steps[deploy]["env"].items()))
    test.assertEqual(json.dumps(workflow).count("secrets."), len(secrets))

    # The key is a file that nobody else can read, in the job's own folder, and gone after every run.
    machine = Machine(test)
    folder = machine.folder / "site-ssh"
    run = machine.run(steps[key], KEY="the key", KNOWN_HOSTS="the host's key")
    test.assertEqual(run.returncode, 0, run.stderr)
    test.assertEqual({file.name: file.read_text() for file in folder.iterdir()},
                     {"key": "the key\n", "known_hosts": "the host's key\n"})
    test.assertEqual([oct(path.stat().st_mode & 0o777) for path in (folder, folder / "key")], ["0o700", "0o600"])
    test.assertEqual(list(machine.home.iterdir()), [])
    (machine.folder / "site" / "scripts").mkdir(parents=True)
    machine.program("deploy.sh", 'echo "$GLINT_SITE_SSH"')
    (machine.bin / "deploy.sh").rename(machine.folder / "site" / "scripts" / "deploy.sh")
    ssh = shlex.split(machine.run(steps[deploy]).stdout)
    # The runner's own configuration of ssh has no say, the server must be the one that is known, and a
    # question would wait for an answer until the job's time is up.
    test.assertEqual(ssh[:5], ["ssh", "-F", "/dev/null", "-i", str(folder / "key")])
    for option in (f"UserKnownHostsFile={folder / 'known_hosts'}", "StrictHostKeyChecking=yes", "BatchMode=yes"):
        test.assertIn(("-o", option), list(zip(ssh, ssh[1:])))
    for fails in ("Key", "Deploy", None):
        test.assertIn(steps[-1], steps_that_run(workflow["jobs"]["deploy"], PUSH, fails))
    test.assertEqual(machine.run(steps[-1]).returncode, 0)
    test.assertFalse(folder.exists())


# `gh` for the store's publish.yml. Its releases are the folders of `releases`; a draft holds a file `.draft`.
STORE_GH = """
releases=$RUNNER_TEMP/releases tag=$3
# Whether this upload breaks off.
broken() { [ -s "$RUNNER_TEMP/broken" ] && sed -i.bak 1d "$RUNNER_TEMP/broken"; }
case "$1 $2" in
  api*)
    # What GitHub says when it cannot answer comes out where the answer would.
    [ -d "$releases" ] || { echo '{"message": "Server Error"}'; exit 1; }
    while [ "$1" != --jq ]; do shift; done
    for release in "$releases"/*; do
      [ -e "$release/.draft" ] && draft=true || draft=false
      ls "$release" | jq --raw-input --slurp --arg tag "$(basename "$release")" --argjson draft $draft \
        '{tag_name: $tag, draft: $draft, assets: (split("\\n") | map(select(. != "") | {name: .}))}'
    done | jq --slurp . | jq --raw-output "$2" ;;
  "release view") [ -d "$releases/$tag" ] ;;
  "release create")
    mkdir "$releases/$tag" || exit 1
    # Without a file everyone sees it at once. With one it is a draft until the file is there.
    [ -f "$4" ] || exit 0
    touch "$releases/$tag/.draft"
    broken && exit 1
    cp "$4" "$releases/$tag/" && rm "$releases/$tag/.draft" ;;
  "release edit") [ "$4" != --draft=false ] || rm -f "$releases/$tag/.draft" ;;
  "release download")
    [ "$4" = --pattern ] && [ -f "$releases/$tag/$5" ] || { echo "no assets match the file pattern" >&2; exit 1; }
    case "$6" in
      --dir) mkdir -p "$7" && cp "$releases/$tag/$5" "$7/" ;;
      --output) cp "$releases/$tag/$5" "$7" ;;
      *) echo "the stand-in for gh does not know $6" >&2; exit 1 ;;
    esac ;;
  "release upload")
    file=$releases/$tag/$(basename "$4")
    if [ -e "$file" ]; then [ "$5" = --clobber ] && rm "$file" || exit 1; fi
    # By now the file that was there is gone.
    broken && exit 1
    cp "$4" "$file" ;;
  *) echo "the stand-in for gh does not know $*" >&2; exit 1 ;;
esac
"""


def the_store(test, releases):
    """A machine beside a store with these releases: the files of each by its tag. `None` answers nothing."""
    machine = Machine(test)
    machine.program("gh", STORE_GH)
    machine.program("sleep", ":")
    machine.program("jq", f'exec "{shutil.which("jq")}" "$@"')
    for tag, files in (releases or {}).items():
        folder = machine.folder / "releases" / tag
        folder.mkdir(parents=True)
        for name, content in files.items():
            (folder / name).write_text(content)
    return machine


def check_how_the_store_reads_its_list(test):
    """In the store's repository the next list begins with the one that is out. One that could not be read, or
    that is gone, must not pass for none, or the next would lack every version that only it names."""
    publish = load(ROOT / "infra/extensions-registry/.github/workflows/publish.yml")
    tools = {"tools": {"glint-store-linux-x86_64": "the program"}}
    for job_id, job in publish["jobs"].items():
        step = job["steps"][index(job["steps"], "--pattern index.json")]
        for what, releases, passes, says in [
            ("a list", {**tools, "index": {"index.json": "the list"}}, True, ""),
            ("none yet", tools, True, "No index yet: this is the first."),
            ("one that never came out", {**tools, "index": {".draft": ""}}, True, "No index yet: this is the first."),
            ("one without its file", {**tools, "index": {}}, False, 'README.md, "If a run fails"'),
            ("no answer", None, False, ""),
        ]:
            with test.subTest(job=job_id, there=what):
                machine = the_store(test, releases)
                run = machine.run(step, GITHUB_REPOSITORY="glinthq/extensions")
                said = run.stdout + run.stderr
                test.assertEqual(run.returncode == 0, passes, said)
                test.assertIn(says, said)
                test.assertEqual(machine.lines("published/index.json"), ["the list"] if what == "a list" else [])


def check_how_the_store_uploads(test):
    """A version is published once, also when a run before this one was cut off, and the list gets there."""
    job = load(ROOT / "infra/extensions-registry/.github/workflows/publish.yml")["jobs"]["publish"]
    archive, tag = "ruff-1.0.0.tar.gz", "ruff-1.0.0"
    step = job["steps"][index(job["steps"], "gh release upload \"$tag\"")]
    for what, there, passes in [
        ("nothing", {}, True),
        ("a draft without its file", {tag: {".draft": ""}}, True),
        ("a draft with it", {tag: {".draft": "", archive: "ruff"}}, True),
        ("the same", {tag: {archive: "ruff"}}, True),
        ("another one", {tag: {archive: "other bytes"}}, False),
    ]:
        with test.subTest(there=what):
            machine = the_store(test, {**there, "tools": {}})
            (machine.folder / "dist").mkdir()
            (machine.folder / "dist" / archive).write_text("ruff")
            run = machine.run(step)
            test.assertEqual(run.returncode == 0, passes, run.stdout + run.stderr)
            files = {file.name: file.read_text() for file in (machine.folder / "releases" / tag).iterdir()}
            test.assertEqual(files, {archive: "ruff" if passes else "other bytes"})

    step = job["steps"][index(job["steps"], "gh release upload index")]
    last = {"index": {"index.json": "the last"}}
    for there, broken, passes in [({}, 0, True), ({}, 2, True), ({}, 9, False), (last, 0, True), (last, 2, True), (last, 9, False)]:
        with test.subTest(there=there, broken=broken):
            machine = the_store(test, {**there, "tools": {}})
            (machine.folder / "index.json").write_text("the next")
            (machine.folder / "broken").write_text("once\n" * broken)
            run = machine.run(step)
            said = run.stdout + run.stderr
            test.assertEqual(run.returncode == 0, passes, said)
            test.assertEqual(machine.lines("releases/index/index.json"), ["the next"] if passes else [])
            # A release that everyone sees has its file, or had one before.
            test.assertEqual((machine.folder / "releases/index/.draft").exists(), not passes and not there)
            test.assertEqual('README.md, "If a run fails"' in said, not passes, said)


def check_the_stores_previews(test):
    """The job after the index: the colors and the pictures that the site shows of themes and icon packs. It
    reads other people's archives, so it has no secret, and whatever happens in it the index stays."""
    workflow = load(ROOT / "infra/extensions-registry/.github/workflows/publish.yml")
    job, publish = workflow["jobs"]["previews"], workflow["jobs"]["publish"]
    test.assertNotIn("environment", job)
    test.assertNotIn("secrets.", json.dumps(job))
    test.assertEqual(job["permissions"], {"contents": "write"})
    token = {"GH_TOKEN": "${{ github.token }}", "GH_REPO": "${{ github.repository }}"}
    for step in job["steps"]:
        # Nothing is checked out, so `gh` is told the repository; and no other step sees the token.
        test.assertNotIn("uses", step)
        test.assertEqual({name: step.get("env", {}).get(name) for name in token},
                         token if "gh " in step["run"] else dict.fromkeys(token), step["name"])

    # It runs when the index is out, also when `publish` ended red after that, and only then.
    upload = publish["steps"][index(publish["steps"], "gh release upload index")]
    test.assertEqual(publish["outputs"], {"index": "${{ steps.%s.outcome }}" % upload["id"]})
    for outcome, fails, runs in [("success", None, True), ("success", "publish", True), ("failure", "publish", False),
                                 ("skipped", "publish", False), (None, "code", False)]:
        for event in (PUSH, SCHEDULE, DISPATCH):
            run = {**event, "needs.publish.outputs.index": outcome}
            test.assertEqual("previews" in jobs_that_run(workflow, run, fails), runs, (outcome, fails))

    names = ["The program", "The index published now", "Fetch the archives", "Make the file", "Upload the file"]
    test.assertEqual([step["name"] for step in job["steps"]], [*names, "What has no picture"])
    good = 'echo "the next" >"$RUNNER_TEMP/previews.json"'
    bad = f"{good}; echo 'icons-two-1.0.0.tar.gz: a broken icon' >&2; exit 1"
    for what, lost, make, broken, file, passes, says in [
        ("all goes well", "", good, 0, "the next", True, ""),
        ("archives come at the third try", "try-1 try-2", good, 0, "the next", True, ""),
        ("one never comes", "icons-two", good, 0, "the last", False, "icons-two-1.0.0.tar.gz did not come"),
        ("one pack cannot be drawn", "", bad, 0, "the next", False, "icons-two-1.0.0.tar.gz: a broken icon"),
        ("no file is made", "", "echo no >&2; exit 1", 0, "the last", False, "no"),
        ("the upload breaks off twice", "", bad, 2, "the next", False, "a broken icon"),
        ("the upload never ends", "", good, 9, None, False, "run this workflow again"),
        ("another program is there", "", good, 0, "the last", False, "FAILED"),
    ]:
        with test.subTest(what):
            program = f"""#!/bin/sh
                case $1 in
                  list) [ "$(cat "$3")" = "the index" ] && printf 'icons-two-1.0.0.tar.gz\\ntheme-one-1.2.0.tar.gz\\n' ;;
                  make) [ "$(cat "$RUNNER_TEMP"/archives/* | sort)" = "$(printf '%s\\n' \\
                    https://github.com/glinthq/extensions/releases/download/icons-two-1.0.0/icons-two-1.0.0.tar.gz \\
                    https://github.com/glinthq/extensions/releases/download/theme-one-1.2.0/theme-one-1.2.0.tar.gz)" ] || exit 9
                    {make} ;;
                esac"""
            pinned = hashlib.sha256(program.encode()).hexdigest()
            if what == "another program is there":
                program += "\n"
            machine = the_store(test, {"tools": {"glint-previews-linux-x86_64": program},
                                       "index": {"index.json": "the index", "previews.json": "the last"}})
            (machine.folder / "broken").write_text("once\n" * broken)
            # A Mac may have no `sha256sum`.
            machine.program("sha256sum", 'exec shasum -a 256 "$@"')
            # Writes the address it was asked for, and like curl it takes GitHub's "not found" for a file without
            # `--fail` and stops at the first address without `--location`. The tries of each file are counted.
            machine.program("curl", f"""
                fail= location=
                while [ $# -gt 1 ]; do
                  case $1 in --output) out=$2 ;; --fail) fail=yes ;; --location) location=yes ;; esac
                  shift
                done
                echo once >>"$out.tries"; try=$(wc -l <"$out.tries" | tr -d ' ')
                for lost in {lost}; do
                  case "$1 try-$try" in *$lost*) [ "$fail" ] && exit 22; set -- "Not Found" ;; esac
                done
                rm "$out.tries"; [ "$location" ] || set -- ""
                echo "$1" >"$out" """)
            said, passed, outputs = "", True, {"steps.make.outputs.failed": ""}
            for step in job["steps"]:
                if not holds(step.get("if"), {**PUSH, **outputs}, passed):
                    continue
                run = machine.run(step, GITHUB_REPOSITORY="glinthq/extensions", GLINT_PREVIEWS_SHA256=pinned)
                said += run.stdout + run.stderr
                passed = passed and run.returncode == 0
                if "failed=true" in machine.lines("GITHUB_OUTPUT"):
                    outputs = {"steps.make.outputs.failed": "true"}
            test.assertEqual(passed, passes, said)
            test.assertIn(says, said)
            test.assertEqual(machine.lines("releases/index/previews.json"), [file] if file else [], said)
            test.assertEqual(machine.lines("releases/index/index.json"), ["the index"])
