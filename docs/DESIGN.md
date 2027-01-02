# Glint — design

Two decisions from the product owner drive everything:

1. **Visual style = shadcn/ui preset `b2BVC6P0i`**: style *nova*, neutral (achromatic) grays,
   **emerald** accent, radius 10px, **JetBrains Mono for the entire UI** (body, headings,
   code, terminal — `fontHeading: inherit`; a person may give the interface another font, see
   "Fonts"), Lucide icons. Tokens live in
   `crates/glint-theme` ("Nova Emerald Dark/Light"). Never hard-code colors or sizes.
2. **UX = JetBrains Fleet**: "islands" layout, ⌘K-first navigation, minimal chrome.
   Plus **VS Code-level configurability** (all behavior in JSON) and **VS Code keymap** by
   default with a first-run import from other editors.

Mockups (open the HTML to read exact sizes and colors): `docs/design/mockups/`
- `FleetMain` — the main window. `FleetGoto` — unified ⌘K popup (text-search mode).
- `FleetEdit` — Git island, diff, split editors, completion popup.
- `FleetSettings` — settings.json with schema completion + generated settings UI.
- `FleetWelcome` — no folder open. `FleetOnboard` — first-run import from other editors.
- `Nova*` — earlier explorations in the same palette (inset sidebar variant, light theme).
- `ReleaseNotes` — the Release Notes tab. `ReleaseNotesReady` — an installed update: the
  toast and the version in the status bar.
- `MarkdownPreview` — the Markdown preview beside its editor (its `mode` and `entry` tweaks
  show the tab and the entry points). `MarkdownPreviewStates` — an empty file, an image
  that is not there, a link under the pointer.

## Who decides what: shadcn = look, Fleet = layout and flows

The product owner's rule: **every visual decision comes from shadcn** (the preset above:
colors, typography, radii, borders, shadows, focus rings, and the look of every control —
buttons, inputs, tabs, lists, menus, popovers, dialogs, toasts, badges, kbd, switches).
**Fleet only informs layout and user flows**: where things are, which panels and tabs
exist, how navigation, focus, panels, search, runs and git flows behave.

`docs/design/fleet-ux-spec.md` is the detailed, research-backed spec for that layout and those flows
(window anatomy, title-bar items, panel behavior, CommandPopup modes and ranking, peeks, shortcuts,
motion timing, what not to copy). **Ignore the spec's visual styling** wherever it prescribes one
and use the shadcn equivalent instead:

| Fleet spec says (visual) | Glint does (shadcn) |
|---|---|
| Islands without border | Islands are shadcn **Card**s: `card` fill `#171717`, 1px `border` (white/10%), radius 14 (`rounded-xl`), no shadow in dark, `shadow-sm` in light |
| Focused island's active tab = emerald tint + emerald border + emerald text | shadcn **Tabs**: active trigger = `input/30` fill + 1px `input` border + `foreground` text in the focused island; in other islands the active tab is `foreground` text with no fill; inactive = `muted-foreground` |
| CommandPopup input with emerald border/ring | shadcn **Command** in a Dialog: the search field without its box, over a line from side to side (the owner); groups with `text-xs muted-foreground` headings; items `rounded-md`, selected = `muted` `#262626`; `CommandShortcut` on the right |
| Focus = emerald | Focus rings are the neutral shadcn `ring` (`#737373`/50%, 3px) |
| Fleet type scale/sizes | shadcn sizes in JetBrains Mono: UI 12–13px, `text-xs` labels, buttons/inputs `h-8`/`h-7`, rows 26–28px |

Emerald (primary) is used exactly where shadcn uses `primary`: filled primary buttons,
checked switches/checkboxes, progress, badges/dots that signal state, the logo mark, the
editor caret and fuzzy-match characters. Layout numbers (38px title bar, 28px info bar, 8px
gaps, 300/340/260px panels, 720px popup) come from the theme tokens.

Precedence when sources disagree: **product-owner decisions > shadcn (visuals) / Fleet
spec (layout and flows) > theme tokens > mockups**. The mockups predate both refinements.

Product-owner decisions that override the spec:
1. **Default keymap = VS Code.** Presets for JetBrains, Sublime Text and Zed sit beside
   it. (The spec's own shortcut table was a `fleet` preset until 0.1.1; Fleet was
   discontinued, and a settings file that still names it gets VS Code.) With the VS Code keymap the CommandPopup opens as: ⌘P All, ⇧⌘P
   Actions, ⌘T workspace symbols, ⇧⌘O symbols in file, ⌃G line, ⇧⌘F Search, ⌘, settings;
   panels: ⌘B left, ⌘J bottom, ⌥⌘B right, ⌃` terminal. (⌘K is a chord prefix in VS Code.)
   Panel keys toggle at once, as in VS Code and Cursor: showing a side panel leaves focus
   where it is, hiding the focused one returns focus to the editor (no Fleet "focus it
   first" step). ⌘J shows the bottom panel with the keyboard in it (product owner: "⌘J
   should focus the terminal right away"), so the terminal is ready to type in; ⌘J again
   hides it and the editor has the keyboard back. ⌃` and the Focus commands are the other
   ways into a panel. What has the keyboard is in sight, and so is what the person opens: an
   island maximized with ⇧⌘' gives way to it, as VS Code's maximized panel does for a file that
   opens, and the panel keys show the panel behind it.
2. **First-run setup** with the import from other editors (see `FleetOnboard` mockup) —
   not in the spec. The product owner's rule: the first launch shows **one page** that
   welcomes and sets up together, in place of the welcome page of a window without a
   folder: the logo and version, the look — dark or light, an accent, the grays and a
   style, the Nova themes the theme picker offers (product owner: more themes than the two it had;
   17 accents as dots, Neutral / Stone / Zinc / Gray / Slate and the eight shadcn styles as chips,
   each shown at once in the whole window and written as `workbench.colorTheme`,
   `glint.theme.baseColor` and `glint.theme.style`) — "Moving in from another editor?" (editors
   found, what to bring over and its preview, keymap presets) and a bar pinned at the bottom with
   the main button, "Start fresh", "Open Folder… ⌘O" and "Skip esc". Import, Start fresh or Skip
   ends the first run (`state.json` `onboarding_done`) and the window shows the usual welcome page;
   a notification says what was written. A folder opened before that takes the setup along as its
   "Get Started" tab, choices kept. Inside a folder the setup is that tab: two steps, Theme and Move
   in (Glint's own steps, which only show where the setup is), and never an offer to open a folder (one is open). "Import Settings" (⇧⌘P, the Glint menu,
   the title-bar gear) opens it at the import; with no folder open it shows the page. The main
   button says what it will do: "Import from VS Code", "Import from VS Code with JetBrains
   shortcuts" when another preset is picked, "Start with Zed shortcuts" when there is nothing to
   import.
   - What a page offers but Glint has not built yet (product owner: what is not built must be
     marked, or it misleads) reads faint and is tagged **Soon** by the same rule that greys a
     command out in ⇧⌘P (no action behind its id). Choosing it still says it is not available; once
     it is built the tag goes by itself, as it went from "Clone Repository…" on the welcome page and
     "Clone from Git…" in an empty Files panel when Git: Clone came.
   - A window without a folder shows the tabs opened in it — New File and Settings from the welcome
     page (product owner: there they opened nothing), or ⌘N — as the editor alone, its empty panels
     left out; the welcome page is back once the last tab closes. A command run with nothing focused
     (a click on the welcome page moves no focus) starts from the workspace, so its handlers get it.
3. **Caret blink default `smooth`** (fade), configurable via `editor.cursorBlinking`.
4. **Zoom = the whole window**, as in VS Code and Cursor: ⌘+ / ⌘= / ⌘− / ⌘0 scale
   everything by 20% per level (`window.zoomLevel` is the starting level), through GPUI's
   window zoom (`vendor/README.md`). The info bar shows the level (e.g. `120%`) while it
   is not 100%; a click resets it. In a drawing that an extension edits these keys zoom the
   drawing, as in the drawing programs people come from; the View menu still zooms the window.
5. **Destructive confirmations are modal** (shadcn AlertDialog): the window dims under
   `surface.scrim`, a centered 440px card asks, Cancel (outline) and the action
   (destructive) sit bottom right; ↵ / esc answer through the owning tool. Moving to the
   Trash offers "Don't ask again" (writes `"explorer.confirmDelete": false`, as VS Code);
   a permanent delete always asks. An inline card in the panel corner was easy to miss.

## Own components only where shadcn has none

Product owner, 2026-12-28: "we make our own kit in Rust that shows everything one to one as shadcn",
"everywhere, for consistency"; "only the notifications should be at the top right, and not at the
bottom". The kit is `crates/glint-kit`: every component of shadcn, whole, drawn from shadcn's own
sources, with gpui-base for focus, keys and text input. All 64 are in it, also those that Glint has
no place for yet, such as the calendar and the charts. gpui-kit's own components (gpui-component)
repeat shadcn with numbers of their own, so they do not show how shadcn looks, and they are not in
the build: `deny.toml` fails when one comes back. shadcn's registry shows it:
`https://ui.shadcn.com/r/index.json` lists its components, and
`https://ui.shadcn.com/r/styles/base-nova/<name>.json` has each, where 1 rem is 14 px in Glint.
Below, "the kit" is `glint_kit`, which has a file for each component. What shadcn has none of is
Glint's own: the steps of the first run, a rating's stars, the status bar, a row of a tree, a share
as a ring.

Glint writes a component of its own only when shadcn has none, or where the kit's cannot do what
DESIGN.md asks (a size table, a platform as a value, Fleet's layout).

- **Every own component says so.** Its doc comment has a line `shadcn: <the kit or shadcn
  analogue, or none> …` with the reason the kit's is not used (`IconButton`: the named
  sizes below; `Kbd`, `TitleBar`: the platform is a value, not `cfg`).
  `crates/glint-ui/tests/owner_rules.rs` fails on a `pub` or `pub(crate)` type deriving
  `IntoElement` under `crates/*/src` without one, and review refuses a reason that is not
  there.
- **No buttons drawn from a `div`.** Something that looks and acts like a button is kit's
  `Button` (text) or `glint_ui::IconButton` (icon), not a `div` with `cursor_pointer` and
  `on_click`. Rows of lists and trees are not buttons. shadcn's sizes: 28 px, `.small()` 24.5,
  `.xsmall()` 21; in a row of a list or a tree (24 px) a button is `.xsmall()`, so that the row keeps
  its height. A button without a variant is the filled one; the usual one in Glint is `.outline()`.
- **Links** are `glint_kit::link::Link` with `.inline(true)`: in the color of the words around them and
  underlined, as shadcn draws a link in a text. shadcn's other form, words in the accent, is not used:
  Nova's dark accent on a card has a contrast of 2.4 to 1, too little to read. A button of the `link` variant is underlined at rest the same way.
- **Dialogs** are `glint_ui::DialogCard`: the scrim and a card from the parts of
  `glint_kit::dialog`, as shadcn's: 14px of padding, a title, a body, and the buttons at the right
  on a strip along the bottom edge. In a low window the body scrolls, and the title and the buttons
  stay in sight. The view that asks draws it: the kit's own `Dialog` opens in the window's dialog
  layer, away from the view that owns the question, its keys and its fields.
  `crates/glint-ui/tests/owner_rules.rs` fails on a scrim painted anywhere else. A × in the corner
  does what Cancel and Esc do (`.on_close(…)`). A question that has to be answered (`.asks()`,
  shadcn's `AlertDialog`) has none.
- **Menus** are the kit's `PopupMenu`, and their rows `glint_ui::menu::command_row`: a label, and at
  the right the key the keymap gives its command. ↑ and ↓ move, ↵ runs, → and ← open and close a
  submenu. The keyboard goes back to where it was before the command runs, so the command acts
  there. A row that cannot be chosen now is dimmed, passed over by the arrows, and says why in its
  tooltip (`dimmed_row`). A menu that opens by itself, not from a kit button, is held in
  `open_menu.rs`. ☰ is a list of the menu names, each with its entries in a submenu; Esc closes both
  at once, as the kit does (← goes back one).
- **Toasts** are `glint_kit::toast`: at the top right, 8 px under the title bar, 336 px wide, at
  most three, in shadcn's stack: those behind take the height of the one in front, show 10.5 px of
  themselves, each a tenth narrower, and under the pointer the stack opens. A toast comes from under
  the title bar in 500 ms, and goes after 5 seconds, but not under the pointer and not when it has a
  button; its × is always there. The icon and the × are level with the first line of the words, as
  in shadcn's `Alert`, and not in the middle of the height, as in its toast: ours say more than a
  line or two (the owner, 2026-12-31). One button stands beside the first line while every line has
  room there; else it goes under the words, which take the whole width, and so do several (the
  owner, 2026-12-31). Words that change while the toast stands (a clone's progress) are one line,
  cut where the toast ends, and have the button under them from the start: Cancel does not jump. The
  record behind the bell (`glint-base/src/notifications.rs`) decides which toasts there are, and
  `notices::Toasts` keeps the screen the same as the record: code changes the record and never
  pushes a toast itself. The stack is drawn inside the workspace: menus and pickers open above it,
  and Esc and the other keys work with the keyboard in a toast. New words (a clone's progress)
  change inside the toast that stands there.
- **The bell's list** keeps what the toasts said, newest first, each with its toast's buttons under
  the words (the owner, 2026-12-31): opening the bell takes the toasts away, and what they offered
  must not go with them. A button is there only while it has something to do: Install goes once the
  extension is installed or being installed, Trust Folder once the folder is trusted or no tab
  shows it any more, Undo once it is undone. One whose work Glint cannot see (an extension's
  answer, Try Again) goes when it is pressed, here or in the toast. Of entries that offer the same,
  only the newest has the button. A press closes the list and does what it says, but Dismiss takes
  only its row; the keyboard stays in the editor. Which button lasts how long is one `match`,
  `glint-app/src/workspace/notice_buttons.rs`, and a command it does not name can be pressed once.
- **Small pieces** are in `glint_ui::pieces`, each the kit's: `count_badge` (a count on an icon, for
  which shadcn has no component), `count_tag` (a count in a row: `Badge`), `separator` and
  `vertical_separator` (`Separator`), `avatar` (initials in place of a picture: `Avatar`, gray),
  `ProgressRing` (a share as a ring; shadcn's `Progress` is a bar). A field with buttons in it is
  `Input` with `prefix` or `suffix`, never a frame drawn around a bare field. A field in a form
  stands in a `Field`, with its label, its help and what was refused: the refused one is red with
  its label, and a click on the label goes to it. Every field is 28px high, but for the one a row is
  renamed in (`row_field`, 21px). In a form and in the settings a choice of one answer is a
  `Select`; elsewhere it is still a menu with a tick. A choice of one in a card is marked with
  `RadioGroupItem`.
- **Cards** are `glint_ui::Card`: shadcn's small `Card`, 10.5px inside, with a title beside a 14px
  icon, what it says, and its buttons in a strip along the bottom edge, where they wrap. Its border
  says what it is: the hairline when it tells, its color when it asks (`asks`), that color with a
  faint fill when it is about something to be careful with (`tinted`).
- **Nothing new is drawn by hand.** `crates/glint-ui/tests/owner_rules.rs` reads every `div()` under
  `crates/*/src` and finds what looks like a scrim, a popup, a line, a tag, a field's frame, a card
  or a button. Those that stay are in `owner_rules.txt`, counted, each with its reason; one more
  fails the tests, and so does one fewer until the number is lowered.

## Esc closes every layer

Product owner (2026-12-16): any modal or popup closes on Esc. Every modal,
dialog, popover, menu, picker and popup closes on Esc, wherever the keyboard is, as in VS Code.
One press closes the topmost layer only; the next press reaches the one below, then the editor.
A modified Esc (⇧Esc and so on) is not this rule's.

- **A layer that takes the keyboard** (a Glint picker, a kit menu or popover, New Task) binds
  Esc in its own key context and closes on it. Its context is in
  `glint_ui::escape::OWN_ESCAPE_CONTEXTS` when an outer layer must leave Esc to it.
- **A layer that does not take the keyboard** (the bell's list, a chat
  row's context menu, a dialog whose card holds the focus) registers with
  `glint_ui::escape::register` when its owner is made. Glint sees every Esc before any key
  binding does and asks the window's registered layers, newest first, to close their topmost
  one. Without that, the editor's or a panel's own Esc takes the key and the menu stays open.
- Tab and ⇧Tab go round inside an open dialog and do not reach the window under it
  (`DialogCard`); ↵ and Space press the button, or tick the box, that has the keyboard, also in a list's
  header.
- A new floating layer (`deferred(` or a `DialogCard`) either registers or gets a line in
  `crates/glint-ui/tests/owner_rules.txt` (its kind is `layer`) that says how Esc closes it; the
  test of the same name fails otherwise. `crates/glint-app/tests/escape.rs` opens each kind with the editor
  focused and presses Esc.
- The panel of side questions is a part of its chat, not a floating layer: Esc closes it with the
  keyboard anywhere in that chat, before it stops the turn. So is the goal opened in full over the
  field: Esc folds it after that panel and before the turn.
- Toasts are not layers here: Esc hides them only when nothing else takes it (an agent's
  Esc stops its turn first).

## Color themes

The preset (Neutral grays, Emerald accent) stays the default, and the product owner asked
for the rest of shadcn's palette both ways (`crates/glint-theme`):

- **Nova accents × base colors**, as shadcn Create offers them. `Nova <Accent> Dark|Light`
  takes any of the 17 Tailwind accents (Amber … Yellow; Emerald is the preset), and
  `glint.theme.baseColor` picks the grays: `neutral` (preset), `stone`, `zinc`, `gray`,
  `slate`. Colors are Tailwind v4's OKLCH palette converted to sRGB (`palette.rs`,
  generated from `tailwindcss@4.1.11`'s `theme.css`). A base swaps every pure neutral gray
  for the same shade of that base (white/black and their overlays stay); an accent swaps
  every emerald shade in the accent fields for the same shade of the accent, alpha kept.
  Semantic colors (git, diagnostics, syntax, terminal ANSI) never change.
- **shadcn CSS files**: any theme copied from ui.shadcn.com/themes or tweakcn, saved as
  `~/.config/glint/themes/<name>.css`. `:root` becomes `<Name> Light` and `.dark`
  `<Name> Dark` (appearance from the background's luminance). Colors may be `oklch()`,
  `hsl()`, bare v3 HSL triples, `rgb()` or hex. Mapping: `background` → canvas;
  `card` → islands, editor, terminal; `popover` → menus and popups; `foreground` /
  `muted-foreground` → text; `accent` → selected rows; `border` / `input` / `ring` →
  borders and focus; `primary` / `primary-foreground` → the accent (buttons, caret,
  selection, matches); `destructive` → errors and deletions; `--radius` → radii
  (sm r−4, md r−2, lg r, islands r+4; another style scales its own from r). The file's
  fonts are ignored (JetBrains Mono stays).
- **Fonts** (product owner): `editor.fontFamily` is the font of code, and of the whole interface
  until `glint.ui.fontFamily` names another for tabs, menus, the file tree, chats and dialogs
  (`system-ui` is the system's own, on Linux the first installed of its desktops' fonts). Both are
  lists that fall back left to right; a missing interface font falls back to the code font. The rest
  of a list draws the letters its first font lacks, and the system's own font ends the interface's:
  Russian beside Anthropic Sans is San Francisco on macOS, as in Claude. The interface's font may be
  proportional, so whatever is code or lines up in columns (the editor and its completions, diffs,
  commands and their output, the terminal) asks for `font.code_family`, never for the one it
  inherits.
- **shadcn styles** (product owner), `glint.theme.style`: the shape of every theme beside its
  colors, as shadcn Create's Style menu (`style-*.css` in shadcn-ui/ui). Glint takes each style's
  geometry: corners on the theme's `--radius` (r = 10 for Nova; multiples of r on shadcn's scale),
  the height of rows / tab pills / island headers, and the islands' shadow on light themes. Fonts
  stay JetBrains Mono (Sera's serif headings and uppercase labels are not taken).

  | Style | Corners xs/sm/md/lg/xl, islands (r = 10) | Rows / tabs / headers | Islands (light) |
  |---|---|---|---|
  | Vega | 4 / 6 / 8 / 8 / 14, 14 | 26 / 28 / 40 | `shadow-xs` |
  | **Nova** (default) | 4 / 6 / 8 / 10 / 14, 14 | 24 / 26 / 36 | `shadow-xs` |
  | Maia | 6 / 10 / 14 / 18 / 26, 18 (pills) | 26 / 28 / 40 | none |
  | Lyra | all square | 24 / 26 / 36 | none |
  | Mira | 4 / 6 / 8 / 8 / 14, 10 | 22 / 24 / 32 | none |
  | Luma | 8 / 12 / 18 / 22 / 26, 26 (pills) | 26 / 28 / 40 | `shadow-md` |
  | Sera | all square | 28 / 30 / 42 | `shadow-sm` |
  | Rhea | 6 / 10 / 14 / 18 / 22, 22 | 24 / 26 / 36 | `shadow-sm` |

  What each radius is for: `xs` tiny controls inside others (a tab's ×, thumbnails,
  symbol badges), `sm` tree rows, key chips and small chips, `md` buttons, tab pills and
  list rows, `lg` popovers, menus, dialogs and GPUI Kit's buttons and inputs, `xl` the
  command palette, `panel` the islands. Nothing draws a fixed corner radius: a new
  component takes one of these, so every style reaches it.

- **VS Code color themes** (product owner: support any extension from Open VSX; the first step,
  which runs no extension code): the color themes any VS Code extension contributes, from the
  extensions installed in Glint (Open VSX, `.vsix`) or already in VS Code, Cursor, VSCodium or
  Windsurf (`crates/glint-extensions`, no GPUI). A theme starts from Nova of its look (`uiTheme`),
  follows `include`, and its colors go where Glint uses them (`crates/glint-theme/src/vscode.rs`):
  `editor.background` → editor and gutter; `sideBar.background` → islands; the first of title bar,
  tab strip and activity bar backgrounds that is darker than the islands → the page (else the
  islands darkened, as Nova's page is darker); `sideBar.border` / `widget.border` → island outlines
  (never `panel.border` or `editorGroup.border`: VS Code draws those between groups, and Dracula's
  are purple); `list.*` → hover and selected rows; `focusBorder`, `activityBarBadge.background` →
  the accent; `editorError.*`, `gitDecoration.*`, `editorLineNumber.*`,
  `editor.selectionBackground`, find, bracket, indent guide and diff colors, `terminal.ansi*` →
  their Glint places. Tokens: each highlight category stands for typical TextMate scopes (a function
  is `entity.name.function`), and the theme's `tokenColors` are matched as VS Code matches them (dot
  prefix, most specific wins, a later rule wins a tie, a selector with a parent only when no plain
  one applies); `semanticTokenColors` fill what the rules leave, then the foreground. `.tmTheme`
  files are not read yet.
- **File icon themes**, `workbench.iconTheme` (VS Code's key; `vs-seti`, the built-in
  Seti glyphs, by default): an extension's icon theme (Material Icon Theme,
  vscode-icons …) draws its own SVG/PNG icons in their colors, 16px, SVGs rasterized at
  the window's scale. Files resolve as in VS Code: name, extensions longest first,
  language, default; folders by name, open or closed; the theme's `light` section on
  light themes. What it does not cover keeps Seti (files) and Lucide (folders). Icon
  themes drawn from a font (VS Code's own Seti, Monokai Pro's) are not read yet.

`workbench.colorTheme` holds the name (with `window.autoDetectColorScheme` the preferred
dark/light key). **Color Theme…** (⌘K ⌘T, Glint menu) lists Nova Dark, Nova Light, From
files, From extensions (each with its extension's name; typing an extension's name finds
its themes) and More ("Base Color…", "Style…", "File Icon Theme…", "Open Themes
Folder…"); **File Icon Theme…** lists Seti and the extensions' icon themes, previewed the
same way; **Theme Style…** opens the
styles directly, each with a corner in its shape, its description and row height; a dot shows each theme's accent,
moving through the list previews it at once, ↵ keeps it and esc puts the old one back.
**Toggle Light/Dark Theme** keeps the accent and base (Nova Violet Dark ↔ Nova Violet
Light, a file's Dark ↔ Light).

**The Extensions view** (product owner, 2026-12-04: no tabs, but `@installed` and the like): as VS
Code's, one search field with `@` filters over one list, in a side panel; every extension opens in a
tab of its own. The tool **Extensions** (Lucide `blocks`) lives in the left island and is in no
panel until asked for: View: Show Extensions (`workbench.view.extensions`, VS Code's id; ⇧⌘X,
Ctrl+Shift+X off the Mac), a command below, or the Tools list. The key brings it to the front with
the keyboard in its field; pressed again it hides nothing, as ⇧⌘E.

- **Top to bottom:** the tools' top row: the field ("Search Extensions"), **Clear Search** while there
  is text and **Filter Extensions** (a menu of the filters, with Categories); the groups. No section
  switch and no hint line; a button's tooltip names its key.
- **Groups**, each with its count, collapsed by a click on its heading (remembered with the
  window): **Installed** (Glint's extensions, then the ones installed by Glint from Open VSX
  or a `.vsix`, then other editors'), **Glint Store** (what is not installed), and **Popular
  Themes on Open VSX** (an empty field; **Open VSX** when searching). An extension is listed
  once. Under `@openvsx` and `@popular` the list is Open VSX's answer alone, an installed one
  marked **Installed** in its place, with its gear and no Install (the owner, 2026-12-05). A group says its own state in its place ("Loading the extension store…", the offline
  line with Try Again, "Searching…", "Open VSX did not answer: <why>", "No extensions
  match").
- **A row** is two lines (`ToolRow`): its initials, the name, its state if it has one ("Disabled",
  "asks for more") and at the right the button that acts (Install, "Update to 1.1.0", Stop, Install
  Guide, Show Glint's Extension) and a gear with the rest (Choose Theme, Uninstall, Disable or
  Enable…); under them what one chooses by (stars and installs, a publisher), then the description.
  Who made it, its version and what it gives are in the words' tooltip and on its page. A state with no
  room beside the name leads the second line: a sentence at any width, "asks for more" and
  "Disabled in this project" under 380 px, each under 280. The name keeps 60 px and the button stays
  whole.
- **`@` filters:** `@installed`, `@enabled`, `@disabled` (only Glint's extensions can be turned
  off), `@updates` / `@outdated` (only store extensions are checked), `@popular`, `@store` (Glint's
  store), `@mcp` (connectors: extensions that give MCP servers, in Installed and Glint Store),
  `@registry` (the MCP Registry alone), `@openvsx` (Open VSX alone), `@category:themes` (also
  `snippets`, `"programming languages"`, `formatters`, `linters`, `"mcp servers"`: what a Glint
  extension gives, what another's `package.json` says, and Open VSX's own filter). Filters and words
  add up. A filter Glint does not have says so ("Glint has no @recommended filter."). Typing `@`
  suggests them; ↵ or ⇥ takes one, Esc closes them. The first four and `@mcp` send nothing to Open
  VSX. A connector's row says how it works after who it is from: "by Glint · Remote · OAuth or an
  API key", "by Glint · Local · needs Node.js".
- **The MCP Registry**: thousands of servers that Glint does not review, read from Glint's hourly
  copy of the official registry (`glint.mcp.registryUrl`). Only `@registry`, and `@mcp` with words
  typed, ask it: then they get the MCP Registry group after Installed and Glint Store; plain words
  and `@mcp` alone ask it nothing. The group opens with an amber line that Glint does not review
  these servers. A row says its registry name and how it runs (Remote, npx, uvx, Docker), and
  Installed, or "Installed 0.3.0" with "Update to 0.3.1"; one Glint cannot run says why where the
  state goes. Install opens a review before anything is written: what it may do, the command or URL
  as it will run, what in Docker's arguments reaches this computer in amber, what it needs that is
  missing, and a field per variable (secrets masked, to the keychain). The group also says when the
  copy is still being built, when it could not be reached (with Try Again) and when
  `glint.mcp.registry` is off.
- **Opening** (the owner, 2026-12-04): a click previews the extension's page and keeps the
  focus in the list; ↵ or a double click keeps the page and moves to it. ⌘↵ uninstalls, ⌥↵
  turns off or on. Installing is the row's button.
- **What changes elsewhere** (a setting, an install, another window) leaves the selection on
  its row and the list where it was scrolled to, so ⌘↵ acts on what was looked at.
- **Closed and opened again** in the same window, the view is as it was left: its words, its
  row and its collapsed groups (the owner, 2026-12-05).
- **Online** (the owner, 2026-12-04): opening the view (the key, a command, or its first draw
  in a restored window) asks the store at most once an hour and Open VSX's popular themes
  when they are over an hour old; coming back by the key or a command counts, a click on the
  tool's tab does not. Typed text asks Open VSX after a pause when nothing fresh is kept.
  On Open VSX alone (`@openvsx`, `@popular`) it asks Glint's store nothing and checks no
  Node.js; the store's list is read only for the pointers below, when none was ever kept.
- **The count** on the tool's tab: the extensions with an update waiting, as Git's changes
  (`glint.extensions.countBadge`, on).

**An extension's page**: one tab per extension, in the editor area, as VS Code's. The head
(the square, the name, publisher, version, where it is from, an Open VSX one's downloads, the
description), the buttons that act, then **Details** (what the window says under its list),
**README** and **Changelog**: an installed extension's from its folder, an Open VSX one's
fetched from the registry when the page opens (the owner, 2026-12-04), none for a store
extension that is not installed. Markdown preview's rules: only https images load, https
links open in the browser. Uninstalled, the page offers Install again or says "This
extension is no longer installed." Insert Snippet there goes to the editor active last, or
says "No editor". Pages that are kept come back with the window and go online only when
shown.

**What an extension's code shows** is Glint's own and says whose it is:

- **Its commands** are in ⇧⌘P among Glint's, "Category: Title"; the category is the extension's
  name when it gives none. One turned off in the project is not listed there.
- **Its notifications** have the extension's name as their title, so none passes for Glint's. One
  with buttons waits until a button is pressed or it is closed, which answers "nothing". Newer
  toasts or the bell only move it to the bell's list, where its buttons still work. Answered or
  closed, it stays there as what was said, without its buttons.
- **Its pick list** is the palette's list in the window the command was run in, with the
  extension's words in the field and its name in the footer; Esc answers "nothing".
- **Its settings** are a section of the Settings page with the extension's name, after Glint's own;
  a name already taken by another section has the extension's id after it.
- **In a folder that is not trusted** its command does not run and a notification offers Trust
  Folder; with `glint.smartMode` off one says so.
- **A failure** is one notification, "The Lua Tools extension stopped: it ran past its time.", not
  one for each call.

**The Extensions window** (Install from Open VSX…, which opens it with `@openvsx `): the same
list, filters and rows in the popup. It has no tab beside it, so the selected extension's
details stay under the list with the key hint line, ↵ does what the row's button says, and
Esc closes it. The box of details grows with what it says, up to 400 px, and scrolls past
that (the owner, 2026-12-02); a smaller window takes from the box and the list, which keeps
at least three rows, group headings counted among them (the owner, 2026-12-05).

**Which command opens what** (the owner, 2026-12-04):

| Command | Opens |
|---|---|
| ⇧⌘X, View: Show Extensions | the view, its field as left |
| Show Installed Extensions; Uninstall Extension or Tool without a name | the view with `@installed ` |
| Show Enabled Extensions; Disable without an id | `@enabled ` |
| Show Disabled Extensions; Enable without an id | `@disabled ` |
| Show Extension Updates; Update Extension or Tool without a name; Check for Extension Updates when some wait | `@updates ` |
| Clear Extensions Search Results | empties the field |
| Show Extension Store, Show Tools; Install Extension or Tool without a name | `@store ` |
| A notification's Review; Show Extension Store with an id; a notification's Show Tools for one tool | `@store `, its row, and its page |
| MCP: Browse Connectors; Browse Connectors… in MCP Servers | `@mcp ` |
| MCP: Browse the MCP Registry | `@registry ` |
| Install from Open VSX… | the Extensions window, `@openvsx ` |
| Install from VSIX… | the file dialog |

Commands that name an extension act without opening anything.

- **What Open VSX answered is kept** (product owner, 2026-12-02: opening Open VSX showed "loading"
  every time): the most downloaded themes and recent searches (32 answers in all), for the app, not
  for one opening of the view. A query asked before shows its kept rows at once. Open VSX is asked
  again, in the background, only when they are over an hour old (as the store's index: its lists
  change over days, and the old rows show meanwhile, so the hour sets how often Glint asks, not how
  long anyone waits). The newer answer replaces the rows and the selection stays on its extension. A
  failed refresh keeps the rows and says nothing. "Searching…" shows only for a query never asked.
- **The most downloaded themes are also kept on disk**, in
  `<cache>/extensions/open-vsx-themes.json` (`~/Library/Caches/Glint` on macOS), so a
  fresh start shows them at once too, with the same refresh. Searches are not kept on
  disk.
- **Install** downloads from Open VSX (checked against its published SHA-256), unpacks into
  `<config>/extensions` and says what it gave, with "Choose Theme". An extension with
  nothing Glint uses is not kept, and the notification says why: Glint runs no extension
  code. An install under way says **Installing…** and is not started twice, from any window.

**Glint extensions** (product owner: "Let's make it possible to write extensions for Glint at all"):
Glint's own extensions are a folder with a `glint-extension.json` (`docs/EXTENSIONS.md`): language
servers and the programs they download, color themes, file icon themes and snippets, all as data.
They live in `<data>/extensions` (not the config folder: they are not configuration), are read off
the UI thread at start, and act only when a file of their languages opens.

- **Installed** lists them first, above the VS Code
  ones. A row: the name, "by <publisher>", what it gives ("1 language server:
  TypeScript", "2 color themes", "snippets"), "from folder" for an author's, "Disabled"
  or "Disabled in this project" (the row dimmed), and the version at the right. One this
  Glint cannot read says why instead ("Needs Glint 0.7.0 or newer", or its manifest's
  first error) and can still be uninstalled.
- **Under the list**, the selected one: name, version and publisher, its description,
  what it may do — sentences Glint writes from the manifest, so they cannot differ from
  what happens ("Downloads typescript-darwin-arm64 7.0.2 from registry.npmjs.org,
  SHA-512 checked", "Runs it as the language server of … files, in trusted folders, with
  your user's rights", "Color themes: Dusk, Dusk Soft"; in the interface's language, as
  every place they show, the new mark and the update's notification too, while what an
  accepted version records is in no language, so a change of language never asks again) —
  and where it lives, as the
  system writes it (`~/Library/Application Support/Glint/extensions/typescript`,
  `%LOCALAPPDATA%\Glint\extensions\typescript`, `~/.local/share/glint/extensions/typescript`;
  "Linked from …" for a folder). A project's Disable adds "Disabled in this project's
  settings (.glint/settings.json), shared if it is committed".
- **Keys.** ↵ opens the theme picker on its themes when it has some and is on; ⌘↵
  uninstalls; ⌥↵ disables it for every project or enables it (Ctrl+Enter, Alt+Enter off
  the Mac). The hint line names only the keys that act on the selected row.
- **Install Extension from Location…**
  (`workbench.extensions.action.installExtensionFromLocation`, VS Code's id) asks for a
  folder and links it, not copied: an author edits it and runs the command again, which
  reads it again and restarts its servers. A wrong manifest is not installed; the
  notification gives its first error with line and column
  (``glint-extension.json:12:5: unknown field `languageServer` ``). One with a store
  extension's id takes its place until it is uninstalled, with its own downloads.
- **Uninstall** (`workbench.extensions.uninstallExtension`, `{"id": …}`): its servers
  stop in every window, then its folder and downloads go; for a folder extension only
  its record and downloads, the author's folder stays. A file still in use (a server
  that has not left yet, on Windows) goes at the next start, and the notification says
  so. Without an id it opens the view with `@installed `.
- **Disable and Enable** (`glint.extensions.disable` with `{"id", "scope": "user" |
  "project"}`, `glint.extensions.enable`), as VS Code's Disable and Disable (Workspace),
  write `glint.extensions.disabled`: the user's settings for every project, the
  project's `.glint/settings.json` for one (VS Code keeps the latter in its own storage;
  Glint makes it a setting, so a committed file disables it for everyone who opens the
  project). The two lists add up: a project cannot enable what the user disabled. A
  disabled extension gives nothing — servers, themes, icon themes, snippets — and its files
  and downloads stay, so enabling needs no network. **Each window follows its own project**,
  as in VS Code (product owner): an extension a project turns off gives nothing in that project's
  window — no servers, no row as on, none of its themes in Color Theme… and File Icon Theme…, none
  of its snippets for Tab or Insert Snippet — and keeps giving in the windows of other projects. The
  user's list turns it off in every window. The theme in use is one for the app: it falls back, as
  when its extension is uninstalled, when the user's list turns that extension off; a project's list
  leaves it on the windows and in every window's picker, selected. Files already open follow at
  once.
- **Formatters from extensions**: an extension can declare a formatter, a program that reads a
  file's text on its input and writes it formatted. It is used only where `editor.defaultFormatter`
  names it (as VS Code, and Biome and Ruff here); Format Document With… lists it for its languages
  where its program is found, and Configure Default Formatter… can make it the default. See
  Formatting.
- **Not here yet**: linters from extensions that Glint does not drive.

**Glint's store** (product owner: "an extension in the store, and when you open ts, js, tsx or jsx
files, offer to install it"): the view's **Glint Store** group, and Installed for what is installed
from it. Its index comes from `https://extensions.tryglint.dev/index.json`, built from the
repository `glinthq/extensions` (`infra/extensions-registry/README.md`).

- **Opening the view** asks the store for its index, at most once an hour: "Loading the
  extension store…". On failure, "Glint could not reach the extension store: <why>." with
  Try Again. With an index kept from before, that one shows under "Offline: the store as
  of 1 December", with Try Again, and Install asks the store again when pressed. An index
  past its expiry (the store's or the one kept) shows under "The store's list is out of
  date (1 December), so Glint cannot install or update now. Glint will try again.", and
  its rows offer no Install or Update.
- **A store row** says what it fetches on this system (its archive and downloads, "9.3 MB") with
  **Install**; installing, "3.2 of 9.3 MB" with **Stop**; an installed one is under Installed, with
  **Update to 1.1.0** when one waits ("Update to 1.2.0 · asks for more" when it asks for a new
  permission); "Needs Glint 0.8.0"; "No build for this system". One whose program runs with Node.js,
  on a machine without it, says **Needs Node.js** and offers **Install Guide** (Node.js's guide, as
  the agents' card) in place of Install, with Check Again in the group; installed, ⌘↵ still
  uninstalls it.
- **Search** as you type, over the index in Glint: the name, id, description, keywords and
  the languages its servers serve ("jsx" finds TypeScript). With nothing typed: Glint's own
  first, then the most installed, then by name.
- **The details** (under the window's list, and a page's Details): its name, its publisher (`glinthq on GitHub`),
  licence, version and date; its description; its repository (a link); what it gives; for a
  tool, its program's licence and maker ("Ruff: MIT, Astral") and when Glint uses it; its
  permission sentences, where an update marks the new ones **new**; and where it goes. The
  window's box under the list grows with what it says up to 240 px and scrolls past that.
- **Keys** (in the window). ↵ does what the row's button says; on an installed extension
  with themes it opens the theme picker. ⌘↵ uninstalls one installed from the store.
- **Installing** checks the archive against the index's size and SHA-256 (a mismatch
  deletes it and says so), fetches its downloads for this system, checked against the
  checksums the manifest pins, records the permission sentences it was installed with, and
  starts its servers for the open files in every window. The title bar says
  "TypeScript · Downloading 4.1 of 9.3 MB" meanwhile. A stopped or failed install leaves
  nothing. "TypeScript and JavaScript 1.0.0 is installed." when done.
- **Open VSX points to it**: an Open VSX row whose id a Glint extension stands in for
  (`standsInFor`) says "Glint's <name> extension does this", and its **Show Glint's
  Extension** leads to it. Prettier's, Biome's and Ruff's extensions point to Glint's this way. The pointers
  come from the store's list kept from an earlier look; with none ever kept, opening the
  view on Open VSX's rows asks the store for it in the background (the owner, 2026-12-02): the rows
  stay where they are and their note changes when it arrives. Offline, they say their
  downloads, nothing is said about the store, and the next opening asks again.
- **What Glint trusts.** An index only with the store key's signature (a second Ed25519
  key, compiled into Glint apart from the release key), a sequence no lower than the last
  one taken (the same one only with the same bytes), and before its expiry (30 days after
  it is published; the registry re-signs it weekly). A refused or failed fetch changes
  nothing: the index kept stays, in `<data>/extensions/store.json`. Installed extensions
  keep working either way.

**Installs, ratings and reviews** (the owner: "as people know them from VS Code's Marketplace";
connectors have them too, the MCP Registry's servers and Open VSX's extensions do not):

- **A store row** begins its second line with "★ 4.6 · ↓ 12.3k", before the description: a narrow
  view cuts the end, and half a number misleads. The arrow is the one of Open VSX's downloads. The stars show only from
  three ratings on; no installs, or a store that gave no counts, say nothing. A page's head says
  "★ 4.6 · 128 ratings · 12.3k installs". Counts are cut, never rounded up, and at most two
  hours old.
- **Reviews**, the last tab of a store extension's page: the average and of how many, what the
  reader may do, then the reviews, newest first, 20 at a time with **Show More**: the stars (the
  `glint_ui::Rating`), login, date, "edited", the text, and **Report** at the right of everyone
  else's. The tab is there only while the store gives counts or this Glint can sign in.
- **What the reader may do** is one thing: **Sign In to Rate**; **Write a Review** (the main
  button); **Edit Your Review** with **Delete**; or, for an account the store refuses, one muted
  line in place of any button: "You publish this extension, so you cannot rate it." or "GitHub
  accounts can rate once they are 30 days old (yours: 12 days)." A review the team hid shows to
  its author alone, with an amber line that says so.
- **The dialogs** are the kit's cards (Dialogs). The editor: five stars to click, or 1 to 5 while
  the text box has no keyboard, the text (optional), how many of its 1,000 characters are left,
  and **Post** (↵ on the stars, ⌘↵ in the text), which waits for a star. A failed request keeps
  what was typed and turns Post into **Try Again**; a refusal is said without it. Report asks for
  one of three reasons; Delete asks first.
- **The sign-in** is GitHub's device flow with the store's own app, apart from GitHub Actions': it
  says so each time, shows the code, and **Copy and Open GitHub** does both. What asked for it
  (Write a Review, Report) goes on after it. The session is in the system keychain
  (`glint-extension-store://session`), read when reviews are first shown or a command needs it. A
  session that is over is forgotten; found so under the editor, **Sign In** brings what was typed
  back.
- **Commands**: Extensions: Sign In to Extension Store (`glint.extensions.signIn`), Sign Out of
  Extension Store (`glint.extensions.signOut`), Write a Review (`glint.extensions.writeReview`),
  Show Reviews (`glint.extensions.showReviews`) and Delete Your Review
  (`glint.extensions.deleteReview`), the last three with `{"id": "typescript"}`; without one, the
  extension whose page is in front, then the one selected in the view, else the store. Hidden from
  ⇧⌘P and bindable: Report (`glint.extensions.reportReview` with `{"review": "<id>"}`) and Try
  Again (`glint.extensions.retryReview`, in a dialog or for the page's reviews) and Show More
  (`glint.extensions.moreReviews`).

**Updates of store extensions** ("as in VS Code"):

- **When Glint goes online for extensions**, and at no other time: when the Extensions view,
  window or a page opens (the store at most once an hour, its counts with its index; a restored
  one when first drawn); when a page's Reviews tab is shown, and on signing in, writing, deleting
  or reporting a review;
  when Open VSX's rows show and no list of the store was ever kept; on Install or Update; on the offer's
  Install; when a file opens that Glint has no highlighting or no language server for (Automatic
  language extensions, below; at most once an hour); and once a day while an extension from the store is
  installed (`extensions.autoCheckUpdates`, VS Code's key; the first a minute after start when the
  last look is a day old).
- **`extensions.autoUpdate`** (VS Code's key, `true` or `false`): a newer version Glint can
  run, whose permission sentences have no new identity, installs without a word, and the
  Installed row shows the new version. Off, the row says **Update to …**, and Extensions:
  Update Extension and Update All Extensions update. A version that needs a newer Glint is
  left.
- **A running server keeps its version**: the new version goes beside the old one, and a
  running server moves to it when it next starts (a new window, Restart Language Servers, a
  crash, Glint's next start). The old version's files go once nothing runs them.
- **An update that asks for more** never installs by itself: one notification per version,
  "TypeScript 1.2.0 also wants to: Download … from github.com." with **Review**, which opens
  its page, with the new sentences marked. Its Update accepts them.
- **A withdrawn version** (only for malicious or dangerous ones) is left at the next check,
  even with auto-update off: Glint moves to a newer version that asks for nothing new, else
  uninstalls the extension (the newer one, when it asks for more, waits for Review), and says
  why: "Glint removed Some Extension: It sent the person's tokens to a server." A folder
  extension of the same id is the author's own and stays. Install never picks a withdrawn
  version.

**Automatic language extensions** (`glint.extensions.autoInstallLanguages`, on; the user's settings
only, so a project cannot turn it back on): opening a file in a trusted folder installs the language
pack that colors it, or the extension that brings its language server, without a question.

- **Only Glint's own extensions**, and only those with nothing but grammars or language servers in
  them. The file is matched on this machine against the store's signed list: no name, path or text of
  it is sent.
- **Not installed** when Glint highlights the file and a server for it is found (the project's own or
  the one on `PATH`), when the person set the server's path or turned the server off, when
  `extensions.ignoreRecommendations` is on in the user's settings or the folder's, or when the extension is in
  `glint.extensions.ignoredRecommendations`. Uninstalling a language extension puts it there.
- **One notification says it**, after the installation: "You opened a .ts file. Glint automatically
  installed the TypeScript extension." The file is open and editable all the while, and nothing is
  said when the store cannot be reached.

**The offer to install TypeScript**, when automatic installation is off: a table of Glint's own, so
it needs no network, gives TypeScript, TSX, JavaScript and JSX files the `typescript` extension.
When such a file opens in a trusted folder (with `glint.smartMode` and `glint.lsp.enabled` on) and
no server is found for it, the notification "The TypeScript extension gives TypeScript and
JavaScript files completions, problems, go to definition and rename." with **Install** and **Don't
Show Again** says so in place of "No TypeScript language server was found". Once per window and
session: closed without an answer, it comes back next session. Don't Show Again writes `typescript`
to `glint.extensions.ignoredRecommendations` in the user's settings;
`extensions.ignoreRecommendations` (VS Code's key) turns every offer off. Not offered in an
untrusted folder, when the project's own server is found, when the extension is installed, or when
the person set the server's path.

**Commands**: Extensions: Show Extension Store (`glint.extensions.showStore`), Install Extension
(`workbench.extensions.installExtension`), Update Extension (`glint.extensions.update`), each with
`{"id": "typescript"}` (without one, the view as the table under The Extensions view says); Check
for Extension Updates (`workbench.extensions.action.checkForUpdates`) and Update All Extensions
(`workbench.extensions.action.updateAllExtensions`). The buttons' commands are hidden from ⇧⌘P and
bindable: Stop (`glint.extensions.stopInstall`), Try Again (`glint.extensions.retryStore`), Don't
Show Again (`glint.extensions.ignoreRecommendation`).

**Tools: Prettier, Biome and Ruff** (product owner: "like an app store: Prettier is not for
everyone"; they are Glint's own extensions, by the same rule as TypeScript). Glint's code drives
these three; an extension gives each one's program (the `tools` contribution) and nothing changes in
how Glint uses it.

- **The extensions** (in the registry, `glint/prettier`, `glint/biome`, `glint/ruff`),
  each at a pinned version with every system's checksum: Prettier from npm (`prettier`,
  run by Node.js), Biome from npm (the program alone,
  `@biomejs/cli-<system>-<cpu>`), Ruff from GitHub's releases of `astral-sh/ruff`. The
  registry's `bump.yml` proposes a newer release as a pull request.
- **Extensions: Show Tools** (`glint.extensions.showTools`) opens the view with `@store `,
  the whole list as it is (the owner, 2026-12-02); a notification's Show Tools for a tool selects
  that extension's row and opens its page. Tools: Install Tool, Update Tool, Uninstall Tool
  (`glint.tools.install` / `update` / `uninstall`) act on the extension of the tool their argument
  names (`prettier`, `biome`, `ruff`; a key binding's `args`: `{"tool": "ruff"}`, a notification's
  button); from ⇧⌘P without one, they open the view. No settings: installing is the choice.
- **Updates** are every store extension's: by themselves unless `extensions.autoUpdate` is off (the
  owner).
- **Tools installed by Glint 0.5 and 0.6** (`<data>/tools/<tool>/`) become their
  extensions at the first start: recorded as from the store, at the program's own version,
  with the permissions the store's extension asks for. The program stays where it is, so
  it works with no network. The row says "✓ 0.17.6 (installed by an earlier Glint)", and
  **Update to 1.0.0** while the store's version waits. The next update check installs the
  store's version and removes `<data>/tools/<tool>/`; uninstalling removes it too; the
  folder goes when nothing is left in it.

## Updates

As VS Code on macOS (`crates/glint-base/src/updater.rs`; packaging and the feed are in
`docs/RELEASING.md`). A released `Glint.app` looks for a new version on `update.mode`'s
schedule (`default`: 30 s after start, then hourly; `start`; `manual`; `none`), downloads it
and puts it in place of itself while it runs. The interface stays out of the way until
there is something to do:

- **Title bar, right cluster, before the icons.** While a version downloads: muted
  `↓ Updating · 42%` (the Indexing indicator's style). Once it is installed: **Update**, a
  small primary button (22px high, `primary` fill, `primary-foreground` text, the same
  arrow). A click restarts into the new version. Nothing is shown the rest of the time.
- **Toast** "Glint 0.2.0 is ready — Restart Glint to finish updating. Your windows open
  again." with **Restart** and, when the release has notes, **Release Notes**. It stays
  until answered, in the window the user is in.
- **Restart** closes every window as ⌘Q does (agents at work and unsaved changes are asked
  about; Cancel keeps Glint running), then opens the same folders in the new version. Quitting and
  opening Glint later gets the new version too.
- **Check for Updates…** (Glint menu; `update.checkForUpdate`) always answers: "Glint is up
  to date", the progress and the Update button, or why it could not look. A scheduled look
  that fails says nothing and tries again in an hour.
- After the restart, once: the **Release Notes** tab opens on the new version
  (`update.showReleaseNotes`), in the window the user is in.
- **After a crash** that closed the window's Glint (a panic on its main thread; a panic Glint lives
  through is kept in the folder, not offered), once, in the window the user is in: a warning notice
  "Glint closed unexpectedly last time." with **Open Report** (the report's text in a tab), **Report
  on GitHub** (the browser on a new glinthq/glint issue with the panic's message as the title and
  the report's first lines as the body, which the user edits before sending; Glint sends nothing)
  and **Dismiss**. The buttons wrap to a second row when they do not fit one. Reports are text files
  in `<data>/crash-reports/` (the newest 20), the home folder written as `~`; **Help: Open Crash
  Reports Folder** shows them. `glint.crashReports.write` and `glint.crashReports.offerOnStart` turn
  each part off.
- **Release Notes tab** (`docs/design/mockups/ReleaseNotes.dc.html`; notes from `CHANGELOG.md`, see
  `docs/RELEASING.md`). Left, the versions (240px, a hairline on its right): the version, an accent
  **New** chip on what the latest update brought, the short date. Right, a column of at most 860px:
  the selected version's **card** (xl radius; a kicker line "New version" / "Updated from 0.2.0" /
  "Current version" / "Earlier version"; **Glint 0.3.0** with the date; for an update that waits, a
  bar "Installed. Restart Glint to use it." with a primary **Restart**; one row per area, the area
  as a chip in a 180px column and its items beside it). The newest version's card has the accent
  border and a faint accent fill. Under the card, **In detail**: the version's Markdown, at most
  740px wide, left out when the version has none. In a tab narrower than 640px the versions list
  gives way to a select at the top of the column ("0.4.2 · Nov 29 ⌄", its menu every version with
  its New chip and short date, the shown one ticked) and the column's side padding is 16px. A
  summary row puts its chip above its items when the card has no room for 300px of text beside the
  180px column; the date goes under the version when it does not fit beside it; the restart bar's
  words wrap and Restart stays whole.
- **Version in the status bar**, its last item: the sparkle in the accent and `v0.3.0`;
  an accent dot while an installed update waits for a restart (tooltip "Glint 0.4.0 is
  installed. Restart to use it."). A click opens the Release Notes tab; it has the
  selected fill while that tab is active. `workbench.statusBar.version` hides it.
- Where Glint cannot replace itself (opened from the disk image or the Downloads folder),
  it says the version exists and asks to move Glint to Applications. A build from source
  never looks, and says so when asked.

Commands: `update.checkForUpdate`, `update.restartToUpdate`,
`update.showCurrentReleaseNotes` (the Release Notes tab).

## Markdown preview

VS Code's "Markdown: Open Preview" (`crates/glint-tabs/src/items/markdown_preview.rs` and
`crates/glint-project-host/src/markdown/`, mockups `MarkdownPreview`, `MarkdownPreviewStates`):

- **Where it opens.** ⇧⌘V (`markdown.showPreview`) puts the preview right after the
  editor's tab in its own island; ⌘K V (`markdown.showPreviewToSide`) in the island to its
  right, split off when there is none, and the keyboard stays in the editor. Both act in a
  Markdown editor only (`editorLangId == markdown`). The editor's context menu has the two
  rows after the chat rows, and the island header of a Markdown editor shows a book icon
  (VS Code's editor title action) at its right; a preview's header shows Show Source
  (`markdown.showSource`) there instead. These header icons are the active item's
  `TabItem::header_actions`, drawn as `IconButton`s in an `action_group()`.
- **One for each file** (the owner, 2027-01-01; VS Code has one that follows). A preview keeps
  its file, and asking for the preview of a file shows its own: the tab that is open, or a new
  one. Coming to another Markdown editor brings its preview to the front of an island where
  another file's preview covers it; one picked by hand stays beside the same editor.
  `markdown.preview.toggleLock` lets the preview in front follow the Markdown editor active last
  (a crosshair in place of the book; one in a window) or locks it again, in place of an earlier
  preview of that file. While one follows, `markdown.showLockedPreviewToSide` opens the file's
  own. Previews come back after a restart, with the same ones in front.
- **The page.** The file through gpui-kit's `TextView` in JetBrains Mono,
  `markdown.preview.fontSize` (14) at `markdown.preview.lineHeight` (1.6); a column 32px from
  the island's sides, at most 860px and centered in a wide island. H1 and H2 have a hairline
  under them. Code blocks: the kit's `CodeBlock` with the hover card's highlighting, the
  language at the top left and a copy button at the top right. Tables: a hairline frame,
  the header in the muted color. GitHub alerts (`> [!NOTE]` …) are hairline cards with the
  kind's icon in `status.info` / `success` / `syntax.type` / `warning` / `error`. Task boxes
  are read-only. Front matter is hidden; a `<picture>` shows its source for the theme.
- **Live.** Edits reach the preview within 150ms (it takes the text at most every 100ms and
  parses in the background). It scrolls with its editor both ways
  (`markdown.preview.scrollPreviewWithEditor`, `scrollEditorWithPreview`); a 2px accent bar
  in its left gutter marks the block of the editor's caret line
  (`markdown.preview.markEditorSelection`); a double-click goes to that line in the editor
  (`markdown.preview.doubleClickToSwitchToEditor`).
- **Links and images.** `https://` links open in the browser, other schemes do nothing; a
  `#heading` scrolls to it; a path (relative to the file's folder, `/` for the workspace
  root) to another Markdown file opens its own preview after this tab, or shows it in a preview
  that follows (`markdown.preview.openMarkdownLinks`: `inPreview`, or `inEditor`), to any other
  file opens it in Glint (`#L42` at the line).
  Images: files by the same paths, `https://` downloaded, `data:` decoded; an image on its
  own line that cannot be shown is a dashed box with its alt text and why ("…was not
  found", "Only https images are loaded").
- **Info bar** while a preview is active: the file's path and the heading at its top.

## Logo

The mark is the block cursor cut as an emerald (step cut). In the logo it stands in the
cell after the wordmark `glint`, set in JetBrains Mono Bold. It brings together the
editor's caret, the emerald accent, and the glint on the gem's lit corner. The brand kit
(logo, marks, app icon, usage rules) and its generator live in `assets/brand/`
(see its README). In the app, `glint_ui::Logo` draws it on the welcome page, and
`glint_app::brand` sets the Dock icon and the About panel.

## Window anatomy (dark) — summary (numbers from the theme; spec has the full detail)

- Canvas `#0A0A0A`. **Title bar** 38px on the canvas: traffic lights (x 14; the room they
  get is measured from the window's own buttons — 60pt on macOS 26+, three 14pt lights 9pt
  apart — and kept at their size under the window zoom, then an 18px margin; product
  owner: "the icons are too close to the three dots") → three panel
  toggles (left / bottom / right; dashed icon variant in `text.faint` when closed) → Tools
  grid → the robot (Chats, with the count of chats that need the person) → centered
  *workspace name* ▾ + *branch* (↑↓ counts; click = branch popup), both of the folder of the
  tab in front →
  right: background-task progress (only while busy), Code intelligence ⚡ (status only),
  Run ▶ (accent dot while running), Search, Notifications, Settings. The counts on the robot and the bell are `count_badge`, "9+" past
  nine; its white number needs a dark enough fill, so amber and a pale accent are darkened under it.
- **Islands** (shadcn Cards): `#171717`, 1px border white/10%, radius 14, 8px gaps and 8px window
  inset. Left (300px, open by default): Files · Git · Work · Chats · "+" (a window with no folder:
  Chats). Center: editor island(s) above a bottom island (260px, closed by default): Terminal ·
  Problems · "+". Right (340px, closed by default): Structure · "+". Any tool can live in any
  island. A terminal can run a shell of one's choosing (product owner: "a choice in the terminal —
  Bash, CMD, PowerShell — as other tools have"; "a plus with a dropdown, as in Cursor"): an island
  that has a terminal shows a caret beside its "+" — the same 26px target, corners, faint icon color
  and hover fill (also while its menu is open), and a glyph as wide as the plus (the chevron drawn
  at 16px, the plus at 14px), so the two read as halves of one control — and the caret drops down
  the **terminal profiles** — "zsh (Default)", "bash", … — then Select Default Profile ▸; picking a
  shell opens a terminal with it in that island, its tab named by the shell until the shell names
  itself. Every island's "+", the editor's, a panel's and the terminal's alike, opens the popup on
  its **All** tab with an empty query, as ⌘P does (product owner, 2026-12-22: any "+" opens All;
  before, a panel's "+" opened Tools and a terminal's was filtered to the shells). The New Terminal
  With Profile command opens the Tools list filtered to the shells: the query is "Terminal: ", the
  rows "Terminal: zsh", "Terminal: bash", …, the default one first and marked, so ↵ right away opens
  what a plain new terminal would; clearing the query shows every tool again. The profiles are the
  shells found on the machine (`/etc/shells` and fish, PowerShell, Nushell where installed; the
  login shell first) with VS Code's `terminal.integrated.profiles.osx` over them
  (`{ "path": …, "args": … }` adds or replaces one, `null` hides one). "Default Terminal: …" rows
  (typing "def") set `terminal.integrated.defaultProfile.osx`, the shell a plain new terminal starts
  with. Commands: `workbench.action.terminal.newWithProfile`,
  `workbench.action.terminal.selectDefaultShell`. Both settings are machine-scoped: a folder's own
  settings file cannot name a program to run. A terminal opened with a profile comes back with it
  after a restart. The Files tree follows the file in front (VS Code's `explorer.autoReveal`, on by
  default; product owner: "a file opened from the chat or anywhere should be shown in Files"): its
  folders open, its row is selected and scrolled to, and the focus stays where it was. Only a change
  of file moves the tree, and a file outside the project leaves it alone. What git ignores (`.env`,
  `node_modules`) is listed in the tree, dimmed, as VS Code lists it (product owner, after `.env`
  was nowhere to be seen); `explorer.excludeGitIgnore` hides it, and a change of that setting or of
  `files.exclude` re-filters the open tree at once. The tree hides nothing else either: `.git`, what
  `files.exclude` names (`.DS_Store`) and the folder of agents' worktrees (`.glint/worktrees`) are
  listed, dimmed (product owner: the tree shows everything); `explorer.showExcluded` hides them. Go
  to File and Find in Files do not search what git ignores either way, and its changes on disk reach
  only the tree and its open tabs, never git status, lint, import links or the other views.
  Following the file in front unfolds ignored folders too (go to definition into
  `node_modules/@types/…` opens `node_modules`): unlike VS Code, Glint has no
  `explorer.autoRevealExclude` (product owner, asked whether to skip `node_modules` as VS Code does:
  show everything, and, told that VS Code leaves it folded: open it). Rows of the tree can be
  dragged (product owner: "drag from Files into the chat"): a row in the selection takes the whole
  selection along, any other row itself, under a chip with the icon and name ("3 items" for more)
  just right of and below the pointer. Dropped on the agent chat they are attached; dropped on an
  editor island its files open there (the island's border lights up while they hover). Cut, Copy and
  Paste (⌘X ⌘C ⌘V, Ctrl off macOS, and the row menu; product owner: as in VS Code) act on the
  selection through one clipboard for the app, so a paste in another project window works; Copy also
  puts the paths on the system clipboard as text. Cut rows sit at half opacity until the paste or
  Esc. Paste goes into the selected folder, a selected file's folder, or beside a folder that is
  itself on the clipboard (copy + paste duplicates: `name copy`). A moved entry whose name is taken
  asks "Replace?" (Replace / Skip); a folder into itself is refused in the error banner. Copies run
  off the UI thread.
- **Island header** 36px with shadcn **tab** triggers 26px (radius 8): the active tab of every
  island = `input/30` fill + foreground text, so it stays visible when focus moves away
  (product-owner override); the focused island's adds the `input` border; inactive = muted; every
  tab leads with an icon (product-owner override): files their file glyph, tools the Lucide icon the
  Tools popup shows (Files, Git branch, Search, Structure, Problems, Terminal); every tab shows its
  name, in a panel island too (the owner, 2026-12-18: what does not fit scrolls, and a tab shortens
  its title): a tab not in front shortens its name with "…" when the island is narrow, and the strip
  scrolls past what still does not fit. A panel tab of a tool may show its icon alone while another
  tab is in front, its name in a tooltip and no room for ×: the tool's id in
  `glint.panelTabs.iconOnly` (`"*"`: every tool), which the tab's menu sets (Show Icon Only / Show
  Name); the Git tab carries the number of changes in emerald, as VS Code's Source Control badge
  (`scm.countBadge`: staged and unstaged entries, none for a clean tree); preview tab italic; dirty =
  dot until hover. **Hover layers over selection** (product-owner override, like macOS sidebars): an
  item that is already active or selected gets the `surface.hover` layer composited over its fill
  under the pointer, one step brighter — everywhere (product owner: without it, pointing at a
  selected row looks as if nothing happened): island tabs, ⌘K mode tabs, segmented controls, tree
  and list rows, the selected row of every popup (⌘P, ⇧⌘P, themes, languages), the find bar's
  toggles, a chosen answer of the agent's question, and the chosen card or chip of a choice (agent
  cards, the first run's). New selectable things take `ui::selected_row` or `style::selected_hover`.
  Problems widget chip at the editor's top right, only while the file has problems (product-owner
  override: no badge for a clean file); Find bar (⌘F) below it.
- **Tabs by number** (product owner: Ctrl and a digit open a tab of the focused island): ⌃1 … ⌃9
  show the tab at that place in the island that has the keyboard — the editor's tabs from an editor,
  a panel's own from a panel — and focus it, as a click on it would; ⌃0 shows the island's last tab.
  A number past the last tab changes nothing. VS Code's keys and commands
  (`workbench.action.openEditorAtIndex1` … `9`, `workbench.action.lastEditorInGroup`), so
  `keybindings.json` moves them as usual.
- **Editor**: code 13/22, line numbers `text.faint` (current `text.primary`), fold
  chevrons on hover, 3px change bars, current line white/4% (neutral, shadcn),
  inlay/code-vision hints italic `text.faint`, flat emerald caret 2px, selection
  emerald/22% (white/10% unfocused), search matches amber 30% / 60%. Soft wrap follows
  `editor.wordWrap` (`off`, `on`, `wordWrapColumn`, `bounded`; Markdown wraps by default);
  ⌥Z (View → Word Wrap) flips it for every editor of the session, as in VS Code.
  Continuation rows keep the line's indentation and have no line number; side-by-side
  diffs wrap too and still scroll together.
  - **Matching tags** (what the Auto Rename Tag and Highlight Matching Tag extensions do in VS Code)
    in HTML, XML, Vue, Svelte, the HTML of PHP and JSX: with the caret anywhere in a tag, from `<`
    to `>`, both names of the pair get the matching bracket's box (`editor.bracket_match`; product
    owner: the bracket's box), a bracket at the caret keeping its own
    (`highlight-matching-tag.enabled`). Editing one name edits the other in the same undo step, with
    one caret (`editor.linkedEditing`, on by default: product owner's choice; VS Code's is off), so
    `<div>` → `<>` → `<p>` renames `</div>` too; a space, `>`, `/`, `=` or a quote, the caret
    leaving the name, Escape, undo or a second caret ends it. As in VS Code the names are linked as
    soon as the caret rests in one (product owner), so Escape before typing makes the next edit
    one-sided, and the first Escape in a linked name is linked editing's, before the find bar or the
    selection. Linked names are filled inside their box with `editor.linked_editing` (the box's
    emerald, fainter than a selection; VS Code's `editor.linkedEditingBackground`; product owner),
    so Escape shows: the fill goes, the box stays. Go to Matching Tag
    (`editor.emmet.action.matchTag`) jumps to the same place in the other name; Start Linked Editing
    (⇧⌘F2) links them with the setting off.
- **Info bar** 28px, Glint's own, on the canvas like the title bar: no fill and no rule along its
  top, so the islands' rounded bottom corners and shadows above it show whole (the owner,
  2026-12-18: the shadow was cut off and the corners were not rounded). An editor or a terminal that
  fills an island's body rounds its own fill's bottom corners (`glint_ui::island_inner_radius`).
  Breadcrumbs, the path then the symbols, with kit `Breadcrumb`'s chevrons between them (product
  owner, 2026-12-14: shadcn's look as the kit draws it) (left); `42:9`, indentation, encoding, line
  endings, language, toolchain (right). No branch/problems here. A click on the language opens
  "Select Language Mode" (⌘K M, VS Code's picker): Auto Detect, Configure File Association for
  '*.ext'… (writes `files.associations`), Configure 'Name' Language Based Settings… (settings.json
  at `"[id]"`), then every language as "Name (id)" with its file glyph. A chosen language holds for
  the file this session; `files.associations` follows VS Code (longest matching pattern wins). The
  indentation, the encoding and the line ending open their menus too (product owner: "support these
  as well", after VS Code's), in the same popup, filtered by typing, the current value marked:
  - **Indentation** ("4 spaces", `changeEditorIndentation`) — "Select Action", in two
    groups. Change View: Indent Using Spaces, Indent Using Tabs, Change Tab Display Size;
    each asks for a width next (1–8, "current" and "configured tab size" marked;
    Backspace in the empty field steps back). Convert File: Detect Indentation from
    Content, Convert Indentation to Spaces / to Tabs (every line's leading spaces and
    tabs rewritten at the same width, one undo step), Trim Trailing Whitespace. The
    choice is the document's, over the settings and what was detected. Each action is a
    command of its own as well (`editor.action.indentUsingSpaces`,
    `editor.action.indentationToTabs`, …).
  - **Line ending** ("LF", `workbench.action.editor.changeEOL`) — "Select End of Line
    Sequence": LF or CRLF, written by the next save (the file becomes dirty).
  - **Encoding** ("UTF-8", `workbench.action.editor.changeEncoding`) — "Select Action":
    Reopen with Encoding reads the bytes on disk as another encoding (a file with unsaved
    changes asks for a save first; a file that is not valid UTF-8 opens read-only as
    "UTF-8 (lossy)" until it is reopened as what it is), Save with Encoding writes the
    text in another one and saves at once. Characters the encoding has no bytes for are never
    replaced: every save asks first, and offers Save as UTF-8 or Cancel. Both list VS Code's encodings by
    name and id ("Cyrillic (Windows 1251) windows1251"): UTF-8 with and without a BOM,
    UTF-16 LE/BE, ISO 8859-1 and the WHATWG set (the Windows code pages, ISO 8859, KOI8,
    Mac, East Asian); the DOS code pages VS Code also lists are left out. A file that
    starts with a UTF-16 byte-order mark opens as text by itself. The file is written
    in the encoding it was read in, and a reload from disk reads it the same way.
- **File icons** (product owner: "language icons everywhere, not the faceless file icon"):
  VS Code's default **Seti** theme, as in VS Code and Cursor — single-color glyphs tinted
  per type (Seti's palette, darker on light themes; Rust in orange) at 20px overhanging a
  16px slot, as VS Code draws Seti at 150%; devicon logos where Seti has none (Erlang, Nix,
  Visual Basic, ShaderLab). Resolution as VS Code: file name, extensions longest first,
  the file's language, else Seti's default glyph; every language in Select Language Mode
  has one. Folders keep Lucide folders. Files tree, tabs, Go to, Search, Problems, diffs,
  commit details and the media toolbar all use them.
- **CommandPopup** = shadcn Command in a Dialog, drawn with `glint_kit::command` (720px, top at
  y=82, radius 12.25, scrim black/55% dark and black/20% light): tabs *All · Go to · Actions · Tools
  · Search* as `glint_kit::tabs`, a search field without a box (36px high, `ui_size_lg`, a line
  under it from side to side: the owner's exception to shadcn), scope chips, 28px items (≤10
  visible) in the text's color with their icons, group headings, emerald bold match characters on
  the neutral `muted` selected row, preview 240px, hint bar. It stands still while one types: the
  same height whatever is found, the last query's rows until the new ones are there, and ↵ waits for
  those. Prefixes `>` actions, `#` symbols, `@` in file, `:` line, `?` help. Each tab searches its
  own kind; what the text matches in the other tabs is listed after its own rows (product owner: "it
  is a universal window… but a chosen tab should not search everything"): under the heading "In
  other tabs", a row per tab that has matches — "Actions · 4 matches", "Go to · 12 matches" (files
  and the front file's symbols, counted in the background), "Tools · 2 matches" — in tab order, and
  ↵ or a click goes there with the same text. A tab that found nothing says so first ("No tools
  match 'split'") and ends with "Search text for 'split'"; the text search itself is never run to
  count. A Go to prefix is that prefix's alone, and is counted nowhere else. **All** is the first
  tab and the one ⌘P, Go to Anything and the title bar's search open on (product owner, 2026-12-16;
  JetBrains' Search Everywhere). One query lists a short group from each tab, in this order: FILES,
  SYMBOLS (of the front file), TOOLS, ACTIONS, TEXT (a plain search stopped at 50 matches). A group
  shows five rows; one with more ends in "Show all in Actions · 23 matches", which opens that tab
  with the same text. The last row is "Search text for '…'". An empty query lists the recent and
  open files, at most five when there are recent actions, so that the first of the actions under
  them are seen without scrolling. Go to's prefixes work in All as in Go to, and Backspace in an
  empty input of another tab returns to All. All counts nothing "In other tabs": it already lists
  them.
- **Completion**: `#171717` as every popup, radius 10, kind badges (f/S/I/c in tinted squares), match in
  emerald bold, doc line at the bottom.
- **Empty states**: centered title, one line of help, key hints as `Kbd` chips. The empty
  editor's rows (Go to file, Show all commands, Find in files) are ghost buttons that run
  their command and show the key of the current keymap. A row click focuses its island
  first, like any click in an island: Go to opens the file there, and Esc from the popup
  returns to that island (after the key, Esc returns to whatever had focus). Only the first
  press of a double-click counts, so the popup it opens never takes the second press.

## Tool headers and icon buttons (one pattern everywhere)

Product owner: "groups of icons side by side have a different size or spacing in each
place — keep one pattern across the app, and look deeper than icons". So the chrome of
the tools is built from shared pieces that carry no sizes of their own:

- **Icon buttons** (`glint_ui::IconButton`, `IconMenuButton` for one that opens a menu or
  a popover) come in named sizes only — `.size(px(..))` does not exist:

  | Size | Button | Icon | Where |
  |---|---|---|---|
  | `Toolbar` (default) | `metrics.icon_button`: the density's tab pill − 2 (24px in Nova) | 14px | tool headers, toolbars, rows, section headers, pane controls |
  | `Small` | `metrics.icon_button_sm`: a row − 4 (20px in Nova) | 12px | inside a field or a card (dismiss an error) |
  | `TitleBar` | 28px | 16px | the title bar |
  | `Large` | 32px | 16px | a player's controls |

  Each is the kit's ghost `Button` at Glint's own size: shadcn's icon buttons are 28, 24.5 and 21 px
  and do not follow the density. Something shown beside icons (the History branch pill) is as tall and round as
  they are.
- **Groups of icons** have one gap, the tabs' own (2px: `sizes::ACTION_GAP`,
  `glint_ui::action_group()`).
- **A tool's header row** is `glint_ui::ToolHeader`: the island header's height (follows
  the density), 12px on the left where the title starts, 6px on the right (the last icon
  lines up with the island's "+"), 6px between its parts; on the left an optional 14px
  icon and the title (`ui_size`, medium, primary, cut with …), then words and text buttons
  (a status, Sync), then the icon actions. Changes, the agent chat and a diff's toolbar use it
  (the Files tree's root row is its title, as tall as the others).
- **The top of a tool in a panel** is `ToolHeader::top`, the same in Work, Chats, Extensions,
  Structure, Search, Problems, Git and GitHub Actions (the owner, 2026-12-30, "variant 1"): one row
  2px higher than a header (38px in Nova), over a line from side to side, 14px on the left. It has no
  title, as the tab says the name (an extension's panel says there what it shows, with a second muted line
  if it has one). The tool's search stands on that line with its icon actions after
  it, a loupe and a field with no box (the owner: "I like the underline search"; an exception to
  shadcn's field, as ⌘P's is). With text in it a × empties it, and so does
  Esc, except in Search, where Esc stops a running search and keeps the query as before. The board's own row
  of fields is `glint_ui::filter_row()`.
- **A row of a tool's list** (Work, Chats, Extensions) is `glint_ui::ToolRow`: one line of 28px or two
  of 46px, never three; a mark in a square of 18px, 8px before the words, so the words of every row
  stand on one vertical; a state, an age or a button at the end of the first line. Trees and code
  (Files, Search, Structure, Problems) keep their rows of 24px.
- **A row that opens in place** (an extension's panel) keeps its title and its line. What it holds follows on the
  same surface, half as strong as a selected row and in line with the title: no card in a card, and
  nothing is said twice: a question that waits stands in the second line of a closed row, before the
  extension's words, and over its choices once the row is open. Icons of a row stand in its corner, in place of the age, on an open row, under
  the pointer and under the cursor. An answer that waits to go stands in the second line with **Undo** at its end,
  where the button that sent it was.
- **A group's heading** in a tool is `glint_tools::ui::SectionHeader`: a chevron, the name, and at the
  right end how many it has. A click folds it, and that is remembered.
- **Tooltips** are `glint_ui::tooltip()` (or `tooltip_element()` for content of their
  own): the kit's tooltip, light on a dark theme and dark on a light one as shadcn's, with an arrow
  to what it is about (`.tip(…)`, `glint_kit::tooltip::TooltipTrigger`), at most 320px wide
  (`TOOLTIP_MAX_WIDTH`); `.says(…)` puts one on any control of the kit;
  a longer text wraps onto several lines, a short one keeps its own width. The owner asked for one
  maximum width for all tooltips on 2026-12-16, after a task row's prompt ran across the whole
  window in one line. A raw `Tooltip::new` is refused by `crates/glint-ui/tests/owner_rules.rs`.

New chrome uses these pieces rather than numbers; a size the table lacks is added to it
(and to the theme's density) for every place at once.

## Narrow panels

The panels go down to their minimums (left 200px, right 240px, the editor island 360px),
and the product owner found names squeezed to a letter a line there. One rule for every
peer: **a name gives way last, and a control never vanishes while a neighbour keeps its
width.** Text is cut with "…" inside its box, never mid-letter by an island's edge.

- **Rows with a name and a detail** (every picker's `PickerRow`, Git's changes, Search's
  files, the agent trace's lines, the media toolbar): the name keeps its whole width while
  the detail beside it (a folder, a maker and description, "5 steps", "512 × 512 · 92 KB")
  can give way; only a name wider than the whole row is cut, and what sits at the row's
  right (a version, a count, a key) stays in sight. A name must not shrink at all while
  the detail can: a shrink of a thousandth of a pixel is enough for GPUI to cut the text.
- **Section headers**: the label gives way, with "…", to actions that are always in sight;
  actions shown under the pointer take only what the label and count leave. The count is
  whole or not drawn, never "…".
- **Cards** (the agent chat's sign-in, install, permission, merge cards): titles wrap,
  buttons go onto a second line rather than past the card.
- **The row under the agent's field**: + at its left, the microphone and the send button
  at its right are always whole; the agent, mode, model and where menus between them go
  onto more lines when one does not hold them, and a label longer than the row ends in "…"
  before its caret. One height and one middle line (the owner, 2026-11-30): +, the menus
  and the microphone are an icon button's height (24px) with 14px icons, the labels 12px
  and their carets the kit's 12px; Send, the one filled button, is 4px taller (28px). All
  of them share Send's middle line, and when the menus take more lines, the last one
  shares it. The dictation bar in the row's place keeps its sizes (the language and Cancel
  24px, Done 28px), so nothing under the field moves.
- **Git below 280px**: the sync button keeps its arrow and count without its word (the
  count beside the branch, the same numbers, goes); History's branch filter shows its icon
  alone and its Refresh leaves to the panel's own; the subject of a History row keeps six
  characters while the pills shrink to their icons.
- **Search**: a result line ends in "…" inside the panel.
- **Settings below 600px**: the categories give way, as VS Code's Settings editor does; the
  search field keeps 200px and the User / Workspace switch goes under it; a setting's key
  and "Edit in settings.json" wrap.
- **Get Started**: the two theme cards go one under the other when each would have less
  than 220px.
- **Extensions in a narrow panel** (200px): a row's name gives way last, and its button
  stays; its publisher and state give way first.
- A tab strip too narrow for its tabs first shrinks the inactive ones, their names
  ending in "…" (the folder gives way first), down to 120px; the selected tab keeps its
  whole name. Past that the strip scrolls, fades (as wide as a tab's padding, so never over the
  shown tab) at the end that hides tabs, and a
  chevron beside it lists every tab, the shown one checked, as VS Code's "Show Opened
  Editors" (UX audit 9-H2). A field's placeholder is one line (the kit's), cut by a
  narrow field.

## Terminal links

Product owner: addresses in the terminal were not clickable. As in iTerm2 and VS Code:

- **What is a link.** An address a program printed as text — `http://`, `https://`,
  `file://` (a dev server's `http://localhost:3000`) — and a hyperlink a program printed
  with OSC 8 (`ls --hyperlink`, `gh`, `cargo`). Rows joined by a soft wrap are read as one
  line, so a long URL that wrapped is one link; trailing punctuation and a closing bracket
  the URL did not open are not part of it. Only `http`, `https` and `file` targets are
  links: the terminal never hands another scheme to the system.
- **File paths** a compiler, linter or test runner printed: `crates/app/src/main.rs:12:5`
  (rustc), `src/a.ts(10,3)` (tsc), `./README.md`, `/abs/path`, `~/x.py`. A path is a link
  only when that file exists: relative to the folder the terminal started in (the
  project), or absolute, or under `~`; a version number or a plain word never is. The
  line and column after it go along: ⌘-click opens the file in a tab at that place. A
  shell that `cd`-ed elsewhere prints paths relative to its new folder, which are links
  only where they also name a file from the starting folder.
- **Pointer.** Under the pointer a link is underlined in its own color; with ⌘ held the
  pointer is a hand. **⌘-click** opens it — a web address in the browser, a file in a
  tab — and starts no selection; it works over a program that reads the mouse
  too (its reports carry no ⌘). A plain click still selects text.

## Links in code

Product owner: "imports don't navigate: in VS Code you hold Command, hover an import's path and
click to go to the file". VS Code can do it because its TypeScript server is part of the editor.
Glint ships no server, so it finds the file itself.

- **What is a link.** A path in code that names a file that exists, and an `http://` or
  `https://` address in any text. The paths are:
  - imports in TypeScript and JavaScript, also in Vue and Svelte `<script>`:
    `import … from "x"`, `import "x"`, `export … from "x"`, `import("x")`, `require("x")`;
  - CSS, SCSS and Less `@import`, `@use`, `@forward` and `url()`;
  - HTML `src` and `href`, also in Vue and Svelte templates;
  - Markdown links and images in the editor, by the preview's rule. A `#heading` is a link
    when the file has that heading; another file's `#heading` opens at its line.

  An import resolves as TypeScript resolves it, types first. A `.js` path names its `.ts`.
  A folder means its `index`. Aliases come from `paths` and `baseUrl` of the nearest
  `tsconfig.json` or `jsconfig.json` (with `extends`, and `references`). Packages are read
  from `node_modules`: `exports`, `types`, `@types/…`, `main`. `node:fs` opens
  `@types/node`. A path that names no file is not a link (the terminal's rule). Nothing
  runs, so links work with no server and in a folder that is not trusted. Rust `mod`,
  Python and Go imports go through their servers.
- **Before ⌘.** Paths in CSS, HTML and Markdown and web addresses are underlined 1px in
  the text's own colour, as VS Code's document links are. Import paths are not.
- **⌘ held** (Ctrl off macOS). The link under the pointer is drawn in the link colour
  (`syntax.link`) and underlined, and the pointer is a hand. Pressing ⌘ while the pointer
  rests shows it. Releasing ⌘, another key, a scroll, an edit or losing focus takes it
  away. Over a symbol the file's server knows, ⌘ asks it once per word. If the definition
  is in a file that exists, the symbol is a link too.
- **⌘-click** on a link opens its file in a tab at its top, or at the line a Markdown link
  names. A heading of the same file is shown at its line, and a web address opens in the
  browser. A click on a link starts no selection. Glint's own link answers first, so what
  the card names is what opens.
  - On a path that names no file, Glint asks the server. When there is no file to open,
    a notification says "Cannot find `./nope`".
  - On a symbol, ⌘-click is the server's definition, as before. A definition in a file
    that is not there opens nothing. With nothing to go to, a ⌘-click says nothing, as
    in VS Code, and F12 says "No definition found" (product owner).
- **F12** at the caret does what ⌘-click does there. **Open Link**
  (`editor.action.openLink`, in ⇧⌘P) opens the link at the caret.
- **The card.** The pointer resting on a link opens the hover card, even with no server.
  Its last line names the target and the way to follow it: `src/lib/api.ts` — Follow link
  (⌘ + click), or Ctrl + click off macOS.
- **Setting.** `editor.links` (on) turns Glint's own links on or off. Off, ⌘-click is the
  server's definition or nothing.

## Display layers

What the editor draws among the code that is not in the file. None of it is ever selected,
copied, saved or found by search, and the caret never stops inside it.

- **Inlays.** Text inside a line, such as a language server's inlay hint: italic
  `text.faint` on a rounded `surface.selected` background (as the fold chip), in the code font at the code size
  (one shaped line has one size, so not smaller as in VS Code). It takes room: the text
  after it moves on and soft wrap counts it. A `before` inlay (a parameter name) is drawn
  left of the caret at its offset, an `after` one (a type) right of it. Right from just
  before one lands just after it; a click on one puts the caret at its offset.
- **Line-end notes.** Notes about a line (blame, inline diagnostics): 4 spaces after the row's last
  screen row, never moving text, never wrapping, never widening the scroll width. A note too long
  for the view is cut at its right edge with "…". A click on or past it puts the caret at the line's
  end.
- **Blocks.** Rows between lines that hold an element, above or below a line, a whole
  number of rows tall, across the text area. They scroll with the text, line numbers skip
  them, a fold hides the blocks of the rows it hides, and deleting a block's line removes
  it. Clicks on a block go to its element, not to the caret.
- Scenes: `editor-inlay`, `editor-line-note`, `editor-block`, `editor-layers-wrap`.

## Blame

"Who changed this line and why", as VS Code's built-in blame (since 1.96) answers it, with
VS Code's keys, defaults and commands, so imported settings carry over.

- **After the line.** With `git.blame.editorDecoration.enabled` (off by default, as VS Code
  ships it), the line with the caret ends, four spaces after its text, with a note in the
  faint text colour, in the code font: `git.blame.editorDecoration.template`, by default
  "Add the answer, Ada Lovelace (3 days ago)". Each caret's line has one. With soft wrap it
  follows the line's last row; after a fold, the fold chip. It shows 300 ms after the carets
  stop, so moving through lines does not flicker, and not while text is selected. It is
  drawn, not written: it is never selected, copied or found, the text and the caret never
  move for it, and a click on it or past it puts the caret at the line's end.
- **In the info bar.** With `git.blame.statusBarItem.enabled` (on), the info bar shows
  `git.blame.statusBarItem.template`, by default "Ada Lovelace (3 days ago)", before
  `42:9`. A click opens the commit's details tab, as a click on a History row does.
- **A line not committed** (new in the file, or typed since the last blame) reads "You,
  not committed yet", in both places. A file outside a repository, one git ignores, one
  over 50,000 lines or a blame that takes over 5 s shows nothing; the log says why.
- **The card.** Pointing at the note or the info bar item shows a card like History's:
  the author and e-mail, the age and the date in the interface language, the whole message,
  then the short id with a copy button and **Open Commit** (ghost, extra small).
- **When blame runs.** `git blame --porcelain --contents -` with the editor's text, once
  per file when it is first needed, again after a save, a reload from disk or a change of
  the repository (a commit, a checkout, a pull). Never per keystroke: lines typed in
  between read as not committed and the lines below move with them.
- **Templates** take `${subject}`, `${authorName}`, `${authorDateAgo}`, `${hash}`, and
  VS Code's `${hashShort}` and `${authorEmail}`.
- **Commands.** Git: Toggle Git Blame Editor Decoration
  (`git.blame.toggleEditorDecoration`) and Git: Toggle Git Blame Status Bar Item
  (`git.blame.toggleStatusBarItem`) flip their setting in the user's settings.json.
- Scenes: `editor-blame-line`, `editor-blame-hover`, `editor-blame-info-bar`.

## Snippets

VS Code snippets, with VS Code's syntax and files (product owner: the second step of supporting any
extension from Open VSX).

- **Where they come from**: the extensions Glint sees (`contributes.snippets`, in Glint
  or in VS Code, Cursor, VSCodium, Windsurf), the user's `~/.config/glint/snippets/`, and
  the `User/snippets/` folders of VS Code and its forks, as VS Code keeps them:
  `<language>.json` for one language, `*.code-snippets` for those their `scope` names.
  Read in the background at start-up, again after an install and when a snippet file is
  saved in Glint.
- **Body syntax** (`crates/glint-text/src/snippet.rs`): `$1`, `${1:placeholder}`,
  `${1|a,b|}` (the first choice), `$0` (the end when absent), mirrors (the same number
  again: edited together, one caret each), nested placeholders, variables
  (`TM_SELECTED_TEXT`, `TM_CURRENT_LINE`, `TM_FILENAME`, `CLIPBOARD`, `LINE_COMMENT`,
  `CURRENT_YEAR` … `UUID`; an unknown one becomes a placeholder showing its name), escapes.
  Transforms (`${1/re/fmt/}`) are read and left out. New lines take the line's
  indentation and a body tab becomes the indent unit.
- **Typing it**: the prefix, then Tab (`editor.tabCompletion`, on by default as in
  JetBrains' live templates and Sublime; VS Code's default is off). A prefix starting with
  a letter must start a word (`xfn` is not `fn`); the longest wins; every caret gets the
  snippet.
- **Inside it** (`inSnippetMode`, `hasNextTabstop`, `hasPrevTabstop`, VS Code's keys):
  Tab and ⇧Tab select the next and previous tabstop (`jumpToNextSnippetPlaceholder`,
  `jumpToPrevSnippetPlaceholder`), Escape leaves it (`leaveSnippet`, before
  `cancelSelection` as in VS Code); the final tabstop, undo or a caret leaving the current
  tabstop ends it.
- **Snippets: Insert Snippet** (`editor.action.insertSnippet`): the snippets of the
  file's language by name or prefix (one starting with what is typed first), with the
  extension or "User" they come from and the body under the list. **Snippets: Configure
  Snippets** (`workbench.action.openSnippets`) opens `<language>.json` in Glint's folder,
  created with an example.

Language configurations (`contributes.languages`) are read with the manifest but not
used yet: Glint's languages are a fixed set with their own comments, brackets and pairs,
and a language Glint does not know would need a grammar it does not run (TextMate).

## Linters

Product owner: support linters, and offer each person the ones for their languages, not Rust's to
someone who writes JavaScript. Chosen with the product owner: **the linters' own CLIs first**, a
language-server client later as its own step (the editor's squiggles, the problems chip and Problems
stay the same then). `crates/glint-lint` runs them, `project_host/lint.rs` decides when.

- **Whose linter.** Glint ships none; Biome and Ruff come as extensions, installed only
  when asked (Extensions: Show Tools). A file gets a linter when the project has its
  configuration in the file's folder or one above it (up to the project root), its program
  is there (the project's own install first, then the installed extension's for Biome and
  Ruff, then `PATH` as a terminal has it), and the file is in a language it reads:

  | Linter | Configuration | Program | Files |
  |---|---|---|---|
  | ESLint | `eslint.config.*`, `.eslintrc*`, `"eslintConfig"` in `package.json` | `node_modules/.bin/eslint`, else `PATH` | js, jsx, mjs, cjs, ts, tsx, mts, cts, vue, svelte, astro |
  | Biome | `biome.json`, `biome.jsonc` | `node_modules/.bin/biome`, else the extension's, else `PATH` | js/ts family, json, jsonc, css |
  | Ruff | `ruff.toml`, `.ruff.toml`, `[tool.ruff` in `pyproject.toml` | `.venv/bin/ruff`, `venv/bin/ruff`, else the extension's, else `PATH` | py, pyi |
  | Clippy | the outermost `Cargo.toml` (the workspace's) | `cargo` | rs |
  | TypeScript | the nearest `tsconfig.json` | `node_modules/.bin/tsc`, else `PATH` | ts, tsx, mts, cts |

  So a JavaScript project never starts cargo. In a monorepo the nearest configuration
  wins and the program is looked up from there upwards. A project that configures Biome
  or Ruff with the program nowhere is said only in the ⚡ tooltip, "Linters of this file:
  Ruff (not installed: Extensions › Glint)" ("Ruff (disabled)" when its extension is
  turned off), never in a notification (the owner's
  choice); once the extension is installed, the open files are linted with it, in every
  window.
- **When.** As a file is opened, reloaded or saved; and, with `glint.lint.run`
  `onType` (the default), 400 ms after typing stops for the linters that read unsaved
  text from their input (ESLint, Ruff). Biome's input mode prints fixed text, not
  findings, so it reads the saved file. Clippy builds the workspace
  (`cargo clippy --workspace --all-targets --message-format=json`): once when the first
  Rust file opens, then on every save of one. TypeScript runs the project's `tsc`
  (`--noEmit --pretty false -p …`, writing nothing) the same way, over each project the
  `tsconfig.json` stands for: its `references` (Vite's `tsconfig.app.json`,
  `tsconfig.node.json`), and itself unless it lists no files of its own. So the
  TypeScript version is the project's: an option a newer TypeScript deprecates shows
  once the project uses that TypeScript. A run whose text has moved on is stopped
  and started again; findings are shown only if the text is still the one that was read.
- **Trust.** A linter's configuration is the project's code (`eslint.config.js` runs in
  node), so linters run only in a trusted folder: the "Do you trust the authors of …?"
  notification covers git hooks, filters and linters, and is offered for a folder
  without a repository too.
- **Where it shows.** Squiggles, gutter dots, scrollbar marks and the problems chip in
  the editor; Problems lists every finding with its linter and rule (`ESLint(no-undef)`);
  the status bar shows what is said at the caret (the worst finding there, first line;
  a click opens Problems) and the file's linters (`ESLint`, `Clippy…` while it builds,
  an amber dot when one could not run; a click opens ⇧⌘P at "Lint: "). The ⚡ button in
  the title bar names them in its tooltip. A linter that cannot run (no clippy
  component, a broken configuration) says so once in a notification, in its own words.
  Resting the pointer on a squiggle shows its text in the hover card (see Language
  servers).
- **At the end of the line**. With `errorLens.enabled` (off by default, as Zed's
  `diagnostics.inline.enabled`; Error Lens: Toggle flips it in the user's settings.json), each row
  with a problem shows its most severe one (then the first by column) after the text, four cells on:
  the level's icon (circle-x, triangle-alert, info) and the first line of the message, in the
  level's status colour; a hint in faint text, with no icon. A row with an error or a warning is
  tinted 6% in its colour across the editor's width. The rest is Error Lens's own settings, so VS
  Code's carry over: `errorLens.enabledDiagnosticLevels`, `messageTemplate` (`$message`, `$source`,
  `$code`), `messageMaxChars` (cut with "…"), `delay` and `followCursor`. The note is drawn, not
  written, like blame's, which follows it on the same row; a message longer than the room left is
  cut with "…" at the editor's edge. A row typed on since its problems arrived shows no note until
  new ones come, so a note is never out of date. A click on the note opens the squiggle's hover
  card, quick fixes included. Scenes: `editor-inline-diagnostics`, `editor-inline-diagnostics-wrap`.
- **Fixes.** "Lint: Fix All Auto-Fixable Problems" replaces the text with the linters'
  safe fixes as one undo step (ESLint `--fix-dry-run`, Biome `lint --write`, Ruff
  `check --fix`; Clippy does not fix). `glint.lint.fixOnSave` does it on every save and
  saves the result. "Lint: Run Linters" looks for the linters again and lints every
  open file.
- **Quick fixes**. ⌘., the lightbulb or Quick Fix… at an ESLint problem list what VS Code's ESLint
  extension offers, in its order and words, from the last run's JSON (`--format json-with-metadata`:
  each problem's `fix` and `suggestions`, each rule's page). Per rule of the caret's line (or the
  selection's lines): "Fix this
  <rule> problem" (preferred), each suggestion as "<suggestion> (<rule>)", "Disable
  <rule> for this line", "Fix all <rule> problems" (two or more fixes that do not
  overlap), "Disable <rule> for the entire file", "Show documentation for <rule>" (an
  `https` page, in the browser); then "Fix all auto-fixable problems" (ESLint's
  `--fix-dry-run`). Where a rule has several problems there, the one under the caret,
  else the nearest. The comments are VS Code's: `// eslint-disable-next-line <rule>`
  above the line with its indentation (or added to one already there, before its
  ` --` description), `/* eslint-disable <rule> */` first in the file (second after
  `#!`); `eslint.codeAction.disableRuleComment` (`enable`, `location`
  `separateLine`/`sameLine`, `commentStyle` `line`/`block`) and
  `eslint.codeAction.showDocumentation` (`enable`) are its keys. In Vue, Svelte and
  Astro files the disable rows are offered only inside `<script>` (and Astro's front
  matter), where `//` is a comment, and not for the entire file. An edit is one undo
  step, cut to what changes. The answer is used only for the text ESLint read: ⌘. on a
  text it has not read yet (just typed, or `onSave`) has it read the text at once, and
  the list opens when it answers. ESLint's "Unused eslint-disable directive" is the rule
  `unused-disable-directive`, with its fix and page and no disable rows.
- **Settings.** `glint.lint.enabled`, `glint.lint.run` (`onType` / `onSave`),
  `glint.lint.fixOnSave`, and one switch per linter: `glint.lint.eslint`,
  `glint.lint.biome`, `glint.lint.ruff`, `glint.lint.clippy`. `glint.smartMode` off
  turns them all off. Files over 2 MB are not linted.

## Language servers

Product owner: support VS Code / Open VSX extensions. About a third of the popular ones only wrap a
language server, so Glint runs the server itself. `crates/glint-lsp` speaks the protocol and has no
UI, `project_host/lsp.rs` decides when, the editor draws.

- **Whose server.** Glint ships none. A file gets the server of its language that the project or its
  person has, or that a Glint extension brings (see Extensions › Glint extensions). Where a
  TypeScript or JavaScript file finds none, Glint offers the TypeScript extension from its store
  (Extensions › The offer to install TypeScript):

  | Language | Server (`glint.lsp.servers` id) | Programs, in order |
  |---|---|---|
  | Rust | rust-analyzer (`rust-analyzer`) | `rust-analyzer` |
  | TypeScript, JavaScript, TSX, JSX | TypeScript (`typescript`) | `typescript-language-server --stdio`, `vtsls --stdio` |
  | Python | Pyright (`python`) | `basedpyright-langserver --stdio`, `pyright-langserver --stdio` |
  | Go | gopls (`gopls`) | `gopls` |

  Each is looked for in this order: the path in `glint.lsp.servers.<id>.path`; the
  project's own install, from the file's folder up to the project root
  (`node_modules/.bin`, `.venv` and `venv`, with Windows' `.cmd` and `Scripts`), then an
  extension's programs (a name, a path, or a file of a package found as Node.js finds it
  from the project's package, npm's, pnpm's and Yarn's layouts alike); the extension's
  download; `PATH` as a terminal has it; `~/.cargo/bin`, `~/go/bin`. The project's own
  comes first because it is what the project runs in CI; the extension's before `PATH`
  because installing it was the choice. A virtualenv in the
  project is handed to Pyright as `python.pythonPath`. One server runs per server and
  project, started with the first file of its languages; every open file of them is
  synced to it.
- **Servers from extensions**. An extension's server with the id of one of Glint's (`typescript`)
  adds its programs and its download to it; a new id serves its languages that no server serves yet;
  when two extensions serve one language, the one installed first does. Arguments and defaults
  belong to the program found: a catalog program takes the user's `args` and the catalog's defaults;
  an extension's keeps its own arguments and its manifest's `settings` and `initializationOptions`,
  the user's `glint.lsp.servers.<id>` merged over them, and takes the user's `args` only with
  `path`. **The first start fetches the download** when it is not there yet, only when the server
  would start (so never in an untrusted folder): the title bar says
  `TypeScript · Downloading 4.1 of 9.3 MB` where it says `rust-analyzer · Indexing 45%`, and the
  server starts with every open file of its languages once it is in place. **A failure is said
  once**: "Could not download TypeScript 7.0.2 from registry.npmjs.org: <why>." and "The download of
  TypeScript 7.0.2 did not match its published checksum and was deleted." with **Try Again**
  (`glint.extensions.retryDownload`); "TypeScript has no build for this system (linux-aarch64).";
  "TypeScript needs Node.js." with **Install Guide** (`glint.extensions.nodeInstallGuide`). The
  server stays down until Try Again or "Restart Language Servers". A download in place is never
  fetched again: a second window's server, or a second project's, starts from the first one's. A new
  version of a download goes beside the old one; the old one is removed once nothing runs it, or at
  the next start.
- **Trust.** A server runs the project's code (build scripts, proc macros, the
  project's own `node_modules`), so servers run only in a trusted folder, with
  `glint.smartMode` and `glint.lsp.enabled` on — the same rule as linters.
- **Its life.** A server that cannot start says so once, in a notification with its
  last words (rust-analyzer's "Unknown binary 'rust-analyzer' in official toolchain",
  or "No rust-analyzer language server was found. Install one (rustup component add
  rust-analyzer), …"), and is not tried again. One that crashes after it started is
  started again after 0.5 s, 1 s, 2 s, 4 s with every open file; the fifth crash in
  three minutes leaves it down. "Restart Language Servers" (`glint.lsp.restart`)
  starts them all afresh. The ⚡ button's tooltip names the file's server, the program
  that runs and where it comes from, and its state ("TypeScript · tsc 7.0.2 (TypeScript
  and JavaScript extension) · Running", "TypeScript · typescript-language-server
  (project) · Running · Indexing 45%"), or why it does not run ("TypeScript · waits for
  Trust Folder", "TypeScript · Off (glint.lsp.enabled)").
- **Indexing in the title bar** is for the first time alone (product owner, 2027-01-01: "so that
  it does not appear on every indexing, it appears very often and distracts"). A server's work
  (`rust-analyzer · Indexing 45%`) shows while it loads the project: from its first work until it
  has had nothing to do for 5 seconds. What it does later, such as indexing again when
  `Cargo.lock` changes, is in the ⚡ tooltip. A server started again loads again. The project's own list of files
  (`Indexing · 1200 files`) shows while it is first read, or read by other filters
  (`files.exclude`), and only once that has taken a second. It is read again when the root's
  `.gitignore` changes or the system lost changes: then nothing is said, and Go to File keeps the
  old list until the new one is whole.
- **Problems.** What a server reports joins the linters' findings: squiggles, gutter
  dots, the problems chip and Problems, written `message source(code)`
  (`mismatched types rustc(E0308)`). Each server's set for a file replaces its last
  one; a server that stops takes its problems with it.
- **Completion.** The list opens on a server's trigger characters (`.`, `::`'s `:`;
  `editor.suggestOnTriggerCharacters`), as a word is typed, and with ⌃Space. It is the
  FleetEdit mockup's: 470 wide, a kind badge per row (`KindBadge`), the typed letters
  in the accent, the detail dimmed after the label, the selected item's documentation
  (Markdown, code highlighted) under a divider, 10 rows. Typing filters it as VS Code
  does (the first letter must start a word of the item; prefixes rank first, then the
  server's order). ↑ ↓ wrap, PageUp PageDown jump, Tab and Enter accept
  (`editor.acceptSuggestionOnEnter`), Escape closes; the caret leaving the word closes
  it. Accepting replaces the typed word and makes the item's other edits (an
  auto-import); a snippet item is inserted as a snippet (see Snippets): its first
  tabstop selected, Tab to the next. An answer that arrives after more was typed is
  followed; one about a text that changed otherwise is dropped.
- **Hover.** The pointer resting on code (`editor.hover.delay`, 300 ms; `editor.hover.enabled`)
  opens a card above it (below near the top of the window): the problems at that place first, at
  once — linters' too — then what the server says, as Markdown with its code highlighted in the
  editor's colors. A picture in it is a link that opens the browser, as in a reply (see Pictures in
  replies), and so is one in a completion's documentation. It stays while the pointer is on the word
  or the card; typing, scrolling, a click or Escape close it. ⌘K ⌘I opens it at the caret. A problem
  is its lines as written, then who says it and its code in the muted color (`typescript(TS2322)`);
  the code is underlined and opens its explanation when there is one (a server's `codeDescription`;
  typescript.tv for the codes it explains), and an `https://` address in the text opens too.
  TypeScript's problems (product owner: "do a small part" of the Pretty TypeScript Errors
  extension): each level of the chain two characters further in; a type without its quotes, in the
  editor's TypeScript colors on the inline-code fill, what TypeScript cut from a long type
  (`... 23 more ...`) in the comment color; names keep their quotes. No pretty-printer and no
  folding: a long type wraps. `glint.typescript.readableErrors` off draws TypeScript's messages as
  written.
- **Go to definition.** ⌘-click (Ctrl-click off macOS) and F12 open the definition;
  several open the list of places below ("Definitions"); F12 says "No definition found"
  when there is none, or when the place is in a file that is not there, and a ⌘-click
  then says nothing, as in VS Code. On a path (an
  import, a CSS or HTML path) Glint's own link answers first: see Links in code. The editor's context menu has Quick Fix…, Go to Definition, Go to References and
  Rename Symbol where the file's server offers them.
- **References.** ⇧F12 (`editor.action.goToReferences`) asks the server for the
  references to the symbol at the caret, its declaration included. One opens it;
  several open a list in the popup: "References of `name` · 12 in 3 files" for a
  title, grouped by file (`src/main.rs · 3`), each row the line with the symbol on
  the find-match fill and its `line:column`, the code around the selected one under
  the list, typing filters by file or text, ↵ opens it.
- **Quick fixes.** ⌘. (`editor.action.quickFix`), the lightbulb, or Quick Fix… in the
  editor's context menu ask the server for the code actions at the caret (or the
  selection), with the problems it reported on those lines as it sent them, and ESLint
  for its rows (see Linters, "Quick fixes"); the list opens when both have answered. It
  opens under the caret's line, in VS Code's order: the preferred fixes first and
  semibold (the server's, then ESLint's "Fix this … problem"), then the other fixes of
  the problems (the server's quick fixes, ESLint's suggestions), ESLint's other rows,
  the server's refactorings (a wrench) and file actions (a file); quick fixes have an
  amber lightbulb. One that cannot be done now is faded with its reason, last, and
  skipped by ↑ ↓. ↵ or Tab picks, Escape,
  moving the caret or editing closes it. A pick makes the action's edit as a rename's
  are (asked for first with `codeAction/resolve` when the server sent it without one),
  then has the server run its command (`workspace/executeCommand`), which may ask for
  edits of its own (`workspace/applyEdit`, made the same way and answered). The
  lightbulb, 16px, sits left of the caret's line when the line has a problem and the
  file's server has code actions or ESLint lints the file; a click is ⌘.
- **Rename.** F2 (`editor.action.rename`) asks the server what would be renamed
  (`prepareRename`: a range and maybe a placeholder; the word at the caret when the
  server does not say) and opens a box under the symbol, 280px, the name in it and
  "Enter to rename, Escape to cancel" under it; Escape or focus leaving it closes it.
  ↵ asks for the edits (`textDocument/rename`, a workspace edit: text edits only, the
  client declares no file operations) and makes them: in the open files' editors (one
  undo step each, left unsaved), and on disk for files no tab shows (as VS Code's
  `files.refactoring.autoSave` does), those written first so a write that fails
  changes nothing. An open file that changed while the server worked stops it. A
  notification says "Renamed `old` to `new`: 7 places in 3 files; 1 open file is not
  saved yet".
- **Settings.** `glint.lsp.enabled`; `glint.lsp.servers.<id>` with `enabled`, `path`,
  `args`, `settings` (what the server reads through `workspace/configuration`, by
  section: `{"rust-analyzer": {"check": {"command": "clippy"}}}`) and
  `initializationOptions`. `glint.lsp.servers` chooses programs, so only the user's
  settings may set it, as with the terminal's shell. A change restarts the server it
  is about.
- **Protocol choices.** Positions offered as UTF-8 then UTF-16 (rust-analyzer and
  TypeScript 7 take UTF-8); incremental sync, each edit sent as the change sets the
  document applied (the whole text before the encoding is known, or if an edit was
  missed); nothing but `initialize` before its answer; a request a newer one replaces
  is cancelled (`$/cancelRequest`); every request of a server is answered; only
  implemented capabilities are declared (snippets yes, workspace edits of text only,
  `workspace/applyEdit` and `executeCommand` yes; no pull diagnostics).
- **Not yet.** Signature help, symbols from
  servers, inlay hints, semantic tokens, renaming files with their imports, a second
  server on one file (Ruff beside Pyright),
  watched-file notifications, servers Glint downloads itself. A test runs the whole
  path against an in-process stand-in server (`glint_lsp::fake`), and an ignored one
  against a real rust-analyzer; typescript-language-server, Pyright and gopls are not
  installed on the machine this was written on and were never run.

## GitHub Actions

Product owner: Glint should do natively what a friend's VS Code extensions do; the first of them is
GitHub's Actions extension (mockups `docs/design/mockups/GitHubActions.dc.html` and
`GitHubActionsLog.dc.html`, approved 2026-11-29). The second part (mockup
`GitHubActionsRun.dc.html`, approved 2026-11-29) adds re-running, cancelling and starting workflows
by hand. `crates/glint-github` talks to GitHub, glint-base's `github.rs` signs in, refreshes and
sends the actions, `workspace/github_run.rs` is the Run workflow form, `glint_tools::actions` draws
the tool.

- **Name and place.** "GitHub Actions", as VS Code names it (the owner's choice over
  "Actions"), with Lucide's `workflow` icon. It opens in the left island beside Files and
  Git, has no tab until it is first opened (⇧⌘P "GitHub: Show Actions", the Tools list, the
  title bar's dot), and keeps its place after that as every tool does.
- **Nothing goes to GitHub before a sign-in**, even for a public repository (owner,
  2026-11-29). Signed in, requests go to `https://api.github.com` only, with the token as
  `Authorization: Bearer`; a log's redirect to GitHub's storage is followed without it. A
  token is never in a URL, a setting, Glint's state or a log line.
- **Signing in** ("GitHub: Sign In…") is a dialog as git's question is (a 440px
  `DialogCard`): "Use the GitHub CLI's account" when `gh` on the login shell's `PATH`
  prints a token (asking `gh` is local); without `gh` a muted line links to
  cli.github.com ("if there is no CLI, give a link to install it"), with a `gh` that has
  no account it says to run `gh auth login`. Or "Paste a token": a masked field with a key
  icon, the link to make a fine-grained token and the line saying what it needs. Either
  is checked with `GET /user`: "Signed in to GitHub as <login>" follows, a refused token
  says "GitHub did not accept this token" under the field and the dialog stays. A pasted
  token is kept in the system keychain under `https://api.github.com`; the CLI's choice is
  a flag in Glint's state and `gh` is asked again at each start. "GitHub: Sign Out"
  forgets either. A 401 later signs out with "GitHub refused the saved sign-in. Sign in
  again." and Sign In….
- **The tool.** The top row is the tools' `ToolHeader::top`: `owner/repo` ("GitHub Actions"
  while there is no repository), Refresh and Open on GitHub (the repository's `/actions` page). A
  2px accent line under it while GitHub is asked. Rows are tree rows (24px, 16px a level,
  ↑ ↓ ← → ↵ as Files): **Current branch · main** (or **Current commit · a1b2c3d** with a
  detached HEAD) lists the latest 20 runs; **Workflows** lists every workflow, each opening
  to its latest 10 runs. A run row has two lines: its status icon and title, then muted
  `CI · #412 · 3 min ago · 1m 42s` (the age from its end once it ended). A run opens to its
  jobs, a job to its steps, each with its duration on the right. ↵ or a click on a job
  opens its log, on a step the log at that step; the context menu has Open on GitHub (the
  row's page) and Open Log.
- **Status icons**, one set for runs, jobs, steps and the log: success a check in
  `primary`; failure, timed out and startup failure a cross in `status.error`; queued,
  waiting and in progress a circle in `status.warning`; cancelled, skipped and neutral a
  slashed circle in `text.muted`. The log's step headers use ✓ ✗ ○ ⊘.
- **Empty and error states** (the empty-state pattern): no GitHub remote — "This project
  has no GitHub remote"; signed out — "Sign in to GitHub to see this repository's workflow
  runs" with Sign In…; no runs — a muted row "No workflow runs on main yet" under the
  branch, the workflows still listed; an error — GitHub's message in its own words with
  Retry, a 404 as "This sign-in cannot see owner/repo", the rate limit as "GitHub's limit
  is reached until 14:05" (local time).
- **Refreshing**: every `glint.github.refreshSeconds` (30, at least 15) while signed in
  and the window is active, with the last `ETag` (an unchanged answer is free); an
  inactive window never refreshes, and becomes current at once when it is active again.
- **A job's log** is a read-only editor tab "<job> · #<run>" (scroll-text icon): the
  timestamps removed, each step a header line (`✓ Set up job · 2s`) with its lines
  indented two spaces under it, so indentation folding folds each step; `##[group]`
  markers dropped. It opens with every step folded but the first failed one, the caret on
  its header. A job still running says "The log is ready when the job finishes" with Open
  on GitHub. One tab per job.
- **A run's actions** are in its context menu, above Open on GitHub, as VS Code's extension has them
  (no one-click icon): **Re-run** on a finished run created less than 30 days ago (GitHub's limit),
  **Re-run Failed Jobs** on one that failed or timed out, **Cancel Run** on one that has not
  finished. While GitHub is asked the header's progress line shows and the run's actions are
  disabled; success shows on the row (no notification). A re-run's line has its attempt, as
  github.com shows it (`CI · #412 · attempt 2 · …`); a run whose cancel GitHub accepted reads
  `CI · #411 · cancelling…` until it has finished.
- **Cancel asks first** (the owner's choice, 2026-11-29; VS Code's extension, github.com
  and `gh` do not): the tools' confirmation card, "Cancel CI #411?", the run's title,
  branch and who started it, "A cancelled run cannot be resumed, only re-run from the
  start.", **Keep Running** (esc) and **Cancel Run** (↵, destructive). The dismissing button
  does not say "Cancel" beside "Cancel Run". "Don't ask again" writes
  `"glint.github.confirmCancelRun": false`. Re-run does not ask.
- **Run Workflow…**: ▶ at the right of a workflow's row while it is hovered or selected,
  and Run Workflow… in its menu, on a workflow whose file on disk has `workflow_dispatch`
  (any form YAML allows); ⇧⌘P "GitHub: Run Workflow…" picks one of the project's such
  workflows (the open file's first; with exactly one, its form opens at once). The form is
  a card in the git prompt's pattern: "Run workflow", the workflow and its path muted,
  **Branch or tag** (the current branch's upstream on the GitHub remote, as VS Code's
  extension starts; else the default branch), then one control per input in the file's
  order — a text field for `string` and `number`, a checkbox for `boolean`, a dropdown of
  `options` for `choice` and of the repository's environments for `environment` (a text
  field with a muted line when they cannot be listed); a required input has `*`. A wrong
  field sends nothing and says "Required" or "Not a number" under it. GitHub's refusal shows
  at the foot in its words (a 422 adds "GitHub reads ci.yml as it is on main there…") and
  the form stays. After Run: "Requested a run of Release on main", the workflow's row opens,
  and the new run shows when GitHub has it.
- **A sign-in that cannot write** (a role below write, a token without `repo`, a
  fine-grained token GitHub refused for Actions: Read and write) has none of these actions;
  one muted bordered line with a lock under the header says why and what to do, with
  Sign In… or Token Settings. Refresh asks GitHub again.
- **Following**: after an action Glint asks about the run at once and every
  `glint.github.followSeconds` (2) until the change shows, for a minute at most, rather than
  waiting for the 30 s refresh; an inactive window asks nothing.
- **The title bar's dot**: 6px after the branch name (a 14px target of its own, so the
  branch's click stays the branch picker's), the sum of the newest commit's runs on the
  branch as GitHub sums a commit's checks — `status.error` if one failed, else
  `status.warning` while one runs, else `primary`. Tooltip "Actions: 3 passed, 1 failed
  on a1b2c3d · 3 min ago"; a click opens GitHub Actions. No dot when signed out, without
  a GitHub remote, with no runs, or with `glint.github.titleBarStatus` off. The same on
  every platform.

## Formatting

Product owner: do natively what the Prettier extension does in VS Code.
`crates/glint-lint/src/prettier.rs` finds and runs the project's Prettier (or the Prettier
extension's), `biome.rs` and `ruff.rs` run Biome's and Ruff's formatters, `external.rs` a formatter
an extension declares, `glint-lsp` asks a server to format, `project_host/format.rs` chooses and
applies.

- **Which formatter.** Decided each time one is asked for:
  1. `editor.defaultFormatter` for the file's language
     (`"[typescript]": {"editor.defaultFormatter": "prettier"}`): `prettier` (the importer writes
     the extension's `esbenp.prettier-vscode` so), `biome`, `ruff` (`biomejs.biome`,
     `charliermarsh.ruff`), a language server's id (`rust-analyzer`, `typescript`, `python`,
     `gopls`) or an installed extension's formatter. Glint's own names come first. Any other name
     says "Glint cannot run the formatter `dprint` yet". Biome and Ruff format only where it names
     them, as in VS Code: a project's `biome.json` or `ruff.toml` alone makes them its linter, not
     its formatter.
  2. With none: the project's Prettier, when the project has it for the file (a
     `.prettierrc*`, `prettier.config.*` or `"prettier"` in a `package.json`, or
     `node_modules/.bin/prettier`, in the file's folder or above it up to the project
     root) and Prettier reads the language; else the language server, if it formats;
     else none. VS Code asks when it finds several: here the project's own Prettier is
     the project's choice, and Format Document With… makes another the default.
- **Prettier.** Glint ships none; the Prettier extension brings one when installed. The
  program is `prettier.prettierPath` (your settings only: it names a program), else the
  nearest `node_modules/.bin/prettier` (`prettier.cmd` on Windows) from the file's
  folder up, else the extension's (its script, run by Node.js, in the project root), else
  `prettier` on `PATH` as a terminal has it. The project's own comes first: it is the
  version its CI runs. The extension's is used only where Prettier is expected: the project
  has a Prettier configuration and no program, or `editor.defaultFormatter` is
  `prettier`; a project with neither is not formatted by it. It runs as
  `prettier --stdin-filepath <file>` with the unsaved text on its input, in the folder
  whose `node_modules` held it (the project root for one on `PATH`), so the package's
  `.prettierignore` applies; `prettier.configPath` and `prettier.ignorePath` become
  `--config` and `--ignore-path`. Its languages: the JavaScript and TypeScript family,
  JSON, CSS, SCSS, Less, HTML, Vue, Markdown, YAML, GraphQL, Handlebars.
  `prettier.enable` off never chooses it; `prettier.requireConfig` on leaves files
  without a Prettier configuration to the server. An ignored file comes back as it
  was. It runs only where linters may: a trusted folder, smart mode on.
- **Biome and Ruff**: `biome format --stdin-file-path <file>` (JavaScript, TypeScript, JSON, JSONC,
  CSS; whole files only) and `ruff format --stdin-filename
  <file> -` (Python; Format Selection sends `--range=<line>:<column>-<line>:<column>`),
  with the unsaved text on their input; the project's program, else the extension's, else
  `PATH`, in the folder of the nearest `biome.json` or `ruff.toml` (else the project
  root). Their errors and timeouts are said as Prettier's. Format Document With… lists
  them where their program is found.
- **An extension's formatter**: only where `editor.defaultFormatter` names it. Its program is the
  extension's download or a command found as a language server's is; it runs on the unsaved text on
  its input, in the project root, with `${file}`, `${fileDirname}`, `${tabSize}` and
  `${insertSpaces}` filled in its arguments. It formats whole files only ("shfmt formats whole files
  only"); its failures and timeouts are said as Prettier's. Where formatters may run: a trusted
  folder, smart mode on.
- **Language servers.** `textDocument/formatting` and `rangeFormatting` where the
  server offers them, sent the document's indentation (`tabSize`, `insertSpaces`).
- **Commands.** Format Document (⇧⌥F; Ctrl+Shift+I on Linux), Format Selection (⌘K ⌘F;
  Ctrl+K Ctrl+F): the server's range formatting, Prettier's `--range-start` /
  `--range-end` for the JavaScript and TypeScript family and JSON, else "Prettier
  formats whole files only"; without a selection, the caret's line. Format Document
  With…: the file's formatters in the popup, the default marked, then Configure Default
  Formatter…, which writes `editor.defaultFormatter` into your settings'
  `"[language]"` block. The editor's context menu has Format Document and Format
  Document With… for a file with a formatter, and Format Selection with a selection.
- **The result.** The formatted text is made as small edits (the changed lines, and in
  a line its changed part), one undo step, so the caret stays on its text. A result for
  a text that changed while the formatter ran is dropped; a text left as it was stays
  clean.
- **Format on save** (`editor.formatOnSave`, off by default as in VS Code). Save, Save
  All and Save As (as the new name says) format the text, then write it, in one write;
  the window stays responsive.
  A formatter that has not answered within `glint.format.saveTimeout` (5000 ms) is
  stopped. A formatter's error or timeout never stops a save: the file is saved as it
  was, and the failure is said once per file and message. Text typed meanwhile is
  saved as it is. A file with no formatter saves as before, silently. With
  `glint.lint.fixOnSave` too, ESLint's fix comes after the write and saves again
  (formatted again), so the file ends fixed and formatted.
- **What is said.** "Prettier could not format App.tsx" with Prettier's first error
  line; "Prettier is not installed in this project" with `npm install --save-dev
  prettier` and **Install Prettier**; "Biome is not installed" (Ruff the same) with
  **Install Biome**; "Prettier needs Node.js" with Show Tools; "Prettier runs only in a
  trusted folder" with Trust Folder; "No formatter for TypeScript files" with Format
  Document With…, and Install Prettier beside it for a language Prettier reads while no
  Prettier is anywhere. An Install button installs the tool's extension at once, says
  "Prettier 1.0.0 is installed.", and then runs the format that waited. A tool or a
  formatter whose extension is installed and turned off is not offered for install: it
  is "Ruff is disabled" with **Enable Ruff**, which turns the extension on again and runs
  that format, as Install does (only from that button, and only while the text is the one
  it was asked for), and
  "Ruff (disabled)" in the ⚡ tooltip (the owner, 2026-12-02; in Russian too). An asked-for
  format always says
  what went wrong; a format on save says a failure once per file, and once when the
  formatter `editor.defaultFormatter` names cannot run there ("gopls does not read
  TypeScript files"), and keeps quiet about a file with no formatter.
- **Where it shows.** The ⚡ button's tooltip names the file's formatter beside its
  linters and server: "Formatter: Prettier 3.7.4" (from `prettier --version`, asked
  once per program), "Formatter: rust-analyzer", "Formatter: none for this file", and
  why it cannot run when it cannot: "Prettier (not installed)", "Prettier (runs only
  in a trusted folder)", "none (rust-analyzer is not running)".
- **Not yet.** A bundled or long-lived Prettier (one process per format: measure
  first), `editor.formatOnSaveMode` `modifications`, `editor.formatOnPaste`,
  `editor.formatOnType`, Black's and clang-format's own CLIs, Yarn
  Plug'n'Play projects (Prettier is then looked for on `PATH` only). An untitled file
  is not formatted until it has a name (VS Code formats it by its language): Format
  Document says "Save the file to format it", and its first save, which names it,
  formats it.

## Diff views

Default: **inline diff with a single line-number column** (numbers of the new version;
deleted lines show no number, a `−` marker and the deleted-line tint). A **side-by-side**
mode (each pane with its own numbers, like VS Code's diff editor) is a toggle in the diff
tab header and the setting `diffEditor.renderSideBySide`. Never show two number columns in
one pane — the product owner found it confusing.

Side by side is **two real editors** (product owner: "like Cursor, the right side is
editable"). The left one shows the old text, read-only. The right one is the file's own
document for a working-tree diff: typing, undo and ⌘S work there, and the diff follows edits
after a short pause. Lines keep their heights; there are no filler rows. Instead, the views
**scroll together** (the middle row of one stays next to its counterpart), and a 28px
strip draws a band from each changed block to its other side (JetBrains / Fleet style).
Changed rows are tinted (deleted on the left, added on the right), with changed words
stronger. A thin marker shows where one side lacks lines. Stage, revert and unstage of
the change under the caret sit in the diff toolbar. A diff without changes shows the whole
file, as Cursor does.

**Comments on changed lines** (Claude's Code tab puts a "+" on every line of its diff; owner,
2026-12-12: straight to the agent): the inline layout of a diff whose new side is the working tree —
a Changes tab, a worktree chat's Review, the Git tool's diff of unstaged changes — has a 16px column
before the line number. The row under the pointer shows a "+" there (14px, the accent's fill,
tooltip "Comment on this line"). A click opens a box under the row, as wide as the diff, and the
diff scrolls to show it whole: a field of two lines that grows to eight with "Comment for Claude
Code…" (the chat it would go to; "Comment…" with none), Cancel and Comment, dimmed while empty.
Enter saves, Shift+Enter breaks the line, ⌘↵ (Ctrl+Enter) saves and sends, Esc cancels. A drag along
the column, or a Shift-click on another row's "+", takes a range: the lines of the side it starts on
(from a removed line, the removed lines next to it; from any other, the working tree's, a removed
row between them left out), drawn as it is taken. A saved comment is a card under its last line:
"Lines 12–14" over a range's text, ✎ and × at the right on hover. One box is open at a time; another
"+", or a switch to side by side, keeps the first box's text as its line's draft (an edit's as that
comment's, for its ✎). While the folder has comments a 32px bar in the accent's soft tint sits under
the diff's toolbar (in a Changes tab under its header, counting every file: "3 comments in 2
files"): the count, Discard (ghost; it asks once, in the bar) and **Send to Claude Code** (primary,
its tooltip ⌘↵ with the diff in focus, no key side by side; "Send to Chat" while there is no chat,
and for a Review whose chat is closed). Send makes one message — "Comments on the changes:", then
for each comment `path:line` (an old line's with "(removed)", and "(file no longer changed)" for a
file Changes no longer lists), at most 20 quoted lines and the text, files in Changes' order — and
gives it to the worktree's chat for a Review, else to the chat in sight, the first or a new one
(never one on another machine, which does not have these lines), which comes to the front. It goes as typed text does, and the comments clear;
`glint.review.send: "field"` puts it after the field's text instead. When no chat can take it (a
Review's chat is closed), a warning toast says "No chat can take the comments" and they stay.
Comments belong to the folder: every diff of its working tree shows them, they follow their line's
text when the diff is made again ("This line changed", faint, when the text is gone; an open box and
a draft go with their line too), and they stay across a restart until sent or discarded. A removed
line's comment belongs to the old side it was written on (a Changes tab's base, or the index for the
Git tool's diff): other diffs of the folder count it but do not draw it. Side by side takes none:
its right side is a real editor with no room between lines; "Review: Comment on Line" there turns
the diff inline first, as the toolbar's switch does (owner, 2026-12-12); the command opens the box
on the current change's first added line, the agent's text, or the first removed line of a change
that only removes (owner, 2026-12-12). Comments are on the file as saved, which the agent reads:
while the file has unsaved edits, its diff draws no "+" and no cards and moves none (the bar still
counts and sends them, and says "Save the file to see and add comments" in faint text after the
count), and once the diff shows the file as saved they find their lines.

**Find Issues** (Claude's `/code-review` card and Cursor's Find Issues; owner, 2026-12-12: the
chat's own agent reviews, in the chat): the chat that reviews the folder is asked, as the person, in
the app's language, to find bugs, risks and unclear code in the changes (a worktree chat: its branch
since it left its base, with what is not committed; another chat: what is not committed) and to end
its reply with a `glint-findings` block of one JSON line per finding. It is the chat review comments
go to, as long as it works in that folder (the worktree's chat for a Review, else the chat in sight,
the first, or a new one); it comes to the front. Find Issues is a ghost button with a bug icon in a
Changes tab's header, before the files toggle, an icon button in the Git tool's diff toolbar, and
⇧⌘P's "Review: Find Issues". While the request is out it reads "Finding issues…", dimmed; a second
one waits for the first one's turn to end. When the turn ends, the reply's last block is read a line
at a time; a line that is not a finding, or names a file the changes do not have, is left out and
counted. In the chat the block is drawn as an **Issues card** in place of its text (copying the
reply copies the block as written): "Issues · 3 in 2 files" over the files in path order, each a row
per finding: the severity word (Bug in the error color, Risk in the warning color, Nit faint), the
title, `:line` as a link, and on hover Fix and Dismiss (ghost, extra small); "Sent" or "Dismissed",
faint, once it is; "2 lines could not be read", faint, under them; then **Fix All** (primary, small;
dimmed with none open) and **Show in Changes** (outline). No block and no words: "No issues found"
under the turn. In every diff of the folder's working tree an open finding is a card under its line,
after the person's comments there: 10px inset, the elevated surface, a subtle border (the accent's
at 60% for the current one), the agent's mark, the severity word, the title semibold, the detail in
secondary text, Fix and Dismiss at the right. Findings follow their line as comments do ("This line
changed" when its text is gone) and stay across a restart. ⌥F8 / ⇧⌥F8 (Alt+F8) go to the next and
previous one across a Changes tab's files, as VS Code's ⌥F8 goes to the next problem; Show in
Changes opens the chat's Changes at the first. Fix sends "Fix this issue:
<title> (<file>:<line>). <detail>" to the chat that found it (else the chat that reviews the
folder); Fix All sends every open one as a numbered list in Changes' order; both mark them
Sent, which takes them out of the diffs. A Changes tab's summary counts the open ones ("· 2
issues").

**Commit details** (a click on a History row; Fleet's "Detail for …" tab): a preview tab
`Commit 4f2c1e9`, replaced by the next preview like a diff, kept on a double click. A header
holds the summary (`text-lg` semibold), the body, then the author's initials (the kit's `Avatar`),
author, e-mail, local date and age; on the right the parent id(s) as outline chips (a
click opens that commit) and the id with a copy button. Below, the changed files (300px,
status letter, file icon, name, folder or "from old-name", `+n −m`, ↑↓ to move, ↵ opens
the file) sit beside a read-only diff of the selected one against the first parent, in
the user's diff layout. Binary files say so instead of a diff.

**The commit message field** (VS Code's sparkle in the Source Control field): a sparkle icon button
(Toolbar size) at the field's top right, "Write a Commit Message (⌥⌘G)" on hover. A click has the
agent write the message from the diff: what is staged, or every change with nothing staged. While it
writes, "Writing…" in `text.faint`, a small spinner and a stop icon button ("Stop Writing (Esc)",
the chat composer's square) take the sparkle's place; Esc in the field and typing in it stop it too.
The message replaces the field's text in one Undo step, the caret at its end. Dimmed, with the
reason on hover: "No changes to describe", "Trust this folder first". Any agent in Glint writes it:
Claude Code and Codex by their one-shot CLIs, Cursor and added agents in a throwaway chat that
changes nothing, or the person's own command (`glint.git.messageCommand`, which `auto` prefers when
set). With no agent installed the sparkle stays enabled, "Install Claude Code, Codex or Cursor to
write messages" on hover ("Install Cursor to write messages" when the setting names one), and a
click opens that agent's install page (Claude Code's for `auto`). A failure is a toast in the
writer's words ("Claude Code could not write the message: not signed in", Sign In for Claude Code,
Codex and Cursor; "`llm` could not write the message: …" for a command).
`glint.git.messageAgent: off` draws no sparkle. A worktree chat's Merge and Pull Request cards put
the same sparkle after their one-line message field, for the worktree's uncommitted changes; a
one-line field takes the message's first line.

**History graph** (product owner: "a graph like this in the commits section, and its actions"; "and
this hover"): the Git tool's History is VS Code's source control graph. Each row starts with the
graph: the commit's dot in its lane and the lines that pass through (12px lanes, 1.5px lines, a line
turning into another lane with a 5px curve), as tall as the row so neighbors meet. A commit is a
disc, a merge a ring with a dot, the checked-out commit a wide ring. Colors: the checked-out branch
in the accent, its upstream violet, the remote's default branch (`origin/HEAD`) orange — each from
its commit down the first parents — and the other lines take five hues in turn (the theme's yellow
and blue, then pink, lime and indigo at the blue's strength). Commits come in
`git log --topo-order`, a hundred at a time, all from one `git log` that waits between pages. After
the graph: the summary, the author (faint; first to give way), and at the right edge the branches
and tags on the commit as pills — two at most, the branches of note first, each with its icon
(target: checked out, branch, cloud: remote, tag) and name, then a plain `+N` pill for the rest,
which the card lists; the branches of note are filled with their color. A pill's name gives way
before the subject, down to its icon, and the subject keeps six characters and "…". The header's
actions are always in sight: the branches shown (a branch icon and Auto / All / a name; a click
opens the branch picker at "Select the branches History shows": Auto — what is checked out, its
upstream and the remote's default branch — All, or one branch or tag; a branch that is deleted falls
back to Auto), Go to Current Commit, Fetch, Pull (dimmed with nothing to pull), Push (Publish Branch
while there is no upstream) and Refresh. Commands: `git.fetch`,
`workbench.scm.action.graph.pickHistoryItemRefs`,
`workbench.scm.action.graph.revealCurrentHistoryItem`. A commit the pointer rests on for half a
second shows a card: the author and "4 days ago (November 19, 2026 at 1:41 PM)", the message, "84
files changed, 1409 insertions(+), 1220 deletions(-)" against the first parent (read while the
pointer rests, kept for the next time), its branches and tags by name, and the short id — a click
copies the full one. Blame's card is the same one (`git::CommitCardFrame`), with the e-mail and its
own buttons. The card is tied to the row, not to the pointer (product owner: "the commit popup
jumps"): it sits beside the panel, level with the row — right of it where the window has room, else
left — so it never covers the list and keeps its place while the pointer moves along the row. It is
460px wide and never resizes: the message comes with the log, and the one line read later has its
place kept. While a card is open the next row's shows at once; it stays while the pointer is on it
and goes 250ms after the pointer left both it and the row, at once on a click or a scroll.

**File history** (Zed's File History, VS Code's Timeline, JetBrains' Show History): History filtered
to one file, in the Git tool rather than a Timeline under the Explorer, so Glint has one list of
commits with the same rows and menus. Opened by Git: Open File History (`git.viewFileHistory`, the
file in front, no default key), "Open File History" in an editor tab's menu and the Explorer's file
menu, and "File History" on blame's card. For a file git does not track the menu rows are dimmed
with "Not in git" as their tooltip, and the command says "Not in git". The Git tool shows History
with the file's filter on: the header reads "History of element.rs" (the repository path on hover)
with ✕ always in sight, back to the whole repository. The rows are History's without the graph (one
file has one line of commits): a commit icon, the summary, a faint "renamed from old.rs" on the
commit that renamed it (the whole old path when it moved folders), the author
(`git.timeline.showAuthor`) and the age by the committer's or the author's date
(`git.timeline.date`); with `git.timeline.showUncommitted` an "Uncommitted changes" row comes first
while the file differs from HEAD, and opens its diff. `git log --follow`, a hundred at a time;
scrolling near the end asks for the next hundred with a faint "Loading…" row meanwhile. git's error
shows its first line in the list with Retry. A click opens what the commit did to the file in the
preview tab, "element.rs (a1b2c3d)" (its text in the first parent, under its old name on a rename,
against its text in the commit; read-only, side by side or inline as last chosen); a double click
keeps the tab. A right click's menu: Open File at This Commit (a read-only tab, "old.rs (a1b2c3d)"),
Open Commit (Commit details), Copy Commit Hash. Scenes: `git-file-history`,
`git-file-history-renamed`.

**The programs git runs** (product owner, 2026-12-01: a husky `pre-push` hook said "npm:
command not found" from Glint, not from a terminal or VS Code): git in a trusted folder runs
with `PATH` as the login shell has it, as in a terminal and in VS Code. Its hooks (husky's
`npm`), filters (`git-lfs`), credential helpers (`gh`) and git itself are then the ones a
terminal finds, whether Glint was started from the Dock or from a terminal. This holds for
every git Glint runs for a folder: the Git tool's commit, fetch, pull, push and publish, Init
Repository, and an agent chat's worktree, merge and pull request. The shell is asked once,
in the background, when Glint starts; a git that starts before it answers waits for it,
never the window. An untrusted folder runs no hooks, filters or helpers and keeps Glint's
own `PATH`.

**A worktree's trust** (product owner, 2026-12-01): a linked worktree of a trusted project is
trusted as that project is, wherever it lies (a chat's worktree outside its project,
`glint.agent.worktreeFolder`). Opened in a window of its own ("Open in New Window"), its git,
linters, language servers, `gh` and agents all run as they do in the project's window, and it offers
no "Do you trust the authors…?". Which project a worktree belongs to is read from git's own records,
both ways: a folder whose `.git` only claims a trusted project stays untrusted.

**The programs an agent runs** (the same report, 2026-12-01): an agent's CLI gets the login shell's
`PATH` where git gets it, in a trusted folder. This covers Claude Code, Codex, Cursor and an added
agent, in a chat and when asked for past chats. Its sign-in and the sign-in check belong to no
folder and get it too, and so does a chat in a window with no folder (product owner), which works in
the home folder, where a terminal opens, not in `/`. An agent npm installed (`#!/usr/bin/env node`),
`npx` and `uvx`, and the `npm`, `gh` or `cargo` an agent's commands run are then the ones a terminal
finds. An agent in the home folder gets it whole, trusted or not: that folder is the person's own,
as a terminal's first folder is. A chat with no folder makes no worktree there, even when the home
folder is a repository (dotfiles). An agent in any other untrusted folder gets that `PATH` without
its relative entries (`.`, `node_modules/.bin`, an empty one), which would name the folder's own
files (product owner): it finds `node`, and the folder's files cannot stand in for it. Everything
else there stays restricted: git, linters, servers and `gh` keep Glint's own `PATH`. The registry
and an agent's sign-in method still cannot set `PATH`; the person's own `env` in
`glint.agent.servers` is applied last, so a `PATH` there wins.

**What a chat runs in an untrusted folder** (product owner, 2026-12-01): a Claude Code chat runs
none of the folder's own code. Claude Code started by Glint shows no trust prompt of its own, and in
such a folder it ran the folder's `.claude/settings.json` hooks, `env` and `apiKeyHelper` and its
`.mcp.json` servers. There it now loads only the person's own settings (`--setting-sources user`).
What stays: the person's hooks, user and local-scope MCP servers (Glint passes the folder's
local-scope servers, found in their `~/.claude.json` as Claude Code finds them, with `--mcp-config`
in a file only they can read: their tokens never go on a command line), skills, agents, commands and
saved workflows. What is left out until the folder is trusted: the folder's own
`.claude/settings.json` and `.claude/settings.local.json` (their hooks, `env`, `apiKeyHelper`,
permission rules and plugins), its `.mcp.json` servers, and its skills, agents, commands and saved
workflows. Always Allow there (a rule or a folder) holds for the chat while it is open: Glint gives
it again to every later start of its Claude Code; a new chat, or the chat after Glint restarts, asks
again until the folder is trusted. Trust Folder brings the folder's own back: an open chat's Claude
Code starts again before its next message. The home folder is the person's own and keeps them. Codex
is started as anywhere: its docs say it leaves a project's `.codex/` out until Codex itself trusts
it; the folder's skills are not sent to it either. Every other agent waits for the trust (below).
The restricted-mode notice says what Glint holds back.

**Which agents start in an untrusted folder** (product owner, 2026-12-01: the others only in a
trusted one): only Claude Code and Codex. Started by another program, Gemini CLI, OpenCode and
Copilot may run a folder's hooks or MCP servers, Qwen Code's `--setting-sources user` is not checked
in its ACP mode, and Cursor's agent is unknown; no one flag keeps a folder's own code out of all of
them. So a chat with Cursor or an added agent starts nothing in a folder the person has not trusted:
not when the agent is picked (a blank chat's card, ⇧⌘P, the Agents picker), not for a message, not
to read a past chat back (after a restart, from Past Chats), not in a worktree of an untrusted
project. A card takes the place of the install card, laid out as it is: "Do you trust the authors of
glint?", "Gemini CLI can run this folder's hooks and servers, so it starts only in a trusted
folder.", what waits ("This chat comes back once you trust this folder.", "Your message goes once
you trust this folder."), "To work here without trusting it, pick Claude Code or Codex.", and
**Trust Folder** (`glint.trustWorkspace`, as the restricted-mode notice's). The cards and the agent
picker stay, so Claude Code or Codex is a click away. Trusting the folder starts what waited at
once, without a restart: the agent gets ready, the past chat comes back, the waiting messages go
after it, in order (a message typed while it is read back goes after those that waited). A chat that
comes back after a restart keeps its conversation while it waits, and is saved with it. Past Chats
does not ask such an agent for its chats there and says so: "Not listed until you trust this folder:
chats with Cursor, Gemini CLI." A worktree is trusted as its project is. A window with no folder
runs its chats in the home folder, which is the person's own (as for the `PATH` above): every agent
starts there.

A CLI found nowhere else is looked for on the login shell's `PATH`; finding one never waits
for a program the shell's profile left running. Changes asks `gh` for the branch's pull
request the same way, so Homebrew's `gh` is found in a trusted folder.

**Media** (product owner: "show media, but keep opening it as binary"; "no less than
Cursor"): images (every format GPUI decodes; on macOS also AVIF, HEIC/HEIF, JPEG XL, JPEG
2000, PSD, ICNS and camera RAW through ImageIO, which also retries files GPUI rejects) and
SVGs (rasterized at the screen's density × zoom; Open as Text opens the editor) open in a
viewer tab: a 40px toolbar
with the name, `512 × 512 · 92 KB · PNG`, zoom − / Fit·% / + and Open as Binary; the image
fits the view (never enlarged). Zooming (product owner: "pinch, and the other usual ways"):
a pinch on the trackpad, ⌘ or Ctrl with the scroll wheel, a click (⌥-click out), + and −
on the keyboard (0 fits, 1 is 100%; ⌘+ / ⌘− stay the window's zoom), from 10% (or Fit, if
that is less) to 2000%. A zoom keeps the point under the pointer where it is — once the
image is larger than the view; while it fits it stays centered. A zoomed image moves with
a two-finger scroll or a drag (open hand, closed while dragging), and all of it can be
reached. Pinches and ⌘-scrolls are taken by where the pointer is, so they work right
after a key press, when GPUI counts nothing as hovered. Audio (MP3, WAV, Ogg
Vorbis/Opus, FLAC, M4A/AAC, AIFF, CAF; `glint-media`: symphonia, Core Audio for Opus, rodio
output) plays in the tab: a centered card with the file's waveform (bars, the played part
in emerald, hover previews the time; click or drag seeks), ⟲10 / play·pause / ⟳10, the
time and mute + a volume bar; Space, ← / → (5 s) and M work while the tab has focus, and
the volume carries over to the next file. The output device opens on the first play only.
Video (MP4, M4V, MOV, 3GP through AVFoundation; WebM and MKV through `glint-video`'s own
Matroska demuxer + VideoToolbox (VP9, AV1, H.264, HEVC) + AudioToolbox (Opus, Vorbis, AAC,
…); frames are CVPixelBuffers GPUI paints without a copy) plays in the tab: the picture on
black above a controls bar (seek bar with hover time, ⟲10 / play / ⟳10, `0:42 / 3:15`,
loop, mute + volume); a click on the picture plays/pauses; Space, ← / →, M and L; the
toolbar reads `1280 × 720 · 0:06 · 30 fps · VP9 · Opus · 685 KB · WEBM`. PDF, VP8 and
anything no decoder reads show what the file is with Open in Default App.
A right click (two fingers on a trackpad) on a media tab: Copy (pictures; ⌘C too — the
picture itself goes to the clipboard, as its own file for PNG, JPEG, GIF and TIFF, else as
a PNG of what is shown, so it pastes anywhere), Save As…, Copy Path, Reveal in Finder.
Open as Binary turns the tab into the text editor
with the file opened anyway. The "Binary file" placeholder keeps its button under the text.
**Files an extension shows** (`contributes.views`; an Excalidraw file as its drawing) open in the
same viewer, with Open as Text in the toolbar's right corner. The text of such a file has an icon at
the right of its header, where a Markdown file has its preview: "Open as Drawing". Both are in ⇧⌘P,
listed only where they do something. The two are one tab: one takes the other's place, and unsaved
text stays. The picture follows the text as it is typed; zoom and place stay. The first picture
shows a spinner after 300 ms, with "Preparing Excalidraw…" while the extension's code is compiled.
When there is no picture, the extension's sentence stands in the middle with Open as Text, and Try
Again if the extension was stopped. When a later text cannot be drawn, the last picture stays,
dimmed, and the sentence takes the place of the size in the toolbar, in amber. The whole of it is in its tooltip. When the extension
goes, the tab becomes the text editor. A `.excalidraw` file with no extension for it opens as text
and offers the extension, by the rules of the TypeScript offer.

**Agent chat** (⌘L, `workbench.action.chat.open`; product owner: "like Cursor's ⌘L: my
local Claude Code behind my own interface"; look after shadcn's AI elements, Chat and
Trace). A tool in the right island (widened to 460px when it opens in a narrow panel).
`glint-agent` drives the locally installed `claude` over its stream-json protocol (what the
Agent SDK speaks): `claude -p --input-format stream-json --output-format stream-json
--verbose --include-partial-messages --permission-prompt-tool stdio`, spawned in the project
root with the first message, so the person's own login, settings, `CLAUDE.md`, skills and
MCP servers apply; `glint.agent.claudePath` overrides the binary.
- **Agents** (product owner: "support Codex too"): a chat talks to Claude Code or to OpenAI Codex
  (and Cursor, below). The agent is picked in ⇧⌘P (product owner: there instead of a dropdown):
  "Agent: Claude", "Agent: Codex", "Agent: Cursor", then "Agent: <name>" for each agent the person
  added (below), listed first for "Agent:", in the list's order. A blank chat shows the agents as
  cards under "What should we build?" (product owner: islands to pick the agent and the model from,
  with the picked ones lit): the maker's mark (Claude's Spark, OpenAI's Blossom, Cursor's cube: the
  owners' own files, unchanged, from their brand kits, in `assets/agents/` with their sources; a
  dark or light variant by the theme's look), the name and its maker (Anthropic, OpenAI, Anysphere),
  and the model as a select. The chat's own card is in the accent with a tick; every card's select
  opens that agent's model menu (the same menu as the field's) with the model it would start with
  (the last one picked for it), and opening another agent's menu makes it the chat's — one click
  picks the agent and opens its models (product owner). A click elsewhere on a card makes it the
  chat's too. A model the agent has not listed in this run reads as its id without the settings an
  agent appends (`kimi-k3`, not `kimi-k3[reasoning=medium]`). A CLI that is not installed reads "Not
  installed" (picked, the card under the field offers the install). Three in a row from 480px; one
  under the other below that (the side panel), each one line from 340px and two lines below it, the
  model select under the name and as wide as the card (a name and a maker are one line each at any
  width, cut with "…" only where the card cannot hold them). A card's model menu hangs from its
  select's right edge, so it grows into the panel, but from the left edge on the first card of a row
  of three (product owner: the menu ran into the right edge); a chat opens in the arrangement the
  last one was drawn in (stacked the first time, as in the side panel), so the cards do not jump as
  it opens (product owner). While the cards show, the field leaves the agent and the model to them.
  Once the chat has a conversation, the first button under the field names the chat's agent and
  opens its menu: the agents, the chat's ticked, then "Continue in…" ▸ (below). A blank chat
  switches in place; a chat with a conversation keeps its agent — the conversation is that agent's
  session — so the other one opens in a tab of its own beside it.
  - **Changing the agent**. "Continue in…" ▸ in the agent menu and `/continue` carry the
    conversation over to another installed agent, between turns only (while a turn runs the row is
    dimmed: "Stop the agent first"); the palette's "Agent: Continue in Another Agent…" writes
    `/continue ` in the chat's field, whose list names the agents (one list for every place; with
    none installed it says so). A new chat of that agent opens as the tab right after this one, in
    the same folder, with this chat's title; a worktree chat's worktree passes to it (Review, Merge,
    Pull Request, Remove), as a worktree lives with one chat. The old chat stays to read and sends
    nothing; its field gives way to "Continued in Codex →", which goes to the new chat. The new chat
    starts with a card, "Continued from Claude Code · <title> · 14 of 38 messages carried over",
    which goes back, and an empty, focused field. The person's first message there goes with the
    history in front of it; the thread shows only their words. The history is text for every agent:
    the person's messages, the replies, plans, errors, each command with its exit code and the last
    2,000 characters of its output, each file change as its path; no thinking, tool inputs or
    attachments. It holds at most 64,000 bytes, chosen as T3 Code chooses (the last message, the
    last reply, the first message, the newest command or file change, the newest file change, then
    the rest of the conversation newest first, then everything else), in its original order, under a
    header that names the old agent, the count and a Markdown file with the whole chat
    (`chat-<id>.md` in the temporary folder's `glint-chats`). A chat opened from another one talks
    to that one's agent;
  the first one to `glint.agent.defaultAgent` (`"claude"`, `"codex"`, `"cursor"` or the id of an
  added agent; an id that is not added reads as `"claude"`). Codex is the installed `codex` CLI run
  as `codex app-server` and driven over JSON-RPC, one line a message, the protocol its own
  extensions use (`glint-agent::codex`; the shapes come from the schema the CLI prints with
  `codex app-server generate-json-schema` and were checked against live turns). It is found on
  `PATH`, in the usual install places and inside the ChatGPT and Codex apps; `glint.agent.codexPath`
  overrides it. Its login, `~/.codex/config.toml`, `AGENTS.md` and MCP servers apply. Both agents
  draw the same thread: Codex's items are told in the chat's terms — an agent message is a reply,
  its reasoning summary a thought, a command a command line (without the `zsh -lc` wrapper; one that
  only reads a file, lists a folder or searches reads as "Read caret.rs", "Listed src", "Searched
  for glide", as Codex's own apps show it), a file change one line a file (Edited with the patch's
  hunks, Created, Deleted), its plan the to-do list, an MCP call a tool. What is Claude Code's alone
  is left out of a Codex chat: its own slash commands, More models, Fast mode, the price of a turn.
  Codex's `/` list has three: **/compact**, **/review** (what is not committed, or against the
  branch a worktree was made from; a branch's name or instructions after it) and **/goal** (the
  words set it, alone it says how the goal stands, `/goal clear`, `pause`, `resume` and `edit` do
  that to it). Compact and a review wait in the queue for the running turn; what comes of a goal is
  said in the faint notices, and between two of its turns the chat stays at work (the line over the
  field: "The goal"). A picture Codex made is a step "Made a picture" with the picture under it,
  320px on its longer side at most and never larger than it is; a click opens its file. Skills work
  in every agent: `/name` goes with the text of the project's or the person's skill where the agent
  does not know the command itself, and the `/` list has them under **Skills**, between the agent's
  commands and the chat's. Off with `glint.agent.skills`.
  - Mode, in Codex's words (its sandbox, and when it asks): **Ask permissions** — it
    reads freely, a change is asked (read-only sandbox, approvals on request);
    **Auto** — it edits and runs commands inside the project, leaving it or the network
    is asked (workspace-write); **Read only** — nothing can be approved; **Full access**
    — no sandbox, never asks. A request is the same card: "Run this command?",
    "Edit a.rs?" with the diff, Allow / Always Allow (the rule Codex proposes for the
    command, or a yes for the session) / Deny; "Give the agent more access?" when it
    wants out of its sandbox; its questions with their options.
  - Model: Default (named for the model it stands for), then the models Codex's server
    lists for the account, and Effort ▸ with the levels the model takes. Where the
    configured model is not one the account can use (a ChatGPT plan without it), Default
    is the model Codex recommends instead of a turn that only fails. Model, effort and
    mode go with each turn, so a change needs no restart.
  - A message sent while a turn runs joins it (`turn/steer`); Stop interrupts the turn.
  - Sign in: the card says "Sign in to Codex" and signs in with ChatGPT — Codex's
    server gives the page, Glint opens it in the browser, and the server says when the
    person is done (no code to paste); the failed message is then sent again. Use an
    API Key takes an OpenAI API key instead, in a masked field: it goes to Codex's
    server, which keeps it with its own credentials; Glint keeps nothing.
  - Past Chats lists Codex's threads of the project with Claude Code's, by when they
    were last touched (asked of Codex, so they arrive a moment after the rest). Every row has its
    agent's mark (The list, below). A
    Codex chat reopens from Codex's own record and continues its thread; renaming goes through
    Codex, and its row has Archive in place of Move to Trash (Codex keeps an archived thread). After
    a restart a Codex chat comes back the same way, by its thread id.
- **Cursor** (product owner, through ACP): a third agent, Cursor's CLI run as `cursor-agent acp` and
  driven over the Agent Client Protocol (agentclientprotocol.com: JSON-RPC 2.0, one line a message;
  `glint-agent::acp`, written for any ACP agent, Cursor the one listed; checked against Cursor's CLI
  2026.11.22). It is found on `PATH` and in `~/.local/bin` (its installer links `cursor-agent` and
  `agent` there). Grok Build, the same CLI under its new name since 2026-11-30, links the same names
  there, and on Windows is `agent.exe` in `%USERPROFILE%\.grok\bin` (checked against Grok Build
  2.0.15 up to the sign-in); `glint.agent.cursorPath` overrides it, `"cursor"` in
  `glint.agent.defaultAgent` makes it the first chat's. Glint offers it no file system or terminal
  of its own: Cursor reads, writes and runs commands itself, by its own rules — it edits files
  unasked and asks before a command outside its allowlist (`session/request_permission`; the card
  says why: "Not in allowlist: sed, wc"). Its updates are told in the chat's terms like Codex's
  items. Cursor names a call first ("Read File", "Terminal", "Find", "Edit File") and says what it
  does in the next update, so a call can turn into the tool it is: a command line, Read, Found files
  matching (its `Find` is by name), Edited with the hunks of the whole file's old and new text
  (three lines of context), Created for a new file (which Cursor writes as a diff from `/dev/null`);
  anything else is a step that reads as Cursor titled it. Command output and exit codes come from
  its raw output; its plan entries are the to-do list.
  - Mode, in Cursor's words: **Agent** (its agent mode, asking as Cursor does),
    **Ask** (answers, changes nothing), **Plan** (its plan mode), **Run everything**
    (agent mode, every request answered by Glint itself). Plan mode ends in Cursor's
    plan (`cursor/create_plan`), shown as the plan's step and card: approving it lets
    Cursor keep the plan and end the turn, then the chat switches to Agent and sends
    "Build the plan." — as Cursor's own Build button does. Cursor's questions
    (`cursor/ask_question`) are the question card.
  - Model: Default (Cursor's Auto), then the models Cursor lists for the session (a
    config option of category `model`, ids with their parameters); the menu scrolls
    when the list is long. Effort ▸ and Fast mode only where Cursor offers them as
    config options, as for any ACP agent (below); no More models.
  - A message sent while a turn runs waits and goes as the next prompt (ACP has no way
    into a running one); Stop answers what waits for the person and cancels the prompt.
  - Sign in: a session Cursor refuses (`-32000`) is first retried after `authenticate`
    with its stored sign-in (its one method: `cursor_login`, or Grok Build's
    `grok.com`); with none stored the card "Sign in to Cursor" runs
    `cursor-agent login` (it opens the page in the browser itself), and the message
    goes again through a new agent that reads the new sign-in. The card says the
    agent's reason, from the error's `data` where the agent puts it there (Grok Build:
    "Sign-in failed: couldn't reach the sign-in server…").
  - A chat whose agent process ended continues its session with the next message
    (`session/load`, whose replay the chat already shows).
  - Past Chats lists Cursor's sessions of the project beside the other agents' (asked
    of Cursor with `session/list`, so they arrive a second later). Cursor keeps its sessions itself and offers no
    way to rename or remove one: its rows have no Rename or Archive, and keep their age.
    A Cursor chat opens — from Past Chats, or after a restart by its session id — by
    `session/load`, whose replay rebuilds it; meanwhile the empty chat says "Opening
    the chat…" (a few seconds), as it now does for Codex too.
  - `glint-shot agent-cursor-live` runs one short turn of the real CLI (signed in),
    only when named in full.
- **Any ACP agent**: beside the three built in, the person adds agents from the ACP registry, or
  their own program, in `glint.agent.servers` (the user file only: a cloned repository cannot choose
  what runs). The list of agents is one for every place that shows it: a blank chat's cards, ⇧⌘P,
  the Agents picker, Past Chats. Mockups: `docs/design/mockups/AgentsChat.dc.html`,
  `AgentsChatLight`, `AgentsChatNarrow`, `AgentsPicker`, `AgentsPickerRegistry`, `AgentsMissing`,
  `AgentsSignIn`.
  - **Cards** (the owner chose variant A): every agent's card in the list's order, three in a row,
    then Add Agent, which opens the registry tab. An added agent's card has the registry's icon in
    place of a maker's mark, in its brand's color (read once, at most 64 KiB, when the agent is
    first shown, and kept), or the first letter of its name while there is none, its maker under its
    name, and its model select, or what it lacks in its place: "Needs Node.js", "Needs uv", "Not
    downloaded", "No build for this system", "Not installed". The name under the field is in the
    agent's brand color, as the brand gives it, in both themes (product owner, 2026-11-29: the
    brand's color, as it is; not one text color for all): Claude's Clay, Codex and Cursor in their
    marks' black or white, an added agent in its color from Glint's table (`glint-tools`
    `agents/brand.rs`, each color read from the brand's own logo, brand page or site CSS), the
    dark-background color where the brand publishes one. A registry icon or a monogram is drawn in
    the same color on the cards and in the Agents picker. A black-and-white brand, and an agent the
    table does not know, take the text color; Glint never makes one up. A blank chat whose cards and
    the card under them are taller than the panel scrolls to that card when it comes.
  - **Agents picker** (`glint.agent.showAgents`, "Agent: Show Agents"; `glint.agent.addAgent`,
    "Agent: Add Agent…"): the palette's popup with two tabs. Agents: a row has the mark,
    the name, the maker and how it runs ("Claude Code CLI", "npx @github/copilot 1.0.116",
    "OpenCode 2.4.2 · downloaded", "node ~/agent/index.js"); ↵ opens a chat with it, ⌘↵
    removes an added agent (the selected row says "⌘↵ Remove", Ctrl+Enter off the Mac),
    and nothing else (a key binding's id that is not an added agent does nothing): its entry leaves the user settings and its
    downloaded builds go once no chat runs them, its model and effort stay. ACP Registry:
    the registry's agents but Glint's own three, by name, filtered by name and
    description; a row has the version (ticked, "✓ 2.4.2", once added), or "Soon" for one
    Glint cannot unpack yet; the selected row's detail, under the list, says who makes it, its license and how
    it would run ("Runs npx -y @github/copilot@1.0.116 --acp (needs Node.js)", "Downloads
    opencode-darwin-arm64.zip from github.com, SHA-256 checked"). ↵ writes `"<id>": {}`
    into the user settings and opens a chat with it, which downloads its build if it has
    one. The tab says "Reading the ACP registry…", "The ACP registry is off
    (glint.agent.registry).", "The ACP registry as read before: <why>." when only the
    copy kept could be shown, and "Glint could not read the ACP registry: <why>." with ↵
    Try Again.
  - **What is missing** is a card above the field, laid out as the install card:
    Install Node.js or uv (Install Guide, uv's command with Copy and Run in Terminal,
    Check Again), the program of `command` not found, no build for this system
    (Website), the registry unread (Try Again), an entry the registry does not list
    (also a warning with the settings' problems), an agent whose registry entry now runs
    it from another package or repository ("<name> moved … Add it again to use that").
    Picking an agent downloads nothing: its card names the file, its size as the server
    gives it to a HEAD (else "size unknown") and the host, with Download; Download or a
    sent message starts it, the card shows the progress with Stop, and messages sent
    wait for the build ("Your message goes once <name> is ready."). Stop keeps them
    waiting; picking another agent puts them back in the field. Where an added agent
    comes from is noted when it is added and forgotten when it is removed.
  - **Sign in**: a session refused for want of a sign-in shows "Sign in to <name>" with a
    button for each method the agent lists, its description under it; one method is the
    primary button. An agent's own method waits for the agent ("Waiting for <name>…",
    Cancel); turned down, the card says why ("<name> did not sign you in: …") with the
    methods again. A terminal method runs the agent's sign-in in a terminal tab of its
    own in the bottom panel, the command and the names of the variables it sets shown on
    the card first ("In the terminal: …", "It sets ACP_INTERACTIVE_LOGIN."); ending with 0
    starts the agent again and sends the message again, another end says so with its code
    and leaves the tab open with what the sign-in printed. A Windows batch file is shown
    with Copy, quoted as cmd.exe reads it, and the variables to set first, not run.
  - **Its chat** draws the same thread as Cursor's. The mode menu lists the agent's own
    modes by their names, then Run everything ("Allows everything <name> asks, without
    showing it"); an agent without modes has Default ("Asks you whenever <name> asks") and
    Run everything. The model menu lists Default and the agent's models, then Effort ▸
    with the agent's own levels by their names (its `thought_level` option) and Fast mode
    (a boolean `speed` option), each only where the agent offers it; the picks are kept in
    `glint.agent.models.<id>` and `glint.agent.efforts.<id>`, and the agent's own mode
    comes back with the chat after a restart. Cursor's own requests (`cursor/…`) are
    Cursor's alone.
  - **Past Chats** asks, three at a time, each added agent that starts without a
    download or a first fetch (one started before) for its chats; one that does not offer
    them to other apps has none there. After a restart an added agent's chat comes back by `session/load`, the agent
    as it is on this machine (nothing is asked of the network at startup); one whose
    agent cannot load comes back blank with its agent and says why ("This chat with
    Gemini CLI could not come back: Gemini CLI does not let other apps reopen its
    chats."); one whose agent was removed comes back blank with the default agent.
- **Following the agent** (Zed's follow mode): a crosshair icon button under the field, right after
  the model menu, in `text.faint` while off and in the accent (with its soft fill) while on; tooltip
  "Follow the agent" off, "Following the agent: Glint opens each file it reads or edits. Click to
  stop." on; `glint.agent.toggleFollow` (Agent: Follow the Agent), no default key. While on, each
  new step about a file opens it: a read when it starts, an edit or a write when its change arrives,
  as a preview tab at the step's first line, in the editor group the window last used for a file
  (beside the chat when that group's front tab is the chat), the keyboard left in the field. Steps
  less than 300 ms apart open only the last. The person's own move (typing in an editor, moving its
  caret, picking another tab in that group) turns it off and the info bar says "Stopped following
  the agent" for 3 s; a turn's end does not. Each chat keeps its own state across restarts; a new
  chat starts with `glint.agent.followByDefault` (off).
- **Worktrees** (Cursor 2.0's and Zed's parallel agents): a chat may work in a git worktree of its
  own, a separate checkout of the project on a branch of its own, so several agents work at once
  without touching each other's files or the person's. Mockups:
  `docs/design/mockups/AgentsWorktree{Start,Chat,Project,Merge,Conflict,Remove,MergeLight}.dc.html`.
  - **Choosing**: under the field, after the model menu, a menu that opens upwards names
    where the chat works, with a folder or a branch icon: **Local** ("Works in the project
    folder.") or **Worktree** ("Works on its own branch in a copy of the project. You review
    and merge it."), ticked at the right. A pick is kept in `glint.agent.worktree` for the
    next chat. Outside a git repository, or with no commit yet, Worktree is dimmed with its
    reason and the chat works locally. A blank Worktree chat says under the field, in faint
    text, where it will start: "Starts from main at d7f0879 · 3 uncommitted changes stay in
    the project". Once a chat has a conversation the button names where it works ("Local",
    or the worktree) and does not switch. New Chat from a Worktree chat, and "Agent: New
    Chat in a Worktree", open a Worktree chat with a worktree of its own.
  - **Creating**: the first message makes it: `glint.agent.worktreeFolder`/<name> (inside
    the project, `.glint/worktrees`, unless the setting moves it; an absolute or `~/…`
    folder holds each project apart), on `glint.agent.worktreeBranchPrefix` + name, from the
    project's `HEAD`. The name is the message's first four words, Cyrillic transliterated
    (GOST 7.79 B), `-2`, `-3` when taken. The project's uncommitted changes stay in it; the
    ignored files `.worktreeinclude` lists are copied. The thread shows "Creating the
    worktree…" (shimmering), then "Created glint/… from main at d7f0879" (a click reveals
    the folder); a refusal is red with git's words, the message goes back to the field and
    the chat stays blank, never Local by itself. Every agent starts in the worktree; Claude
    Code and Codex are also told where they are.
  - **Setting up** (product owner, 2026-12-12 and 2026-12-13): after the copies, and before the
    agent starts, the project's setup commands run in the worktree: `glint.agent.worktreeSetup`,
    else the file a project already has for Grok Build (`.cursor/worktrees.json`), Codex, Orca
    (`orca.yaml`), T3 Code (`t3.json`) or Conductor (`conductor.json`); `[]` turns it off. Folders
    listed in `glint.agent.worktreeSharedFolders` (or Orca's `sharedDirectories`) that git ignores
    are linked in first ("Not shared: .cache (not ignored by git)" otherwise). A step drawn as the
    agent's: "Setting up the worktree" with the running command in faint text, open on its last 8
    lines; "Set up the worktree · 2 commands · 41s", closed, its output under "From
    .cursor/worktrees.json"; a failure is red and open on its last 20 lines with Retry and Start
    Anyway, and the agent waits for the person; Stop (and Escape) ends the command with what it
    started. In a folder the person has not trusted nothing runs: "Worktree setup not run: this
    folder is not trusted." with Trust Folder and Start Without Setup. Every message waits for the
    setup; Merge and Remove are dimmed with "The worktree is being set up.". Agent: Run Worktree
    Setup (⇧⌘P) runs it again at the end of the thread.
  - **At work**: the tab has the branch icon (the spinner, "!" and dot still take its
    place), its tooltip names the worktree. The chat's row in Chats names the branch, and its
    menu has Open in New Window, Reveal in Finder (each system's words), Copy Path and Remove
    Worktree… (red); a row that cannot act is dimmed, its reason on hover ("Remove when Claude
    Code is done."). A bar on the field's top edge says what the
    chat changed, "3 files changed +42 −7", with Review and Merge (dimmed while a turn
    runs), read again as the agent works (at most once a second) and when a turn ends. The
    trace names paths against the worktree, and its links open the worktree's files.
  - **Reviewing**: Review opens a Changes tab bound to the worktree, "Changes ·
    fix-the-caret-blink", `main → glint/…` with what is not committed yet, and Merge into
    main in its header, which brings the chat with its merge card.
  - **Merging**: a card above the field, laid out as the sign-in card: "Merge glint/… into
    main", what goes ("3 files changed +42 −7 · 2 commits"), a commit message filled with
    the chat's title when something is uncommitted, Merge and Cancel. What stands in the
    way replaces Merge, in amber: a turn running; the project on another branch (Switch to
    main); uncommitted project changes in the files the merge changes, or staged changes in
    any file (named, Open Git); an operation in the middle in the project or in the chat's
    worktree; a chat started from a detached commit; git older than 2.38. Merge commits the
    worktree's work, checks for conflicts with `git merge-tree`, then `git merge --no-ff`;
    the thread gets "Merged glint/… into main · 9c1d2e4" (a click shows the commit), the bar
    goes, and the chat goes on in its worktree.
  - **Conflicts**: "main changed these files too: a.rs, b.rs. The chat's work is committed
    on glint/…", with Resolve in Chat (it asks the agent, as the person, to merge main into
    its branch and resolve them; the card opens again when the turn ends), Merge Anyway
    (git's conflict state in the project; the card says "Resolve the conflicts in … in the
    project, then commit." with Open Git, and goes once that merge ends) and Cancel.
  - **Pull request** (product owner, 2026-11-30; T3 Code's commit, push and pull request in one
    action): **Pull Request** sits beside Merge, after it, in the bar, in the Changes tab's header
    after Merge into main, and in ⇧⌘P ("Agent: Open Pull Request…") while a worktree chat is in
    sight; each brings the chat with its card. It is dimmed with "Open a pull request when <agent>
    is done." while a turn runs, and with "This project has no GitHub remote.". The card, laid out
    as the merge card: "Open a pull request from glint/… into main", the repository under it
    ("glinthq/glint"), what goes, the commit message when something is uncommitted, Title (the
    chat's title), Description (the commits' subjects as a list), a Draft box
    (`glint.agent.pullRequestDraft`, `false` by default; Create writes the choice back), Create Pull
    Request and Cancel (Esc). As it opens, the chat's agent is asked, as the person and in the
    interface's language, for a title and a description ("… Follow the template in
    .github/pull_request_template.md." when the repository has one, found as GitHub finds it); while
    that turn runs the two fields shimmer with "<agent> is writing…" and Create is dimmed ("Create
    when <agent> is done."); Stop or Esc stops it. Its reply's first line becomes the Title (without
    `#`, `**` or "Title:"), the rest the Description; a stopped, failed or empty turn keeps the
    prefill with a faint "<agent> did not write it. The chat's title and commits are filled in.".
    Create commits, pushes with `git push -u` to the base branch's upstream remote (else `origin`)
    with git's own credentials, and opens the pull request into the base's name on that remote, its
    button naming each step ("Committing…", "Pushing…", "Opening…"); the thread gets "Opened pull
    request #42 · <title>" (a click opens it). A refusal stays on the card in red, in git's words
    for a push and GitHub's (`message`: first `errors[].message`) for the API; "a pull request
    already exists" closes the card and the bar shows that one. What stands in the way replaces
    Create, in amber: signed out (Sign In), a sign-in that cannot write (the Actions tool's reason,
    worded for pull requests), no GitHub remote, the base not on the remote ("main is not on GitHub
    yet. Push it first." with Open Git), a detached start, the worktree in the middle of an
    operation or with conflicts (Merge's words), nothing to propose. **Following it**: the branch's
    pull request is the newest one GitHub has for `<owner>:<branch>` in any state, stored nowhere,
    read when the chat comes into sight, when a turn ends, after Create or Push, and once a minute
    while the chat is in sight in an active window (never while hidden; `If-None-Match` keeps an
    unchanged answer free). The bar's place: "#42" (opens it) when it has everything, **Push to
    #42** for uncommitted work or commits not on the remote (a push form: "Push to #42 · <title>",
    what goes, the commit message, Push and Cancel; the thread then says "Pushed 1 commit to #42"),
    "Pull request #42 was merged." with Remove Worktree… once merged, and Pull Request again once it
    is closed unmerged.
  - **Checks** (product owner, 2026-12-12: a button and Auto-fix): the checks of the pull request's
    head commit, its check runs and its statuses, are read with the pull request at its moments, and
    while Auto-fix or a merge when ready is on also once a minute wherever the chat is open, in
    sight or not (with Auto-fix, also before a pull request is known, after a restart or a sign-in).
    While GitHub's rate limit is used up, nothing is read until it lifts; the last sum stays. A
    pasted fine-grained token, which GitHub refuses the check runs of a private repository, reads
    the commit's Actions jobs instead. Their sum, as GitHub's merge box counts it (failed, running,
    cancelled, passed), is a 12px icon of the Actions tool's set after "#42" in the bar; no icon
    without checks, signed out or for a pull request that is not open. On hover: "Checks on a1b2c3d:
    1 failed, 2 running, 3 passed", "Failed: <names>", "Auto-fix is on.", the merge when ready's
    line, and what the token could not read ("Only GitHub Actions: this token cannot read other
    apps' checks.", "This token cannot read commit statuses."); a click opens the pull request's
    checks on GitHub. While the sum is failed, **Fix CI** (outline, xsmall, a wrench) follows the
    pull request's place in the bar, and is in the menu of the chat's row in Chats and in ⇧⌘P; it is
    dimmed with "Fix CI when <agent> is done." while a turn runs. It sends, as the person and in the
    interface's language, "The checks of pull request #42 failed on a1b2c3d:
    <names>. Find the cause and fix it in this worktree. Do not push: Glint pushes the
    fix.", then for each failed check its name and: for an Actions job the last 100 lines
    of each failed step's log in a fenced block under the step's name (three jobs at most;
    the others, and a log Glint could not read, give the job's page, with why); for another
    app's check its output's title, 30 lines of its summary and its page; for a status its
    description and its page. The fix then waits for the person's Push to #42.
    **Auto-Fix CI**, ticked in the row's menu, is the chat's own and starts from
    `glint.agent.pullRequestAutoFix` (`false`; the toggle writes it back): at a read whose
    sum failed it sends Fix CI's request once per head commit, when nothing waits (no turn,
    no card, no Create, Push or merge, nothing uncommitted or unpushed), then commits the
    turn's changes as "Fix CI: <names>" and pushes them ("Pushed 1 commit to #42
    (Auto-fix)") once the read the turn's end starts says #42 is still open. A stopped or
    failed turn, one that changed nothing, or a pull request merged or closed meanwhile
    ("Auto-fix pushed nothing: #42 was merged.") pushes nothing and the thread says why;
    turned off during its turn, it leaves the changes to the person's Push, and Fix CI is
    dimmed with "Auto-fix is pushing its fix." until its push is done. After three
    auto-fixed commits in a row that failed again it stops ("Auto-fix stopped after 3
    tries: the checks of #42 still fail.") until a sum that passed, the person's Fix CI or
    Push, or a toggle.
  - **Merging the pull request** (product owner, 2026-12-12): Glint merges, while it is open,
    through GitHub's API: GitHub's own auto-merge is not offered on a private repository of GitHub
    Free. The menu of the chat's row in Chats has Merge When Ready… (Cancel Auto-Merge while one
    waits), and ⇧⌘P "Agent: Merge Pull Request When Ready…" and "Agent: Cancel Auto-Merge". The
    card, laid out as the merge card: "Merge #42 into main when its checks pass" ("Merge #42 into
    main" when they passed or there are none and GitHub can merge it now), the repository, the
    checks' line ("No checks ran on a1b2c3d." without any), **Method** (the methods the repository
    allows, in GitHub's order and words, starting from `glint.agent.pullRequestMergeMethod`,
    `squash` by default, else the first allowed; each button writes it back), then Merge When Ready
    and, while checks run or failed, Merge Now (outline), or one Merge; Cancel (Esc) last. Merge and
    Merge Now merge at once, with the same lines as a merge when ready; where the repository
    requires the checks, GitHub's refusal is said in its words. Signed out, the card has no checks
    line. What stands in the way replaces the button, in amber: signed out (Sign In), a sign-in that
    cannot write (the Actions tool's reason, worded for merging), a draft ("#42 is a draft. Mark it
    ready for review on GitHub first."), conflicts ("#42 has conflicts with main."), work GitHub
    does not have ("Push to #42 first: the merge takes what GitHub has." with Push to #42). Merge
    When Ready keeps the request with the chat's state (a restart keeps it), shows a muted
    "Auto-merge" after the checks' icon ("Glint merges #42 into main (Squash and merge) when its
    checks pass, while Glint is open." on hover) and says "Auto-merge is on for #42."; Cancel says
    "Auto-merge of #42 is off.". When the sum passed and GitHub can merge it, Glint merges with the
    method and the head whose checks passed: "Merged pull request #42 into main · 9c1d2e4", then
    Merged. Failed checks and GitHub's 409 (the head moved) keep the request; another refusal ends
    it, in red, in GitHub's words ("Glint could not merge #42: Pull Request is not mergeable"); a
    pull request merged or closed elsewhere ends it without a line. In the bar the checks' icon and
    "Auto-merge" stand right after "#42", before Fix CI; in the row's menu Fix CI, Auto-Fix CI and
    the merge's row are a group of their own before Open in New Window.
  - **Removing**: the worktree lives as long as its chat (a Merge, a closed tab and a
    restart keep it). Remove Worktree… asks, in red, when something would be lost ("Remove
    the worktree glint/…? 3 changed files that are not committed will be lost, with the
    files copied from .worktreeinclude. 2 commits not merged into main stay on the branch
    glint/…"), and removes at once otherwise; then the field gives way to "This chat's
    worktree was removed." with New Chat. A worktree Glint did not make is never removed
    ("Made outside Glint. Remove it where it was made."). A folder gone after a restart
    says "This chat's worktree is gone: .glint/worktrees/…".
    Before the removal, after the person agreed, the project's cleanup commands run in the
    worktree (`glint.agent.worktreeCleanup`, else Orca's or Conductor's `scripts.archive`; in a
    trusted folder only): the card says "Cleaning up the worktree" with Stop; a failure keeps
    the worktree and asks, "Cleanup failed: … exited with code 1", with Remove Anyway and Keep
    Worktree. A shared folder's link goes first; what it points to stays.
  - **The project window**: the worktree folder inside the project is left out of Files,
    Go to File, Find in Files and the watcher's events, as `.git` is, and out of git status
    (one line in `info/exclude`). A worktree's file in the editor has its branch after the
    name in faint text, its breadcrumbs start at the worktree, it saves into the worktree
    and reloads when the agent writes it; no language server runs for it, and the status
    bar says "No language servers in a worktree · Open in New Window". The chat's worktree
    commands are in ⇧⌘P only while a worktree chat is in sight.
  - **Several agents** (product owner, 2026-12-12; Cursor's and Claude's parallel runs): the place
    menu's third row, **Several Agents** ("Each agent works on its own branch. You compare and merge
    one."), dimmed as Worktree is. With it picked, a runs line under the field: a chip per run, the
    chat's agent first, then the runs picked last time (`glint.agent.runs`), × on each but the
    first, + Add (agents and models; dimmed at four, "Four runs at most."), and "Starts 3 worktrees
    from main at d7f0879" in faint text. Send makes a worktree per run from one commit, named with
    the agent (`fix-the-caret-blink-claude`, `-codex`, `-claude-2`), and gives each the same
    message; the blank chat is run 1 and stays in front, the others open after it, as tabs, their
    rows in Chats standing under the first. The bar on each run's field top edge begins with the
    runs strip: "Run 1 of 3", a chip per run with its state (a click brings that chat), and Compare.
    The Compare tab ("Compare · <title>", one per group): "3 runs from main at d7f0879", a row per
    run with its state, changes, cost, and Review, Merge… and "…" (Open Chat, Remove Worktree…), so
    the table fits a narrow editor area. After one run is merged its strip says "Merged Claude
    Code's run" and a card asks to remove the other runs' worktrees, naming what would be lost, or
    Keep Them. The group comes back after a restart.
- **On a paired machine** (product owner, 2026-12-31): a chat with Claude Code or Codex may work on a
  machine paired by code, on a branch of its own there. The mockup is screens 9 to 12 of the owner's
  design. What says "as built" is the implementation's choice, not the owner's word. Everything a
  Worktree chat has holds for it, but for this:
  - **Choosing**: the same menu has a group **Other machines** after Several Agents, a row with a
    monitor for each: "On its own branch, there. Works while this Mac sleeps.", and Machines… last,
    which opens their page. Without a machine there is neither. A row that cannot take the chat is
    dimmed with one reason: "Home PC does not answer", "Runs 4 of 4 agents", "Cursor runs only on
    this Mac", "feature-x is not on GitHub yet. Push it first". The pick is kept in
    `glint.agent.machine`, which a project cannot set; Local and Worktree clear it. The button names
    the machine with a green monitor. The line under the field: "Starts from main on GitHub · 3
    uncommitted changes stay on this Mac · 2 commits are not pushed". The palette has New Chat on
    Another Machine (as built).
  - **Never moved by itself**: a kept machine that cannot take the chat stays in the button, in
    amber, with the reason under the field and **Use This Mac**. As built, that starts this one chat
    here and leaves the pick for the next. A start that fails gives the message back to the field, as
    a worktree's. What is about the files here (comments on changes, Find Issues, Set Up Preview)
    goes, as built, to a chat that works here, or to a new one beside the chat for the machine.
  - **At work**: "Created glint/… on Home PC from main at 4496b66"; the ended turn says "Worked for
    41m on Home PC"; the chat's row in Chats names the machine. The trace names paths against the
    folder there, and a file opens read-only. A picture goes with a message; another file only when
    it is in the project there, else the field says "notes.txt is not on Home PC".
  - **Away**: when the machine is silent for 15 seconds (as built), above the field in amber, "Home
    PC does not answer · as of 14:20", and in faint text "The agent may still be working there. Its
    changes come here when the machine is back." The mockup's Try Again is left out, as built: Glint
    tries by itself, at least every 10 seconds. A message written meanwhile waits in the queue and
    goes once. What the agent did comes whole, after a restart of Glint too.
  - **Taking the work**: the bar and Review read the work there, committed or not, with no checkout
    here. Merge and Pull Request first commit what is left there and push the branch, then act as a
    Worktree chat's; the card says "from Home PC". Resolve in Chat asks the agent there.
  - **Leaving**: Remove Worktree… removes it there; when the machine does not answer the chat goes
    from here, and the notice names the folder left there. A chat idle for 30 minutes (as built)
    gives its place on the machine back, and its next message goes on in the same conversation. Chats
    and tasks share the machine's places. Ignored files, MCP servers and secrets of this computer
    never go there. As built, Edit, Rewind, Fork, Several Agents and Find Issues work only here, and
    say so.
- **Preview** (product owner, 2026-12-12, with the system browser for now): a chat runs its
  project's dev servers from Claude Code's `.claude/launch.json` (the chat's folder first, so a
  worktree's own copy, then the project's). A **globe** at the right end of the field's lower row,
  before the microphone, opens the Preview menu, upwards: each configuration with what it runs under
  it ("npm run dev"), one click starting it; a running one is "web :3000" with its own menu (Open in
  Browser, Show Log, Restart, Stop); an entry with nothing to run, or every row in a folder the
  person has not trusted ("Runs only in a trusted folder.", with Trust Folder at the end), is dimmed
  with why; Open .claude/launch.json last. With no file, or one that lists nothing: "No dev servers
  for this project yet." and **Set Up Preview**, which sends the agent, as the person, the request
  to write the file. The menu reads the file again as it opens. A server runs in a terminal tab of
  its own named after it, in the bottom panel, with `PORT` set; a taken port moves to the next free
  one unless `"autoPort": false`. Its **chip** sits on a bar on the field's top edge, above the
  changes bar: a spinner while it starts, a green dot once its port answers (the browser opens it
  once, `glint.preview.openBrowser`), amber when it has not answered in 120 s, red with "web exited
  with code 1". A click on a ready chip opens it, on another shows its log; the chip's caret has
  Open in Browser, Show Log, Copy URL, Restart, Stop. Stop ends the program and what it started and
  keeps the tab with the log; Ctrl+C typed in the tab is a stop too, with no red chip (owner,
  2026-12-12); a restart keeps the keyboard where it is; closing the tab stops it; Remove Worktree
  stops the worktree's servers first; closing a chat does not. A start that cannot happen (a taken
  port with `"autoPort": false`, a program not found, a `cwd` that is not there) says why in the
  window's notification, "Cannot start web" (owner, 2026-12-12).
- **Width** (product owner, 2026-12-31: "let's add a maximum width to the chat too, as in Claude"):
  in a panel wider than the chat, what is said and all that is under it (the cards, the bars, the
  message field and its row) stand in one column in the middle. What is said takes 720px at most
  (`glint.agent.maxWidth`; `0` is the whole panel, any other number at least 320): 60 times the
  interface's 12px, as in the Claude app, about 100 characters a line. The field stands 4px further
  out at each side, as in a narrow panel, which looks as it does with no limit. The scrollbar, the
  find bar, the fade at the conversation's end and the place to drop files are the panel's. So is the
  empty ground at both sides, beside the field too: the wheel scrolls the conversation there. A
  terminal chat takes the whole panel.
- **Thread**: the person's messages in bubbles at the right (the kit's `Bubble`
  `muted`, 80% of the row at most); replies as Markdown that
  streams in (selectable, links open); the list follows the reply while the reader stays
  at its end. A message taller than 12 lines of the chat's text (19 px each), as laid out
  at the bubble's width, folds as in the Claude app (owner, 2026-12-02): 12 lines, the last 3 fading
  into the bubble, and **Show more** under them at the left in muted text; it shows all of it and
  becomes **Show less**, kept for the chat's life. A message's text selects as a reply's does, by
  character and by word, folded or not, and a selection across messages and replies copies them in
  their order; one that leaves a folded message copies it to its end, the folded lines too. Opened,
  a message too large to select in a frame's time (owner, 2026-12-02: a limit) is drawn but cannot
  be selected: past about 225 lines of a log, or one line of about 3 KB, in a 900 px chat; folded,
  it selects and copies all of it. Code blocks in replies (product owner: "like Claude: run in the
  console and copy") are in the editor's syntax colors, by the fence's language (`bash`, `rs`, `ts`,
  … — any language Glint has a grammar for), each the kit's `CodeBlock`, with the
  language in the top-left corner, and ▶ Run in Terminal (shell blocks: the
  command goes to the terminal in front of the bottom panel, opened if need be, and is entered
  there) and Copy (a tick for a moment) in the top-right corner.
- **Trace** (the kit's `Trace`): every step is one line, an icon and a sentence that says what
  happened — "Thought for 5s", "Read src/main.rs", "Edited lib.rs +4 −2", "Running cargo test"
  (shimmering while it runs; failures red, "Failed to run …"). A command is named by what the agent
  says it is for ("Run the caret tests"; "Failed: …" in red), and by its first line only without
  that. **The steps between two messages fold into one line** (product owner: "compress the actions
  between messages, as Claude does"): two or more thoughts and tool calls in a row show as a layers
  icon, what they did — the changes first, then the commands, then the rest: "Edited element.rs, ran
  3 commands, read 2 files" — and "5 steps" (", 1 failed"); while the agent is in the run, the line
  is the step in hand, shimmering. A click opens the steps under it, along a guide line; a step
  alone, a plan and a question to the person are never folded. A line with detail opens and closes
  it on a click, with a chevron after the sentence: a command as a terminal shows it (`$`, the
  command in the shell's syntax colors, wrapped, then its output), a to-do list (opened by default),
  a subagent's own steps nested under it, a change to a file. A change — Edited, Created, Wrote —
  shows opened (product owner: "render them open by default"): a block with a header, the file's
  icon, its name and the lines the change spans ("element.rs Ln 26–32", from the CLI's structured
  patch; a written file is all of its lines), then the diff with red − / green + signs in the file's
  syntax colors (each side parsed as the fragment it is; no colors for a language without a
  grammar). A click on the header opens the file at the first changed line; the line above it only
  folds the block. A line that is only about a file (Read) opens the file itself.
- **Confirmation**: a permission request is a card above the field — what the agent wants ("Run this
  command?" + the command, "Edit a.rs?" + the diff), Allow / Always Allow (the rule the CLI
  suggests) / Deny. `AskUserQuestion` asks its questions one at a time (the kit's `Questionnaire`):
  a click or a number key picks an answer and goes no further, Next and on the last one Submit wait
  for an answer, Previous finds the one that was given, Skip passes over the question and the agent
  is told so. The card does not take the keyboard as it comes; a plan shows with Approve Plan / Keep
  Planning. What the request would do may be long (product owner: "a huge Run this command does not
  fit the screen and does not scroll"): the command, diff or plan sits in a box at most 40% of the
  window tall (at least 120px) that scrolls, so the buttons stay in sight; a command of more than a
  dozen lines says how many in the card's title, and up to 400 of them are there to read (60 in the
  conversation's own lines). A chevron in the title folds the detail away and brings it back
  (product owner: "let me collapse these code blocks, they block the work"); the question and its
  buttons stay.
- **Code can be selected** (product owner: "inside these blocks I want to select text
  and copy it"): the lines of a command, its output, a diff and a plain code box are
  selectable text, like the replies: a drag selects, across lines too, and ⌘C copies
  what is selected — also while the keyboard is in the message field, in an editor or
  a terminal, since a click anywhere else drops the selection. Each block's lines have
  their own place in the window's selection order, so a selection in one block never
  spreads to another.
- **Prompt input**: Enter sends, Shift+Enter breaks the line; the send button is Stop while a turn
  runs (Esc too); "Working 12s" above it. While a turn runs, Enter queues the message and ⌘Enter
  (Ctrl+Enter) steers it into the turn, or the other way round with `glint.agent.followUp: steer`;
  an ACP agent, which cannot take a message mid-turn, queues on both. A faint one-line hint under
  the field says which ("Enter to queue · ⌘Enter to steer"), only while a turn runs and the field
  has text; with a permission card open it reads "Enter to deny and send this to Claude Code", and
  Enter does that. Queued messages are rows at the top of the field's box, oldest on top: a clock,
  the first line, a paperclip count, then ✎ ↑ × (12px icons in 22px squares); at most three, then a
  faint "+N more". ✎ (⌥↑ in an empty field) puts the message back in the field; ↑ (⌃Enter,
  Ctrl+Shift+Enter) stops the turn and sends it; × removes it. A turn that ends well sends the
  oldest; a stopped or failed one holds them. A steered message is the person's bubble with a faint
  "↵ steered" under it, where it went in. **The goal**, the same in Claude Code and Codex: while
  `/goal` is set, a line at the top of the field's frame, above "nearly full" and the queue, has a
  target icon, "Goal" muted, the goal's first line, the time since it was set ("12 min") and
  **Clear**. In place of the time it says "Goes on with your next message", "Waiting for you",
  "Paused" (with **Resume**), "Blocked", "Limit reached" or "Budget used up". Clear acts at once,
  asks nothing and stops no turn; Claude Code takes it after its turn, so until then the line says
  "Clears when this turn ends" with **Undo**; a turn that would go on after a verdict "not yet" ends
  there. The queue is not touched, and the goal's words are in the notice "Goal cleared: …". A click
  on the goal opens it in full under the line, 40% of the window tall at most, with a divider before
  the field; a second click or Esc folds it, before Esc stops the turn. As the panel narrows the
  time gives way, then the word "Goal"; the buttons are always whole, and what has no room is in the
  tooltip with the turns or tokens and the last verdict's reason. The end is a notice: "Goal
  reached: …" with why, "Goal ended without being reached: …" with why, or "Goal ended: …" where the
  agent did not say. A verdict in between is a faint "Not there yet: …". **A side question**, in
  Claude Code and Codex: `/btw words` (or `/side words`) asks about the chat beside it, also while a
  turn runs; the turn goes on, and nothing of it is in the conversation, the queue, the title, the
  context ring or a notification. The answers are in a card over the field, above the cards that
  wait for the person: "Side question", Clear and ×; the questions muted, each answer drawn as a
  reply with Copy and **Add to Chat** (question and answer as a quote in the field, nothing sent); a
  field of its own, "Ask about this chat"; and a faint "Not added to the chat. Uses your plan's
  limits." It is 40% of the window tall at most, then the questions scroll, the newest at the top of
  the box; in a low window it alone shrinks, so a permission card stays whole. ⌘; (Ctrl+;), "Ask a
  Side Question" and `/btw` alone open it with the keyboard in its field. One question at a time:
  Enter waits, and the faint line says so. Cancel gives the words back, before what is typed there
  since. An error stands in the answer's place with Try Again, the chat's ways to sign in, or Update
  in Terminal where that is the way out. Cursor and other ACP agents have none, and the card says
  so. Under the field, two menus that open upwards and tick the chosen row at the right, as the
  Claude Code app's do. The permission mode: Ask permissions, Auto accept edits, Plan mode, Bypass
  permissions, each with its one-line description. The model: Default (with what the CLI's default
  stands for), the current models by id, as Claude Code itself lists them (Glint's own list until it
  has answered, or for a CLI too old to give ids), Effort ▸ (Default, Low, Medium, High, Extra, Max;
  a running CLI takes it at once, and only one too old for that is replaced, resuming the session,
  before the next message), More models ▸ (earlier models and the CLI's own aliases under the
  version they stand for), and Fast mode with a bolt (not for a model Claude Code says it does not
  speed up, such as Opus 5.6), ticked when on, as in the Claude Code app (the CLI's `fastMode`
  setting for this chat: given with `--settings` at start, switched in a running CLI with
  `apply_flag_settings`); the model button then leads with a bolt, and says so when the CLI reports
  fast mode paused after a rate limit. After Fast mode, in a Claude Code chat only, **Ultracode**
  with Lucide's `network`, ticked while it is in effect: before Claude Code runs the row shows the
  chat's choice, then what Claude Code confirms, and a change the person did not make is a notice in
  the thread. Where it cannot be on, the row is dimmed and says why in the faint detail ("Not
  available for Opus 4.6"). While it is on, the button leads with `network`, after the bolt; in a
  narrow field the name truncates and the icons stay. ⇧⌘P "Toggle Ultracode"
  (`glint.agent.toggleUltracode`) does what a click on the row does and is listed only where the row
  is enabled. The last pick is kept in `glint.agent.claudeUltracode` (`null`: Claude Code's own
  settings decide). A chosen effort shows after the model's name in the accent color ("Opus 5.5
  (Extra)"; nothing while it is the default), and the chosen level is in the accent in the Effort
  menu. The model and the effort picked last are remembered (product owner: "remember the last
  chosen model, and the effort too"), for each agent its own: the menu writes them to
  `glint.agent.claudeModel` / `glint.agent.claudeEffort` and `glint.agent.codexModel` /
  `glint.agent.codexEffort` (`null`: the agent's default), and a chat with no conversation starts
  with them — a new chat with no chat to take after, a chat switched to the other agent, a chat that
  comes back blank after a restart. Written by hand they are the defaults of the next chat. The
  permission mode and fast mode stay each chat's own; a chat whose agent lacks its mode runs the
  nearest and has its own again with an agent that has it. ⌘L with a selection in the editor adds
  `@path#L10-24` to the message, unless the message holds it already.
- **A workflow**: Claude Code's `Workflow` call is a block with `network`, "Running workflow:
  review-changes", "2/5 agents · 1m 12s" at the right and a square Stop, which stops this run only,
  as ⇧⌘P "Stop Workflow" (`glint.agent.stopWorkflow`, listed while one runs) does for all of the
  chat's; Esc stops the turn and leaves the run going. Whoever gave the chat its work (Stop Task, a
  parent chat's stop) stops the run too. While it runs the block is open: its description, its
  phases with a spinner, a check or a red cross and "3/5", each opening to its agents (the model,
  the time, the result's first words or the error in red; a muted dot for one that waits for a
  place, a muted crossed circle for one that was stopped), and a folded Script. When it ends it
  folds to "Ran workflow: …", "Workflow failed: …" or "Stopped workflow: …". A run goes on after its
  turn, and so does the chat's work: the tab keeps its spinner, the place of "Working 12s" reads
  "Workflow review-changes · 2/5 agents" (or "2 workflows · 5/14 agents"), and whatever waits for
  the chat to finish waits for the turn Claude Code takes when the run ends. Its permission card
  shows the description, the phases and the script, which scrolls in its box.
- **File links** (product owner: "support links to files like these"): a file the agent
  mentions is a link, as in the Claude app — `[foo.ts](src/utils/foo.ts)`,
  `[Bar.tsx:42](app/components/Bar.tsx:42)` — and a click opens it in the editor, at the
  line when the link names one. Both agents are asked to write them so, on top of their
  own instructions (Claude Code: `--append-system-prompt`; Codex: the thread's
  `developerInstructions`). The target may be relative to the project, absolute, `~/…`
  or `file://…`, with `:42`, `:42:7`, `#L42` or `#L42-L50` for the line and `%20` for a
  space. A link to the web opens in the browser; a path that is not there does nothing.
  A click may move a little (product owner: "the links need many clicks"): the replies'
  text can be selected, and the text view took any move of a pressed pointer, even one
  pixel, for a selection, after which it follows no link. While a press in the
  conversation stays within 4px of where it went down, the pointer's moves are kept from
  the text; past that it is a drag and the text selects as before.
- **Pictures in replies**: a picture in what an agent wrote, or in what a tool returned, is a link
  that looks as the text's other links do and says its description, or its file's name when it has
  none. A click opens the browser, or the file in Glint; a badge goes where its link goes. Drawing a
  chat asks the network for nothing: an agent that read a poisoned file can be made to put what it
  knows into a picture's address. A picture written into the text itself (`data:`) is drawn, unless
  it is in a link: there it is words too. Resting on any link of a chat shows its address in a
  tooltip: 200 characters of it, always with the whole host, which says where the click goes, and
  without a name in front of the host (`https://bank.example@other.example` says
  `https://…other.example`). It is a rule of safety, like the preview's "only https images", so it
  has no setting.
- **Attachments** (product owner: "drag photos into the chat, and a plus"): pictures,
  files and folders go with a message. Three ways in: dropped on the chat from Finder or
  from the Files tree (the whole chat is the target, and shows a dashed emerald "Drop to
  attach" while files hover over it; such a drop never opens the files), pasted into the
  field (a copied picture or
  screenshot is saved to a temporary file; files copied in Finder attach as themselves;
  text pastes as text), or the **+** at the left of the field's menus — Add Files or
  Photos (⌘U, `glint.agent.attachFiles`), Add Folder (`glint.agent.attachFolder`), Slash
  Commands ▸ (the CLI's own list; a pick puts `/name ` in the field). What is attached
  shows as chips over the field (the kit's `Attachment`: a thumbnail or the file icon, the name and ×), in one row
  that scrolls, and, once
  sent, over the message's bubble (a click opens the file). A message can be attachments
  alone. PNG, JPEG, GIF and WebP up to 3.5 MB are sent as images; anything else (other
  formats, larger pictures, files, folders) as an `@path` reference, which Claude Code
  reads itself. A chat reopened from Past Chats shows them again, whoever recorded it
  (Glint, the CLI, the Claude Code app): the pictures come out of the transcript itself
  (written once to a temporary folder, `image-1.png`…), the files and folders from the
  references that end the message while they still exist.
- **Dictation** (product owner: "a microphone as in Claude"): a microphone button left of
  Send (`glint.agent.dictate`). The Claude app transcribes on Anthropic's side and offers
  that to no one else (the API takes no audio, the CLI has no voice mode), so Glint uses
  macOS's own speech recognition (`glint-media::dictation`: AVAudioEngine and the Speech
  framework, on the Mac itself for the languages that allow it). While it listens, the
  composer's menus give way to a bar: a red dot, a 28-bar waveform of the loudness, the
  time, the language (EN ▾ / RU ▾: the person's preferred languages speech recognition
  knows, picked for every chat and kept in `glint.agent.dictationLanguage`), Cancel (×,
  Esc: the field as it was) and Done (✓, Enter: the words stay, nothing is sent). The
  words come into the field as they are recognized, after what was typed. The first time
  macOS asks for the microphone and for speech recognition (the binary carries an
  Info.plist with the reasons: `crates/glint-app/build.rs`); a refusal says, under the
  field, where to turn it on.
- **The Claude app's next-step box** (product owner: "show those boxes in Glint"): a chat
  recorded in the Claude app ends its turns with that app's `mcp__ccd_turn__wrap_up` call
  (a recap, a question, answers). Glint draws it as a card after the turn's reply: the
  recap in muted text, the question, and the answers as buttons (the first filled) on the
  last card not yet answered; a click sends the answer as the person's message. A box
  without a question is not drawn, as in the app, and the app's own actions (commit, open
  a PR) are left out. The CLI offers no such tool, so chats started in Glint have none.
- **Turn end**: "Worked for 2m 4s · $0.07 ⓘ". The price is what this turn cost at API
  rates (product owner: "this is the price of the whole session, not of the call"): the
  CLI's `total_cost_usd` is the session's running total, which goes on across
  `--resume` (the transcript notes it as `cost-state` when a process ends), so the turn
  is what it added to the last total. A reopened chat starts from its transcript's last
  note; with none, its first turn shows no price. A failure that reports nothing keeps
  the total; a total lower than the last (the CLI counting over) shows no price for that
  turn. Pointing at the price explains that a Claude subscription is not charged (the
  turn counts toward the plan's limits), or that the API account was billed, and gives
  the chat's total so far — in a few short
  lines, 260px wide (product owner: "the hint on the price runs the whole width").
- **Usage limits**: beside a Claude Code or Codex chat's model menu, a 12px ring (the kit's) filled
  in the accent to the plan's tightest window and its percent ("62%") in muted text, kept on one
  line with the model menu (the menu narrows first); amber (`status.warning`) from 80% or the
  service's warning, red (`status.error`) over the limit, where the text becomes the reset's time
  ("resets 18:40"; where the line is too short for it, the time alone, never the model menu pushed
  to the next line). No number yet: no meter, though Show Usage Limits still opens the popover,
  which says "No numbers yet." The hover names the agent, the window and the reset. A click (or
  Agent: Show Usage Limits) opens a popover, 372px wide (404 in Russian): a block per account, its
  mark and name, then a line per limit: its name, a 4px bar in the accent or the tone, the percent,
  and when it starts over ("in 2h 48m", past a day "Mon 09:00"). "used" and "resets" stand once,
  over the first block's columns; a limit with no percent has the service's words ("Near the
  limit") in place of both. The order never follows the numbers, so no row jumps: Claude Code's
  default account, its profiles as the settings list them, then Codex's; of an account the 5-hour
  limit, the weekly one, then a model's. The foot has **Agent Profiles…**, how old the numbers are
  ("3 min ago"; its hover says where they are from) and, with `ask`, a Refresh icon that spins while
  every account is asked. An account whose numbers are older than the newest says its own age beside
  its name. Under Claude Code with `fromChats`, "Show numbers between turns too…" explains in one
  sentence what `ask` sends, and OK sets it. A second ring after it is the chat's context (no
  percent; hover "48k of 200k tokens in this chat's context"; amber from 80%), drawn only when the
  agent named its window's size. A turn the limit stopped ends with an amber card in place of the
  CLI's error ("Claude Code's 5-hour limit is used up. It resets at 18:40.") with **Retry at
  18:40**; at 90% context a quiet line at the top of the
  field's frame, over the text, offers **Compact** and ×. A compaction's notice says why ("Context
  compacted (148k tokens → summary)", "Compacted on request") and opens to its summary when the
  agent sent one. `glint.agent.usageLimits` = `off` hides all of it.
- **Usage in the status bar** (after Orca): at the bar's left end, before the breadcrumbs, one ghost
  xsmall button per signed-in Claude Code and Codex account that has a number, in a fixed order
  (the popover's): the agent's 12px mark and one number in muted text, the percent of the account's
  fullest limit. No bar (the owner, 2026-12-31: "maybe we make this panel narrower?"). An added
  profile's name stands between them without the agent's in front ("work 72%"), at most 120px wide;
  a mark alone is the agent's default account. From 80% the number is amber and says which limit it
  is ("84% wk", "91% 5h"); used up it is red and says until when ("until 18:40"). The items keep
  their width; the breadcrumbs are cut first. Hover: "Claude Code · work: 62% of the 5-hour limit
  used, resets at 18:40". A click opens the usage popover above it with that account alone, and with
  every account in a window narrower than 640px. `ask` is the default: every 15 minutes while a
  window is in front Glint asks Anthropic with each Claude Code profile's own sign-in and each Codex
  profile's own `codex app-server`. `workbench.statusBar.usage` hides the items.
- **Switching profile on a limit**: when another profile of the same agent has room, a turn the
  limit stopped ends with a quiet muted line in place of the card, a clock icon first: "Claude ·
  personal limit used up (resets 18:40). Continuing on Claude · work." The old profile's name is a
  link to the Agent Profiles page; when the session could not be carried, the line ends "… with the
  conversation carried over." The chat goes on there at once: the turn's message again when the turn
  did nothing, else a faint system line ("The usage limit stopped your last turn. Continue from
  where you stopped.") instead of a bubble. With `glint.agent.switchOnLimit` = `ask` the card stays
  and gets **Continue on Claude · work** before Retry; with every profile spent, Retry names the
  earliest reset and its profile ("Retry at 18:40 on Claude · work"). A new or role chat on a spent
  profile starts on the next one and its first line says "Claude · personal is used up until 18:40;
  started on Claude · work."
- **Past Chats** (product owner: "history as in Cursor, in our style") are in Chats, in one
  list with the open ones (see The list below): a project's 200 newest, with no days between them
  (the owner, 2026-12-29), each with its age at the right ("now", "5m", "3h", "2d", "3w", "4mo"). One opens again and goes on where
  it was (Claude Code's with `--resume`). A rename is Claude Code's own (`custom-title` in the
  transcript, as `/rename` writes), so the CLI and the Claude Code app show it too; a chat moved
  to the Trash can be put back from Finder.
  Every agent's list is of the project's folder and of each linked worktree of its repository,
  whoever made it (Glint, Claude Code's `--worktree`, Codex, by hand); a worktree's chat opens
  in that worktree, and its Move to Trash (or Archive) removes a worktree Glint made with the
  chat, asked first as Remove Worktree asks (a Cursor chat held in another folder is not this
  project's). Codex and Cursor answer for their lists through their CLIs, a second or so. So
  that no row loads in under the eyes (product owner: Codex's sessions loaded again at every
  opening), a chat asks them as it is created, and what an agent listed last for a folder is kept
  for the whole app: a list opens with it at once and reads it again behind.
- **Find in a chat**: ⌘F (Ctrl+F) with the keyboard in a chat's field or conversation opens its find
  bar: a card 8px in from the conversation's top right corner, over it (what is in sight does not
  move, except at the conversation's very top: there the first message moves down clear of the card
  while the bar is open, as VS Code's editor makes room above its first line), 360px wide or the
  conversation's width less 16px. It holds the field ("Find in chat"), the count ("2 of 5"; "No
  results" in the error color; "1000+" past a thousand), ↑ (Previous Match, ⇧Enter), ↓ (Next Match,
  Enter) and × (Close, Escape), with the editor's find bar's look. It finds the person's messages
  and the agent's replies as shown (the owner), not steps, tool output or thinking, in any case, a
  space matching any run of spaces and line breaks. Every match is painted in `editor.find_match`,
  the current one in `editor.find_match_active`, scrolled into view with a line of air, clear of the
  card and of the jump-to-latest button; a folded message opens at its match. Typing starts from the
  first match at or below the top of what is in sight. ⌘G and ⇧⌘G (F3, ⇧F3) step too, and open a
  closed bar with its query. A streaming reply adds matches without moving the current one, and the
  conversation stops following the reply's end while the bar has a match. Closing gives the keyboard
  back to the field and keeps the query: ⌘F shows it selected. Each window keeps its own bar of a
  chat. ⌘F in a chat finds in it (the owner); in Chats it goes to the list's search.
- **Search by what chats say**: Chats' list finds a chat by its title (every word) or by a place
  where its conversation says the query as typed, as the find bar finds it; a one-character query
  finds by titles only. Chats found only by their text follow the rest, newest first, under "Found
  in conversations"; the second line of such a row has, after its project, faint, the words around the first place with the
  query in the text's color, cut with "…": the words before the query take at most a
  third of the line and give way first, cut at their start, so the query shows in the narrowest
  list; the words after it are cut at their end. Opening one opens the chat with its find bar on the
  query and the first match current, "1 of N". While a newer query is searched, the rows found for
  the one before stay, as Quick Open keeps its results, and open with the query each was found for.
  A reply's raw HTML is searched as the words it shows. The lists never wait: titles show at once,
  transcripts are read in the background newest first so found rows join the end, and a faint
  "Reading chats… 120 of 480" ends the list until all are read. A Cursor or other ACP chat is
  searched by the text Glint showed of it; one Glint never showed is searched by its title, and the
  list ends saying so per agent ("3 Cursor chats are searched by title: Glint has not opened them"),
  as it says which chats could not be read and when Codex could not list its older threads. The text
  is kept by chat in `<data dir>/chat-search/`, read again only when its file changes, and goes with
  a chat moved to the Trash (put back, it is read again). It also goes when a search's listing names
  every chat an agent has of a project and no longer names that one: deleted outside Glint (the
  owner). A listing that may have left chats out, or names none, deletes nothing. Where an ACP agent
  has more chats in a project than a list holds, the search asks it for all of them itself, as it
  does Codex, once a search and after the other chats are listed, so none waits for it; the older
  chats Glint kept are found meanwhile in their place (the owner).
  `glint.agent.searchChatText: false` finds by titles only, reads and keeps nothing, and deletes
  what was kept.
- **Going back** (the owner, 2026-12-12; the buttons under the message rather than at its top right,
  the owner, 2026-12-14): under a message of the person's, at its right, the pointer over it shows
  Copy, Edit (pencil), Rewind (rotate-ccw) and Fork (git-branch) as small ghost icon buttons; a
  reply's last line shows Fork at its right, always on the last finished turn and on hover on the
  others. Edit Message, Rewind to Message and Fork Chat from Here (⇧⌘P) act on the message whose
  text has the keyboard, else the last one. A button that cannot act now is dimmed and says why on
  hover: "Stop the agent first" while a turn runs, "Wait for this turn to end" for Fork on the turn
  that runs, "Wait for the message to be sent" while a worktree chat's message waits for its
  snapshot, that a message sent while the agent worked joined that turn (go back to the message that
  began it), that the agent gives no point to go back to there or cannot open a chat again (an ACP
  agent without `loadSession` or resume), or that the conversation was compacted after it.
  **Rewind** goes back to just before the message, in a new session of its agent made from the old
  one up to there (the old one stays in Past Chats, whole), and puts the message's text and
  attachments in the field. **Edit** turns the bubble into the kit's `Textarea` in its place, as
  wide as the widest bubble (Enter sends, Shift+Enter breaks the line, Esc or Cancel leaves
  everything as it was); Send goes back and sends the new text. When files changed after the
  message, a card above the field asks first, as Claude Code's CLI does (the owner): "3 files
  changed since this message", up to eight paths and "and 2 more files", then Restore Code and
  Conversation (filled), Restore Conversation Only and Cancel, a label cut short where the chat is
  narrow; with nothing changed it does not ask. A worktree chat's files come back from Glint's own
  snapshot, taken as each message is sent (a separate index, commits under
  `refs/glint/checkpoints/`: the branch and the stash are untouched, and the snapshots go with the
  worktree; `glint.agent.worktreeSnapshots: false` takes none, and the card then says so). While
  another chat works in the same worktree (a fork shares it), the card offers the conversation only:
  "'<chat>' is working in this worktree: stop it to restore the files". In the project's folder,
  Claude Code's own checkpoints put back what its Write and Edit tools changed, and another agent's
  card says its changes there are not restored. When the turns being undone ran commands there, the
  card says "Changes made by commands are not restored: undo them in Git" (the owner, 2026-12-14):
  as its question when only commands changed files, else on a line under the files. **Fork** opens a
  new chat of the same agent in the same folder (a worktree chat's fork shares its worktree), in a
  new tab right after the chat's, in front; in Chats its row is right under the chat's. It is named
  "<title> (fork)", and a tab that cuts its title keeps "(fork)"; it holds the conversation up to
  the end of that turn, and its first line says "Forked from <title>", the title a link that brings
  that chat to the front, or opens it again from its session once it is closed. Its first message
  starts a session of its own from the old one; the chat it came from does not change. Both last
  across a restart (the owner, 2026-12-14): a chat that went back, or a fork that sent nothing yet,
  comes back up to where it went back and starts its session there; a fork reopened later, or from
  Past Chats, keeps "(fork)" and its first line.
- **Several chats** (product owner: "several agent windows"), as Cursor's chat tabs: each chat is a
  tab of the island, named by its first message ("Agent" while blank), with its own CLI process, so
  they work at the same time. New Chat (⌘N, an island's +; a chat draws no header) always opens a
  tab right after the chat it came from, which goes on working, and runs as that one does (mode,
  model, effort, fast mode). A chat's commands in ⇧⌘P act on the chat in front, wherever the
  keyboard is, and leave it there unless they are about typing. They are listed while a chat is in
  sight; New Chat opens one also without it. A past chat opens in the tab that shows it already,
  else in the blank chat it was picked in, else in a new tab. ⌘L goes to the chat in front of its
  island rather than the first one. The island's + lists Agent under New as well. A chat at work out
  of sight shows it on its tab (product owner: "a working indicator on the chat's tab"): a spinner
  in place of its icon while a turn runs, an amber "!" while it waits for a permission or an answer,
  an emerald dot once the turn ended, until the chat is seen. Chats may each work in a worktree of
  their own (see Worktrees), so two agents never edit the same files. After a restart every chat tab
  comes back with its conversation, in its worktree when it has one, and how it ran (mode, model,
  effort): the workspace layout keeps the CLI's session id and its transcript's path in the tab's
  `state`, the transcript is read in the background and the next message continues the session with
  `--resume`; a transcript that is gone leaves a blank chat that still runs as before. A chat saved
  without a conversation takes the model and the effort picked last instead of the ones it showed. A
  closed chat comes back the same way with ⇧⌘T, Reopen Closed Tab (product owner: "⇧⌘T should work
  when I close the agent, to get the window back"): closed chats with a conversation are kept in the
  same history as closed files, the last one closed first, and return to the island they were in (a
  blank chat there takes the conversation; the tab that already shows it is focused instead). A
  blank chat has nothing to bring back and is not kept.
- **Sign in**: when the CLI has no credentials (asked once with `claude auth status`) or a
  turn fails with an authentication error, a card above the field offers Sign In (and Use
  API Billing for a Console account). Glint runs `claude auth login`: the browser opens the
  sign-in page, the card waits ("Waiting for you to finish in the browser…", Open the
  Sign-in Page, Cancel) and takes the code the page shows when the browser can't return by
  itself. When the CLI reports success the failed message is sent again in a fresh
  process. Glint never sees the password or the credentials; the CLI stores them.
- **Out of date** (product owner: "are you sure it runs through the CLI on my
  subscription? this error popped up"): the newest models are refused to an old CLI
  ("API Error: 400 Claude Code 2.1.183 does not support this model; version 2.1.280 or
  newer is required" — the CLI's wording for any refusal by the service, whatever the
  account). The chat reads the two versions out of the refusal and shows a card in the
  sign-in card's place: "Update Claude Code", which version is installed and which the
  model takes, `claude update` in a box with Copy, Update in Terminal (the command goes
  to the bottom panel's terminal) and Try Again, which sends the refused message again in
  a new process — the one that ran is still the old version. The card goes with the next
  message. Glint never talks to the service itself and passes no key: the chat is the
  installed CLI with the account it is signed in to, and each turn's price line says
  whether that account is billed per use or is a subscription.
- **Not installed** (product owner: "if there is no CLI, give a link to install it"):
  Glint looks for the chat's agent in the background when the chat opens, when the agent
  or its path changes and after a turn that ended. When its CLI is not found, a card
  takes the place of the sign-in card above the field: "Install Claude Code" (or
  Codex), why (not installed, or the configured path names nothing), the command its
  makers give (`curl -fsSL https://claude.ai/install.sh | bash`,
  `npm install -g @openai/codex`) in a box with Copy, and three buttons — Install Guide
  (the makers' page, in the browser), Run in Terminal (the command goes to the bottom
  panel's terminal) and Check Again. The card goes when the CLI is found. An API key
  does not stand in for a CLI: the CLI is the agent (its tools, sandbox and sessions),
  a key only pays for it.
- A crashed CLI: an error note in the thread says what happened.

**Branches** (a click on the title-bar branch, `git.checkout`; product owner: "like VS
Code"): the CommandPopup shell without tabs, as VS Code's "Select a branch or tag to
checkout". Create new branch…, Create new branch from…, Checkout detached…, then groups
Branches / Remote branches / Tags, newest commit first; a row is the git-branch (cloud,
tag) icon, the name, `author • subject` and the age at the right ("current" in emerald for
HEAD). Typing filters fuzzily and offers "Create branch 'name'" for a new name. Backspace in
an empty query steps back. A remote branch becomes a local tracking branch; a tag checks
out detached; git's refusal (local changes in the way) is an error toast with git's words.

## Chats: every project's chats in every window

There is one kind of window, the project window. Every window lists every project's chats in its
**Chats** tool, and a chat of any folder opens there as a tab, as Cursor 3, VS Code, Codex and
Claude keep chats beside the code. The separate Agents window was folded into it (the owner,
2026-12-15: there are always three islands). The owner's choices of 2026-12-01 that still hold:

1. "**Per folder, the IDE by default**": nothing opens unasked, and no update changes it.
2. "Done is closing it, and ⇧⌘T brings it back. Nothing archives itself." The order by state
   chosen with it is gone (the owner, 2026-12-29: "I do not like that Chats jumps, can we take
   the logic of Claude?"): see **The order** below.
3. OS notifications: "**Yes, when the chat is out of sight**", with a setting (off, when out of
   sight, always).
4. "**⇧⌘A**" (Ctrl+Shift+A on Windows). Linux has no default for now (owner): Ctrl+Shift+A is VS
   Code's block comment there.
5. A chat shown in two windows: "**As Cursor does it**", read as one chat, two views (below).

**Showing it.** Chats is a tool of every window, in the left island after Files, Git and Work,
Files in front at first. A saved layout without it gets it once after the left island's last
tab; closed by the person, it stays closed. Agents: Show Chats (`glint.agents.showChats`; the
old id `glint.agents.openWindow` runs the same in a user's keymap), ⇧⌘A and the title bar's
robot bring it to the front where it sits, opening its island, the keyboard in the list;
pressed again there, the keyboard goes back to the editor. The robot sits after the Tools grid
with a count, on a darkened amber, of the chats that need the person in any project and window (not drawn at
zero), its tooltip "Chats" with the key.

**The list.** A search field over the list (titles, and what chats say: chats found by their text
under "Found in conversations"). The open chats of every window and the known projects'
past chats are one list, with no days in it (the owner, 2026-12-29: as in Claude). The known
projects are the open windows' folders, the recent folders and the open chats' folders; a recent
folder that no longer exists is left out. A row is 46px: the agent's mark, the title, at the right
its state (**Needs you** as an amber chip, **Working** with a spinner, **Unseen** with the tab's
emerald dot) or, with nothing to say, its age; under the title the project and the worktree's
branch. The row of the chat in front is drawn selected. Under the pointer a row offers "…" and, for
a chat this window shows, ×. While Chats or a chat has the keyboard (context `chatsFocus`), ⌘N is
New Chat, ⌘] and ⌘[ step through the list and ⌘F finds in the chat or the list; elsewhere those keys
keep their editor meaning. A row chosen opens its chat as a tab of this window: a live chat's tab
comes to the front (a new tab when this window has none), a past chat continues in a new tab and
keeps the row's name. A fork is a row under its chat until the person writes in it.

**Pinned** (the owner, 2026-12-29: pins and dragging as in Claude Code's sidebar). Chats the person
pinned stand above the others under **Pinned**; the others follow under **Recents**. Each heading counts its
chats and folds them. With nothing pinned the list has neither heading. A chat is pinned
with **Pin** in its row's menu, which puts it at the end, or by dragging its row to the place it is to
have: an accent line shows the place, and while nothing is pinned yet a strip "Drop here to pin" shows on
top during the drag. Pinned chats stand in the person's order: dragging moves them, and nothing else does,
their own messages, Rewind and Edit
included. Dropped on the heading or above it, a pinned chat goes to the top. **Unpin**, or dropping one on Recents, puts it back among the others by its
time. A pinned chat leaves the chat that started it, brings those it started along, and is listed however
old it is. Pins are the app's, the same in every window, and outlive a restart (`pinned-chats.json` in
Glint's data folder, `agent/pins.rs`). A search shows one list and has no dragging. The project's main
chat, which is first anyway, and a chat with no conversation yet, or a terminal's, cannot be pinned.
Work's list does not show pins.

**The order** of the others. A chat stands where the person last wrote in it, the newest first; a new one where
it was made. Opening a chat, closing it, its state and its agent's work move no row: the row
shows the state, and the robot's count and the notification say that a chat needs the person. A
message is what Enter, ⌘Enter, an answer's button, an edited message and comments given to the
agent send; what Glint's own buttons ask (Fix CI, Compact) is not one, and a terminal chat stays
where it was made. The place is kept with the tab over a restart. A past chat that was not open in
this run stands by its record's time. What changes a block does move rows: a chat whose parent or
group's first run was closed stands alone, at its own place. The main chat of the window's
project is first, the chats it started under it, the newest first. Work's chats of no task have the
same order, and its tasks stand by number (`chats_list::in_place`).

**A row's menu** (the owner), on a right click or under "…", the kit's as every menu, its groups
parted by a line: Close Chat (for a chat this window shows); Pin or Unpin for every chat with a
conversation; Rename… and Move to Trash (Archive for Codex) for every Claude Code or Codex chat with
a conversation, open or past; for a worktree chat whose pull request is open, the rows of its checks
(Fix CI, Auto-Fix CI ticked while on, Merge When Ready… or Cancel Auto-Merge); for a worktree chat,
Open in New Window, Reveal, Copy Path, then Remove Worktree… in red. Rename turns the title into a
field (Enter keeps, Esc goes back); the name is the agent's own, so its other apps see it. A command
that cannot act now is dimmed and says why on hover: Move to Trash closes the chat here first, and
waits while another window shows it ("Another window shows this chat. Close it there first.") or
while the agent works in it. A worktree chat's Trash takes the worktree Glint made too, asked first
in a chat's card when something would be lost: its own card for an open chat, which then closes; for
a past one, the chat in front of its project, else a new chat there. Every Move to Trash takes the
row away once done, and says why in a toast when it could not. Under the pointer, and while its menu
is open, a row's "…" and × take the place of its state.

**A chat's tab.** A chat draws no header in any window (the owner): its tab names it, Chats is its
history (`/history`, Past Chats and Search Chats show Chats with the keyboard in its search), ⌘N
makes a new chat, and what its worktree offers is in its row's menu, the bar over its field and its
Changes. A split moves a chat
rather than showing it twice, as one chat is drawn once in a window.

**A window is its folder**. The title and its branch, Files, Changes, Git, Search, Problems,
Structure, Terminal, Run, Work and the task panel, ⌘P, ⇧⌘F, Run ▶, ⚡ and New Chat act on the
window's own folder, whatever tab is in front and wherever the keyboard is. A chat or a file of
another project opens as a tab here, a guest, and nothing moves with it, as VS Code opens a file
from outside its folder. A guest file gets its folder's language server, linters, formatter, trust
and preview; a notice about it (Install, Enable, Trust Folder) acts on its folder. A worktree of the
window's own project is its own folder: it lies inside it. A window with no folder of its own (the
one that took the Agents window's place) is VS Code's empty window: Chats and chat tabs, and the
tools that need a folder show none until one is opened. Opening a menu or a picker from a tab moves
nothing: the island it was opened from is not taken as the one in focus. A folder's task queue runs
in its own window.

**New Chat** (⌘N, an agent's card) starts the chat in the window's own
folder (in a window with none, the project picker below says where). In a window with no folder of its own, a new chat has a project picker over its
agent cards: the open windows' folders, the recent ones, No Folder. Each chat keeps its own folder's trust (an ACP agent starts only in a
trusted folder, Trust Folder on its card trusts that folder); a chat with no folder runs in the
home folder.

**A window with no folder of its own** (File → New Window, or the old Agents window brought
back) has only Chats on the left: Files, Git and Work need a folder. With no tab it shows the
welcome page until Chats is asked for. It keeps its tabs and layout across a restart
(`no-folder-window.json`; the owner: as the Agents window did). An Agents window saved by 0.7.x
comes back once as such a window, with its layout and chat tabs.

**One chat, two views.** A chat is one session: one agent process, one thread, one draft. Shown
in two windows at once, both draw it live: typing in either sends from that one session, a
permission answered in one is answered in both, the draft typed in one is the draft in the
other. Each window keeps its own field and scroll. Closing the chat's tab in one window leaves
it running in the other; it ends only when its last view closes, which is what closing a
chat's tab always meant. What a chat asks (open a file, run a command) is done by the window
the person is in: the one the chat last had the keyboard in.

**One state.** Needs you, Working and Unseen are the chat's own state, the one its tab's "!"
and "●" show; the list, the robot's count and the notification read it too. Unseen clears
when the chat is drawn in a window that is in front.

**Empty, loading, error.** No chats anywhere: the list says "No chats yet"; a search that
finds none, "No chats match". While a project's chats are read, its rows come in as they are
read and a quiet line names the project and "Reading Codex's chats…"; an agent that could not
list them says so once, in red, in its own words ("Codex could not list its chats: …"), and
the rest works.

**Notifications.** A chat that starts waiting for the person, or finishes a turn, while it is
not drawn in the window in front posts one system notification: the title names the agent
("Claude Code needs you", "Codex finished"; a turn that failed, or whose agent ended, "Codex
stopped: <reason>", never "finished"; one the person stopped posts nothing), the body is the
chat's title. A click brings the chat to the front in the window that shows it, else as a tab
in the window used last. `glint.agents.notifications` is `whenHidden` (the default), `always`
or `off`. A build run with `cargo run` on macOS posts nothing: the system takes them only from
an app bundle.

**Sound and badge.** A sound plays at the moment a notification would be posted: `needs-you` when a
chat starts to wait for the person, `done` when a turn ends, finished or failed, and none for a turn
the person stopped. `glint.agents.sound` is `whenHidden` (the default: only for a chat that is not
on screen), `always` or `off`. Sounds within 1.5 s of the last one played are heard once, but a chat
that needs the person after a `done` still plays: what needs them is never lost to what finished.
With no sound device nothing plays and nothing is said. The app's icon carries the title bar's
count, the chats in any project and window that wait for the person, at the same moment, and nothing
at zero: the Dock badge on macOS; on Windows an overlay on the taskbar button, a red circle with the
number ("9+" past nine) that a screen reader reads as "3 chats need you"; on Linux the launcher
entry's count, which Ubuntu's dock, Dash to Dock and KDE read (a desktop without one shows nothing).
Unseen chats are not counted: they have their dot. `glint.agents.badge` `false` takes it away at
once, and quitting takes it away.

**Keep awake.** While a chat in any window runs a turn that does not wait for the person, the
computer's idle sleep is held back, and let go 5 s after the last such turn ends; nothing on screen
says so. `glint.agent.preventSleep` `false` lets go at once.

**Quitting while agents work.** An agent's turn ends with Glint, so ⌘Q, Restart to Update and
closing the last window (Glint quits with it) ask first, before the question about unsaved changes:
"2 agents are still working", the chats' titles (one that waits for a permission says "Needs you";
past eight, "3 more"), then Quit Anyway (Restart Anyway) or Cancel. It is the system's dialog, like
the unsaved one, in the window in front. A terminal chat counts while its program prints, and a chat
while its worktree is set up. Claude Code on a paired PC goes on without Glint and is not counted;
the other agents there start over, and are. Closing a window that is not the last asks nothing about
agents (the owner, 2026-12-01). `glint.agent.confirmQuit` `false` never asks.

## Chats an agent starts

An agent can give a part of its work to another chat of Glint, of any agent and model, when the
person asks for it ("check this with Codex", "split this between three chats"). bb and Claude's
own projects have the shape: a chat starts chats, and is written to when one ends. Such a chat is
an ordinary chat in every way; only who started it is kept. The plan's eight points are the
owner's (2026-12-22: "Go ahead and build it").

- **Nothing opens and nothing takes the keyboard.** The new chat is a row in Chats, indented under
  the one that started it as a second run is, with its own state. A chat that started others keeps
  its own place, whatever they do. When the parent is closed or filtered out, the row stands alone.
  Work's list indents it the same way, and shows it with its parent under the parent's task: that
  task needs the person when the started chat does. The task's own chat stays the parent.
- **Closing.** The × of its tab leaves it working, as nobody opened it to begin with; × on its row
  while no tab shows it, and Close Chat, end it. ⇧⌘T and a click on the row bring back the same
  chat.
- **The step that started it is a card** in the parent, never folded among the steps: the agent's
  mark, the title (a link that opens the chat; it wraps, as every card's does) and the state as it
  is now, not as it was, the same its row in Chats has: Working, Needs you, Finished, Failed,
  Stopped, Cut short.
- **What came of it is a card too**, not a bubble of the person's, since Glint wrote it: a line per
  chat with a chevron, the title and the state, the reply folded under it. A cut reply says how
  much of it is there. It has no Edit and no Rewind.
- **When the parent may not be woken** (the person stopped it, its turn failed, it was opened again
  after a restart) the same news is a row over the field, drawn as a queued message is: "Review the
  login test finished", with ↑ to send it now (⌃Enter does too when nothing is queued) and × to drop
  it. A narrow row cuts the title, never what became of the chat. Stop means stop: an end elsewhere
  never starts a turn the person stopped, nor does going back to an earlier message of that chat.
- **In the started chat** the first line says "Started by" and the parent's title, a link, also Go
  to the Chat That Started This One (`glint.agent.openParentChat`). A message the parent sent
  later has a faint "from <title>" under it, and beside it in the queue, so it is not taken for the
  person's.
- **Rights.** A started chat may never do more without asking than the chat that started it. What
  it asks, the person answers, in it; the parent has no way to.
- **Notifications.** A started chat that needs the person notifies as any does. Its end does not
  while the parent goes on from it, since the parent's own end notifies. When the parent is closed,
  or may not be woken, the end notifies as any chat's does.
- **Settings.** `glint.agent.childChats` (`true`) `false` takes the tools from every chat;
  `glint.agent.maxChildChats` (4, 1 to 16) is how many of one chat's may work at a time.

## The project's main chat

Every project has one main chat, as a project in Claude does (the owner, 2026-12-22: "I want a
project in Glint to have its own main chat too"). It answers short questions, and hands the rest
out: small work to chats it starts, large work to tasks in Work. It does not edit code: a rule in
what it is told, not a lock.

- **Its row is first in Chats**, whatever its state, with its chats under it. A window of a worktree
  has the main chat of the repository's main checkout. Before the first message the row reads "Main
  Chat" with "Send anything about this project" under it; no agent runs and nothing is written until
  the person writes. Another project's main chat is an ordinary row marked "Main".
- **It is an ordinary tab**, "Main Chat". Closing it stops nothing. It never renames, never goes to the
  Trash, and never gives its place to another chat, blank or not. Its empty field says "Ask for
  anything in this project…", since it changes no code itself. Agents: Show Main Chat
  (`glint.agents.showMainChat`) puts the keyboard in its field.
- **Claude Code or Codex**, the agents that take Glint's instructions: its menus offer these two.
  What is picked in it is its own, and does not change what new chats start with.
- **What comes back** (a chat's end or question, a task it made that waits for the person, is done or
  has failed) wakes it, one message for all that came while it worked, behind the person's own. With no
  window of the project open, or after a restart, it waits: the row says how many ("2 results"), and
  they go with the person's next message. Nothing starts an agent by itself.
- **The same is told once.** Work that tries again to start an agent that cannot start does not wake the
  main chat for each try.
- **Links** in its replies to a chat or a task open that chat or the task's panel.
- **Start Over…** (its row's menu, Agents: Start Main Chat Over…) asks first. The conversation so far
  becomes a past chat; the memory and the running chats stay.
- **Memory** is `.glint/memory.md`, out of git, a fact to a line, for the person to read and edit
  (Agents: Open Project Memory). The main chat writes it, its chats read it, and only in a folder the
  person trusts.
- **In a mode that only reads** its mode menu says that the chats it starts change nothing either.
- **Setting.** `glint.agents.mainChat` (`true`): `false` takes the row and the commands away and keeps the
  chat and the memory.

## Terminal chats

Any agent's own CLI (Claude Code's TUI, Codex, OpenCode, Amp, aider) or a shell, as a chat in
the list of chats, as Zed's Terminal Threads do. The terminal is the chat: Glint does not read its
screen (the owner, 2026-12-13).

- **Starting.** A blank chat's agent cards end in a **Terminal** row (the terminal icon, a
  chevron). It opens a list under the cards: the commands of `glint.agent.terminalCommands`
  found on this machine (default `claude`, `codex`, `opencode`, `amp`; a command not found is
  not listed), each with its agent's mark when Glint knows it (Claude Code, Codex, Cursor) and
  the terminal icon otherwise, then **Shell** (the default shell, as a new terminal tab runs).
  A row starts it. The place the blank chat picked holds: **Worktree** runs it in a new
  worktree of its own. Agent: New Terminal Chat (`glint.agent.newTerminalChat`) opens a new
  chat with the list open.
- **The body** is the terminal, the whole island, with the terminal tabs' font and colors; the
  keyboard goes to it whenever the tab takes the keyboard. Above it, for Claude Code only, a
  faint line: "Claude Code rings the terminal bell when it needs you only with its Local
  Notifications set to Terminal Bell (/config)." with **Don't Show Again**
  (`glint.agent.terminalBellHint`).
- **Title**: the program's terminal title (OSC 0/2), else the command's name; Rename wins.
- **State**, read by the list, the tab's marks, the title bar's count, the sound, the badge and
  the system notifications as for other chats: **Working** while the program printed in the
  last 2 s; **Needs you** after a bell until the chat is seen in a window in front; when the
  program exits, **Unseen** until seen. An exit code other than 0 shows the failed mark: a red
  dot on the tab and a red "Failed" with an alert icon at the row's end. A notification names
  the command ("claude needs you", "claude finished").
- **Ended.** Under the terminal, a bar says how the program ended ("claude exited.", "… exited
  with code 2.") with **Run Again**. Closing the chat's last tab while the program runs asks
  "End claude?" (End, Cancel); End ends the program.
- **After a restart** a terminal chat comes back as a tab and in the list, ended, with its last
  screen and Run Again; the program itself is not kept alive.
- **Left out**: what needs the agent's protocol (find in the chat, rewind, the queue, continue
  in another agent, the usage meter); ⇧⌘P does not list their commands while a terminal chat is
  in front.

## Work and the task panel

Work reads each task from `NNN-slug/task.json` in the main checkout. The stage menu on a card and in
the panel offers the five board stages, and a stage picked there does what dragging the card does:
Done on a task in review merges its branch first. Only the person and the agent move a task. An
external merge adds "Branch merged" and leaves the card in its column.

- **Work** (left island, after Files and Git; Files stays in front): the project's tasks. On
  top the search, Open Board and "+". Every task that is not done, newest first by number, with no
  headings: a task stays in its place whatever its state, and its row ends in its turn chip (amber
  for you, red when failed), which is the only thing that changes (the owner, 2026-12-17). A task's
  chats stay in the order they were linked. Nothing to do: "Nothing waits for you" and one calm
  line. With `glint.work.looseChats` on, the project's chats of no task come next, folded, under
  "Chats without a task". Last, "Open the board". Under the pointer, and on
  the row the keyboard is on, a chevron takes the place of a task's mark: it opens the task to its
  documents (`research.md`, the spec, other files; never the internal task document) and its chats.
- **Task** (right island, in front of Structure): the task of the tab in front of the focused
  island. Above its tabs a header: the title in two lines at most with the ⋯ menu; one muted line
  with the number, the stage chip coloured by whose turn it is ("Review · your turn" amber), the
  pull request link and its checks; one with `base ← branch`, how the branch stands and `+N −M`
  in the git colours (the owner, 2026-12-31), with a dot between, as "up to date" is green too. No
  property grid. The Overview, top to bottom:
  - **Next step**, always first: a card that says whose turn it is and why, in words, with the
    moves that change it. The person's turn is amber (Merge into main, Send Back…, which opens a
    one-line field, and for a finding only the owner can close "Move to a QA Task"; Approve,
    Open Spec, Back to Research). An agent's starts with its mark: "Claude is
    building · 14m", the plan step it is on ("Step 2 of 5: Draw the list."), Open Chat, Stop,
    Diff. Queued and failed say why, with Start Now or Retry.
    When an agent ends a turn without advancing the task, the chip says "Codex stopped".
    The panel shows its last sentence without completion buttons. A read-only task shows no
    moves and says why.
  - **Chats** groups sessions by role, including closed tabs. A continuation chain occupies
    one row with its session count. Unlink from Task removes the association.
  - **Roles**, each saying what it did: "done 11:02", "done, sent back 3×", "working 14m",
    "stopped · round 3 of 3" (amber), "next · after build". Never "working" for a reviewer
    that ended its turn.
  - **Review** (in review): the reviewer's round, its findings as whole wrapped sentences,
    open (and "only you") first, each with who fixed it; then New lessons as plain lines with
    Keep and Skip, and Keep All.
  - **Steps · N of M** (while building, and while the plan waits for approval): the plan's
    `## Steps`, "done" in green, the step it is on as "now" in the accent, the rest plain.
  - Questions, while any is open; the Schedule of a template.
  - **Activity**: what happened to the task on this machine, newest first, the time in a
    narrow muted column ("Moved to Review", "Codex started building", "The reviewer sent it
    back · round 1"); six lines, then "Show N more".
  - **Folds**, closed: About the task (its text and files), Decisions · N (the owner's),
    Notes · N (the builder's notes and pain points), Settings (autostart, owns, where checks
    come from). Part headings are small muted capitals.
  Research, Spec and Changes tabs appear only when there is something to show. How many lines
  changed stands on the branch's line alone, not on the Changes tab too (the owner, 2026-12-31). In
  a panel narrower than its tabs the bar scrolls, and the first tab stays at its edge. Any other tab:
  "This tab is not part of a task." with "Open Work".
- **A done task's worktree** goes, with its build folders, when the task moves to Done. One
  notification says so: the task, the size freed, the branch that keeps its commits, and Undo while
  the branch is there. What stays is a faint line above Next step with one small button: "Worktree
  kept: 3 changed files are not committed." Remove Worktree… When something would be lost the line
  becomes the red card of a chat's Remove Worktree, with the files; a failed cleanup is the same
  card with the end of its output. The board's cards say nothing of it. "Work: Remove Done
  Worktrees" clears those done before, one at a time, and ends in one notification that counts both
  and names at most three that stayed; Show Kept lists them all, and Enter opens the task.
- **Colour** only on the stage glyphs (In Progress and Done in the accent), the amber
  needs-you family and `+`/`−` counts. Every control is the kit's.
- A task only on a branch is read-only: the controls are dimmed and say why on hover.
- **The board** (one tab a window in the centre, Lucide `square-kanban`): under the tab bar the
  project's name, List | Board (kit segmented tabs, kept per project), then at the right Filter and
  "+ Task". Five equal columns, Inbox, Plan, In Progress, Review, Done, on the canvas colour; a
  column's header is its glyph, its name, its count and "+" on the first three. Done shows its five
  latest cards and "N more", which opens the List filtered to Done.
- **Whose turn**: every task has one turn, said the same on a card, a List row and the Work tool:
  "You: answer", "You: approve plan", "You: review" (in Review, no reviewer verdict yet), "You:
  merge" (after the reviewer found nothing open); the agent's mark, name, what it does and the time
  since its turn started ("Codex · building 14m"), moving each minute; "Queued · slots 2/2", "Waits
  for 004" (dashed); "Failed: …" (red); a template's schedule; "Merged · today" (the `done:` day);
  "Not started"; "Idle". "You" always wins over a working chat.
- **A card** is `glint_ui::Card` in the kit's own colors and shadow: the number
  muted, the title in two lines at most, the turn chip, then one muted meta line (machine,
  owned paths, "sent back · N", PR, CI, `+N −M`, "from a chat") and a warning glyph when
  `task.json` has problems. The selected card has the selected-row fill. A task that cannot be
  written does not lift: the pointer says not allowed, the tooltip says why.
- **Board header**: "Waiting for you N" (kit button, amber while it filters; a click shows only
  those tasks, again clears) and "Agents N / M" (the slots tasks hold, as the runner and the status
  bar count them, against `maxAgents`). Plan, In Progress and Review show their agent's mark in the
  header; a click opens the agent menu and writes `glint.work.planAgent`, `buildAgent` or
  `reviewAgent`. Done is a narrow strip "Done · N this week" (moved to Done by Glint in the last 7
  days, by the `done:` day it writes; a task with no day is not counted) that opens to the column on
  click. The columns row scrolls sideways only with a sideways gesture: a column's vertical scroll
  that reaches its end does not move the board.
- **Moving** a card is a drag (to another column, or onto a card to go before it) or ⌥ with the
  arrows in the board (Alt on Windows and Linux). A drag stores a new position only in the moved card's
  document. Unplaced cards follow by number.
- **List**: the same tasks as rows, grouped by whose turn (Waiting for you, Agents working,
  Queued, Not started, Done) or, with "Group by", by stage, kept per board: number, title,
  turn chip, stage, agent, branch `+N −M`, when `task.json` changed. The filter (number and title, and one agent) shows as a chip with "×".
- **Empty board**: "No tasks in this project yet", one line on what a task is, then New Task
  (primary) and Make Task from Chat with the count of chats of no task, dimmed with "No chats to
  make a task from." at zero. Under them Take from YouTrack….
- **YouTrack** is read only. *Connect YouTrack* is a 440px card in the GitHub sign-in's look:
  Address, Token (masked), "Where to get a token", Cancel and Connect (primary); a failure is one
  red line under the token, an `http://` address one amber line under itself. *Take from YouTrack…*
  is the picker: the issue's id muted, its title, and at the right its state and priority, "taking…"
  or "in Work · 113". Enter takes and the picker stays; the footer says what Enter does to the row
  and "take all 7" for ⌘↵. No issues and each failure are one line under the search field with the
  one thing that helps (Connect…, Try Again, the setting).
- **A task of an issue**: the id leads the card's meta line and fills the List's Issue column,
  muted, with a 6px dot in the info colour when the issue changed after it was taken. The
  Overview has a YouTrack row after Next step: the id as a link, the state as YouTrack names it,
  "changed in YouTrack 3h", and Update. Nothing said there moves the task.
- **New Task** is a 600px `DialogCard`: Title (focused),
  Description (Markdown, six lines growing to twelve), Stage and Agent menus, the Autostart
  switch with what it does, and a footer with the path the task will get at the left and
  Cancel and Create (⌘↵) at the right. Create is dimmed with no title; a failed write keeps the
  dialog with the error under the fields.
- **The loop**: while Glint is open, agents take tasks in Plan and In Progress with Autostart on, in
  the board's order, up to `glint.work.maxAgents` (2). A task waits for its `after` tasks and for a
  running task whose `owns` overlaps its own. Taking makes the worktree `NNN-slug`, moves the task
  there and opens a chat in the Agent dock with the plan or build prompt from project settings. A
  card that waits says why in its footer with a clock glyph, muted: "queued · limit 2", "waits for
  067", "waits for 066 (crates/…)"; "stopped" when Autostart is off; a failed take in red with the
  reason.
- **A failed step and its fixer**: any step of a task that fails (clone, worktree, task files, setup
  on another machine, starting the agent, a gate, push, merge, a move) names itself: "clone on Home
  PC: Host key verification failed." With `glint.work.fixer: auto` a Fixer chat opens on the same
  machine, in the folder the step ran in, asking before each action, and the chip says "Fixing:
  clone on Home PC" (agent look). Its Next step card says what failed, where, the command and the
  output's last 10 lines ("… 5 lines before" above them), with Open Fixer Chat and Retry. When the
  fixer stops without asking for a retry, or the step failed again `glint.work.fixerRounds` times,
  the chip is "Couldn't fix: …" (failed look) with Retry and Open Fixer Chat. With `ask` the card is
  "It failed: …" with **Fix…** (primary) and Retry; with `off` only Retry. Glint never moves the
  stage for it; a merge conflict still goes back to the builder.
- **A task in rounds**: a `task.json` task with a check, a command, works in rounds until that check
  passes. Its chip says "Round 7 of 20 · 2h", "Checking · round 7", "Resets 18:40" (agent look),
  "Loop paused · round 7" or "Stopped" (stopped look); stopped by itself it is the person's turn:
  "You: no progress in 3 rounds". The line under the chip is the check's last line, cut with "…".
  Its Next step card has one move, Stop or Continue; when something else changed the command in the
  file, it shows the new one before Continue accepts it. The Overview has a **Loop** part after
  Roles, one line "· work until a check passes" while the task has none: Check (code font) and
  Rounds (empty: "No limit"), Start Loop (primary; "Loop After Approval" before In Progress),
  Continue and Check Now (outline), Turn Off (ghost), then the rounds, newest first: "Round 6 · Not
  yet · 14m · 2 commits" with Output at the right and the check's last line muted under it. A click
  on a row opens its round's chat; five are shown, then Show All. A line says when the agent asks
  before it acts. It is not drawn for a template, a `task.md` task, a task on another machine or in
  a folder that is not trusted. A round's end notifies nobody: one notification when the loop ends
  or stops by itself, and one when a round waits for the person.
- **The two gates** are the owner's. The plan gate: a card on the panel's Overview, above the
  grid, "Waiting for your decision" with Approve (primary), Open Spec and Back to Research
  (opens a field; the text goes into the plan chat). The review: under the grid, the pull
  request, its checks, the findings with their places, and the Ready to merge card with one
  sentence of what Merge does, "Merge into main" (primary) and "Send Back to the Agent". A merge
  waiting for checks says "Merges when checks pass". Both gates notify once and count in the title bar and the badge.
- **The status bar** shows "N agents working · limit M" only while one works; a click opens the
  board.
- **A click on a task**, a card or a list row, picks it and shows the panel without taking the
  keyboard; a double click or Enter gives the panel the keyboard. A task's chats open from their
  rows under it and from Roles, never from the task's own row.
- **An issue's link in New Task**: "Reading ADM-12 from YouTrack" stands where "Assembling the task"
  does; the link alone fills the form with no agent.
- **New Task from text** replaces the form-first dialog above: it opens on one field, "Describe the
  problem — paste links, drop files", with the line "An agent fills in the task; you check it and
  press Create." and Fill In Myself, Cancel and Continue. While the plan role's agent assembles the
  task, a spinner line "Assembling the task · Claude Code" and "Esc stops it" show under the text,
  which stays editable. The form then has the title, the description ending in a `Context:` list of
  the links and paths, the stage menu, three role pickers (flask, hammer, shield; "Project's choice
  (Claude Code)" first), Autostart, and "Add or change by text". A request that failed fills the
  form from the text and says why in one red line.
- **Roles** is the first part of the Overview: a row per role with its icon, its agent picker and
  its chat's state ("not started", "working", "waiting for you", "done", "sent back 1"), the state a
  link to that chat.
- **The reviewer**: the Review part gets "Reviewer · round 2" (a spinner while it works), the
  `## Review` lines with "fixed by the reviewer", "open" (amber) or "fixed by the builder", and New
  lessons, the lines the branch adds to the lessons file in the code font with a `+`. Ready to merge
  counts them ("Checks passed. The reviewer fixed 2 and added 1 lesson."). A card the reviewer sent
  back says "sent back · 1"; one out of rounds says "needs you · 3 rounds" in amber.
- **Templates**: a task with `every:` stays in Inbox and makes run tasks on its schedule. Its card
  has a muted line with the Lucide `refresh-cw` glyph, "day 09:00 · next tomorrow 09:00", "paused",
  or the reason in red when its gate failed; a run's card says "⟳ from NNN", a link to the template.
  The panel's Schedule part has Repeat (the next three times under it, or why the value is
  unreadable), Gate, the last check, Run Now and Pause or Resume, and the last five runs. Make
  Recurring… lives in the panel's "…" menu. Dragging a template off Inbox is refused with "a
  template stays in Inbox; its runs move".

## MCP servers

One list of MCP servers for every agent: the person's (`glint.mcp.servers`) and, once allowed,
the project's `.mcp.json`. Each agent also keeps its own, shown apart under its name.

- **The chat's "+" menu**: MCP Servers ▸ lists Glint's servers with a tick (on for this chat), a
  status dot and the agent's words at the right ("Connected · 3 tools", "Needs sign-in", "Needs
  Node.js"); a server not given is dimmed with why. A server that needs a sign-in has Sign In to
  <server> (Glint signs in once for every agent and profile) and Use a Token… under it,
  for every agent. The agent's own come after a separator under "<Agent>'s own", without ticks. Last,
  Manage MCP Servers…. With no server: "No MCP servers yet.", Add Server…, Import….
- **Cards above the field**, in this order, one of each: a server's question ("Linear asks", a form
  or a page to open), a sign-in ("Linear needs you to sign in" or "…to sign in again", "One sign-in
  serves every agent.", Sign In, Use a Token…, Not Now; then "Waiting for Linear…" with Cancel), in
  an ACP chat whose given token ran out "Linear's sign-in expired in this chat" with Restart Chat
  and Not Now, the project's servers waiting for an answer (what each runs and reads; one replacing
  the person's server says so in amber), each with Allow and Don't Allow.
- **The MCP Servers window** (⇧⌘P MCP: Show Servers) is a picker like Extensions: rows of every
  origin with a switch on the person's own, the selected server's tools with switches, a line
  per agent, its actions (a server Glint signs in to reads Signed in, Needs sign-in or Signing
  in… at the right, with Sign In or Sign Out; its page says "Signed in for every agent" and, after
  Sign Out, "Chats with Cursor that are open keep access until they are restarted."), and a foot with Add Server…, Import… and Browse Connectors… (the
  Extensions view with `@mcp `). A connector's server says From the store, a server
  installed from the MCP Registry says From the MCP Registry; its actions are
  the person's switches and tools, and Open Extension Page instead of Remove (removing it is
  uninstalling the extension).
- **A connector's Install** opens its settings first when it has any: a card like Add Server, a
  field per setting, a secret one masked with "Keep … in the keychain" ticked, a required one marked
  Required and keeping Install off until filled. Then a notification says who signs in (Glint, once,
  for every agent and profile) and what the others need, with Show in MCP Servers and Use a Token…;
  a connector that signs in only with a token opens Use a Token at once, with the vendor's header,
  its name for the token and a link to the page that makes one. The page's Details say the same
  under "Signing in", after its tools.
- **Dialogs** are 480px `DialogCard`s: Add Server (Local, Remote, Paste JSON),
  Import (a tick per server, "Replaces yours" in amber, not ticked), Use a Token. Each secret
  value has a "Keep … in the keychain" tick, ticked; an argument cannot move and says so in
  amber. settings.json holds only `${secret:…}`.
- Nothing claims more than Glint knows: an ACP agent reports nothing, so its servers read
  "Given to <agent>", never "Connected".

## Agent profiles

A profile is an account of Claude Code or Codex, kept apart by a config folder of its own
(`CLAUDE_CONFIG_DIR`, `CODEX_HOME`). Each agent's default profile is the account its CLI uses
without Glint; `glint.agent.profiles` (user settings only) adds more.

- **Every agent picker** (the chat's agent menu, a blank chat's cards, New Task, a task's
  Roles, the project's role defaults) lists an agent's profiles right under it, by their
  names ("Claude · work"); a card of a profile says the agent's product under its name.
- **A chat** shows its profile's name where the agent's would be, keeps it across a restart,
  and its usage meter is that account's. A chat with a conversation keeps its account: another
  pick opens a new chat beside it.
- **A role** naming a profile this machine lacks runs with the default agent, and its row says
  so: "Claude · work not on this machine", the whole sentence in its tooltip.
- **The Agent Profiles page** (⇧⌘P Agents: Profiles) is a picker like MCP Servers: a row per
  profile in the usage popover's order, with the agent's mark, the name, the account beside it
  ("anna@example.com · max") and at the right two columns that do not move: the 5-hour limit and the
  fullest of the others, each its short name, a 48px bar and the percent ("near limit" or "used up"
  where the service gave none). "no numbers yet" stands there before a chat of it ran, and "Not
  signed in" with a **Sign In** button when no account is.
  Under the list, the selected profile's limits as in the popover, then "Model of new chats" (a
  menu), the switch **Switch here when another account runs out**, its folder, and its actions: Sign
  In (opens a chat of that profile beside and signs in there), Sign Out, Rename to what the field
  holds, Remove… (asks first and says the folder stays on disk). The foot adds a Claude or Codex
  profile named by the field, and stays in view when the details scroll in a low window. ↵ signs a
  signed-out profile in, ⌘↵ removes an added one. With its switch off a profile is `paused`: its row
  says "by hand only" before the account, and a switch on a usage limit never goes on with it. With
  `glint.agent.switchOnLimit` = `off` every switch is off and dim, and says where that is set.

## Agents on another machine

A task's chats can run on another computer reached over plain SSH (the system `ssh`, keys and
`~/.ssh/config` as the user has them). `glint.machines` (machine-scoped) lists them: an id, a
name, the SSH target, a folder there and `maxAgents`. `glint.work.runOn` orders where the
runner places a new task ("local" and machine ids); a machine whose chats fill its
`maxAgents` is skipped, and a project with no `origin` stays here (its card says why).

- **A chat** running there ends like a crashed agent when the connection drops: "Lost Home
  PC." Its files, terminal and git are the other machine's; a file it names opens read-only
  in a tab whose bar says "On Home PC · read-only". Claude Code there reads only the person's
  own settings there, and no chat there gets MCP servers. The chat itself does not say where
  it runs, its task's card does: the mark "on Home PC" stood in the chat's header, which no
  window draws.
- **A task card** says "on Home PC"; a card waiting for a lost machine says "waiting for Home
  PC" and the runner asks again every minute. A task's Roles say "All roles run on Home PC".
- **The task file** of a task there is copied back every 30 s and when a turn ends, so the
  board shows its stage. Review pushes the branch there and fetches it here; merge happens
  here on the fetched branch, then the worktree there is removed.
- **The Machines page** lists them with this computer: "Machines, a page of its own" below.

## Machines, a page of its own

"The first thing I think is that machines have no place in agent accounts and limits" (the owner,
2026-12-31). Agent Profiles is about accounts and limits only; what agents run on has a page.

- **Machines** (⇧⌘P Machines: Show Machines, View in the menus, a click on the status bar's counts) is a
  picker. Its field takes the six digits another computer shows, a `user@host`, or a word that filters.
  Under it: **Computers nearby** that show a code now (the heading is absent when there is none), **Your
  machines** with this computer first, and **Add over SSH**. A row has the name, "Windows · by code" or
  "over SSH" in faint, then at the right its state behind a dot and "0 of 4 agents". A click on a machine
  selects it and does nothing more; ↵ and Check ask it everything and open what is left on it. A click on a
  computer nearby asks for its code, which then goes to that computer only.
- **Under the list, the selected machine**: State ("Ready for tasks", or what is wrong, with Set Up…,
  Update or, for a program this computer lacks, Install beside it, which runs in the terminal here), Agents
  at once, New tasks, Signed in (a line per account that an agent there can use, with Sign In where there is
  none), then Check, Rename… and Forget…. A name is typed in the page's own field. Forget… asks in the place
  of the buttons, and names the tasks that work there. Esc gives up the name or the question first, then
  closes the page.
- **New tasks** says who may start a task there: "Only when I choose it" (a new machine's) or "Auto may
  start them here". The last machine of Auto cannot leave it, and what a project's own settings choose is
  dimmed; both say why in the tooltip.
- **What is left on a machine** takes the place of the page after pairing and on Check, and Done or Esc
  brings the page back. It is a card with a computer's icon, the machine's name, and "2 things left" in amber
  or "Ready for tasks" at the end of its title. A row each for Git, Claude Code, the Claude accounts, GitHub
  and Codex: a green tick, an amber mark for what is left, an empty ring for the agent that is optional and
  never counted. That is Codex while the project's roles run with Claude Code. Where the settings give them
  Codex it is Claude Code, and Codex and its account are counted in its place; roles that run with both need
  both. The agents that are needed stand after Git, the optional one last. The rows fill as the answers come, and none waits for the one before it. A row's button mends it from
  here: **Install** shows its command first, then its last lines
  under the row; **Sign In** opens the page in this computer's browser and takes or shows the code; **How to
  Fix** opens what to do about GitHub. The ring of arrows in the footer asks everything again, Done closes
  the card at any time.
- **Nothing secret is sent there.** A sign-in is made on that machine; what goes over is the code the page
  gave.
- **Auto** takes the machine with the smallest share of its agents busy (0 of 4 before 1 of 3), a tie by the
  order of `glint.work.runOn`. New Task names the one it would be now, also when that changes while it is open.

## A PC paired by code

Glint on the other computer is the host: no OpenSSH, keys or settings.json there.

- **Host: Let Agents Use This PC** is a card with one switch at the end of its title. Turning it on starts
  the host, keeps Glint running after its window is closed and shows a code at once; turning it off ends all
  three. Then the folder for projects (`~/GlintWork`, Change… opens a folder picker), "Keep running after
  Glint is closed" (the system's own sign-in item, no admin rights), "Only when nobody is using this PC", and
  Paired machines, each with when it last connected, its agents here now and Disconnect. What is missing
  on the PC is not asked for here: the other computer finds and installs it.
- **The code** is the largest thing on the card, "482 913" in an inset, with "Type this code in Glint on your
  Mac" (on a Mac or Linux "on your other computer") and "Works for 9:41 more, once". Without one, Show Code
  stands in its place. A code that ran out says so; the third wrong try shows a new code.
- **On the other computer** the code is typed in the Machines page. Six digits pair at once, with no Enter. A
  wrong code says so in the foot and can be typed again.
- **Machines: Add Machine** is a picker like VS Code's Remote-SSH: a typed `user@host`, then the hosts of
  `~/.ssh/config`. Choosing one checks it in one step and writes its entry; each problem is one line
  with what to do (Copy for `ssh-copy-id`).
- **Two versions of Glint** that cannot talk: "Glint there is 0.11.2, here 0.12.0. Update it there."
- **The status bar** shows "Agents from Anna's MacBook Pro: 2" while another Glint's agents
  run here; a click opens the host page.

## Where a task runs

A task can run on a PC paired by code, and its agent goes on there while the Mac sleeps.

- **Roles and Where** in the Overview are the kit's small selects, with the rows of New Task: "Project's
  choice (…)", a line, the agents. Three columns: the names, the pickers, the states. The pickers have one left
  edge and one width, the widest name's but at most 47% of the row; what is cut, a name or a state, is whole
  in its tooltip.
- **Where** is the fourth of them: before the first chat Auto, This Mac and each machine with its load at
  the right ("1/4", and "· in use"), writing `machine:`; after it, the machine the task is on, and "Move to"
  as the heading over the machines. While an agent is in a turn, or the pull request is open, the select is
  dimmed and its tooltip says why. New Task has the same choice; the panel's ⋯ menu and a card's right-click
  menu have the same items ("Run on Home PC", "Move to …").
- **A machine that cannot take the task** stays in every list of machines, dimmed, with a short reason in
  place of its load: "no Glint there" (a machine reached over SSH, for a task whose record is `task.json`),
  "loop: only here", "Cursor: only here" (an agent that speaks the Agent Client Protocol). The whole sentence
  is the row's tooltip: "no Glint there: connect it by code". Auto passes over it.
- **A machine that does not answer** leaves the task as it was last seen: the card's meta line and
  the panel's header say "Home PC does not answer · as of 14:20", and a task nothing here knows
  to be at work reads "Waiting for Home PC", never "Idle"; its role says "no answer". On a card this
  is a line of its own, wrapped rather than cut. When the machine answers and the task still cannot
  be read, the same place says why: "What happened on Home PC cannot be read: …".
- **A card's meta line** starts with "on Home PC" for a task there, and "went on while you
  were away" until its chat is opened when a turn ended there while the Mac was gone a minute
  or more. A chat taken up after Glint was closed says "Taken up on Home PC: it went on while
  Glint was closed." Queued reasons are "waiting for Home PC" and "Home PC busy".
- **Next step** of a failed move says which step failed and why, with Retry and Keep Here.
- **The board** has a Machine menu beside the agent filter ("Any machine", This Mac, each
  machine); the pick joins the "Filter: …" chip with its "×". The Agents chip counts per
  machine ("This Mac 1/2 · Home PC 1/4 · in use"). The List has a Where column with the
  machine's whole name.
- **The status bar** shows the per-machine counts while an agent runs anywhere or a PC is in
  use; a click opens Machines.
- **The host page** adds "Only when nobody is using this PC": Auto then passes the PC by while
  someone has used it in the last 10 minutes.

## Interface language

The product owner's decision (2026-11-29): a Russian interface, translated by stages, each
stage whole: ⇧⌘P and every menu; then notifications, the status bar and dialogs; then
settings; then the agent chat. What is not translated yet shows in English, never a key.

- **`locale`**: `"auto"` (default) takes the first of the system's preferred languages that Glint
  has, else English (product owner: as in the system); `"en"`, `"ru"`. User settings only, as VS
  Code keeps it in `argv.json`. A change applies at once: the palette, the menus and the menu bar
  redraw in the new language, with no restart (VS Code restarts).
- **Configure Display Language** (`workbench.action.configureLocale`): "As the system —
  English", "English", "Русский", each language named in itself, the current one marked.
- **⇧⌘P in Russian**: a row reads «Файл: Сохранить» with the English original, muted, beside
  it on the same line, always (product owner); it gives way first in a narrow window. A
  command is found by its Russian or its English words, as VS Code finds it with a language
  pack, and the matched letters are marked in whichever matched. «е» finds «ё».
- **Menus**: the menu bar, ☰, the gear menu and every right-click menu, and the text fields'
  own menu (`glint_kit::set_field_words`). Menus and popovers take the width of their longest
  label. What macOS adds to the menu bar itself follows the system's language.
- **Words**: VS Code's Russian language pack is the glossary («Палитра команд», «Перейти к
  файлу...»), used as a glossary only; sentence case; «ёлочки»; names stay (Glint, Git,
  GitHub, Markdown, Finder); keys are not translated.
- A new palette command, menu item or marked string comes with its Russian in the same
  change (product owner); the tests name the table it goes in.

## Motion

Instant first (spec §5): popups fade + 4px rise in 100 ms, close 60 ms; panels reflow instantly
(content fades 80 ms); caret glide 60 ms ease-out; smooth caret blink (fade, paused while typing);
nothing longer than 200 ms, no springs, except the kit's toasts, which slide in over 500 ms.
`workbench.reduceMotion` holds for the kit's motion too (`themes::apply_theme` tells GPUI). Respect
`theme.motion.animations` (false in screenshots) and OS reduce-motion. Speed budget: input feedback
within one frame, first window frame < 150 ms, file tree < 300 ms.

Whatever is at work shows `glint_ui::spinner` (shadcn's Spinner: the Lucide loader circle,
turning once a second at an even speed), never the loader glyph drawn still: a still loader
reads as a hung one. With animations off it stands still. A rule of `owner_rules.rs` keeps the
glyph out of every other file.

What moves for as long as an agent works never draws the view around it with every frame of the
screen: agents work for hours, and a chat drawn 120 times a second keeps a processor busy and
the machine hot, for a picture that did not change. A spinner turns in the picture that is
already drawn (GPUI's `TimedTransformation`). The light over the words of a running step moves in
60 steps of its 2 s, all such lights at the same moments. A view that says a time has a timer for
it (`glint_ui::Clock`): a chat goes by the second, the lists and a task's panel by the minute.

Reading up through a chat of any length, the text moves as far as the wheel or the fingers did. A
text of more than 4 KB (a reply, a plan) is read in the background, and its row has no height of its
own until then (`MessageScrollerState::with_ready_rows`): kept too early, that height made the chat
jump over the whole text. Only a move past what the list lays out ahead of a frame (400 px), such as
a pull of the scrollbar, goes by an estimate of the heights of rows never seen. No language is
compiled while a chat is drawn either: code in one that was not used yet, or with such a one inside
it, stands there plain for a moment, until it was parsed in the background.

## Configurability (VS Code-level)

Everything is a command id + settings key; JSON files with schema-driven completion and
live reload; per-language blocks; project overrides; keymap presets (VS Code default,
JetBrains, Sublime, Zed); first-run importer (VS Code, Cursor and forks, Zed, JetBrains,
Sublime) with a preview of what maps and what does not. Details: `ARCHITECTURE.md`.
