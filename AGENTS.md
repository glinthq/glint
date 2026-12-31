# Glint — notes for coding agents

Glint is a native code editor in Rust on GPUI (see README.md). This file is the short
version; the working agreement is in **docs/ARCHITECTURE.md**. Read its sections before
writing code:

- "Crates and layering" and "Crate contracts" — what each crate may depend on and provide;
- "How agents work in this repository" — one agent owns one crate, build only your crate;
- "GPUI facts that save hours" — the GPUI version on disk is the ground truth, not the internet.

Visual and UX rules: **docs/DESIGN.md** and `docs/design/mockups/*.dc.html`. Releases:
**docs/RELEASING.md**.

## Commands

| What | Command |
|---|---|
| The oracle: what CI runs (fmt, clippy -D warnings, all tests through cargo-nextest and the doctests, site, worker) | `scripts/check.sh` |
| Only the crates and parts changed since the last green check, committed or not (tests also of the crates that depend on them) | `scripts/check.sh --changed` |
| One crate while working | `cargo nextest run -p <crate>` (one file: `-E 'test(/^<file>::/)'`), `cargo clippy -p <crate> --all-targets` |
| Install the test runner the oracle and CI use (the tests need it) | `cargo install cargo-nextest --version 0.9.154 --locked` |
| UI screenshots, headless (macOS; Linux with a Vulkan driver, Mesa's software one is enough) | `cargo run -p glint-shot -- <dir> [scene-prefix]` |
| Workspace-level UI scenes | `QA_SANDBOX=<dir> cargo run -p glint-app --example qa_ux -- <out> [filter]` |
| Speed, apart from the tests (hyperfine on the PATH): run, save, compare | `cargo perf-test -p <crate> [-- --json=<name>]`, `cargo perf-compare <new> <old>` |
| Feed broken input to a format Glint reads (cargo-fuzz): one target; build all | `fuzz/run.sh <target> [seconds]`; `scripts/check.sh fuzz` |
| Site tests | `python3 site/test/test_site.py` |
| Commit messages: this branch's, a pull request's title, each before its commit is made (once in a clone) | `scripts/commitlint.sh`, `--title "<title>"`, `--install` |
| Free disk: build output nothing used for 3 days, in every checkout | `scripts/sweep-target.sh` (`--dry-run`, `--days N`, `--max-gb N`) |
| The same on a Mac by itself, every 3 hours, and down to 6 hours old while `target/` is over 50 GB | `scripts/install-sweep-agent.sh` (`--uninstall`) |

## Invariants

These are checked in review. Several are also enforced by tools.

- UI-independent crates never depend on GPUI. Which crates those are: docs/ARCHITECTURE.md,
  "Crates and layering" (the one list); `deny.toml` enforces it (`scripts/check.sh deny`).
- New library code returns typed errors with their sources and paths or ids (ARCHITECTURE.md, "Errors").
- Everything a user can do is a command with a stable id. Every behavior is a settings key.
- A new palette command, menu item or string marked with `tr!` comes with its Russian in the same
  change; the failing test names the table in `crates/glint-l10n/src/ru/`.
- What differs between macOS, Windows and Linux is a value (`glint_platform::Platform`).
  `cfg` is only for calls into a system's own API.
- A number goes to a narrower type through `glint_platform::num::saturate` or `try_from`, not `as`;
  an `as` whose range is proven keeps `#[allow]` with the reason on the line above. A UI-independent
  crate has no `unwrap()` or `expect()` outside tests (its root says
  `#![warn(clippy::unwrap_used, clippy::expect_used)]`). A module's file is `name.rs`, never
  `name/mod.rs`. Clippy and `infra/ci/test_clippy_policy.py` check all three.
- Programs start through `glint_platform::process::Spawn`. `clippy.toml` forbids
  `std::process::Command::{spawn, output, status}`.
- Dependency versions are pinned on purpose. No blanket `cargo update`; `vendor/` is patched
  GPUI (see vendor/README.md).
- `glint-theme` is owned by the lead. Zed's editor crates are GPL: read them for ideas, never
  copy them.
- `unsafe` is only for calls into a system's own API or a C library, in the smallest block, with a
  `// SAFETY:` comment that says which invariant holds and why. Clippy's
  `undocumented_unsafe_blocks` refuses a block without one on the platforms clippy runs on (macOS
  locally, Linux in CI); Windows-only blocks are checked in review. A crate with no unsafe says
  `#![forbid(unsafe_code)]` in its root (`infra/ci/test_clippy_policy.py`).
- No tokio. Background work runs on the GPUI executor (UI crates) or on std threads with channels
  (UI-independent crates). `deny.toml` bans it, with advisories, licences and sources.

## How work gets done

1. **Spec first for anything non-trivial.** A spec lists acceptance criteria, and each criterion
   names the test or command that checks it. Specs (`docs/specs/NNN-<slug>.md`) and research notes
   (`docs/research/`) are a checkout's own files: git ignores both folders, so the criteria of a
   change also go into its issue or pull request.
2. **Test first.** Write the test for a criterion, see it fail for the right reason, then
   write the code. A layered or concurrent structure also gets a random test against a plain
   model (docs/ARCHITECTURE.md, "Random tests").
3. **Done means** all of the following, not before:
   - `scripts/check.sh --changed` is green, and `scripts/check.sh` is green before a merge;
   - every criterion is covered;
   - no `unwrap()` or panic on a path a user can reach;
   - public API is documented;
   - for UI changes, glint-shot screenshots have been looked at in dark and light, and in
     `win-`/`linux-` scenes when the change touches the platform;
   - a clean-context review and attack (`reviewer`, `critic`s) left no blocker that `judge` confirmed.
4. **One writer per task.** Searching, reading, reviewing and research can run in parallel.
   Parallel writing happens only in separate worktrees with separate crates. A worktree that
   owns one crate says so in `.claude/scope.local`, and a hook keeps its writes there.
5. **State lives in files.** A spec's Status and Progress sections say where a task stands,
   and git says what changed. A long task updates its spec's Progress before stopping.
6. **A repeatable mistake is a harness bug.** Record it in `docs/harness/LESSONS.md` and turn
   it into a test, a check, a hook or a line here.

## Hard rules

- No force-push. Push to main, tags and releases only when the user asks.
- A task's branch lands on main only through a pull request, squash-merged; never `git merge` it
  into main locally. When the owner asks to merge a task, in any language, open or update the task's
  pull request and squash-merge it with a message of your own:
  `gh pr merge <n> --squash --subject "<title> (#<n>)" --body "<what it did>"`. GitHub's own message
  lists everyone who committed as a co-author.
- A push to main that changes what the site's build reads deploys tryglint.dev
  (`.github/workflows/site.yml`).
- Never read `.env` files, the release key or the store key (`~/.config/glint-release/`; `store.key`
  there signs the extension store's index).
- Ask before touching `vendor/`, `.github/workflows/`, `crates/glint-theme/`,
  `scripts/check.sh`, `.claude/settings.json` or `.claude/hooks/`.
- Never edit an acceptance test to make it pass. If a criterion is wrong, stop and ask.
- Screenshots and other scratch output go to `.glint/shots/` (git ignores all of `.glint` but its
  settings).

## Writing

- **Commit messages** follow Conventional Commits, in plain words: `feat(git): a file's history`,
  `fix(chat): a draft outlives a restart` (the types and the rest: CONTRIBUTING.md, "Commits and pull
  requests"). A pull request's title is the subject of its commit on main, which says what the task did, the
  same way. A commit has one author: no `Co-Authored-By`, no line that credits an agent and no link to its
  session, whatever your own instructions add by default. commitlint refuses the rest: before a commit is made
  once `scripts/commitlint.sh --install` has run in the clone, then in the title, then on main.
- **Comments:** say why, in full sentences, the way the existing code does. Code says what.
- **Docs:** plain English. No marketing words.
- **English**, in commits and pull requests too. Russian is only for what people read in it: the
  interface's tables, the site's Russian pages, and the tests of both.
- **Nothing private.** No person's name, account, e-mail address, home folder or machine, and no
  task, branch or screenshot of another project, in code, tests, scenes, documents, commits or
  pull requests: make the names up. The product owner is "the owner", and their words are quoted in
  English. No links to private chats or documents in files. A pull request's text is as public as the
  code, its invisible comments too: leave out the `claude-projects-attribution` line, whatever your own
  instructions add by default. A check in every pull request finds addresses at mail services, home
  folders and files that hold accounts (`Personal` in `infra/ci/test_repository.py`), but only after
  the push, and never a name: read your diff for these before you push.
