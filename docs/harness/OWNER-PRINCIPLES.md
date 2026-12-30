# What the product owner wants

A compression of what the product owner has asked for in Glint: the decisions docs/DESIGN.md marks
"product owner" and those in commit messages, up to 2026-11-27, and a few newer ones, dated. Each is
put here in short English, not word for word.

This is a **hypothesis about the owner's taste**, not a law. A concrete decision in DESIGN.md, a
spec or a newer word from the owner wins over a general principle here. When work goes against a
principle, say so in the report; do not quietly "fix" it. A new lesson from the owner goes here
through `/lesson`.

`reviewer`, `critic` (lens `owner`) and `judge` check changes against this list. Phrase a
finding as: "principle N, what the owner asked → what in the change goes against it".

## 1. Owner decisions first, then shadcn for the look, Fleet for layout

The order when sources disagree is in DESIGN.md: product-owner decisions > shadcn (visuals) /
Fleet spec (layout and flows) > theme tokens > mockups. Every visual decision comes from shadcn.

- "We make our own kit in Rust that shows everything one to one as shadcn"; "everywhere, for
  consistency"; "let's move every component of shadcn into glint-kit, whole" (2026-12-28). A control
  comes from Glint's kit, `crates/glint-kit`. One that is not there yet is added to the kit first:
  gpui-component is banned (`deny.toml`).
- An own component only when shadcn has none (2026-12-13): it names its shadcn analogue and why that is
  not used (DESIGN.md "Own components only where shadcn has none").
- "Can you give a screenshot of before and after for every such change, and I decide?" (2026-12-27): a
  change of look goes to the owner in pictures.

Check: is there a shadcn component for this, and does the change look as that one does? If it draws
its own, its doc says why.

## 2. Behave like the tools the owner uses every day, in Glint's own look

VS Code, Cursor and the Claude app are the benchmark for how something works. Users should find
the familiar behavior; the look stays shadcn.

- "history as in Cursor, in our style"; "a plus with a dropdown, as in Cursor"
- "compress the actions between messages, as Claude does"; "a microphone as in Claude"
- "show media … no less than Cursor"; default keymap = VS Code; zoom = the whole window, as in VS Code and Cursor

Check: how do VS Code, Cursor or Claude do this? A difference has a reason in the spec.

## 3. Nothing may mislead

A control that does nothing, a number that means something else, a feature that is not there
but looks as if it were — each is a bug.

- "mark what is not built yet, or it misleads" → **Soon** tags
- "New File and Settings on the welcome page open nothing"
- "this is the price of the whole session, not of the call"
- "if there is no CLI, give a link to install it"

Check: every visible control acts; every label and number says what it is; a missing piece says
it is missing and what to do.

## 4. The shortest path: fewer clicks, keys that act at once

- "⌘J should focus the terminal right away"
- "Ctrl and a digit open a tab of the focused island"
- "the links need many clicks"
- "drag from Files into the chat"; "drag photos into the chat, and a plus"
- "any modal or popup closes on Esc" (2026-12-16): Esc closes the topmost
  layer wherever the keyboard is (DESIGN.md "Esc closes every layer").

Check: can it be done in one action? Does a key leave the focus where the user will type next?
Does Esc close every layer the change adds?

## 5. Calm, exact UI: nothing jumps, nothing crowds

- "the commit popup jumps"
- "the icons are too close to the three dots"
- "the hint on the price runs the whole width"

Check in glint-shot scenes (dark and light, and `win-`/`linux-` where the platform matters):
popups keep their place, spacing follows the tokens, text does not run edge to edge.

## 6. Open to everything people already have

Support what users bring with them rather than a curated subset.

- "support any extension from Open VSX"; "add shadcn's styles"
- "more themes: the first-run page has only two"
- "a choice in the terminal — Bash, CMD, PowerShell — as other tools have"
- "support Codex too"; "can Cursor be added?"
- "language icons everywhere, not the faceless file icon"; media formats "no less than Cursor"

## 7. Show it, and keep the user oriented

- "a file opened from the chat or anywhere should be shown in Files"
- "show media, but keep opening it as binary"
- "show those boxes in Glint" (the Claude app's next-step box)
- "addresses in the terminal cannot be clicked" → links are links

## 8. Remember what the user chose

- "remember the last chosen model, and the effort too"

A choice the user made once is kept (a settings key, as every behavior is) until they change it.

## 9. One rule for every peer

Peers are treated alike: every agent tagged when several are listed, not only the others.

- "tag Claude too, as Codex and Cursor are"
- "several agent windows" — each chat a tab with its own process, the same for every agent

Check: the change in one agent, panel or platform — where else must the same hold?

## 10. A newer decision overrides an older one

Decisions in DESIGN.md are revised (the Fleet keymap became VS Code, the welcome page became the
first-run page). Before relying on a rule, check that nothing newer replaced it.
