---
name: spec
description: Writes a feature spec with checkable acceptance criteria into docs/specs/, and says which crates it owns so it can run in its own worktree. Use before any non-trivial feature, before code. Writes no code.
argument-hint: <feature>
---

# Spec: $ARGUMENTS

1. **Context.**
   - Read the parts of docs/ARCHITECTURE.md and docs/DESIGN.md that the feature touches.
   - Read any earlier report in docs/research/, if this checkout has the folder.
   - Read the existing specs in docs/specs/, if this checkout has the folder.
   - Read docs/harness/OWNER-PRINCIPLES.md: which principles the feature touches. The criteria
     must not go against them.
   - To understand code, send `explorer` with concrete questions.
2. **Do not invent product or design rules.** If DESIGN.md or the user has not settled
   something, ask (three or four questions at most) and wait.
3. **File.** Take the next number NNN in docs/specs/ and write `docs/specs/NNN-<slug>.md` from
   `TEMPLATE.md` beside this file. Git ignores the folder: when the work goes to others, its
   criteria go into the issue or the pull request.
4. **Acceptance criteria** must be checkable. Each one names a test (file and name), a
   command, or a glint-shot scene. "Smooth" and "nice" are not criteria: turn them into
   numbers or into a scene with what it must show.
5. **Ownership.** List the crates the spec writes to under "Owns", and list what it needs
   from other crates. If it needs changes in a crate it does not own, split the spec. Mark
   which specs can run in parallel (they own different crates).
6. **Status.** Set Status to `draft`. Show the user a summary and ask them to approve it. When the
   spec changes how something looks, show each place in pictures: as it is now, and as it will be.
   Write no code.
