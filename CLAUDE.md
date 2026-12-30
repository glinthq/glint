@AGENTS.md

# Claude Code in this repository

## Subagents (`.claude/agents/`)

- **`explorer`** (Haiku, read-only). Finds where and how something is done and answers with
  `file:line` references. Use it instead of reading many files in the main session.
- **`researcher`** (Sonnet, web and local crate sources). Researches one narrow question. A hook
  keeps its writes inside `docs/research/`, which git ignores.
- **`reviewer`** (Opus, read-only). Reviews a change with a clean context against its spec
  and the invariants in AGENTS.md. Brief it with the spec path and the diff base **only**:
  your reasoning in the brief makes it agree with you.
- **`ui-reviewer`** (Sonnet, read-only). Renders glint-shot or qa_ux scenes and judges them
  against docs/DESIGN.md and the spec. Use it for every change that alters what is drawn.

- **`critic`** (Sonnet, read-only). Tries to prove a finished change wrong through one lens:
  `correctness`, `invariants` or `owner`. Several run at once, in one message.
- **`judge`** (Opus, read-only). Gets the findings of the reviewer, the critics and `ui-reviewer`
  verbatim and rules on each with evidence: CONFIRMED, REJECTED or UNCLEAR. The author works only
  with confirmed findings.

What a subagent reports is a hypothesis. Check anything critical yourself. A session does not grade
its own work: the oracle and the judge say "done", not the author.

## Owner principles

`docs/harness/OWNER-PRINCIPLES.md` is the product owner's taste, compressed from their words in
DESIGN.md and commits: behave like VS Code, Cursor and Claude in Glint's look; nothing may
mislead; the shortest path; calm, exact UI; open to everything users have; remember choices; one
rule for every peer. Check specs and work against it; a concrete decision in DESIGN.md or a newer
quote wins. New lessons from the owner go there, through `/lesson`.

## Skills

- **`/research <topic>`** — fans the question out to `researcher`s in parallel, then
  synthesizes the answer.
- **`/spec <feature>`** — writes a spec with checkable acceptance criteria into `docs/specs/`, which
  git ignores. No code.
- **`/implement <spec>`** — the full cycle: tests → code → oracle → screenshots →
  review + critics → judge → progress. It is not called `/ship` because Claude Code has a
  built-in `/ship` (commit, push, open a pull request), and the two names clash.
- **`/lesson <what went wrong>`** — turns an agent's mistake into a better harness.
- **`/lplan <task>`** — agrees on what to build and how before a spec or code: numbered
  proposals with alternatives (`3b`) instead of questions. Agreed decisions go into the spec.

## Hooks (they run by themselves; do not work around them)

- **After every edit**, rustfmt formats the Rust file. A parse error comes back to you: fix
  it right away.
- **Before a shell command**, the guard blocks:
  - force-push;
  - a blanket `cargo update` or `cargo clean`;
  - `rm -rf` of the root;
  - reading `.env` or the release key;
  - `curl | sh`.

  It also asks the user before a push to main (a plain `git push` from a checkout on main
  included) and before a push of a tag, which starts the Release workflow. Choose another way or ask; do not rephrase
  the command to slip past it.
- **Before a write**, if this checkout has `.claude/scope.local`, a write inside the
  repository outside the listed paths is refused. `scripts/check.sh` checks the same for
  everything the branch changed since it left main, however it was written (a script
  included). A file you need outside the scope: ask the lead to widen it.
- **At the end of a turn** that changed code, `scripts/check.sh --changed` runs. Red sends you
  back to work. In a fresh worktree the first run builds GPUI, so it is slow. If another check
  is running in the same checkout, it waits for that one first.
- **At session start and after compaction**, the branch, the recent commits, the scope and the
  specs in progress are put in front of you.

## Parallel work

- **Each independent spec in its own worktree** (`claude -w <name>`), with
  `.claude/scope.local` naming the crate or crates it owns, for example:

  ```
  crates/glint-lsp/
  ```

- **One spec per session.** Each spec is built in its own session (in a Claude project, its own
  thread), even when the specs follow one another; `/implement` says how to hand over the next.
- **The lead checkout has no scope file.** It lands branches through pull requests, squash-merged
  (AGENTS.md, "Hard rules"), runs the full
  `scripts/check.sh` and owns `glint-theme`, the root `Cargo.toml` and `Cargo.lock`.
- **Agent teams** are experimental and off. If the user turns them on, use them for review
  and research, not for several writers in one checkout.

## Code graph (`/graphify`)

- One graph of the code per repository, in the main checkout's `graphify-out/` (git-ignored); worktrees ask the
  same one. Ask it through `.claude/graph`: `query "<question>"`, `explain "<symbol>"`, `path "A" "B"`, `status`.
  Cheaper than reading many files for "where is X", "what calls Y", "what does this touch"; it answers with
  `path:line`, which you then check in the code.
- It stays fresh by itself: at session start, if the graph is older than the last commit, it is rebuilt in the
  background (code only, no LLM, one rebuild at a time). Uncommitted work and a worktree's own branch are not in
  it.
- `explorer` starts with the graph (it may run `.claude/graph` and nothing else in the shell); `reviewer`,
  `critic` and `judge` may use it to find callers of changed code.
- `/graphify` only when the user asks. The package is installed by the user, pinned:
  `uv tool install 'graphifyy==0.9.102'`. The skill installs nothing and runs no `install` subcommand.

## No toolchain on this machine

If `cargo` is missing, the rustfmt and oracle hooks skip themselves and say so. Then nothing was checked: say that,
never "green".
