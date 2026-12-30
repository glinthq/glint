---
name: research
description: Parallel research of a product or technical question, synthesized into docs/research/. Use when the user asks to research how other editors do something, a protocol, a crate, a platform API or a design question. Not for searching this repository's code, and not for a question one search answers.
argument-hint: <topic or question>
disable-model-invocation: true
---

# Research: $ARGUMENTS

You coordinate. `researcher` agents do the searching; you synthesize the result and spot-check
it.

1. **Frame it.** State the main question and the decision the answer unblocks. If the topic is
   vague, ask the user one or two questions and stop.
2. **Look at what exists.** `docs/research/*.md`, which git ignores, holds this checkout's earlier
   reports. If one covers this, build on it and research only what is new.
3. **Split it.** Three to five independent sub-questions that do not overlap. If one needs
   another's answer, they are sequential: run them one after the other.
4. **Start them together.** Launch every `researcher` in **one** message. Each brief carries:
   - the sub-question and why it matters;
   - what is known or ruled out;
   - which sources to prefer, including crate sources on disk;
   - limits such as versions or dates;
   - the exact path of the note: `docs/research/<slug>/<sub-question>.md`.
5. **Synthesize** into `docs/research/<slug>.md`, next to the earlier reports:
   - the short answer;
   - key findings with sources;
   - where sources disagree;
   - risks;
   - **options with pros and cons for Glint**;
   - open questions.

   What the agents report is a hypothesis: re-check anything critical or contradictory
   yourself.
6. **Let the user decide.** Show the options. When the user picks one, record it where
   decisions live: docs/ARCHITECTURE.md for structure, docs/DESIGN.md for look and flow, or a
   spec.
