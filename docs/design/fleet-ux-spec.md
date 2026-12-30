# Glint: Fleet-derived UI/UX spec (v0.1)

2026-11-22 · lead product design · based on a study of Fleet 1.44–1.48 (its "islands" era; Fleet was discontinued on 2025-12-22).
We adopt Fleet's *patterns*: layout, interaction model, density and motion. We copy none of its names, artwork, icons, palettes, syntax theme or copy text.
The identity is fixed: shadcn "nova" neutrals with an emerald accent, JetBrains Mono for all UI and code, and Lucide icons. Design is dark first and macOS first. All sizes are logical px.

## 0. Tokens referenced below

| Token | Value |
|---|---|
| `canvas` | `#0A0A0A`: the window, title bar, info bar and gutters |
| `island` | `#171717`: editor and panel surfaces, popups, toasts |
| `muted` | `#262626`: the active tab in an unfocused island, kbd chips, secondary buttons |
| `border` | white at 10%: popups, inputs, and dividers *inside* an island. Never used as an island outline |
| `fg` / `fg-muted` / `fg-subtle` | `#FAFAFA` headings and `#E5E5E5` body / `#A1A1A1` / `#737373` (line numbers, inlays, separators) |
| `hover` / `selected` | white at 6% / white at 10%. These are alpha overlays, so one list component works on islands, popups and menus |
| `accent` / `accent-fill` / `accent-tint` | `#00BC7D` (focus, matches, on states) / `#006045` (primary buttons, white text) / `#00BC7D` at 15% |
| `error` / `warning` / `weak` | `#FF6467` / `#FFB900` / `#A1A1A1` |
| radius | xl 14 (islands, popups, dialogs, welcome tiles) · lg 10 (buttons, inputs, menus, toasts, peek frames) · md 8 (tab pills, popup rows) · sm 6 (tree rows, chips, kbd) |
| type (all JetBrains Mono) | UI 12/16 w400 · small 11/14 · title 13/18 w600 · section label 11/14 w600 UPPERCASE +0.04em · code 13/22 (×1.7) with ligatures on · terminal 13/20 |
| icons | Lucide in a 16px box, stroke 1.5, `fg-muted`. Colour is used only for state |

## 1. Fleet principles we adopt (and how Glint implements them)

1. **Editor-first canvas with floating islands.** Gaps separate the areas, not lines. Glint: the window is `canvas`, and each editor split and tool panel is an `island` card. The outer margin is 8, the gutters are 8 and the radius is 14. Islands have no border and no shadow. The title bar and info bar sit directly on the canvas.
2. **Exactly three tool panels around one editor area.** The left and right panels are full height, and the bottom panel spans only the width under the editor. Glint toggles them with ⌘1/⌘2/⌘3 and with three title-bar buttons that show whether each panel is open.
3. **A panel is just a tab strip of tool instances.** Any tool can go in any panel and can be opened more than once. Tabs drag between panels, and an empty panel closes itself. Glint adds a trailing `+` that opens the Tools list scoped to that panel.
4. **One chrome row.** There is no activity bar, no tool-window stripe and no toolbar row. All global entry points live in the 38px title bar, and everything else is one keystroke away.
5. **One popup grammar.** Go to ⌘K, Actions ⇧⌘K, Tools ⌘T and Search ⇧⌘F are tabs of one popup, and Run ⌘R uses the same layout. In Glint this is one `CommandPopup` component, with shared rows, preview and "open in tab".
6. **Results come to you inside the editor.** Usages, implementations, quick-fix previews, rename and git hunks open inline under the caret line instead of in tool windows. In Glint these are peek frames (§3.6), the inline rename pill and the gutter hunk peek.
7. **Each fact has one home.** Problems for a file appear in the widget at the editor's top right. Cursor, encoding, language and toolchain appear in the info bar. Branch, notifications and analysis state appear in the title bar. Glint never shows the same fact in two bars.
8. **Focus is shown by a tint, not a border.** In the focused island, the active tab is an `accent-tint` pill with a 1px border of `#00BC7D` at 35% and accent text. In every other island the active tab is a neutral `muted` pill. The current line gets the accent at 6% when focused and white at 3% when not.
9. **Every surface teaches its own keyboard.** Shortcut hints appear on popup tabs, chips, rows and tooltips, in placeholders ("Commit message, ⌘↵ to commit") and in empty states. In Actions, ⌥↵ binds a shortcut in place.
10. **A small keymap scoped to context.** One key can mean different things depending on focus: ⌘P opens files in the editor and toggles the preview in the quick-fix list. Families use a leader chord: ⌃G … for Git, with a 1000ms timeout. Glint ships three presets (Glint as the default, VS Code and IntelliJ) and stores user overrides as a delta over the preset.
11. **Everything heavy is a tab.** Diff, Settings, settings.json, run configurations, commit details and assistant chats all use one tab, split and preview system. A single click opens an *italic* preview tab.
12. **One contextual button instead of a row of buttons, and row actions on hover.** One button changes its label with state (`Push` / `Pull` / `Sync`) instead of showing a row of mostly disabled buttons. Row actions such as revert and open appear only on hover.
13. **Calm density.** Rows are a compact 24px, gaps are 8px, and code lines are an airy 22px. The calm comes from the spacing between things, not from large controls.
14. **Quiet, honest feedback.** Background work appears as progress text in the title bar and a pulsing caret, never as a modal. Toasts carry at most one action. A destructive action asks for confirmation once, with "Don't ask again". Glint adds one rule: a degraded feature says that it is degraded (§3.4, §7).

## 2. Window anatomy

The default window is 1440×900 and the minimum is 960×600. When a workspace opens for the first time, the left panel is open and the bottom and right panels are closed. After that, the layout persists per workspace.

```
┌ canvas ──────────────────────────────────────────────────────────────────────────────────────────┐
│ ●●● [pl][pb][pr] | [grid]          glint ▾   ⑂ main ↑2        ◌ Indexing 41% [zap][play][search][bell][gear] │ 38
│ ╭ Files  Git  + ────╮ ╭ buffer.rs ×  lib.rs  Cargo.toml ─────────╮ ╭ Structure  Assistant + ─╮ │
│ │ ⌄ crates          │ │                           [1 ⨯  2 ⚠]     │ │                         │ │
│ │   ⌄ editor        │ │  42 │ pub fn insert(&mut self, …)        │ │   right panel 340       │ │
│ │ ▌   buffer.rs     │ │  43 │     self.rope.insert(…)            │ │   (closed by default)   │ │
│ │  left panel 300   │ ╰──────────────────────────────────────────╯ │                         │ │
│ │                   │ ╭ Terminal  Problems  cargo run  + ────────╮ │                         │ │
│ │                   │ │ ~/glint ❯      bottom panel 260          │ │                         │ │
│ ╰───────────────────╯ ╰──────────────────────────────────────────╯ ╰─────────────────────────╯ │
│ glint / crates / editor / src / buffer.rs › Buffer › insert     42:9  4 spaces  UTF-8  LF  Rust  stable │ 28
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
```

| Element | Size | Notes |
|---|---|---|
| Title bar | 38 (from the window top to the island top) | Controls are centred at y=19. The traffic lights start at x=14 |
| Outer margin / gutter | 8 / 8 | The gutter is also the resize handle |
| Left panel | default 300 · min 200 · max 45% of the window | |
| Right panel | default 340 · min 240 · max 45% | |
| Bottom panel | default 260 · min 120 · max 70% of the work area | |
| Editor island | at least 360 wide and 200 tall | Panels auto-collapse to protect it (§4) |
| Island tab row | 36 | Pills are 26 tall, inset 6 from the top and left, with 4 between pills |
| Tree / list row | 24 (22 in compact mode) | The selection is inset 6px with radius 6 |
| Info bar | 28 (from the island bottom to the window bottom) | Text is 11/14 `fg-muted`; hover turns it `fg` |
| Title-bar ghost button | 28×28 with a 16 icon, 4 apart | Hover uses `hover`; pressed uses `selected` |

### 2.1 Title bar, left to right

| # | Item | Lucide icon / look | Click | Key |
|---|---|---|---|---|
| 1 | Traffic lights | native | — | — |
| 2 | Left panel toggle | `panel-left` when open, `panel-left-dashed` in `fg-subtle` when closed | toggle | ⌘1 |
| 3 | Bottom panel toggle | `panel-bottom` / `panel-bottom-dashed` | toggle | ⌘2 |
| 4 | Right panel toggle | `panel-right` / `panel-right-dashed` | toggle | ⌘3 |
| 5 | Divider | 1×16 `border` | — | — |
| 6 | Tools | `layout-grid` | Tools tab of the popup | ⌘T |
| 7 | Workspace (centred) | name 12/w600 + `chevron-down` 12, max 220 | menu: Open… ⌘O · Clone from Git… · Add Folder… · Rename (inline field, ↵ commits) · Recent ⌃W | ⌃W |
| 8 | Branch (centred) | `git-branch` + name (max 180, middle ellipsis) + `↑2 ↓1` in `fg-muted` when not zero. A detached HEAD shows `git-commit-horizontal` + the short hash. With no repo it shows a muted "No repository" | Branches popup: + New Branch… · current branch (accent dot, ↑↓) · main pinned to the top · recent local branches · More › · Remote › (search, Fetch) · `⋯` on each row (Push, Pull, Compare with Current, Delete) | ⌃G ⌃B |
| 9 | Background task (only while busy) | `loader-circle` spinning + "Indexing 41%" at 11px, max 200 | task list popover with Cancel | — |
| 10 | Code intelligence | `zap`. Outline `fg-muted` means starting. Pulsing means indexing. Filled accent on a 28px `accent-tint` square means ready. A red dot means it failed | popover: each server (rust-analyzer, taplo…) with its state, Restart, and the Trust workspace switch | — |
| 11 | Run | `play`, with a 6px accent dot while something is running | Run & Debug popup | ⌘R |
| 12 | Search | `search` | Go to popup | ⌘K |
| 13 | Notifications | `bell` with a 14px count badge (`accent-fill`, white text) | notification centre, 380 wide | — |
| 14 | Settings | `settings` | menu: Settings ⌘, · settings.json ⇧⌘, · Keymap · Theme · Extensions · Check for Updates | ⌘, |

The workspace and branch stay centred on the window. If they would overlap a side cluster, they left-align 16px after the Tools button instead. Every button's tooltip shows its name and shortcut. While a popup is open, the title bar dims under the popup's scrim.

### 2.2 Panels: default contents

| Panel | Default tabs | Opens on its own when |
|---|---|---|
| Left | Files · Git | never |
| Bottom | Terminal · Problems (workspace diagnostics from cargo check and the LSP, grouped by file) | a run starts (it adds a run-output tab) or a build fails (Problems). It opens without taking focus |
| Right | Structure · Assistant (only when AI is enabled) | a breakpoint is hit (the Debug tool opens and takes focus) |

The Tools catalogue (⌘T) lists Files, Git, History, Search results, Structure, Terminal, Problems, Debug, Breakpoints and Assistant.

### 2.3 Editor area and tabs

- Each editor split is its own island, with its own tab row, problems widget and scrollbars. Splits are unlimited, an empty split closes, and double-clicking the empty part of the tab strip creates an untitled file. There is no hard tab limit.
- **Tab pill:** file icon 14, filename 12px, and a close `x` 14 shown on the active tab and on hover. The full path is in the tooltip; duplicate names get a muted parent folder (`mod.rs  editor/`). Max width 220, middle ellipsis.
- **Tab states:** active in the focused island uses the accent tint (principle 8); active in an unfocused island uses a `muted` fill plus `border`; inactive is transparent `fg-muted`; preview is *italic*; dirty shows a 6px `fg` dot in place of the `x` until hover; pinned tabs sit in a left group with no `x`.
- **Tab context menu:** Close ⌘W · Close Others ⌥⌘W · Close All · Close Saved · Pin · Split Right ⌘\ · Split Down · Move to Left/Bottom/Right Panel · Reveal in Files.
- **Top-right overlays,** one column 8px from the right and 6px below the tab row: first the **Problems widget**, a 24px chip with severity pills such as `1 ⨯  2 ⚠` (Glint shows nothing for a clean file; Fleet's `circle-check` was dropped at the product owner's request); under it the **Find bar** ⌘F, 360 wide (query · count · ↑ ↓ · Aa W .* · ×).
- **Gutter:** `fg-subtle` line numbers; fold chevrons on hover only; 3px change bars (accent added, `#A1A1A1` modified, `error` deleted); `error` breakpoint dots; `play` on `fn main` and tests. Up to 5 sticky scope lines. Inlay hints are italic `fg-subtle`.
- **Highlights:** text selection is accent at 22% in the focused editor and white at 10% elsewhere. Search matches are `warning` at 30%, and the current match is at 60%.

### 2.4 Info bar

Left: breadcrumbs, with `/` between path segments and `›` between symbol segments; each segment opens a popup of its siblings. Right: `42:9` (plus `(24 chars)` with a selection) · `4 spaces` · `UTF-8` · `LF` · `Rust` · toolchain `stable`, or an accent "Select toolchain" call to action when none is set. Every item opens a small picker. The info bar never shows the branch, problem counts or notifications.

### 2.5 Keyboard (macOS, Glint preset)

| Area | Shortcuts |
|---|---|
| Panels | ⌘1 / ⌘2 / ⌘3 left / bottom / right · ⇧Esc hide the focused panel · ⇧⌘Esc hide or restore all panels · ⇧⌘' maximize the focused island · ⌃⌥ + arrows resize the focused panel by 16 · Esc focus the editor |
| Popups | ⌘K go to · ⌘P files · ⇧⌘P symbols · ⇧⌘O symbols in file · ⌘L line · ⇧⌘K actions · ⌘T tools · ⇧⌘F search · ⌥⇧⌘F replace · ⌘R run & debug · ⌃W recent workspaces |
| Inside a popup | ⌃⇥ / ⌃⇧⇥ next / previous tab · ↵ open · ⌘↵ open in tab · ⌥↵ assign shortcut (Actions) or debug (Run) · ⌘2 toggle preview · Esc close |
| Code navigation | ⌘B or ⌘-click definition · ⇧⌘B type · ⌥⌘B implementations · ⌘U usages · ⌘[ / ⌘] back / forward · ⌘E / ⇧⌘E next / previous problem |
| Code editing | ⌥↵ quick fixes (⌘P preview) · ⌃R rename (also F2) · ⌥⌘M / ⌥⌘V / ⌥⌘N extract function / extract variable / inline · ⌘D next occurrence · ⌥⇧↑ / ⌥⇧↓ expand / shrink selection |
| Tabs and splits | ⌘W close · ⇧⌘T reopen · ⌥⌘← / ⌥⌘→ previous / next tab · ⌘\ split right · ⌃⇧[ / ⌃⇧] previous / next split · ⌘N new file · ⌘O open |
| Run and debug | ⇧⌘R run at caret · ⌥⌘R debug at caret · ⌃⇧R rerun · ⌃⌘Y resume · F6 / F7 / F8 step over / into / out · ⌘F2 stop |
| Git (⌃G leader) | ⌃G ⌃C commit tool · ⌃G ⌃P push · ⌃G ⌃U pull · ⌃G ⌃B branches · ⌃G ⌃A blame · ⌥⌘Z revert the hunk at the caret |
| Other | ⌘, settings · ⇧⌘, settings.json · ⌃` terminal (⌃⇧` new session) · ⌘. ask the assistant (in the editor, terminal and commit message) |

## 3. Navigation model

### 3.1 CommandPopup

- **Card:** `island` fill, 1px `border`, radius 14, shadow `0 16 48` black at 50%. Width 720 (min 560, max window width minus 96), centred on the window, top edge at y=82 (8px under the editor tab row). Everything else, title bar included, dims under a black 40% scrim.
- **Contents, top to bottom** (8px padding):
  1. Tab row, 32: `Go to ⌘K · Actions ⇧⌘K · Tools ⌘T · Search ⇧⌘F`. The active tab is a `muted` pill and shortcuts are `fg-subtle`; an "open in tab" icon sits at the right.
  2. Input, 36, radius 10: white 5% fill, 1px accent border, 3px accent ring at 30%, right-aligned hint.
  3. Scope chips, 24. Go to: All · Files ⌘P · Symbols ⇧⌘P · In file ⇧⌘O. Search: Aa · W · .* · In: workspace ▾ · Mask `*.rs` · Include ignored.
  4. Results: 28px rows, at most 10 visible.
  5. Preview, 240, toggled with ⌘2, with a 24px breadcrumb footer. Text Search results can be edited in the preview.
  6. Hint bar, 24: `↵ open  ⌘↵ open in tab  ⌘2 preview  esc close`.
- The query is kept across tab switches (⌃⇥). The card grows as results arrive, but its top edge never moves.

### 3.2 Modes and prefixes

Fleet had only tabs and chips. Glint adds prefixes as shortcuts into the same visible modes.

| Typed first | Goes to | Shown as |
|---|---|---|
| `>` | the Actions tab | the tab becomes active, and the prefix is consumed |
| `#` | Go to · Symbols (workspace) | the Symbols chip is active |
| `@` | Go to · In file (a tree of the current file's symbols, filtered as you type) | the In file chip |
| `:` | go to line, as `42` or `42:9` (⌘L opens here directly) | a "Line" chip |
| `?` | a list of all prefixes and keys | — |

Backspace in an empty input returns to Go to · All. You never need a prefix, because every mode is also a visible tab or chip.

### 3.3 Rows, ranking and grouping

- **Row** (28px, radius 8), left to right: kind icon 16 · name in `fg` · 11px `fg-muted` secondary text (path with middle ellipsis for files, signature for symbols) · on the right, `file.rs:42` for symbols, kbd chips for actions, or a `Recent` / `Open` tag.
- **Highlighting:** matched characters in `accent` at w600, with no background box. The selected row uses the neutral `selected` overlay, which keeps emerald reserved for matches and focus.
- **Group headers** (24px, section-label style). Go to: RECENT, FILES, SYMBOLS. Tools: ACTIVE (open instances with their panel, e.g. `Files · left`), then NEW. Actions: RECENT, then the rest, best match first.
- **Ranking:** exact match, then prefix, then word-boundary / CamelHumps / snake-case initials (`bfi` → `buffer_insert`), then fuzzy. Open tabs, recency and the current file's crate get a boost. `target/` and gitignored files are excluded unless "Include ignored" is on.
- **Actions:** text-only rows with consistent naming ("Git: Push", "Panel: Move Tab to Right"). Aliases work ("forward" finds "Port Forwarding…"). Unavailable actions stay in place, dimmed, with the reason in the tooltip; they are never hidden.

### 3.4 Empty, recent and degraded states

| State | What the popup shows |
|---|---|
| Go to, empty query | RECENT: the last 8 files (each with its last cursor line) and the last 4 symbols |
| Actions, empty query | RECENT (5), then SUGGESTED for the current context (e.g. "Run test at caret" inside a test function) |
| Tools, empty query | ACTIVE, then NEW |
| Search, empty query | the last 5 queries with their toggles; ↑ recalls history |
| No results | centred `fg-muted` text "No files match 'bufr'", plus one action row: "Search text for 'bufr'  ⇧⌘F" |
| Symbols while the LSP is indexing | an inline row with a spinner: "rust-analyzer indexing 41%, showing files only". Never a silently shorter list |
| No workspace open | Go to lists recent workspaces; Actions works normally |

### 3.5 Run & Debug popup (⌘R or the title-bar `play`)

The same card at 640 wide, headed "RUN & DEBUG", with the placeholder "Run configuration or shell command". It lists RECENT (3), then every configuration in `.glint/run.toml`; running ones show an accent dot. The selected row shows `Run ↵` and `Debug ⌥↵` chips and a `⋯` menu (Edit, Duplicate, Delete); the footer row is "Edit configurations…". A raw command plus ↵ runs in a new bottom tab and then offers "Save as configuration". Empty state: a single "Create run configuration" row that scaffolds `cargo run` and `cargo test` from Cargo.toml.

### 3.6 Results inside the editor

- **Peek frame** (⌘U usages, ⌥⌘B implementations, ⌘B with several targets): inserted below the caret line, editor width minus 12, up to 280 tall, radius 10, filled with `canvas` so it reads as recessed. List 40%, preview 60%. Header: "Usages 12 in 5 files", a read/write filter, open in tab. ↑/↓ move, ↵ jumps, Esc closes, ⌘↵ turns it into a panel tab. It stays open when focus returns to the code. Reads and writes are marked with `arrow-right` / `arrow-left` glyphs, not colour alone.
- **Quick fixes** (⌥↵): a list at the caret, max 320 wide, filtered by typing. ⌘P toggles a diff preview beside it (removed lines `error` at 15%, added lines accent at 15%). When nothing applies it says "No actions here".
- **Rename** (⌃R): the symbol gets an `accent-tint` box with a 1px accent border, and a floating pill at the end of the line reads "Renaming `insert` · 7 usages · ↵ apply · esc cancel".
- **Problems dropdown:** 420 wide; severity pills in the header; each row has an icon, message and `:line`. The row at the caret expands into a severity-tinted card with the primary fix as a split button.

## 4. Panel behavior

- **Toggle (⌘1/⌘2/⌘3):** Fleet: a hidden panel opens and takes focus; an open but unfocused panel takes focus; a focused panel hides and focus returns to the last editor. **Glint (product-owner override):** panel keys (⌘B/⌘J/⌥⌘B) toggle at once like VS Code and Cursor; showing a panel leaves focus where it is, hiding the focused one returns focus to the editor. The title-bar buttons do the same.
- **Hide:** ⇧Esc hides the focused panel. ⇧⌘Esc hides all panels, leaving the editor alone; pressing it again restores them.
- **Focus:** Esc in any panel returns to the last editor. In the terminal, Esc goes to the program while it uses the alternate screen (vim, htop), and ⌘Esc leaves instead. ⌘T plus a tool name jumps to an open instance before creating a new one.
- **Resize:** drag the 8px gutter (hit area: the gutter plus 2px into each island). After 100ms of hover, a 2px accent line fades in over 120ms, centred in the gutter, with a `col-resize` / `row-resize` cursor. The layout reflows live while dragging. Double-click a gutter to reset the default size; ⌃⌥ + arrows resize the focused panel by 16.
- **Maximize:** ⇧⌘', or a double-click on a panel's empty tab-row area, maximizes the focused island over the work area; the title bar and info bar stay. The same key restores it, and a `minimize-2` button sits at the right end of the maximized tab row.
- **Tabs and splits:** `+` opens Tools scoped to that panel. Dragging a tab onto another panel or half of an island shows an accent 10% fill and a 1px accent outline on the drop zone, and the tab floats as a chip with an accent ring. "Move Tab to Left/Bottom/Right Panel" does the same from the keyboard. A side panel holds at most 2 stacked splits (e.g. Files over Structure); the editor area is unlimited. Closing the last tab closes its split or panel.
- **Auto-show never steals typing focus:** run output and build failures appear unfocused; only a hit breakpoint takes focus.
- **Small windows:** if the editor would shrink below 360px, panels collapse right, then bottom, then left, and restore at their remembered sizes when space returns.
- **Persistence:** open/closed state, sizes, tabs and splits are saved per workspace in `~/Library/Application Support/Glint/workspaces/<id>/layout.json`, never in the repo.

## 5. Motion and density

| Element | Rule |
|---|---|
| Popups and menus | Open with a 100ms fade and a 4px rise, ease-out `cubic-bezier(0.2,0,0,1)`. Close with a 60ms fade. Content changes (tab switch, new results) are instant |
| Panel toggle | Layout reflows instantly, with no animated width and no text sliding. Panel content fades in over 80ms |
| Caret | Smooth travel of 60ms ease-out. Blinks 530/530ms, paused while typing. Pulses between 100% and 40% opacity on a 1.2s cycle while the language server is busy |
| Analysis "light up" | When the LSP becomes ready, semantic colours, inlays and the problems widget cross-fade in over 150ms |
| Toasts | Top right, 8px under the title bar, 336 wide, at most 3. The kit's toasts, in shadcn's stack and with its motion. Auto-dismiss after 5s unless they carry an action; hover pauses the timer |
| Tooltips | 500ms delay, or instant if another tooltip was visible in the last 300ms. Always include the shortcut |
| Hard limits | Nothing longer than 200ms, except the kit's toasts (500ms). No springs, no bounce or overshoot. With macOS Reduce Motion on, all fades are 0ms and the caret jumps |
| Speed budget | Input feedback within one frame (8ms at 120Hz). First window frame under 150ms. File tree under 300ms. Typing never waits on the LSP |

Density rules:
- 4px grid with paddings of 6 (island inset), 8, 12 and 16. Rows are 24 in trees and lists and 28 in popups; tab pills 26, panel inputs 28, popup input 36. Compact mode: 22px rows, 6px gutters, 13/20 code.
- Mono is wide (about 7.2px per character at 12px): short labels, filename only in tabs, middle ellipsis for paths, icon-only title-bar buttons with tooltips.
- Islands have no shadow, and floating surfaces get exactly one shadow level. Nested radii stay concentric: island 14, inset 6, tab pill 8.

## 6. Screens to mock up next

1. **Main window, default state (1440×900).** A Rust workspace: left panel with Files (active, tree selection) and Git; focused editor with 3 tabs (one italic preview, one dirty); problems widget `1 ⨯ 2 ⚠`; Terminal in the bottom panel; right panel closed; full title bar with branch ↑2 and indexing progress; complete info bar. Variant B: all 3 panels open and focus in the Terminal, so the editor's active tab turns neutral and the Terminal's turns emerald.
2. **CommandPopup in 5 states:** Go to with an empty query (RECENT); Go to with `buf` typed (chips, match highlights, preview); Actions (kbd chips, a dimmed row, the ⌥↵ hint); Tools (ACTIVE / NEW); no results with the cross-tab action row.
3. **Empty states:** the welcome window (tiles for Open… ⌘O, Clone from Git… and New File ⌘N, plus recent workspaces with name, path and branch); the empty editor (keycap tiles ⌘K Go to, ⇧⌘K Actions, ⌘N New file, then RECENT FILES); the empty Files panel (primary "Open… ⌘O", secondary "Clone from Git…").
4. **Diagnostics:** the open Problems dropdown with the caret-line card and its primary-fix split button; the ⌥↵ list with diff preview; the bottom Problems tool grouped by file.
5. **Git:** the Git tool (message box with a `sparkles` button, Commit, Staged and Unstaged groups with checkboxes on the left, Unsynced footer with a contextual button); the branch popup from the title bar; the stacked multi-file Diff tab with per-hunk checkboxes; the gutter hunk peek toolbar `↓ ↑ Stage Revert Diff ×`.
6. **Run and Debug:** the ⌘R popup (running dot, Run/Debug chips, empty state); a bottom run-output tab with a floating `rotate-ccw` / `square` pill; the right-panel Debug tool paused at a breakpoint (Processes, Threads & Frames, Variables + Watches) with the suspended-line band.
7. **Results inside the editor:** a usages peek frame between lines, the inline rename pill, and the Find bar stacked under the problems widget.
8. **Panel mechanics sheet:** gutter hover line, tab drag onto a half-island drop zone, a maximized island, 2 stacked side splits, and the title-bar panel toggles open and closed.
9. **Settings tab:** GLOBAL | WORKSPACE tabs, left navigation, rows generated from the schema with a scope chip and "Edit in settings.json", and one search box across every key.

## 7. What we deliberately do NOT copy

Fleet's criticised parts:
- **Smart Mode as a switch you had to turn on.** Features quietly did less until you enabled analysis. Glint asks one trust question per workspace as an inline banner, not a modal; then language servers start on their own, and `zap` is only a status indicator.
- **Settings that exist only in JSON.** Glint generates the Settings UI from the schema, so every key can be found in the UI. JSON stays the source of truth.
- **Gap-only separation inside one island.** Side-by-side diff panes and the Markdown preview get a 1px `border` divider.
- **A Files tree with no folder icons.** Glint shows Lucide `folder` / `folder-open` in `fg-subtle`.
- **Git gaps:** checkboxes stuck on the right, no stash UI, no staged/unstaged split, the changed-file list shown twice (Git tool and Diff tab), 3-way merge left behind a flag. Glint puts checkboxes on the left, adds Stash and Staged/Unstaged sections, scrolls the Diff tab to the clicked file instead of listing it again, and plans a merge view for P1.
- **A silent limit of 10 open tabs.** Glint has no hard limit.
- **Hard-to-find actions.** Glint keeps a full native macOS menu bar that mirrors every action, and ships keymap presets so IntelliJ and VS Code users don't have to relearn shortcuts.
- **A slow first impression** (JVM startup, long indexing). Glint meets the speed budget in §5.
- **Buttons for features that don't exist yet.** No Collaboration button in v1; its presence design (avatars, caret flags, follow mode) waits for P3.
- **Second accent hues.** Fleet used blue for focus and violet for AI. Glint uses emerald only and marks AI with Lucide `sparkles`.

Proprietary material, never copied:
- **Names as product terms:** "Fleet", "Smart Mode", "Islands", "Interlines", "Code With Me", "JetBrains AI". Glint's UI words are "panel", "Peek", "Code intelligence" and "Assistant".
- **Artwork:** logos, the Fleet product icon, the AI spiral glyph, Fleet's icon set, its file-type lettermark badges and its striped panel-toggle glyphs. Glint uses only Lucide.
- **Colour and type:** Fleet's colour ramp, its Dark / Light / Purple themes, its syntax palette (teal keywords, pink strings) and its Inter Variable type scale. Glint builds its own syntax theme on nova neutrals.
- **Content:** screenshots, GIFs, documentation text, the keymap PDF and Fleet's empty-state copy; Glint writes its own words. JetBrains Mono is OFL-licensed, so we bundle it with its licence.
