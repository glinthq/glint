---
name: lesson
description: Turns an agent's mistake into a better harness — an entry in docs/harness/LESSONS.md and the strongest fix that is practical (a test, a check in the oracle, a clippy rule, a hook, a line in AGENTS.md). Use when an agent got something wrong in a way that could happen again.
argument-hint: <what went wrong>
---

# Lesson: $ARGUMENTS

1. **What happened and why.**
   - Missing context? A wrong or missing rule? No check that would catch it?
   - How was it noticed?
2. **Pick the strongest fix you can make**, strongest first:
   1. a test, or a step in `scripts/check.sh`: caught automatically;
   2. a clippy rule (`clippy.toml` `disallowed-methods` / `disallowed-types`), a hook or a
      permission: forbidden by a tool;
   3. a skill, a template or a glint-shot scene: makes the right way the easy way;
   4. a line in AGENTS.md or docs/ARCHITECTURE.md: the last resort, short and concrete.

   If the lesson is the owner's taste (what a good screen, flow or text is), add or correct a
   principle in docs/harness/OWNER-PRINCIPLES.md with the owner's words.
3. **Ask first** before changing `scripts/check.sh`, `.claude/settings.json`,
   `.claude/hooks/` or `clippy.toml`, and show the diff.
4. **Record** it in `docs/harness/LESSONS.md`: date, symptom, cause, fix, how it was checked.
5. **Clean up.** If a rule became stale or contradicts the new one, fix or remove it rather
   than adding another next to it.
