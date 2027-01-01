# Glint — architecture and working agreement

Glint is a native IDE for macOS, Windows and Linux written in Rust. Goals, in order:
**instant** (typing latency, startup, 120 Hz scrolling), **beautiful** (see `DESIGN.md`),
**configurable like VS Code** (everything in JSON), **Fleet-style UX** (islands, ⌘K).

## Stack (pinned — do not bump)

- Rust `1.100.0` via `rust-toolchain.toml` (the machine default 1.89 cannot build GPUI).
- UI: **GPUI** (Zed's GPU UI framework) through **gpui-kit `=0.13.0`**, which pins **gpui-pre
  `=0.3.16`** (vendored with Glint's patches, `vendor/README.md`). Import GPUI only via
  `use gpui_kit::*;` (it re-exports GPUI). One GPUI step at a time, when gpui-kit releases, in a
  branch of its own. Components: Glint's own, `glint-kit`, on `gpui_kit::base` (gpui-base). gpui-kit
  is taken without its `component` feature: gpui-component is not in the build, and `deny.toml`
  keeps it out.
- Text: `ropey =2.0.0-beta.1`. Syntax: `tree-sitter 0.26` + grammar crates (one tree-sitter
  version per build: `links = "tree-sitter"`).
- Project: `ignore`, `nucleo-matcher`, `notify 8`, `imara-diff`; git via the `git` CLI.
- Terminal: `alacritty_terminal =0.26.0`. Settings: `jsonc-parser`, `schemars`, `serde_json`.
- Updates: `ureq` (blocking HTTPS over rustls, trusting the OS's roots), `ring` (Ed25519,
  SHA-256), `tar` + `flate2`. See `docs/RELEASING.md`.
- No tokio anywhere. Background work = GPUI background executor (UI crates) or std threads +
  channels (UI-independent crates).

## Crates and layering

```
glint-shot ────────────── the headless screenshots: scenes of the whole app, one file per group; ships nowhere
glint-previews ────────── the colors and icon samples of the store's packs for the website; the store's CI runs it
glint-app ─────────────── the binary: window, islands, commands, keymap, wiring
 ├─ glint-editor ──────── editor view + custom GPUI Element (wave 2)
 │   ├─ glint-text  ◄──── UI-independent: rope buffer, selections, edits, undo, search
 │   └─ glint-syntax ◄─── UI-independent: tree-sitter languages, highlights, outline
 ├─ glint-terminal ────── terminal model (alacritty) + GPUI element
 ├─ glint-work ────────── Work in a window: agents that take tasks, gates, loops, schedules, YouTrack; on glint-tabs
 ├─ glint-tabs ────────── what a tab shows, the Chats list, the main chat, the preview; on the next four
 ├─ glint-project-host ── a folder's documents, language servers, linters, formatters, links; on glint-extensions-ui
 ├─ glint-extensions-ui ─ extensions, their store, updates and reviews, the MCP connectors; on glint-base
 ├─ glint-pickers ─────── the palette and the pickers; on glint-base
 ├─ glint-base ────────── what every part of the app stands on: settings, saved state, notifications, commands
 │   └─ glint-work-ui ─── the Work tool: the list of tasks, the board, New Task, the task panel
 │       └─ glint-agent-ui ─ the agent chats and all of a chat, the Changes tool
 │           └─ glint-git-ui ─ the Git tool, a commit, the diff with its review comments and findings
 │               └─ glint-tools ─ the other tool views, and what they share (`ui`, `list`, `dialog`, `attach`)
 ├─ glint-ui ─────────── Glint's own components on glint-kit, the picker, icons
 │   └─ glint-kit ────── shadcn's components, one to one, on gpui-base; nothing of Glint's in it
 ├─ glint-project ◄────── UI-independent: file tree, fuzzy finder, search, watcher, git
 ├─ glint-settings ◄───── UI-independent: settings/keymap JSON, schema, command ids, importers
 ├─ glint-update ◄─────── UI-independent: update feed, download, signature, install, publishing
 ├─ glint-extensions ◄─── UI-independent: VS Code extension manifests, themes, snippets, .vsix, Open VSX;
 │                        Glint's own extensions (glint-extension.json, pinned downloads, their folder)
 ├─ glint-extension-host ◄ UI-independent: runs extensions' code (WebAssembly) in its sandbox, one thread each
 ├─ glint-lsp ◄────────── UI-independent: language servers (JSON-RPC over stdio, document sync)
 ├─ glint-github ◄─────── UI-independent: a remote's repository, the Actions REST API, gh's token, job logs
 ├─ glint-l10n ◄───────── UI-independent: the interface's languages, Russian tables, plurals, command titles
 ├─ glint-tasks ◄──────── UI-independent: tasks as folders (task.json, older task.md), the next number, the live copy
 ├─ glint-youtrack ◄───── UI-independent: YouTrack's REST API, read only: addresses, issues, files, a stand-in server
 ├─ glint-link ◄───────── UI-independent: a Glint as a host for another, pairing by code, the TLS link
 ├─ glint-theme ───────── design tokens (owned by the lead; read-only for everyone else)
 └─ glint-platform ◄───── no dependencies: the three systems' conventions as a value, starting programs
```

The UI crates are `glint-agent-ui`, `glint-app`, `glint-base`, `glint-editor`, `glint-extensions-ui`, `glint-git-ui`, `glint-kit`, `glint-pickers`, `glint-previews`, `glint-project-host`, `glint-shot`, `glint-tabs`, `glint-terminal`, `glint-theme`,
`glint-tools`, `glint-ui`, `glint-work` and `glint-work-ui`: the only crates that may depend on gpui-kit, and through it on GPUI.

**UI-independent crates** (every other crate under `crates/`; this is the one list, AGENTS.md
points here): `glint-agent`, `glint-extension-host`, `glint-extensions`, `glint-github`,
`glint-l10n`, `glint-link`, `glint-lint`, `glint-lsp`, `glint-media`, `glint-perf-macros`,
`glint-platform`, `glint-project`, `glint-settings`, `glint-syntax`, `glint-tasks`, `glint-text`,
`glint-update`, `glint-video`, `glint-youtrack`.

Rules: a UI-independent crate never depends on gpui/gpui-kit. `deny.toml` enforces it: its
`gpui-kit` ban and the bans of the UI crates themselves let in only the UI crates above
(`wrappers`), and `scripts/check.sh deny` fails on any other path to GPUI (`infra/ci/test_deny.py`
checks that this list is the crates outside `wrappers`). A new crate is UI-independent unless it is
added to both lists. No crate depends on tokio, directly or through a dependency (the same file's
`tokio` ban). UI crates never re-implement what a UI-independent crate already does. A
UI-independent crate says `#![warn(clippy::unwrap_used, clippy::expect_used)]` in its root (a new
one too): an `unwrap()` there would end the whole app for a file or a server the person did not
write. Tests may use both. The lints are in the root and not in `Cargo.toml`, because cargo does not
let a crate add its own to `[lints] workspace = true`. Everything a user can do is a **command with
a stable id**; every behavior knob is a **settings key**. That is what makes JSON configurability
real.

### Modules inside a crate

The top-level modules of a crate depend on each other in one direction, as the crates do: a module
that another one uses never uses it back, not even through a third. A crate can only be split where
its modules are not in a cycle, and a module in no cycle can be read and changed alone.

- **What two modules share goes below both**, into a module of its own (glint-agent's `mode`, `models`,
  `launch` and `effect` are what its backends and `session` share).
- **What a lower module has to tell a higher one is handed to it** as a function or an event; it does not
  name the higher module.
- glint-agent: shared types, then `acp` and `codex`, then `session`. glint-git-ui: `diff`, then `git`.
  glint-agent-ui: `agent`, then `changes`. glint-work-ui: what a task says (`gates`, `turn`, `next_step`…), then its views.
- glint-base: `config`, `persistence` and `notifications` at the bottom, then `project` and `windows`, then
  `actions` and `command_hub`, then `extensions`.
- glint-extensions-ui: what a list answered (`open_vsx`, `mcp_registry`, `extensions_store`), then `extensions_picker`.
  glint-pickers: `account` and `machines`, then `add_machine` and `machine_setup`, then `machine_parts`, then the
  pickers and the cards; none of these names another.
- glint-project-host: `blame` and `documents`, `language` and its picker, `markdown` and `problem_detail`, then
  `project_host`, then `extension_host`. glint-tabs: `main_chat`, `chats`, `items`, then `preview`.
  glint-work: `task_news`, `loops` and `youtrack`, then `host`, whose files name each other.
- glint-app: a window (`workspace`) is put together from the features, so no feature names it. A feature
  reaches the open windows through glint-base's `windows` (what it may ask of one is the trait
  `ProjectWindow`), a picker calls the function it was made with (`Workspace::taking`), and what follows a
  change is a function `app` gave glint-base (`config::Hooks` for the settings, `followers` for the language,
  the extensions, their store and the MCP sign-ins). A folder's documents, linters, formatters and language servers are
  its host's (glint-project-host), below the tabs (glint-tabs) and the window.
- **The window's state is grouped by area** (`workspace/state.rs`): `Workspace` itself keeps the project,
  the panes, the docks, the focus and the areas' structs, and a new field goes into the struct of its area.
  They are plain structs, not entities.

`python3 infra/ci/test_module_cycles.py` (part of `scripts/check.sh`) fails on a new cycle or one that
grew. `infra/ci/module_cycles.json` records those that are left in other crates, and they may only shrink.
`python3 infra/ci/module_cycles.py <crate>` shows the references that hold a cycle together. Code only
for tests does not count.

## Errors

UI-independent crates return a separate error enum for each area, such as
`manifest::Error` or `rpc::Error`. Derive `thiserror::Error`, keep the original
error with `#[source]` or `#[from]`, and carry the path or id involved. Callers
can match a variant without parsing its message.

An error that is cloned or compared keeps a source that is neither in
`glint_platform::error::Shared`. An error only the caller knows, such as a
keychain the app chose, is a `glint_platform::error::AnyError`. Both say the
same text as the error inside and give that error as their source.

In UI crates such as `glint-app` and `glint-tools`, use `anyhow::Result` and
`.context(...)` where useful. Format errors once per surface, with `{error}`: a
typed error's text already includes its source's, so `{error:#}` says it twice.
When a surface needs other words than the error's own, `glint_tools::errors::saying`
puts them on top and keeps the error under them. Preserve the text people see
unless it was wrong.

New library code never returns `Result<_, String>`. When migrating existing
code, lower the crate's count in `infra/ci/string_errors.json` in the same
change. The check counts explicit uses throughout each crate's `src/`,
including binaries and tests. New crates start at zero.

## Three systems: the platform is a value

Glint runs on macOS, Windows and Linux (x86-64 off macOS). Two kinds of difference
exist, and they are kept apart:

- **Conventions**: the default keymap, how a key is written (`⇧⌘P`, `Ctrl+Shift+P`),
  the window's buttons, where the application menu is, wording ("Reveal in Finder" /
  "Reveal in File Explorer" / "Open Containing Folder"), the layout of an installed
  copy. These branch on `glint_platform::Platform { Mac, Windows, Linux }`, a value.
  UI-independent code takes it as a parameter (`default_key(command, platform)`,
  `detect_editors_on(home, platform)`, `Layout::of(platform)`); UI code reads the app's
  platform, `glint_theme::platform(cx)`, which is the system GPUI reports unless
  `glint_theme::set_platform` pinned another one.
- **System APIs**: AppKit, the Recycle Bin, `taskkill`, a PTY's child. Only these are
  behind `cfg`, with a path for every system beside them.

Because a convention is a value, the Windows and Linux behaviour is unit-tested on any
machine, and `glint-shot` draws their title bars, menus and key labels on a Mac or on Linux
(scenes `win-*`, `linux-*`). Tests written with macOS keys pin `Platform::Mac`
(`glint_base::config::init_static` does; other crates' test setups call
`glint_theme::set_platform`), since GPUI's test platform reports the host system.

Properties of the machine are another matter and use `Platform::native()`: which shells
exist, the `terminal.integrated.*.{osx,linux,windows}` keys the app reads, fallback
fonts, where another editor keeps its files.

What each system gets:

| | macOS | Windows | Linux |
|---|---|---|---|
| Window buttons | the system's traffic lights | drawn by the title bar as `WindowControlArea`s (the system drags, snaps and maximizes) | drawn by the title bar; the window is client-decorated, its frame and resize edges come from glint-kit's `window_frame.rs` |
| Application menu | the system menu bar | ☰ at the left of the title bar (`Overlay::AppMenu`), the same tree (`menus(platform)`) | the same as Windows |
| Default keys | VS Code's macOS keymap | VS Code's Windows keymap | VS Code's Linux keymap |
| Config / state | `~/.config/glint`, `~/Library/Application Support/Glint` | `~/.config/glint`, `%LOCALAPPDATA%\Glint` | `$XDG_CONFIG_HOME/glint`, `~/.local/share/glint` |
| Trash | `/usr/bin/trash` | the Recycle Bin (`trash` crate) | the freedesktop.org Trash (`trash` crate) |
| Installed copy | `Glint.app` | `%LOCALAPPDATA%\Programs\Glint` (Inno Setup) | `~/.local/glint.app` (`install.sh`) |
| Video, HEIC/AVIF/RAW, dictation | system decoders and speech recognition | not yet: the tab offers the default app, no microphone | not yet, the same |

Starting a program goes through `glint_platform::command` (no console window on
Windows) and finding one through `glint_platform::find_executable` (`PATHEXT`).
Programs start one at a time, through `glint_platform::process::Spawn`
(`spawn_alone`, `output_alone`, `status_alone`; Clippy refuses `Command::spawn`,
`output` and `status`). On macOS the standard library marks a child's pipes
close-on-exec a moment after making them, and a program another thread starts in
between keeps them open: a `git` read to its end would wait as long as an agent CLI
or a shell that started at the same moment. A program a library starts (the
terminal's shell) starts inside `start_alone`.

A command for another machine (`glint_platform::remote`) is a `Spawn` of the system
`ssh -T -o BatchMode=yes` like any other program; `remote::Command` quotes the far side for that
machine's shell (POSIX, `cmd.exe`, PowerShell). Agents, git and the task file there all go through
it; nothing on the other machine runs Glint.

GPUI on the other systems, as far as the code relies on it: `cmd` in a binding is the
logo key off macOS, so PC bindings are spelled with `ctrl`; `cx.set_menus` only stores
menus off macOS; Windows hit-tests the title bar through `window_control_area` and needs
interactive children of the bar to `.occlude()`; a Linux window asks for
`WindowDecorations::Client` and may still be given a server-side title bar
(`window.window_decorations()`), in which case the bar draws no buttons; the headless
renderer exists on macOS and on Linux, not on Windows. The window-zoom patch covers client-decorated windows
(`vendor/README.md`).

## Crate contracts (what wave 2 relies on)

Each crate documents its final public API in crate-level rustdoc (`//!` in `lib.rs`) with a
short "how to use" example. Names below are guidance; behavior is required.

### glint-text
- `Buffer` over `ropey::Rope` (re-export `Rope`). **Byte offsets** everywhere; `Point { row,
  column }` with byte columns; conversions to char and UTF-16 columns (IME, LSP); display
  column with tab expansion + `unicode-width` (for vertical movement with a goal column).
- Line-ending detection/preservation, indentation detection (tabs/spaces + width),
  `version()` counter, dirty flag vs. saved version, cheap `snapshot()` for background work.
- Multi-selection model: `Selection { anchor, head, goal }`, a normalized set (sorted,
  merged) with a primary. All edit/move commands apply to every selection.
- Edits as change sets (sorted non-overlapping replacements against the old text). Applying
  returns tree-sitter-compatible edits: `start_byte, old_end_byte, new_end_byte,
  start_point, old_end_point, new_end_point` (points = row + byte column).
- Undo/redo with transactions: typing coalesces (~500 ms, same kind), selections restored.
- Commands (VS Code semantics): insert (auto-close pairs + skip closers, configurable),
  newline with auto-indent (and `{|}` split), backspace (pair-aware, indent-aware), delete,
  delete word left/right, delete to line start/end, indent/outdent, toggle line comment
  (token passed in), move lines up/down, duplicate lines, delete lines; movement by
  char/word/document and to the ends of a line with extend variants, smart Home; select
  all/line; add cursor above/below; select next occurrence (⌘D), select all occurrences;
  collapse; copy/cut/paste incl. multi-cursor distribution and whole-line cut/copy on empty
  selection. Up, down and by a page go over the rows on the screen: glint-editor does those.
- Find: literal/regex, case-sensitive, whole-word → ranges; replace one/all.
- Bracket matching by scan (bounded), word-at-offset.
- Must handle a 100 MB file: load < 1 s, single-char edit O(log n). Property tests for
  change-set mapping, undo/redo round trips, selection normalization.

### glint-syntax
- Language registry: id (VS Code ids: `rust`, `typescript`, `typescriptreact`, `javascript`,
  `python`, `go`, `c`, `cpp`, `json`, `jsonc`, `toml`, `yaml`, `markdown`, `html`, `css`,
  `shellscript`, `lua`), display name, extensions/filenames, grammar, highlight (+injection)
  queries, comment tokens, bracket and auto-pair sets. `detect(path) -> Option<LanguageId>`.
- Extension grammars live in `glint_syntax::textmate`. Each pack supplies a private set of
  JSON sources, shared by all documents. The document records edits on the foreground
  thread. A worker tokenizes changed lines and any lines whose input state changed.
  Until it answers, a changed line is painted with the colors around the edit, moved with the
  text: no pattern ever runs on the foreground thread.
  The result uses the same byte ranges and `HighlightKind` values as a built-in tree.
- Per-buffer syntax state: full parse; `edit(&[TextEdit])` + incremental reparse from a rope
  (no full-text copies); tree is `Send + Clone` so parsing can move to a background thread.
- `highlights(rope, byte_range) -> Vec<HighlightSpan { range, kind }>`: sorted,
  non-overlapping, innermost capture wins. `HighlightKind` variants mirror the fields of
  `glint_theme::SyntaxColors` 1:1 (Text, Comment, DocComment, Keyword, Control, Function,
  Method, Macro, Type, BuiltinType, Constructor, Variable, VariableBuiltin, Parameter,
  Property, Constant, Number, Boolean, String, StringEscape, StringSpecial, Character,
  Operator, Punctuation, PunctuationBracket, Attribute, Namespace, Label, Tag, Link,
  Emphasis, Title).
- `outline(rope) -> Vec<Symbol { name, kind, range, depth }>` for the Structure island
  (at least rust, typescript/javascript, python, go).
- Structural helpers: matching bracket, expand/shrink selection by syntax node.
- Budgets: highlights for ~80 visible lines < 1 ms; incremental reparse after one keystroke
  in a 10k-line file < 2 ms (`#[perf]` tests, see "Measuring speed").

### glint-project
- Open a root; lazy `FileTree` (dirs first, natural case-insensitive order, respects
  `.gitignore`, hides `.git`, configurable excludes) with expand/collapse and a flattened
  `visible_rows()` list for a virtualized view; create/rename/delete entries.
- Background file index + fuzzy finder (nucleo-matcher): `query(text, limit)` → path, score,
  matched char indices (for highlighting); recency boost hook.
- Project text search (literal/regex, case, whole word, include/exclude globs) streaming
  results over a channel with cancellation.
- Watcher (notify, debounced) → typed project events.
- Git via CLI: discover repo, branch, ahead/behind, per-file status (porcelain v2 `-z`),
  HEAD/index text of a file, `diff_hunks(base, current)` with imara-diff (added / modified /
  deleted row ranges for the gutter), stage/unstage/commit, recent log.
- Git's and ssh's questions (an SSH key's passphrase, an HTTPS password, an unknown host)
  are asked in a Glint dialog, never in a terminal: the app passes `GIT_ASKPASS` /
  `SSH_ASKPASS` (with `SSH_ASKPASS_REQUIRE=force`) pointing at its own executable, which,
  started with `GLINT_ASKPASS_PORT` and `GLINT_ASKPASS_TOKEN`, is only a messenger to the
  running app over the loopback (`glint-base/src/askpass.rs`, dialog in
  `workspace/git_prompt.rs`).
- Everything blocking runs off the main thread; expose sync functions + threaded helpers.

### glint-link
One Glint lends its computer to another, with no SSH set up.
- `Host` listens on `glint.host.port` (47107) on std threads. One port takes three things, told
  apart by the first bytes: a TLS 1.3 handshake (0x16), `GLINT-PAIR/1` and `GLINT-STOP/1`.
- `pairing`: a 6-digit code, 10 minutes, once, 3 wrong tries. SPAKE2 (`spake2`) on the code;
  both sides' Ed25519 keys and names go across sealed with ChaCha20-Poly1305 under the agreed
  key, so the code never travels.
- `tls`: rustls with RFC 7250 raw public keys on both sides; the client pins the host's key,
  the host takes only keys it paired with (`clients.json`). No certificates, no CA. A link is
  written and waited on by one thread; another only reads its socket, all the time.
- `wire`: frames (u32 length, kind byte) carrying JSON control messages and the bytes of a
  program's stdin, stdout and stderr; files are read, written and listed with the same calls
  `remote::Machine` makes over SSH.
- `program`: a program the host runs, for its connection or for a session (`sessions`). Its holder
  asks it for news and never waits for it, so Stop, Disconnect and a lost link end it whatever it
  does, with what it started.
- `client`: a link that says nothing for 15 seconds is lost (each side sends a word every 5). What was
  written and not taken yet is sent again on the next one. A chat asks the helper to say so
  (`glint_platform::remote::LinkNote`, a line of its own on stdout): away, on again, how much of the
  chat's words the machine has, and up to which byte its output came.
- `find`: mDNS (`mdns-sd`, `_glint._tcp`) and `tailscale status --json`; `locate` tries the last
  addresses, then both.
- `cli`: `glint --link-exec …` behaves like `ssh`: one request, the program's exit code, 255
  unreachable, 254 versions differ. `glint-platform`'s `Carrier::Link` runs it, so glint-platform
  stays free of dependencies.
- Depends on `glint-platform`, rustls/ring, spake2, mdns-sd; no GPUI, no tokio.

### glint-tasks
Tasks live in `<project>/<glint.work.folder>/NNN-slug/`. The main checkout holds each `task.json`
and its Markdown documents. The format for agents is in `.glint/tasks/README.md`.
- `json` reads and updates a document under a per-task lock, preserves unknown
  fields and backs up changes. The CLI and the app use the same writer.
- `format` reads the earlier `task.md` format. `Index` selects its live copy for
  editing and conversion. Tasks on another machine stay there until brought back.
- `next_number` adds one to the largest task directory number in the main checkout.
  `glint.work.alsoNumbered` lists folders for Import Specs only.
- The runner records a new worktree's branch and start commit. Merge observations
  never advance a stage. A person or an agent chooses the stage.
- `Links` combines the chats, positions and review rounds in JSON documents with
  the machine's records for remaining Markdown tasks.
- `Place::Machine`, `MachineCopy`, `MachineSource`: a task whose worktree is on another machine is
  read from the app's mirror of it (`<data>/machines/projects/...`); the app hands the mirror over
  as a `MachineSource` closure, which `Index::load` calls off the UI thread. A machine copy wins
  over the branch here.
- A `task.json` task has one record, here. On another machine the agent has a copy of its folder in
  the clone's `.glint`, where `glint task` makes each change and adds it to a journal (`guest`). An
  exchange brings the documents and the journal here, makes each entry once by its number, and
  writes the record back (glint-pickers, `machines::copies`). It runs before a message to the
  task's chat, after a turn, and every 30 seconds while the machine answers.
- Depends on `glint-project` (git) and `glint-platform`; no GPUI, no tokio, no file watching
  (the app wires `glint-project`'s watcher to `Index::refresh`).

### glint-settings
- Files (JSON with comments + trailing commas): user `~/.config/glint/settings.json`,
  `keymap.json`, `themes/*.json`; project `.glint/settings.json`. Layering: defaults < user <
  project < language blocks (`"[rust]": {…}`). Keep last good values on parse errors and
  report errors with line/column.
- Setting keys follow VS Code names wherever an equivalent exists (`editor.fontFamily`,
  `editor.fontSize`, `editor.lineHeight`, `editor.tabSize`, `editor.insertSpaces`,
  `editor.cursorStyle`, `editor.cursorBlinking`, `editor.cursorSmoothCaretAnimation`,
  `editor.formatOnSave`, `editor.rulers`, `editor.wordWrap`, `editor.renderWhitespace`,
  `editor.autoClosingBrackets`, `files.autoSave`, `files.exclude`,
  `files.trimTrailingWhitespace`, `files.insertFinalNewline`, `workbench.colorTheme`, …);
  Glint-only keys use the `glint.` prefix (`glint.layout.left`, `glint.layout.bottom`,
  `glint.layout.right`, …). Typed access + JSON Schema generation (schemars) for completion,
  validation and the generated settings UI. Hot reload: watch files, emit changed keys.
- Command registry: stable ids — **reuse VS Code command ids** where an equivalent exists
  (`workbench.action.quickOpen`, `workbench.action.showCommands`,
  `editor.action.commentLine`, `cursorDown`, …) so VS Code keybindings import directly; title,
  category, default macOS keybinding.
- `keymap.json` in VS Code format (`key`, `command`, `when`, `args`, `-command` removal).
  `when` clause parser (`&&`, `||`, `!`, `==`, `!=`, parentheses; the app hands the clauses to
  GPUI, which evaluates them; context keys like `editorTextFocus`, `terminalFocus`, `filesExplorerFocus`, `inputFocus`, `editorLangId`).
  Presets: `vscode` (default), `jetbrains`, `sublime`, `zed`, `fleet` (the shortcut table in
  `docs/design/fleet-ux-spec.md` §2.5) (vim later).
- Importers (read-only, local, no network): detect installed editors (VS Code, Cursor,
  Windsurf, VSCodium, Zed, JetBrains IDEs, Sublime Text) and plan an import of keybindings
  and settings into Glint → `ImportPlan { applied, unmapped, conflicts }`; nothing is written
  until `apply(plan)` is called.

### glint-terminal
- Model: alacritty `Term` + PTY (`tty::new` **on the main thread**) + event loop; login shell
  with `TERM=xterm-256color`, `COLORTERM=truecolor`; resize; scrollback; selection; title.
  Hide alacritty types behind local types (future backend swap). Display-only constructor
  that is fed bytes (tests, screenshots).
- `TerminalView` (GPUI entity): focus, keys → escape sequences (xterm table), text/IME via
  input handler, paste (bracketed), copy, mouse selection, wheel scrollback, custom Element
  painting cell runs with `shape_line` + merged background quads, block/beam cursor, theme
  ANSI colors from `glint_theme::Theme::terminal`.

### glint-kit
- shadcn's components (style `base-nova`), whole and one to one, a file for each, named as in
  shadcn's registry. A component that shadcn adds and the kit does not have yet goes to
  `shadcn/to_come.txt`. 1 rem is 14 px. Focus, keys and text input are gpui-base's
  (`gpui_kit::base`).
- It knows nothing of Glint: no command, setting or word of the interface. It takes its colors from
  `glint_theme::Theme::shadcn`, and may depend on glint-theme and glint-l10n only.
- shadcn's own files are in `shadcn/registry/`, and what a browser measures of them in
  `shadcn/nova.json` (`shadcn/measure.cjs` writes it). `tests/shadcn.rs` compares every component with
  them; what GPUI cannot do is in `shadcn/exceptions.txt`, each with its reason.
- A field is `Input` or `Textarea` over the caller's `gpui_kit::base::input` state. Its own menu says
  what the program tells it to (`set_field_words`); on its own it speaks English.
- `glint_kit::init(cx)`, after the theme is set and before a window opens, gives gpui-base the theme
  for what it draws itself (text, fields, bars) and keeps it in step (`base_theme.rs`), and gives every
  window its rem, font and ground, and on Linux its frame (`root.rs`, `window_frame.rs`).
- `cargo run -p glint-kit --example gallery` shows the original beside the kit's.

### glint-ui
- `glint_ui::init(cx)`: makes the kit ready, and binds the picker's keys.
- Components (all styled from `glint_theme`): `Island` (rounded panel: header with tabs and
  "+", body, focused state), island tab pill (icon, title, dirty dot, close on hover,
  focused outline), icon buttons with toggled state, title-bar layout (traffic-light space,
  left/center/right slots), bottom info bar (breadcrumbs + items), `TreeRow` (indent,
  chevron, icon, label, git status), file icons by extension, symbol kind badges, `Kbd`,
  ⌘K popup shell (`Picker` with mode tabs, input, virtualized list, preview slot, footer
  hints; generic over a delegate trait), empty states, segmented control.
- `markdown::{view, view_of}`: every Markdown view but those of the documents a person opens
  (the preview, an extension's page). Its pictures are links (`markdown::for_view` writes them
  so, `markdown::Growing` in a reply that is being written), and drawing it asks the network
  for nothing. `clippy.toml` forbids the kit's own constructors: a view that loads pictures
  says so where it is made, and brings an `image_source` with a rule for them, and
  `markdown::links_by_name` for the addresses that the kit's view forgets.
- A gallery example rendering every component (dark + light) to PNG.

### glint-extensions (Glint's own extensions)
- No GPUI and no `glint-lsp`, `glint-syntax` or `glint-settings`: the app gives it what
  it needs as values — the extensions folder (`<data>/extensions`, from
  `glint_settings::paths::data_dir()`), this Glint's version and the languages it
  detects (`glint::Host`), the system (`glint::System`), the download sources.
- `glint::Manifest::read(dir, host)`: `glint-extension.json` version 1, checked; every mistake a
  `ReadError::Invalid { line, column, message }`; a manifest for a newer Glint refused by its
  `glint` range first. `Manifest::code_info` gives an extension with code as the value
  `glint-extension-host` takes; installing one checks its component.
- `glint::download`: `resolve`, `fetch` (HTTPS only; a pinned version for a system,
  checked against the manifest's `integrity` or `sha256`, unpacked through a
  `.download-*` folder with no path or link out of it), `fetched`, `prune`.
- `glint::installed`: `list` (in install order; a broken extension listed with why, never an error
  for the whole list), `install_archive` (the store's way in), `link_folder`, `uninstall`, `tidy`
  (at start). `installed.json` is the record.
- `glint::permissions::sentences`: what an extension may do, written from its manifest, each with an
  identity (an update's are compared with the installed version's).
- `Manifest::parse` reads the descriptors of `contributes.grammars` without touching the
  filesystem. `Manifest::read` checks and loads the bounded files. `glint-base` connects those
  sources to `glint-syntax`. `store::languages` matches eligible signed first-party extensions
  for a file. The folder host applies user settings and trust before requesting an install.
- `sources::glint_extensions` gives Glint extensions' themes, icon themes and snippets the
  shape of a VS Code extension's, so the app's readers serve both.
- Blocking: everything here reads files or the network; the app calls it off the UI
  thread.

### glint-extension-host (code in extensions)
- No GPUI, no tokio. wasmtime on its Pulley interpreter, so no native code is made or run; the
  WIT world is `wit/v<version>/extension.wit`, and a released version never changes. 0.2 is 0.1 with
  `draw`. A component of either runs. A panel on 0.2 also exports `update-panel` from the separate
  world `wit/panels/panel.wit`. Only a manifest declaring a panel requires that export.
- `Host::with_options`, and `Host::extension` for each extension: a thread of its own, which starts
  at its first call and starts afresh after a stop. A call returns a `Reply`; waiting for it blocks,
  so the UI thread never does.
- `Services` is what Glint does for an extension, implemented by the app
  (`glint_project_host::extension_host`). The host checks permissions before it asks, and that a command
  edits only what it was given or read; the app checks what only it knows, such as a document that
  changed since the extension read it. A file read from the disk has the disk's offsets: the host
  gives the app that text with the edits, and the app finds the places in the editor's.
- `HostOptions::cache` is `<data>/compiled-extensions`, a folder only Glint writes: what is in it
  runs unchecked, so nothing from an archive may get there. Checking a component on install compiles
  it, and keeps the result there (`Host::check_and_keep`), so its first call does not compile again.
- The app's side is one global, `glint_project_host::extension_host`: `sync` follows the installed
  extensions, `hooks` gives `glint-lsp` its `Hooks`, `run_command` queues the commands of one
  extension. Questions go to the window the command was run in
  (`workspace/extension_code.rs`). `draw` has an extension draw a file, on a thread that may wait.
- Which view a file opens in is `glint_project_host::file_views`, by the extensions that are on and
  `workbench.editorAssociations`. The tab is `glint_tabs::items::extension_view`, over the file's
  `Document`; it draws the SVG itself (`items/drawing.rs`), since GPUI's renderer takes no fonts for
  one picture. Its toolbar, zoom and Copy are the image viewer's (`items/viewer.rs`). The window
  changes one tab for the other, and offers the extension, in `workspace/file_views.rs`.
- A panel is an optional command and tool tab. `workspace/extension_panels` keeps a session per
  installed panel and projects the eligible windows' live chats and Work snapshots after a grant.
  `glint_extensions::glint::panel` checks the returned view without GPUI. The `extension_panel`
  fuzz target exercises the same checks. `glint_base::panel` owns the bounded queue and local state.
  `glint_tabs::items::extension_panel` draws it with Glint Kit. Guest code gets a fresh instance
  per update and no way to send a reply. The native controls and `glint_agent_ui::agent::panel`
  resolve the current request by its ticket. The host checks access again before delivery.
- Its test components are committed; `scripts/build-extension-fixtures.sh` rebuilds them.

### glint-lsp (servers from extensions)
- `catalog::Catalog` is a value: Glint's own servers (`Catalog::glint()`) and the
  extensions' (`Catalog::with_extensions`, filled by the app from `glint-extensions`; this
  crate does not depend on it). `catalog::locate` finds a program in this order (setting,
  the project's own, the extension's download, `PATH`) and says
  `Missing::Download` when a download must come first.
- `Manager::set_hooks`: a server that lists `hooks` asks this trait on its own thread for its
  command, options and settings (the app answers with `glint-extension-host`, which this crate
  does not depend on).
- `Manager::set_catalog`, `Manager::set_fetcher` (the app's `Fetcher` downloads with
  `glint-extensions`), `Manager::retry_download`: a server waits for its download on its
  own thread, reports it as progress, and a failure as `ServerState::Unavailable` with
  what helps (`Remedy`).

### Chats that start chats

Three crates, each with one part:

- `glint_agent::children`, without GPUI: `server` (an MCP server on the loopback; a connection is
  known by the token Glint gave one chat, and answers go back out of order), `tools` (the tools,
  their arguments, `list` and `instructions` for a `Policy`), `access` (the modes of every agent
  on one scale, and the widest mode a started chat may have), `letters` (what Glint writes from one
  chat to another, and reading it back), `family` (who started whom and what the parent has not
  heard; the record on disk).
- `glint_agent_ui::agent::children`: the app's registry of families and open chats, what each tool
  does (`called`), when a parent is told (`hear`), the cards. A started chat has no tab, so the
  registry holds the only strong handle (`is_held`, `let_go`): whoever closes a chat for good calls
  `let_go`.
- `glint_app::child_chats`: `Glint --mcp-chats`, the program agents run, which only carries lines;
  the window a started chat is made in; the settings and the file.

Rules others build on:

- **One function gives the policy** (`children::policy`): how many of a chat's chats may work at a
  time and how many levels it may start. `tools::list` and `tools::instructions` take it. Nothing
  else assumes 4 or 1.
- **A result is told once.** It leaves the family's news when it is given away: in a message to the
  parent, as an answer to `wait_for_chats` or `read_chat`, or dropped by the person.
- **State is read after the update.** A chat looks at what its family should hear in
  `observe_self`, once whatever changed it is over, not inside that change.

### The project's main chat

A main chat is an ordinary `AgentView` whose family (above) is marked as a main one, so it has no
second way to start chats or to hear of them.

- `glint_agent::main_chat`, without GPUI: the role and the memory as an agent is told them (`Told`),
  the changes of `.glint/memory.md`, the record of which chat it is. `children::main_tools` are the
  five tools only it has, on the server of the chats an agent starts; `children::family` also keeps
  the tasks it made (`TaskStands`) and what it was told in the turn that runs (`given`), which is
  news again when that turn fails.
- `glint_agent_ui::agent::main_chat`: the chat's own part (its agents, what waits going with the person's
  message, Start Over).
- `glint_tabs::main_chat`: one a project. A project is its main checkout; the record is
  `<data dir>/main-chats/<project>.json`, and the module holds the chat, so no tab has to.
  `workspace::main_chat`: the tab, the commands, and Work's part: whose turn the tasks it made are.

What waits to be told is in the family's record alone (`child-chats.json`), under the id both
records share. A main chat's record that is lost is made again under that id (`main_chat::known`).

### Chats on a paired machine

An `AgentView` whose agent runs under another Glint, in a session of glint-link that outlives this one.

- `glint_agent::remote_chat`, without GPUI: the record of such a chat (`<data>/machine-chats/<id>.json`
  and `.jsonl`). Each line holds what changed and the byte of the agent's output it goes up to, and the
  session is taken up again from that byte, so a reply is never repeated or cut.
- `glint_project::git::remote_work`: what is in the worktree there, uncommitted files too, brought here as
  commits under `refs/glint/chats/`. The bar, Review and Merge then read this repository.
- `glint_agent_ui::agent`: `paired` (the machines as a chat sees them, and the trait `Machines` for what
  only the app can do), `machine_chat` (picking one, starting there), `machine_kept` (taking a chat up,
  the machine away, its place given back), `machine_work` (its work), `places` (how many agents run on a
  machine, tasks' and chats' together: whoever counts asks it).
- `glint_app::machine_chats` answers `Machines`, keeps the chats as Glint quits, and ends sessions there
  that no chat needs.

## How agents work in this repository (parallel waves)

- Each agent **owns exactly one crate directory** and edits only files inside it. Read
  anything; write nowhere else. Never edit `glint-theme`, the root `Cargo.toml`,
  `Cargo.lock` by hand, or another crate. Need a token or API from someone else? Work around
  it locally and report it.
- Dependencies: use `dep.workspace = true` for anything in `[workspace.dependencies]`. If you
  truly need a new crate, add it to *your* crate's `Cargo.toml` with an exact version.
- Build only your crate: `cargo build -p <crate>`, `cargo nextest run -p <crate>` (nextest runs each
  test in a process of its own, and Glint's tests need that: `cargo test` would run a crate's
  integration tests in one process), `cargo clippy -p <crate> --all-targets`,
  `cargo fmt -p <crate>`. One file's tests: `cargo nextest run -p <crate> -E 'test(/^<file>::/)'`.
- A crate's integration tests are one program: `tests/main.rs` declares each file in `tests/` as a
  module (`autotests = false`, one `[[test]]` named `tests`). A new test file gets a `mod <file>;`
  line there; `infra/ci/test_test_layout.py`, run by `scripts/check.sh` and CI, fails without it.
  Helpers shared by several files are declared once in `tests/main.rs`, and the files
  `use crate::common;`. **Never** `--workspace`, `cargo clean`, `cargo update`. Other agents share
  `target/`; "Blocking waiting for file lock" is normal — wait.
- Done means: builds, tests pass, clippy clean (or justified allows), no `unwrap()`/panics on
  user-reachable paths, public API documented, and for UI crates screenshots inspected.
- Licensing: Zed's editor crates (`editor`, `text`, `rope`, `language`, `terminal_view`,
  `git`, `workspace`, `ui`, …) are **GPL** — read for ideas only, never copy. GPUI,
  gpui-component (not in the build), gpui-base (Apache-2.0), alacritty (Apache-2.0), Helix (MPL-2.0, ideas only)
  may be studied; adapt Apache-2.0 code with attribution in a comment.

## Random tests

A structure built in layers (the display map over the buffer) or driven by events that can come in
any order (an agent's lines, the person's clicks, the disk, a language server) gets a random test
against a plain model of the same behavior. The test plays a random sequence of steps on the code
and on the model and compares them after every step: a `Vec`, a `String`, a list of entries that
says in a few lines what the code is for.

- **Name** it `random_…`, so the full check finds it.
- **Seeds.** Code that runs on GPUI's scheduler uses `#[gpui::test(iterations = 20)]` (or
  `gpui_kit::test`) and takes its numbers from the scheduler's seed:
  `glint_platform::seeds::Rng::new(cx.executor().rng().random::<u64>())`, so one seed orders
  both the tasks and the steps. `seeds::run` inside such a test would play every seed once for
  each of the scheduler's: 10,000 in the full check, not 100. Code with no tasks (glint-text,
  glint-agent's `Thread`, glint-lsp) uses
  `glint_platform::seeds::run(package, test, DEFAULT_ITERATIONS, |rng| …)`; a crate that does
  not depend on glint-platform includes the file by its path.
- **Replay.** A failure prints its seed. `SEED=<seed> cargo test -p <crate> <test>` plays
  the seeds from that one on, the first being the one that failed; add `ITERATIONS=1` for that
  one alone. Put the steps the test took into its assertion message (a log of the steps), so a
  failure reads without a debugger.
- **Counts.** A random test runs 20 seeds in every test run (`scripts/check.sh --changed`,
  CI). The full `scripts/check.sh` runs the `random_` tests again with `ITERATIONS=100`.
  `ITERATIONS` multiplies every `#[gpui::test]` in a run, so set it only with a filter that
  picks the random tests.
- **Waits.** A step that crosses a thread or a process (a stand-in CLI, a stand-in server)
  waits for its event before the next step, never for a pause; hold the other side at a gate
  (`glint_agent::fake::Step::Wait`, `glint_lsp::fake::Held`) so the seed, not the machine,
  decides the order.
- **A bug it finds** is fixed in a commit of its own whose message names the test and the
  seed.

## Fuzzing

What someone else writes and Glint reads (extension archives and manifests, the store's index,
pasted settings and keymaps, a language server's output, the other machine of a link, the update
feed) is fed broken bytes by libFuzzer. A target only has to return: a panic, an input that takes
over a second or a single allocation over 256 MB is a finding. The second is the wall clock's, so
`fuzz/run.sh` runs such an input again alone: in time there, it was the machine that stalled, and
the target goes on for the rest of its time.

- **Where.** `fuzz/` is a workspace of its own on a pinned nightly: a line per target in
  `fuzz_targets/`, hand-written `seeds/` and the inputs that once broke something in
  `regressions/`. The body of a target is in the crate that owns the format, `src/fuzzing.rs`,
  built for tests and with the feature `fuzzing` only.
- **Run one:** `fuzz/run.sh <target> [seconds]`, with cargo-fuzz installed
  (`cargo install cargo-fuzz --version 0.13.2 --locked`). `scripts/check.sh fuzz` builds them all
  and runs none. They build with a copy of the repository's `Cargo.lock`, so they test the versions
  Glint ships.
- **A finding** is written to `fuzz/artifacts/<target>/`. Copy it to `fuzz/regressions/<target>/`
  under a name that says what is wrong with it: the owning crate's test
  `fuzz_regressions_do_not_panic` replays it with no nightly. Then write a test that states what
  the code should do and fix the crate.
- **A new format** from outside gets a target: a body, a line in `fuzz/Cargo.toml`, seeds, one kept
  input and a `replay` in the crate's test. `infra/ci/test_fuzz.py` says what is missing.
- **Not in CI.** A run finds more the longer it goes, so the targets are run by hand, after a change
  to a parser above all.

## GPUI facts that save hours

- Each UI crate forwards `test-support` to GPUI Kit and its UI dependencies. A dev-dependency on
  itself enables the feature for tests and examples. Keep helpers that need GPUI's test platform
  behind `#[cfg(any(test, feature = "test-support"))]`. The release check builds Glint separately so
  dev-dependencies cannot enable the feature. Run screenshots with
  `cargo run -p glint-shot -- <dir>`.

- Sources of the exact versions we build against (read these, not the internet):
  `vendor/gpui-pre/` (gpui-pre 0.3.16 with Glint's patches; Cargo does not unpack a patched
  crate, so for its `examples/` download it: `curl -L
  https://static.crates.io/crates/gpui-pre/gpui-pre-0.3.16.crate | tar xz`),
  `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/` has
  `gpui-base-0.13.0/` (its `input/` module is a full code-editor
  implementation on this GPUI version — the best reference for Element/IME/scroll patterns),
  `gpui-pre-macos-0.3.16/`, `alacritty_terminal-0.26.0/`.
- A custom `Element` gets `IntoElement` from GPUI's blanket impl: do not write one.
- A window opens on a later turn of the event loop: `gpui_kit::open_window` returns a
  `Task` (dropping it cancels the window) and wants a `'static` builder. In the app, await
  it in a spawned task (see `glint_app::app::open_target`). In tests and headless renders,
  open at once with `glint_ui::testing::open_window` / `open_headless_window`, or wait for
  the app's task with `glint_ui::testing::finish`.
- GPUI derive macros (`IntoElement`, `Action`, …) emit `gpui::` paths: add
  `extern crate gpui_kit as gpui;` at the crate root when you use them.
- Custom `Element`: `request_layout / prepaint / paint` with `id`, `source_location`,
  `inspector_id` params; text via `window.text_system().shape_line(text, size, &runs, None)`
  then `ShapedLine::paint(...)`; IME via `EntityInputHandler` + `ElementInputHandler`.
- Re-rendering: every `cx.notify()` rebuilds that view's element tree — keep hot state
  (caret blink, scroll, hover) in small entities; shape only visible lines.
- Headless screenshots (no window, no Screen Recording permission): see
  `crates/glint-shot/src/main.rs` — `HeadlessAppContext::with_platform(
  current_platform(true).text_system(), Arc::new(Assets), current_headless_renderer)`,
  `window.render_frame(cx)` (needs `use gpui_kit::test::TestWindowExt`), then
  `cx.capture_screenshot(handle)`. Must run on the main thread → write a `[[bin]]` or an
  example, not a `#[test]`. Output is 2× scale. Set `theme.motion.animations = false`
  before capturing. Save PNGs in a scratch folder outside the repository
  and look at them (Read the PNG) — judge them against `docs/design/mockups/*.dc.html`.
  On Linux the renderer draws through Vulkan. A machine with no graphics card, a cloud one too,
  needs Mesa's software driver: `mesa-vulkan-drivers` on Debian and Ubuntu, about a second a scene.

## Measuring speed

Speed is measured apart from the tests, the way Zed does it: a test never holds code to a time
budget, because on a busy machine a budget fails with nothing slower behind it. A path that has to
be fast gets a `#[perf]` test. The one exception is a check that a stop, a drop or a timeout does
not wait: its bound is many times what the code takes, and the event it guards takes no time on the
CPU to wait for.

- **Mark.** `#[glint_perf_macros::perf]` in place of `#[test]` (a dev-dependency,
  `glint-perf-macros.workspace = true`). Above `#[gpui_kit::test]` it goes first, as
  `#[glint_perf_macros::perf(iterations = 1)]`: the window is the test's own. The budget goes in the
  doc comment ("Budget (`cargo perf-test`): under 1 s."). The test checks what the code does, with
  no clock: `cargo test` runs it once and it never fails for speed. `critical`, `important`, `iffy`
  and `fluff` set how much its number matters (the default is `average`); `iterations = n` fixes how
  many times one process runs it.
- **Run.** `cargo perf-test -p <crate>` (hyperfine on the PATH) builds the crate's tests with
  the `release-fast` profile and `--cfg perf_enabled`, and runs each test binary through
  `tooling/perf`, Zed's runner (Apache-2.0, out of the workspace as `tooling/lints` is). In
  that build the body of a `#[perf]` test runs in a loop as many times as the runner asks, and
  hyperfine times the process. It prints a Markdown table for each test binary: test, mean and
  ± of one iteration in ms, the iterations a process ran, importance. The runner finds how many
  iterations a test needs and times processes of that many and of twice as many: one iteration
  is the difference, so the process's start and setup made once a process (a `OnceLock` or a
  `thread_local!`, as glint-text's, glint-syntax's and glint-project's tests do) drop out. A
  test with `iterations = 1` (every GPUI test) cannot run twice in a process: its number is the
  whole process, its window and setup included, so it repeats the timed part enough to make
  the rest small (200 frames when `cfg!(perf_enabled)`, a few in `cargo test`) and its doc
  comment says what the number holds. Where a budget is relative ("twice the Markdown
  preview"), the test it is read against is a `#[perf]` test of its own, beside it in the
  table.
- **Compare.** `cargo perf-test -p <crate> -- --json=<name>` saves the run in `.perf-runs/`
  (git-ignored); `cargo perf-compare <new> <old>` prints each test both runs have, the worst
  slowdown first, a change of 10% or more marked ⚠ and a slowdown of 25% or more in bold, then
  the change per importance.
- **Not in CI.** GitHub's shared machines vary more than the changes a comparison looks for, so the
  two runs of a comparison are made on one machine, and no build fails for speed.

What the code is held to:

| Path | Budget | `#[perf]` test |
|---|---|---|
| Open a 100 MB file | under 1 s | `glint-text` `large_file::opening_a_100_mb_file` |
| One-character edit in it | under 50 µs | `glint-text` `large_file::a_one_character_edit_in_a_100_mb_file` |
| Highlights for ~80 visible lines | under 1 ms | `glint-syntax` `budgets::highlights_of_80_visible_lines` |
| Reparse after a keystroke, 10k lines | under 2 ms | `glint-syntax` `budgets::reparse_after_a_keystroke` |
| An edit through the display layers, 1M lines | under 2 ms | `glint-editor` `display_layers_edit::display_layers_edit` |
| Fuzzy-find in a 100,000-file tree | under 50 ms a query | `glint-project` `fuzzy::tests::query_timing_100k_paths` |
| A frame of a 100 KB changelog | twice the Markdown preview's, 20 ms at least | `glint-app` `workspace::a_long_changelog_draws_fast` |
| A frame of an opened one-line 200 KB message | (opened − folded) ≤ plain text's ×3 + 2 ms | `glint-agent-ui` `long_messages::an_open_message_of_one_long_line_draws_about_as_fast_as_plain_text`, `a_folded_message_of_one_long_line_draws`, `one_long_line_drawn_plainly` |

### Where time goes in the real app

The tests above measure one path at a time. To see what makes a running Glint slow:

- **Record.** Run **Help: Record Performance** (`glint.perf.record`): for 60 s every frame
  over 16 ms is written to `<data>/perf/<time>.log` (`<data>` is `~/Library/Application
  Support/Glint` on macOS, `~/.local/share/glint` on Linux, `%LOCALAPPDATA%\Glint` on
  Windows), and a notification gives the file when it stops. `GLINT_TIMING=1` records for
  the whole run instead and prints the file's path. Nothing is sent anywhere.
- **Read.** A slow frame is one line, `00:12.345 frame 31.0 ms = render … + layout … +
  prepaint … + paint …`, and under it the tabs that took time in it by their view's type
  (`ChatView 28.4 ms: render and layout …, paint …`). A tab is a cached view, so GPUI runs
  its render in the frame's prepaint: a slow tab shows as a long prepaint. Each minute a
  line starting `==` counts the frames drawn, the programs started through
  `glint_platform::process::Spawn` by name (`git 120, claude 2`), and below it each place
  that spawned a main-thread task which ran over 8 ms at once, with how often and the
  longest (GPUI's `profiler` feature times them; glint-app turns it on).
  `crate::perf_log` writes the file on a thread of its own; while nothing records, its
  wrappers are not built.
- **Symbolize.** A release keeps its debug info apart, as a release asset:
  `Glint-<version>-macos-universal-symbols.tar.gz` (`Glint.dSYM`),
  `…-windows-x86_64-symbols.tar.gz` (`Glint.pdb`) and `…-linux-x86_64-symbols.tar.gz`
  (`glint.debug`). The app does not carry them. On a Mac, unpack the dSYM anywhere
  Spotlight indexes (Spotlight finds it by the binary's UUID), then `sample Glint 10 -file
  glint.sample` names functions and lines; for one address, `atos -o
  Glint.dSYM/Contents/Resources/DWARF/Glint -arch arm64 -l <load address> <address>`. On
  Linux, put `glint.debug` next to `bin/glint` (the executable names it by its debug link)
  and `perf report` or `gdb` read it. On Windows, point the profiler's symbol path at the
  folder with `Glint.pdb`.

## Wave 2 and 3: integration contract

Wave 2 builds three things in parallel; wave 3 joins them in `glint-app`.

- **glint-editor** (wave 2) — the code editor: a shared `Document` entity (buffer, syntax, language,
  path, disk state, git base + diff hunks, diagnostics) and an `Editor` view with a custom Element.
  Depends on glint-platform, glint-text, glint-syntax, glint-theme, glint-ui (never on
  glint-app/tools/settings). Options come in as a plain `EditorOptions` struct. Its display is a
  stack of five layers in `display_map`, from the buffer up: inlays (`Editor::replace_inlays`, per
  owner kind), folds, soft wrap, line-end notes (`Editor::set_line_annotations`) and blocks
  (`Editor::insert_block`). Each layer follows an edit through the buffer's `ChangeSet`;
  `DisplayMap::apply_edit` says which display rows changed. Caret motion works on the rows under the
  blocks, so it never stops in a block or an inlay. Features that draw among the code (inlay hints,
  blame, inline diagnostics, comments) go through these layers, not their own offsets in
  `layout.rs`.
- **glint-tools** (wave 2) — tool views hosted in islands: Files, Search, Structure, Problems, Actions,
  Welcome, Onboarding (first-run import), Settings UI. Each tool
  is a GPUI entity (`Render + Focusable + EventEmitter<…>`) built from explicit inputs
  (project handles, settings store); it never reaches into other tools or the editor.
- **glint-git-ui** — the Git tool (Changes, History, the commit message and who writes it), one
  commit (`git::commit`), and the diff (`diff::DiffView`, read-only) with review comments and
  findings on its lines. It stands on glint-tools, which may not name it.
- **glint-agent-ui** — a chat (`agent::AgentView`) over glint-agent's `Session`, with its queue,
  usage, worktree, pull request, checks and the chats it started; past chats; the project's main
  chat; and Changes (a branch against the one it left, `Repository::compare`). A chat on a paired
  machine asks that machine through the trait `agent::paired::Machines`, which glint-app answers. It stands on
  glint-git-ui, for the diff, and on glint-tools; neither may name it.
- **glint-work-ui** — the Work tool and the task panel over a `Snapshot` the host reads: the list,
  the board, New Task, the Overview and its gates. The views say what the person asked for
  (`WorkEvent`) and write nothing; what the host then does to the files is in `disk`, off the main
  thread. `places` says which machine Auto takes and why a machine cannot take a task: whatever
  lists machines asks it. It stands on glint-agent-ui, for the chats' rows, and on glint-tools, for the shared
  controls; neither may name it.
- **glint-base** — what every part of the app stands on: the live settings (`config`), the saved
  state (`persistence`), notifications, actions and the registry of commands, the contract of a tab
  (`item::TabItem`) and of a tool, the open windows (`windows::ProjectWindow`), a folder's project,
  the agents' accounts (`accounts`), the GitHub account, the link to other machines, updates. It
  names no view of the window and no feature: what they must hear is handed to it (`config::Hooks`,
  `followers`). It stands on glint-work-ui, glint-agent-ui, glint-git-ui, glint-tools, glint-editor
  and glint-ui; none of them may name it.
- **glint-extensions-ui** — extensions as the app shows and uses them: the Extensions tool's list
  and search, Glint's store with its installs, reviews and updates, Open VSX and the MCP Registry,
  the MCP connectors and their form, the themes, snippets and developer tools extensions bring. It
  stands on glint-base; glint-pickers does not name it, nor it glint-pickers.
- **glint-pickers** — the palette (`popup`) and the pickers, delegates of glint-ui's picker. A
  picker calls the function it was made with. `machines`, the known machines and what is asked of
  one over SSH or the link, a task sent there included, is here too: `add_machine` needs it, and so
  does Work. So is `machine_setup`: what a machine has and lacks for tasks, and what installs it there. It
  stands on glint-base.
- **glint-project-host** — what belongs to a folder rather than to the window that shows it
  (`project_host::ProjectHost`): the open documents, the language servers, linters and formatters,
  links; git blame; which language a file is in; Markdown read for whoever draws it; and the code of
  extensions (`extension_host`). It stands on glint-extensions-ui and glint-base, and names neither
  glint-pickers nor what is above it.
- **glint-tabs** — what a tab shows (`items`), each kind a `TabItem`: editors, comparisons, the tool
  views, terminals, media, a file as an extension shows it, an extension's page; the Chats list, every project's main chat, the dev
  servers' preview. It stands on the four crates above and names no window: what it wants done it
  says with an `ItemEvent`.
- **glint-work** — Work in a window: the tasks as read, the queue and the agents that take them, the
  gates, fixes, loops, schedules, other machines, worktrees of done tasks, YouTrack. It does not know
  the window: its functions are traits over any `host::work_asks::WorkWindow`, which lists all that Work
  asks of its window. They run in the update that called them, so what they ask happens at once and in
  order; an entity of their own would have to update the window from inside its update, and GPUI panics
  on that. A window has them with `use glint_work::host::work_asks::*`. It stands on glint-tabs and what
  is below it; only glint-app and glint-shot use it.
- **glint-app** (wave 2 shell, wave 3 integration) — window, title bar, islands, tab strips,
  splits, layout persistence, CommandPopup, keymap dispatch, live settings, terminal, info
  bar, notifications, menus. In wave 2 it uses its own placeholder items where the editor and
  tools will go and must not depend on glint-editor or glint-tools. Wave 3 swaps them in.
  Of Work it has only what it answers `glint-work` (`workspace/work_window.rs`).
- **glint-previews** — the program with which the extension store (`glinthq/extensions`) makes
  `previews.json`, the colors of themes and the samples of icon packs that the website shows. It takes
  Glint's own mapping of a VS Code theme (`glint_theme::vscode`), icon themes (`glint_extensions`) and
  icons (`glint_ui`), draws SVGs with the fonts it carries and asks the network for nothing, so the same
  packs give the same bytes. Each pack is drawn in a process of its own with a time limit
  (`store::Painter`): a drawing that ends the program or never ends costs that pack its picture and
  nobody else theirs. The site refuses a file of another format (`store::Previews`): a change of
  it goes to the site first. `store-tool.yml` builds the program; no other crate depends on it.
- **glint-shot** — draws scenes of the whole app into PNGs, headless. The only crate that depends on
  glint-app, with its `test-support`, so no other crate and no release may depend on it. A build of
  the whole workspace turns that feature on in the app too: build the app itself with
  `-p glint-app`, as the releases do. `src/main.rs` runs the scenes and puts back what one left;
  `src/demo.rs` is the project they show; `src/scene.rs` has what a scene is and the steps many
  share; `src/scenes/` has the scenes, one file per group. A new scene goes into the file of what it
  shows, and into that file's `LIGHT` when it is drawn in the light theme too.

Shared rules for the three UI crates:
- **Commands → actions.** Every UI crate exposes `pub fn command_actions() -> Vec<(&'static
  str, Box<dyn gpui_kit::Action>)>` mapping glint-settings command ids to its GPUI actions,
  plus a `pub const KEY_CONTEXT: &str` (e.g. `"Editor"`, `"Files"`, `"Git"`). glint-app turns
  `keymap.json` bindings (VS Code `when` clauses) into GPUI key bindings with those contexts.
- **Events, not callbacks into the app.** Tools and the editor emit typed events (open file,
  open diff, reveal range, dirty changed, cursor moved…); glint-app subscribes and routes.
- **No globals except the theme** (`glint_theme::theme(cx)`); settings arrive as values.
- Each crate's `lib.rs` docs are the source of truth for its API.
