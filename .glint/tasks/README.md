# Tasks

Each task has a numbered folder in the main checkout. The next number is the
largest folder number plus one. Use Work to create a task. When updating task
metadata, change only that task's folder. Leave the task in place when working
in a linked checkout. Keep task state out of code commits.

## Working on a task

The runner sets `GLINT` to the executable and `GLINT_TASK` to the task directory.
Read the linked Markdown files to understand the work. Use the following commands
to update the task, even when the editor is closed. Never edit `task.json` directly.

```sh
"$GLINT" task show
"$GLINT" task spec docs/specs/120-example.md
"$GLINT" task step add "Test the empty case"
"$GLINT" task step 1 done
"$GLINT" task step 1 open
"$GLINT" task decision "Keep the existing file layout"
"$GLINT" task note "The fixture needs a linked checkout"
"$GLINT" task question "Which platforms need screenshots?"
"$GLINT" task ready
"$GLINT" task status review
"$GLINT" task finding open "The empty case fails"
"$GLINT" task finding fixed "The empty case fails"
"$GLINT" task finding owner "Check the release build"
"$GLINT" task reviewed
"$GLINT" task blocked "The staging key has expired"
```

For a versioned spec, pass the existing Markdown file's project-relative path
from the planner checkout before marking the task ready. Glint stores a link
relative to the task directory. It follows the task branch until the worktree
is removed. A local spec.md remains the default without an explicit link.

Use the exact finding text to update its state. Step numbers start at one.
An invalid command exits with code 2.

## Stages

- `inbox`: recorded for later.
- `plan`: research and write the plan. Use `task ready` to request approval.
- `in-progress`: build and test the change.
- `review`: review the committed work. Send it back with `task status in-progress`
  if fixes remain. Use `task reviewed` when it passes.
- `done`: the person or agent marked it done, or the person merged it through Work.

Only the person and the agent change the stage. An idle chat or an external merge
leaves the stage unchanged. One exception: a task that works in rounds until its
check passes (the `loop` object in `task.json`, written only by Glint) goes to
Review when the check passes, and `task status` from a round's chat is refused.
Use `task blocked "why"` there when only the person can help: it stops the loop.

## Roles and the review

The planner writes the spec, the builder implements it and the reviewer checks
the result. The reviewer starts each round in a fresh chat. The reviewer has
not seen the chat that built the task and should work from the spec, lessons,
branch diff and project checks. Commit small fixes separately.

For a JSON task, use `task finding` for each finding. Use `owner` for a decision
or check only the owner can make. The owner can move a finding to another task.
For a legacy Markdown task, the same findings appear under this heading.

```markdown
## Review

- fixed: the empty list now returns None.
- open: add a test for a path with spaces.
```

With open fixes, the reviewer sets `stage: in-progress` using `task status in-progress`.
The builder marks each fix and sends the task to review again. When no fixes
remain, the reviewer sets `reviewed: true` using `task reviewed` and stops.

## Lessons

Read the project's lessons before starting. The default file is `.glint/tasks/LESSONS.md`.
A project can choose another path with `glint.work.lessons`. Record mistakes that
could recur in other tasks. Write one line per lesson, with the rule, why,
and the task's number.

## Files and fields

`task.json` holds the number, title, fields, position, steps, findings, review
rounds, chats, activity, run and pull request. The `roles` object holds the planner,
builder and reviewer. Paths in `docs` are relative to the task directory. The
description is usually in `description.md` and the following sections in `notes.md`.

## Decisions

Record the choice and why it was made.

## Pain points

Record what got in the way and what helped.

## Open questions

Record decisions still needed from the owner.

## Runs

Work records runs of a scheduled task here, including runs that produced no work.

## Field reference

| Key | Value | When it is missing |
|---|---|---|
| `stage` | `inbox`, `plan`, `in-progress`, `review` or `done` | `inbox` |
| `ready` | `true` when the plan is written and waits for the owner's approval | `false` |
| `agent` | the agent that plans and builds it, by its id in Glint: `claude`, `codex`, `grok`, `gemini`, an ACP agent's id | the project's agents |
| `planner` | the agent that researches and writes the plan (the Plan stage) | `agent`, then the project's plan agent |
| `builder` | the agent that builds it (In Progress) | `agent`, then the project's build agent |
| `reviewer` | the agent that reviews it (Review) | the project's review agent |
| `reviewed` | `true` when the reviewer found nothing open; the pull request and the merge wait for it | `false` |
| `autostart` | `true` or `false`: whether the task starts by itself once its plan is approved | `true` |
| `owns` | the paths (prefixes) the task writes to: `[crates/glint-tasks/]` | nothing declared |
| `after` | the numbers of the tasks this one waits for: `[53]` | none |
| `spec` | a path in `docs` relative to the task directory | the folder's `spec.md`, if any |
| `branch` | the task's branch, written when an agent takes it | not taken yet |
| `created` | the day it was written, `YYYY-MM-DD` | the folder's creation time |
| `done` | the day it reached Done, `YYYY-MM-DD`; removed when it leaves Done | not counted as done this week |
| `every` | makes the task a template that repeats: `30m`, `2h`, `day 09:00`, `weekdays 09:00`, `mon,thu 09:00` | not a template |
| `gate` | a command run in the main checkout before each run of a template: `scripts/outdated.sh` | every due time makes a run |
| `paused` | `true` stops a template's schedule | `false` |
| `from` | on a run, the number of the template it was made from | not a run |
| `machine` | where it runs: `auto` (by `glint.work.runOn`, skipping a busy PC), `local` (this machine), or a machine's id from `glint.machines`; an id this machine does not know counts as `auto` | `auto` |

## Existing projects

Older projects may still use `task.md`. Work offers **Move Tasks to the New Format**
and preserves the original as `task.md.old`. Review the result before changing
tracked files. Conversion never commits anything. **Restore Tasks** recovers
missing task folders from Glint's local backups.
