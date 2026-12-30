// What scripts/commitlint.sh lets through, each case with the real commitlint:
//   npm ci --prefix infra/ci/commitlint && npm test --prefix infra/ci/commitlint
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync } from "node:fs";
import { symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { after, describe, it } from "node:test";

const HERE = import.meta.dirname;
const ROOT = resolve(HERE, "../../..");
// An npm that installs nothing: the repositories below share this folder's node_modules through a link, and
// the real one empties a folder before it fills it.
const STAND_IN = mkdtempSync(join(tmpdir(), "glint-commitlint-npm-"));
writeFileSync(join(STAND_IN, "npm"), '#!/bin/sh\necho "npm $*" >&2\nexit 1\n', { mode: 0o755 });
after(() => rmSync(STAND_IN, { recursive: true }));
// Of the machine's own git nothing counts here: no other hooks, no signing.
const ENV = {
  ...process.env,
  PATH: STAND_IN + delimiter + process.env.PATH,
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_AUTHOR_NAME: "tester",
  GIT_AUTHOR_EMAIL: "tester@example.com",
  GIT_COMMITTER_NAME: "tester",
  GIT_COMMITTER_EMAIL: "tester@example.com",
};
delete ENV.GLINT_COMMITLINT;

/** Whether `program` went well, and all it said. */
function run(cwd, program, args, env = {}) {
  return new Promise((done, fail) => {
    execFile(program, args, { cwd, env: { ...ENV, ...env } }, (error, stdout, stderr) => {
      if (error && typeof error.code !== "number") fail(error);
      else done({ passed: !error, said: stdout + stderr });
    });
  });
}

/** A folder of the test's own. */
function folder(t) {
  const path = mkdtempSync(join(tmpdir(), "glint-commitlint-"));
  t.after(() => rmSync(path, { recursive: true, force: true }));
  return path;
}

/** A new repository that has the script. `git` and `script` run there, `commit` takes a message. */
async function clone(t) {
  const path = folder(t);
  const tool = join(path, "infra/ci/commitlint");
  mkdirSync(tool, { recursive: true });
  cpSync(join(ROOT, "scripts/commitlint.sh"), join(path, "scripts/commitlint.sh"));
  for (const name of ["package.json", "package-lock.json", "commitlint.config.mjs"]) {
    cpSync(join(HERE, name), join(tool, name), { preserveTimestamps: true });
  }
  symlinkSync(join(HERE, "node_modules"), join(tool, "node_modules"));
  const git = (args, env) => run(path, "git", args, env);
  const script = (args, env) => run(path, "scripts/commitlint.sh", args, env);
  const commit = (message, env) => git(["commit", "--quiet", "--allow-empty", "--message", message], env);
  const head = async () => (await git(["rev-parse", "HEAD"])).said.trim();
  await git(["init", "--quiet", "--initial-branch=main"]);
  return { path, tool, git, script, commit, head };
}

/** `programs` in a folder that comes first on the PATH; with `alone` there is nothing but them and what
 *  the script and the hook need of the system. */
function programs(t, scripts, alone = false) {
  const bin = folder(t);
  for (const [name, text] of Object.entries(scripts)) {
    writeFileSync(join(bin, name), `#!/bin/sh\n${text}\n`, { mode: 0o755 });
  }
  if (!alone) return { PATH: bin + delimiter + ENV.PATH };
  for (const name of ["bash", "dirname", "git", "sh"]) {
    const found = ENV.PATH.split(delimiter).find((place) => existsSync(join(place, name)));
    symlinkSync(join(found, name), join(bin, name));
  }
  return { PATH: bin };
}

describe("a pull request's title", { concurrency: true }, () => {
  const title = (text) => run(ROOT, "scripts/commitlint.sh", ["--title", text]);

  for (const text of [
    "feat(lsp): references and rename",
    "fix: paths on Windows",
    "chore(release): 0.12.0",
    "feat(settings)!: panel keys have new names",
    'Revert "feat(lsp): references and rename"',
    `docs: ${"a".repeat(86)}`,
  ]) {
    it(`passes: ${text.slice(0, 50)}`, async () => {
      const { passed, said } = await title(text);
      assert.ok(passed, said);
    });
  }

  for (const [text, rule] of [
    ["Language servers: references and rename", "type-empty"],
    ["feature: references and rename", "type-enum"],
    ["feat(lsp): References and rename", "subject-case"],
    ["feat(lsp): references and rename.", "subject-full-stop"],
    ["feat(lsp):", "subject-empty"],
    ["Merge the two dialogs into one", "type-empty"],
    ["Lessons: keep a lesson", "type-enum"],
    ['Revert "the dialogs" and draw them anew', "type-empty"],
    ["fixup! feat(lsp): references and rename", "type-empty"],
    // 93 characters, and with GitHub's " (#1234)" more than a subject may have.
    [`docs: ${"a".repeat(87)}`, "header-max-length"],
  ]) {
    it(`is refused: ${text.slice(0, 50)}`, async () => {
      const { passed, said } = await title(text);
      assert.ok(!passed && said.includes(`[${rule}]`), said);
    });
  }
});

describe("a message of a branch", { concurrency: true }, () => {
  const LINK = "https://claude.ai/code/1";
  const revert = 'Revert "feat(chat): drafts"';

  for (const [message, rule] of [
    ["feat(chat): a draft outlives a restart\n\nThe draft is kept beside the chat."],
    ["Chat: a draft outlives a restart", "type-enum"],
    [`docs: how to build\n\n${"a long line ".repeat(12)}`],
    ["docs: licences\n\nGenerated by scripts/third-party-licenses.sh."],
    ["fix(editor): brackets\n\nMade with the cursor at the end of a line, a pair stays a pair."],
    ["fix(chat): the draft stays\n\nSigned-off-by: Mona <mona@example.com>"],
    // What nobody worded.
    ["Initial commit"],
    [`${revert}\n\nThis reverts commit 1f2e3d.`],
    ['Reapply "feat(chat): drafts"\n\nThis reverts commit 4c5b6a.'],
    ["Merge branch 'main' into drafts"],
    ["fixup! feat(chat): drafts"],
    ["squash! feat(chat): drafts"],
    ["amend! feat(chat): drafts"],
    ["Lessons: keep a lesson"],
    ["Lessons: skip a lesson"],
    // Nobody is credited, whoever it is and whatever the subject.
    ["fix(chat): the draft stays\n\nCo-Authored-By: Claude <noreply@anthropic.com>", "no-credits"],
    ["fix(chat): the draft stays\n\nCo-authored-by: Mona <mona@example.com>", "no-credits"],
    ["fix(chat): the draft stays\n\nClaude-Session: session_1", "no-credits"],
    ["fix(chat): the draft stays\n\nAmp-Thread-ID: T-1", "no-credits"],
    [`fix(chat): the draft stays\n\nAs said in ${LINK}`, "no-credits"],
    ["fix(chat): the draft stays\n\nhttps://app.devin.ai/sessions/1", "no-credits"],
    ["fix(chat): the draft stays\n\nGenerated using GitHub Copilot", "no-credits"],
    ["fix(chat): the draft stays\n\nCo-authored by Claude", "no-credits"],
    ["fix(chat): the draft stays\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)", "no-credits"],
    ["fix(chat): the draft stays\n\nGenerated-by: Codex", "no-credits"],
    ["fix(chat): the draft stays\n\nMade-with: Cursor", "no-credits"],
    ["fix(chat): the draft stays\n\nAssisted-by: Gemini CLI", "no-credits"],
    ["fix(chat): the draft stays\n\nAgent-Logs-Url: https://example.com/sessions/1", "no-credits"],
    ["Initial commit\n\nCo-authored-by: Mona <mona@example.com>", "no-credits"],
    [`${revert}\n\nThis reverts commit 1f2e3d.\n\nCo-Authored-By: Claude <noreply@anthropic.com>`, "no-credits"],
    ["Merge branch 'main' into drafts\n\nMade-with: Cursor", "no-credits"],
    ["fixup! feat(chat): drafts\n\nCo-Authored-By: Claude <noreply@anthropic.com>", "no-credits"],
  ]) {
    it(`${rule ? "is refused" : "passes"}: ${message.replaceAll("\n\n", " / ").slice(0, 90)}`, async (t) => {
      const file = join(folder(t), "MESSAGE");
      writeFileSync(file, `${message}\n`);
      const { passed, said } = await run(ROOT, "scripts/commitlint.sh", ["--edit", file]);
      assert.equal(passed, !rule, said);
      // The rule that refuses it is the only one: nothing else is wrong with the message.
      if (rule === "no-credits") assert.ok(said.includes("[no-credits]") && said.includes("found 1 problems"), said);
      else if (rule) assert.ok(said.includes(`[${rule}]`), said);
      assert.ok(!said.includes("was not checked"), said);
    });
  }
});

describe("the hook", { concurrency: true }, () => {
  it("checks a message before its commit is made, in every worktree", async (t) => {
    const { path, git, script, commit, head } = await clone(t);
    const installed = await script(["--install"]);
    assert.ok(installed.passed, installed.said);
    assert.ok((await commit("Initial commit")).passed);
    const first = await head();
    assert.ok(!(await commit("No type")).passed);
    assert.equal(await head(), first);
    // Another time does no harm.
    assert.ok((await script(["--install"])).passed);

    await git(["add", "infra", "scripts", ":!infra/ci/commitlint/node_modules"]);
    assert.ok((await commit("ci: the script")).passed);
    const other = join(folder(t), "a worktree");
    await git(["worktree", "add", "--quiet", "-b", "other", other]);
    symlinkSync(join(HERE, "node_modules"), join(other, "infra/ci/commitlint/node_modules"));
    utimesSync(join(other, "infra/ci/commitlint/package-lock.json"), 0, 0);
    const made = (message) => run(other, "git", ["commit", "--quiet", "--allow-empty", "--message", message]);
    assert.ok(!(await made("No type")).passed);
    assert.ok((await made("docs: another line")).passed);

    // What git words by itself passes, and so does a branch from before the script.
    await commit("docs: a line");
    const merge = await git(["merge", "--no-ff", "--no-edit", "other"]);
    assert.ok(merge.passed, merge.said);
    rmSync(join(path, "scripts"), { recursive: true });
    assert.ok((await commit("No type")).passed);
  });

  it("reads what a person types above git's notes and the diff", async (t) => {
    const { path, git, script, head } = await clone(t);
    await script(["--install"]);
    const typed = (subject, ...settings) => {
      const editor = `sh -c 'printf "%s\\n" "${subject}" "$(cat "$1")" >"$1"' -`;
      return git([...settings, "commit", "--quiet", "--verbose"], { GIT_EDITOR: editor });
    };
    writeFileSync(join(path, "NOTES.md"), "A session is https://claude.ai/code/1\n");
    await git(["add", "NOTES.md"]);
    for (const [subject, ...settings] of [["Initial commit"], ["docs: notes", "-c", "core.commentChar=;"]]) {
      const { passed, said } = await typed(subject, ...settings);
      assert.ok(passed, said);
      assert.equal((await git(["log", "-1", "--format=%B"])).said.trim(), subject);
      writeFileSync(join(path, "NOTES.md"), "Another is https://claude.ai/code/2\n");
      await git(["add", "NOTES.md"]);
    }
    const last = await head();
    assert.ok(!(await typed("Notes")).passed);
    assert.equal(await head(), last);
  });

  it("is installed among this clone's own hooks, and beside nobody else's", async (t) => {
    const { path, git, script, commit } = await clone(t);
    const hook = join(path, ".git/hooks/commit-msg");
    // From a folder of the repository git would run what a stranger's branch brings.
    await git(["config", "core.hooksPath", "hooks"]);
    assert.ok(!(await script(["--install"])).passed);
    await git(["config", "--unset", "core.hooksPath"]);
    assert.ok(!existsSync(hook) && !existsSync(join(path, "hooks")));

    mkdirSync(dirname(hook), { recursive: true });
    writeFileSync(hook, "#!/bin/sh\nexit 0\n", { mode: 0o755 });
    const refused = await script(["--install"]);
    assert.ok(!refused.passed, refused.said);
    assert.equal(readFileSync(hook, "utf8"), "#!/bin/sh\nexit 0\n");
    // The line it asks for does the work in a hook of one's own, which another --install leaves alone.
    const [line] = refused.said.split("\n").filter((said) => said.includes("--edit"));
    const own = `#!/bin/sh\n${line}\ntouch passed\n`;
    writeFileSync(hook, own);
    assert.ok(!(await script(["--install"])).passed);
    assert.equal(readFileSync(hook, "utf8"), own);
    assert.ok(!(await commit("No type")).passed && !existsSync(join(path, "passed")));
    assert.ok((await commit("docs: a line")).passed && existsSync(join(path, "passed")));
    renameSync(join(path, "scripts"), join(path, "before"));
    assert.ok((await commit("No type, and no script yet")).passed);
    renameSync(join(path, "before"), join(path, "scripts"));
    rmSync(hook);
    assert.ok((await script(["--install"])).passed);
    assert.ok(existsSync(hook));
    assert.ok(!(await git(["config", "core.hooksPath"])).passed);
  });

  it("stands in nobody's way where commitlint cannot run, and a title is not passed there", async (t) => {
    for (const [name, env, installed, says] of [
      ["no Node.js", programs(t, {}, true), true, "nodejs.org"],
      ["no network", {}, false, "could not install"],
      ["an old Node.js", programs(t, { node: '[ "$1" = --version ] && echo v18 && exit; exit 1' }), true, "v18"],
      ["an install of older versions", {}, "older", "could not install"],
    ]) {
      const { tool, script, commit } = await clone(t);
      assert.ok((await script(["--install"])).passed);
      if (!installed) rmSync(join(tool, "node_modules"));
      if (installed === "older") utimesSync(join(tool, "package-lock.json"), new Date(), new Date(Date.now() + 60_000));
      const made = await commit("No type", env);
      assert.ok(made.passed && made.said.includes("was not checked") && made.said.includes(says), `${name}\n${made.said}`);
      const title = await script(["--title", "feat: a title"], env);
      assert.ok(!title.passed && title.said.includes(says), `${name}\n${title.said}`);
    }
  });
});

describe("commits that are made", { concurrency: true }, () => {
  it("land on main one by one, and each is checked", async (t) => {
    const { script, commit, head } = await clone(t);
    const landed = async (from) => script(["--landed", from, await head()]);
    await commit("Initial commit");
    let last = await head();
    assert.ok((await landed("0".repeat(40))).passed);
    await commit("feat(lsp): references and rename (#7)\n\nWhat the task did.");
    await commit('Revert "feat(lsp): references and rename (#7)" (#8)');
    const good = await landed(last);
    assert.ok(good.passed, good.said);
    await commit("feat(git): blame (#8)\n\nCo-authored-by: Claude <noreply@anthropic.com>");
    await commit("feat(git): a file's history (#9)");
    const bad = await landed(last);
    assert.ok(!bad.passed && bad.said.includes("[no-credits]"), bad.said);
    // On a branch nobody words these; on main nobody should have left them.
    for (const message of ["fixup! feat(git): a file's history (#9)", "Merge branch 'main' into drafts"]) {
      last = await head();
      await commit(message);
      assert.ok(!(await landed(last)).passed, message);
    }
  });

  it("on a branch are checked from where it left main", async (t) => {
    const { git, script, commit } = await clone(t);
    await commit("No type, but on main already");
    await git(["update-ref", "refs/remotes/origin/main", "HEAD"]);
    await commit("docs: a line");
    await commit("fixup! docs: a line");
    const good = await script([]);
    assert.ok(good.passed, good.said);
    await commit("No type");
    await commit("docs: another line");
    const bad = await script([]);
    assert.ok(!bad.passed && bad.said.includes("[type-empty]"), bad.said);
  });
});
