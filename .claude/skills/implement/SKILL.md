---
name: implement
description: Takes one approved spec in docs/specs/ to done — tests from its criteria, the code, the oracle, screenshots for UI, a clean-context review, and its progress recorded. Use when a spec is approved and it is time to write code. Not without a spec: run /spec first.
argument-hint: <spec number or path>
---

# Implement: $ARGUMENTS

You are the only writer in this task. Subagents only read.

**Without subagents** (Codex and other agents have none): read what `explorer` would, and look at
the scenes yourself (step 6). Go through steps 7 and 8 against the files in `.claude/agents/`
(`reviewer.md`, `critic.md`, `judge.md`), then write in the spec's Progress that nobody else has
reviewed the change yet, so that a reviewer does before the merge.

**One spec per session (one thread, one conversation).** If you were given several specs, or
a spec is done and another is next, build only the first. Hand the next one to a new session
instead of starting it here: a session that carries several specs runs out of context, gets
compacted and loses the earlier spec's decisions. A spec that builds on another starts its
new session from that spec's branch, and the spec says so in Progress.

0. **Spec.** Find it (by number: `docs/specs/NNN-*.md`). If there is no spec, or it has no
   acceptance criteria, stop and suggest `/spec`. Set its Status to `in progress`.
1. **Base, branch, scope.**
   - Note `git rev-parse HEAD`: the reviewer needs it.
   - If you are on `main`, create `spec/NNN-<slug>`.
   - If this is a worktree for one spec, write the spec's "Owns" paths and the spec file
     itself into `.claude/scope.local`, unless they are already there.
2. **Context.** For more than a couple of files, send `explorer` with concrete questions. For
   GPUI, read the sources of the pinned versions (docs/ARCHITECTURE.md, "GPUI facts").
3. **Tests first.** Write a test for each criterion and run it with `cargo test -p <crate>`.
   It must fail, and for the right reason. Windows and Linux CI run it too: build an expected
   path with `Path::join` and compare it as a `Path`, not as a string with `/`.
   - Take what a test asserts from the criterion's words, not from what the code prints. A
     text the spec gives is asserted as the spec gives it; a limit ("size unknown") is the
     owner's to accept, not a test's to assert.
   - Code that deletes or overwrites is tested inside the test's own temporary folder only:
     every path and id it gets resolves there, `..` and absolute paths included. Never `/`,
     `~` or a folder of the person's: test first runs it on the unfixed code.
   - A test waits for an event (a file, a message, a `Gate` of glint-lsp's stand-in server, a
     `Step::Wait` of glint-agent's), never for a pause to pass: a busy machine misses any window, so
     nothing is asserted while a `Step::Sleep` or a paced server runs. No test holds code to a time
     budget: a criterion about speed is a `#[perf]` test (`glint_perf_macros::perf`) that
     `cargo test` runs once with no clock and `cargo perf-test` times, its budget in its doc comment
     (docs/ARCHITECTURE.md, "Measuring speed"). Only a check that a stop or a drop does not wait
     stays on the clock, with a hang guard's room.
   - A test that times out on a slow machine may have lost what it waited for: read the
     screen or the log it failed with before calling the machine slow.
   - Wait for the event itself, not for a state an older event also leaves: the editor's
     diagnostics move with an edit before the server speaks again, and a turn that never
     started is also "not running". A product timeout a test runs under (a save's
     formatter, a proxy's upstream) is a window too: give it a hang guard's length,
     except where the timeout is what the test is about.
   - A test's temporary folder is `glint_platform::temp::run_dir(name)`, never one named
     by the process id alone: ids come round, and an earlier run's folder can still be
     there with what it wrote (`crates/glint-platform/tests/temp.rs` checks it).
4. **Small steps.** Run `cargo test -p <crate>` and `cargo clippy -p <crate> --all-targets`
   as you go. Do not widen the scope: write what you notice outside it into the spec's "Open
   questions".
   - If the spec has a task (a `.glint/tasks/*/task.md` whose `spec` names it), write its decisions
     and pain points there as they come up (`/task <NNN> decision …`, `/task <NNN> pain …`),
     not only in the spec's Progress. Change no other task's folder.
5. **Oracle.** `scripts/check.sh --changed` must be green.
6. **Pixels.** If the change alters what is drawn, run `ui-reviewer` with the spec path and
   the scene prefixes that matter. If a criterion needs a scene glint-shot does not have yet,
   add the scene as part of this task.
7. **Review and attack, in one message, in parallel.** A session does not grade its own work.
   - `reviewer` — the spec's criteria and the invariants;
   - three `critic`s with the lenses `correctness`, `invariants` and `owner`
     (`docs/harness/OWNER-PRINCIPLES.md`).

   Brief each with **only** the spec path, the base from step 1 and, for a critic, its lens. No
   summary of the implementation, no conclusions of yours. A small change (a line or two, no
   logic) needs only `reviewer`.
8. **Judgement.** Give every finding of the reviewer, the critics and `ui-reviewer`, verbatim, to
   one `judge` with the spec path and the base. Add no opinion of yours. Work only from its
   verdict:
   - CONFIRMED blockers and majors: reproduce each with a test first, then fix it; minors: fix
     them or write them into the spec's "Open questions";
   - REJECTED: leave them;
   - UNCLEAR: take them to the user.

   Then run step 5 again. After large fixes repeat steps 6–8, at most twice.
9. **Record.** In the spec, set Status to `done` only when every criterion is covered by a
   green test or a checked scene. Update its Progress: what was done, how it was checked,
   known limits. A limit that leaves part of a criterion undone is an open question for the
   owner, not a Progress note.
10. **Report to the user.** What changed, how it was checked, what the reviewers found and
    what became of it. Commit with a Conventional Commits subject (AGENTS.md, "Writing"). Do
    not merge to main or push unless the user asks; before a merge the lead runs `scripts/check.sh` in
    full. If another spec is next, name it and the branch it starts from, and ask for a new
    session (thread) for it; do not start it here.

If an agent made a mistake on the way that could happen again, suggest `/lesson`.
