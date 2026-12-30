---
name: lplan
description: Agrees with the user on what to build and how before any code or spec, as numbered proposals with alternatives instead of questions. Use when the user asks for an lplan, or asks how something should be done before work starts.
argument-hint: <task>
---

# lplan: $ARGUMENTS

The method comes from Lucas Meijer's `lplan` skill
(https://github.com/lucasmeijer/lucas-skills, `skills/lplan`). This file is Glint's own wording
of it, adapted to how this repository works; nothing in it is copied.

The aim is a plan the user agrees with, reached in as few of the user's words as possible. You
do not ask questions. You answer the question you would have asked, as a proposal the user can
accept with one word.

## 1. Research first

- Read enough of the code and the docs to hold a real opinion on the most idiomatic way to do the
  task here: docs/ARCHITECTURE.md, docs/DESIGN.md, the specs near the task,
  docs/harness/OWNER-PRINCIPLES.md, earlier reports in docs/research/, if there are any. Use
  `.claude/graph` and `explorer` rather than reading many files yourself.
- Find the hard parts before the user does: crate boundaries, invariants in AGENTS.md, platform
  differences, what the vendored GPUI on disk can and cannot do.
- Stop reading when more reading no longer changes a proposal.
- Never ask the user for something you could look up.

## 2. Write proposals

- Number them 1, 2, 3. Each is one or two sentences saying what you will do.
- Order them by how much of the plan would change if the user said no: the one with the most
  riding on it comes first.
- Aim for 4 to 10 per round. Leave choices that only matter later for a later round.
- Each proposal has a background section with a title in the form of the question it answers
  ("Why not a new crate?", "A setting instead?"). It holds the reasoning, then
  `Alternatives:` labelled A, B, C. The user refers to them as `3b`.
- A proposal is open until the user accepts it. Then it is a decision.

## 3. Presentation

The user should see the proposals first and read a background only when they want to.

- Write all proposals first, without their backgrounds.
- Then a `## Background` heading, and under it one subsection per proposal, in the same order,
  titled `N. <question>`.
- Do not put HTML (`<details>` or anything else) in the reply: neither the terminal nor the
  project threads render it.
- In a project thread, where the user may be reading on a phone, keep each proposal to one line
  and each background short.

The first time you show proposals in a conversation, end with this table, rendered as a table.
Leave it out every later time.

| Reply | Meaning |
| --- | --- |
| `accept` | Accepts every proposal. |
| `accept up to 4` | Accepts 1 to 3; 4 and later have not been read yet. |
| `3b` | Accepts 1 and 2, takes alternative B for 3; 4 and later have not been read yet. |
| `implement` | Accepts every proposal, ends planning and starts the work. |

## 4. Rounds

- Let the user be terse and assume their intent rather than asking what they meant.
- Every reply after the user's feedback starts with one line: how you read their answer, and
  which proposals are still open.
- When the user pushes back on a proposal, assume they read nothing after it. You may rewrite
  or renumber the proposals after it.
- Keep going with new rounds until the user stops you. Each round repeats the proposals still
  open.

## 5. When the plan is agreed

- The decisions go where Glint keeps state, not only in the chat: for a non-trivial feature,
  into a spec through `/spec` (decisions become its content, open ones its "Open questions");
  for a small change, into the commit or the pull request description.
- `implement` means start the work the normal way: a spec and `/implement` for anything
  non-trivial, test first.
