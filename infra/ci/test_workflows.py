#!/usr/bin/env python3
"""The workflows of .github/workflows/, the action .github/actions/rust and .github/rulesets/.

    python3 infra/ci/test_workflows.py

`workflows.py` reads them: a job's and a step's `if:` are evaluated for each kind of run (a push, a
pull request from the repository or from a fork, "Run workflow", a tag). Shell steps run in temporary
folders against stand-in programs. Which paths deploy the site is in site/test/test_deploy.py.
"""

import json
import os
import re
import tomllib
import unittest

import workflows
from workflows import DISPATCH, FORK_PR, PR, PUSH, ROOT, TAG, index, steps_that_run, value

GITHUB = ROOT / ".github"
RUST_ACTION = "./.github/actions/rust"
# The tests' commands: nextest with the ci profile, then the doctests nextest skips.
NEXTEST = "cargo nextest run --workspace --locked --no-fail-fast --profile ci"
DOCTESTS = "cargo test --doc --workspace --locked --no-fail-fast"


def commands(job):
    return "\n".join(step.get("run", "") for step in job["steps"])


class Workflows(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.workflows = workflows.load_all()

    def test_every_workflow_is_safe_for_strangers(self):
        """Anyone may open a pull request, and it brings its own workflow files."""
        used = []
        for name, workflow in self.workflows.items():
            # `pull_request_target` would run a stranger's change with this repository's secrets.
            self.assertNotIn("pull_request_target", workflow["on"], name)
            self.assertEqual(workflow["permissions"], {"contents": "read"}, name)
            for job_id, job in workflow["jobs"].items():
                with self.subTest(workflow=name, job=job_id):
                    # A machine of our own would run what a stranger wrote. GitHub throws each of its
                    # machines away.
                    self.assertRegex(str(job["runs-on"]), r"^(ubuntu|windows|macos)-[\w.]+$")
                    # Without a limit of its own a job that hangs holds one for six hours.
                    self.assertLessEqual(job["timeout-minutes"], 180)
                    # A secret comes from an environment, whose rules say which branch or tag may use it.
                    secret = "secrets." in json.dumps(job)
                    self.assertEqual("environment" in job, secret)
                    if "pull_request" in workflow["on"]:
                        self.assertFalse(secret or "permissions" in job)
                    used += [step["uses"] for step in job["steps"] if "uses" in step]
            self.assertNotIn("secrets.", json.dumps(workflow.get("env", {})), name)
            workflows.check_that_no_stranger_writes_a_script(self, workflow)
        for action in sorted((GITHUB / "actions").glob("*/action.yml")):
            used += [step["uses"] for step in workflows.load(action)["runs"]["steps"] if "uses" in step]
        self.assertIn(RUST_ACTION, used)
        # Somebody else's action is pinned by its commit, which cannot change under us.
        for uses in set(used) - {RUST_ACTION}:
            self.assertRegex(uses, r"^actions/[\w-]+@v\d+$|^[\w./-]+@[0-9a-f]{40}$")

    def test_every_change_starts_the_checks_it_needs(self):
        ci, tools = self.workflows["ci.yml"], self.workflows["tools.yml"]
        ignored = ci["on"]["push"]["paths-ignore"]
        # What ci.yml leaves out and has tests is in tools.yml. Documents and the agents' harness have none.
        untested = ["**.md", "docs/**", ".claude/**"]
        covered = [path for path in ignored if path not in untested] + [".github/**"]
        for workflow, paths in [(ci, {"paths-ignore": ignored}), (tools, {"paths": covered})]:
            self.assertEqual(workflow["on"], {"push": {"branches": ["main"], **paths}, "pull_request": paths,
                                              "workflow_dispatch": None})
            for run in (PUSH, PR, FORK_PR, DISPATCH):
                self.assertEqual(workflows.jobs_that_run(workflow, run), set(workflow["jobs"]))
        # A new push replaces the same job's run for the same branch, and no other.
        jobs = [job for workflow in (ci, tools) for job in workflow["jobs"].values()]
        self.assertTrue(all(job["concurrency"]["cancel-in-progress"] is True for job in jobs))
        groups = [value(job["concurrency"]["group"], run) for job in jobs for run in (PUSH, PR, DISPATCH)]
        self.assertEqual(len(set(groups)), len(groups), groups)

    def test_every_title_and_every_commit_on_main_is_checked(self):
        commits = self.workflows["commits.yml"]
        # A title is what lands, so editing one is a reason to look again.
        self.assertEqual(commits["on"], {
            "push": {"branches": ["main"]},
            "pull_request": {"types": ["opened", "edited", "reopened", "synchronize"]}})
        for run, checks in [(PUSH, "commitlint.sh --landed"), (PR, "commitlint.sh --title"),
                            (FORK_PR, "commitlint.sh --title")]:
            self.assertEqual(workflows.jobs_that_run(commits, run), {"commitlint", "personal"})
            ran = steps_that_run(commits["jobs"]["commitlint"], run)
            order = [index(ran, step) for step in ("npm test --prefix infra/ci/commitlint", checks)]
            self.assertEqual(order, sorted(order))
        workflows.check_the_commit_messages(self, commits)

    def test_every_pull_request_is_searched_for_what_names_a_person(self):
        workflows.check_that_nobody_is_named(self, self.workflows["commits.yml"])

    def test_a_fork_deploys_nothing(self):
        """A fork that turns Actions on has runs of its own on its own main, and none of the secrets."""
        site = self.workflows["site.yml"]
        for run in (PUSH, DISPATCH):
            self.assertEqual(workflows.jobs_that_run(site, run), {"deploy"})
            self.assertEqual(workflows.jobs_that_run(site, {**run, "github.repository": "someone/glint"}), set())

    def test_the_steps_of_each_job(self):
        test = [RUST_ACTION, "cargo install cargo-nextest", "cargo test --workspace --locked --no-run",
                "CACHE_ON_FAILURE", NEXTEST, DOCTESTS, "actions/upload-artifact"]
        for name, job_id, run, steps in [
            ("ci.yml", "checks", PR, [
                RUST_ACTION,
                "cargo fmt --all --check",
                "cargo clippy --workspace --all-targets --locked -- -D warnings",
                "python3 infra/ci/test_string_errors.py",
                "python3 infra/ci/test_module_cycles.py",
                "python3 infra/ci/test_crate_sizes.py",
                "python3 infra/ci/test_clippy_policy.py",
                "python3 infra/ci/test_test_layout.py",
                "python3 infra/ci/test_release_features.py",
                "cargo shear --locked",
                "scripts/check.sh deny",
                "(cd tooling/lints && rustup toolchain install && cargo test --locked)\n"
                "cargo dylint --all -- --workspace --all-targets --locked"]),
            *[("ci.yml", job_id, PR, test) for job_id in ("linux", "windows", "macos")],
            ("tools.yml", "site", PR, ["scripts/check.sh site"]),
            ("tools.yml", "tools", PR, ["scripts/check.sh worker", "scripts/check.sh ci"]),
            # GitHub's runner has an older Inno Setup than the installer needs.
            ("release.yml", "windows", TAG, [
                "choco upgrade innosetup", "scripts/release-windows.ps1", "actions/upload-artifact"]),
            ("release.yml", "macos", TAG, ["scripts/release-macos.sh", "actions/upload-artifact"]),
            ("store-tool.yml", "linux", DISPATCH, [
                "cargo build --release --locked -p glint-extensions --bin glint-store", "actions/upload-artifact"]),
            ("store-tool.yml", "previews", DISPATCH, [
                "sudo apt-get install", "cargo build --release --locked -p glint-previews --bin glint-previews",
                "actions/upload-artifact"]),
        ]:
            with self.subTest(workflow=name, job=job_id):
                ran = steps_that_run(self.workflows[name]["jobs"][job_id], run)
                order = [index(ran, step) for step in steps]
                self.assertEqual(order, sorted(order))
        # One run shows all: the doctests and the report come after a failed test too, and not after a
        # run that stopped before the tests.
        report = tomllib.loads((ROOT / ".config" / "nextest.toml").read_text())["profile"]["ci"]["junit"]["path"]
        for job_id in ("linux", "windows", "macos"):
            job = self.workflows["ci.yml"]["jobs"][job_id]
            for fails, after in [("Test", ["Doctests", "Test report"]), ("Build the tests", [])]:
                names = [step.get("name") for step in steps_that_run(job, PR, fails)]
                self.assertEqual(names[names.index(fails) + 1:], after, job_id)
            self.assertEqual(job["steps"][-1]["with"]["path"], f"target/nextest/ci/{report}")

    def test_the_cache(self):
        action = workflows.load(GITHUB / "actions" / "rust" / "action.yml")["runs"]["steps"]
        vendored, key, cache = order = [index(action, text) for text in (
            "find vendor", "GITHUB_OUTPUT", "Swatinem/rust-cache")]
        self.assertEqual(order, sorted(order))
        for job_id in ("linux", "windows", "macos"):
            with self.subTest(job=job_id):
                steps = self.workflows["ci.yml"]["jobs"][job_id]["steps"]
                workflows.check_the_cache(self, action[vendored], action[key], action[cache]["with"],
                                          steps[index(steps, "CACHE_ON_FAILURE")])

    def test_who_releases_and_which_jobs_see_the_key(self):
        release = self.workflows["release.yml"]
        jobs = release["jobs"]
        self.assertEqual(release["on"], {"push": {"tags": ["v*"]}, "workflow_dispatch": None})
        workflows.check_the_start_of_a_release(self, jobs["prepare"])
        # Without the version and the key nothing is built, and without one of the builds nothing is signed.
        builds = {"linux", "windows", "macos"}
        self.assertEqual(workflows.jobs_that_run(release, TAG, fails="prepare"), {"prepare"})
        for build in builds:
            self.assertNotIn("publish", workflows.jobs_that_run(release, TAG, fails=build))
        for job_id, job in jobs.items():
            with self.subTest(job=job_id):
                if job_id in builds:
                    # `test_every_workflow_is_safe_for_strangers` lets a job with a secret have an environment.
                    self.assertNotIn("environment", job)
                    build = next(step for step in job["steps"] if "GLINT_RELEASE_UNSIGNED" in step.get("env", {}))
                    self.assertEqual(build["env"], {
                        "GLINT_RELEASE_UNSIGNED": "1", "GLINT_UPDATE_URL": "${{ vars.GLINT_UPDATE_URL }}",
                        "GLINT_UPDATE_PUBLIC_KEY": "${{ needs.prepare.outputs.public_key }}"})
                else:
                    self.assertEqual(job["environment"], "release")
                    self.assertEqual(set(re.findall(r"secrets\.(\w+)", json.dumps(job))), {"GLINT_RELEASE_KEY"})
                    index(job["steps"], "cargo build --release --locked -p glint-update --bin glint-release")
        # Nothing that the builds uploaded is made runnable or run beside the key.
        publish = commands(jobs["publish"])
        self.assertIn("infra/ci/sign-release.sh target/release/glint-release ", publish)
        self.assertNotRegex(publish, r"chmod|parts/[^ ]*glint-release")
        # A cache could carry a program that another run made, and what store-tool.yml builds is handed
        # the key that signs the extension store.
        self.assertEqual(self.workflows["store-tool.yml"]["on"], {"workflow_dispatch": None})
        for job in [*jobs.values(), *self.workflows["store-tool.yml"]["jobs"].values()]:
            self.assertEqual([step["uses"] for step in job["steps"]
                              if "cache" in step.get("uses", "") or step.get("uses") == RUST_ACTION], [])
        # Building them takes no secret and no right to write, so neither job has any.
        tool = self.workflows["store-tool.yml"]
        self.assertEqual(tool["permissions"], {"contents": "read"})
        self.assertNotRegex(json.dumps(tool), r"secrets|github\.token|GITHUB_TOKEN")
        for job in tool["jobs"].values():
            self.assertEqual({"environment", "permissions"} & set(job), set())
        # Nor is it built where the other program of the store, with all of GPUI under it, was.
        built = {job_id: re.findall(r"--bin (\S+)", commands(job))
                 for job_id, job in self.workflows["store-tool.yml"]["jobs"].items()}
        self.assertEqual(built, {"linux": ["glint-store"], "previews": ["glint-previews"]})

    def test_the_address_of_the_feed_is_checked_first(self):
        steps = self.workflows["release.yml"]["jobs"]["prepare"]["steps"]
        step = next(step for step in steps if "vars.GLINT_UPDATE_URL" in json.dumps(step.get("env", {})))
        for url, passes in [("https://dl.example.com/x/latest.json", True), ("", False),
                            ("http://a.b/latest.json", False), ("https://a.b/other.json", False),
                            ("https://a.b/x y/latest.json", False)]:
            with self.subTest(url=url):
                run = workflows.Machine(self).run(step, UPDATE_URL=url)
                self.assertEqual((run.returncode == 0, "::error::" in run.stdout), (passes, not passes), run.stderr)

    def test_linux_builds_in_ubuntu_22_04_with_no_network(self):
        """The Linux job's build step, run against a stand-in docker that writes down what it was
        given, a line for each argument."""
        steps = self.workflows["release.yml"]["jobs"]["linux"]["steps"]
        _, image, build, _, _ = order = [index(steps, text) for text in (
            "cargo fetch --locked", "docker build", "docker run", "GLIBC_2.35", "actions/upload-artifact")]
        self.assertEqual(order, sorted(order))
        dockerfile = re.search(r"--file (\S+)", steps[image]["run"])[1]
        self.assertRegex((ROOT / dockerfile).read_text(), r"(?m)^FROM ubuntu:22\.04$")
        machine = workflows.Machine(self)
        machine.program("docker", 'printf "%s\\n" "$@" >given')
        run = machine.run(steps[build])
        self.assertEqual(run.returncode, 0, run.stderr)
        given = machine.lines("given")
        self.assertEqual(given[-2:], ["glint-linux-release", "scripts/release-linux.sh"])
        pairs = list(zip(given, given[1:]))
        for pair in [("--network", "none"), ("--cap-drop", "ALL"), ("--security-opt", "no-new-privileges"),
                     ("--user", f"{os.getuid()}:{os.getgid()}"), ("--workdir", "/glint")]:
            self.assertIn(pair, pairs)
        # What the step sets reaches the script, and the machine's own HOME does not.
        passed = {text for option, text in pairs if option == "--env"}
        self.assertLessEqual({*steps[build]["env"], "GLINT_DIST", "HOME=/build-home"}, passed)

    def test_the_deploy_of_the_site(self):
        workflows.check_the_deploy_of_the_site(self, self.workflows["site.yml"])

    def test_how_the_store_reads_its_list(self):
        workflows.check_how_the_store_reads_its_list(self)

    def test_how_the_store_uploads(self):
        workflows.check_how_the_store_uploads(self)

    def test_the_stores_previews(self):
        workflows.check_the_stores_previews(self)

    def test_the_rulesets(self):
        """What docs/OPEN-SOURCE.md promises about `main`, tags and branches, here and in the store's repository."""
        owner = [{"actor_id": 348170372, "actor_type": "User", "bypass_mode": "always"}]
        # An old checkout of the owner's is what these two have to stop. A signature may not be asked for on main:
        # GitHub would refuse to merge a stranger's pull request whose own commits have none.
        history = ("main-history", "branch", "~DEFAULT_BRANCH", [], {"deletion", "non_fast_forward"}, [])
        signed = ("signed-branches", "branch", "~ALL", ["refs/heads/main"], {"required_signatures"}, [])
        glint = [("main", "branch", "~DEFAULT_BRANCH", [], {"update"}, owner), history,
                 ("release-tags", "tag", "refs/tags/v*", [], {"creation", "update", "deletion"}, owner), signed]
        # The store's workflows write to its main, and GitHub takes no ruleset that excepts them.
        store = ROOT / "infra/extensions-registry/.github"
        for github, expected in ((GITHUB, glint), (store, [history, signed])):
            self.assertEqual(sorted(file.stem for file in (github / "rulesets").iterdir()), [name for name, *_ in expected])
        for github, (name, target, include, exclude, rules, passes) in [*((GITHUB, one) for one in glint), (store, history), (store, signed)]:
            with self.subTest(ruleset=name, of=github):
                ruleset = json.loads((github / "rulesets" / f"{name}.json").read_text())
                self.assertEqual((ruleset["enforcement"], ruleset["target"]), ("active", target))
                self.assertEqual(ruleset["conditions"]["ref_name"], {"include": [include], "exclude": exclude})
                self.assertEqual({rule["type"] for rule in ruleset["rules"]}, rules)
                self.assertEqual(ruleset["bypass_actors"], passes)


if __name__ == "__main__":
    unittest.main()
