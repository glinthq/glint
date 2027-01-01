<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/logo-on-dark.svg">
    <img src="assets/brand/logo-on-light.svg" alt="Glint Code Editor" height="56">
  </picture>
</p>

<p align="center">
  A native code editor for working with Claude Code and Codex.<br>
  For macOS, Windows and Linux, written in Rust.
</p>

<p align="center">
  <a href="https://tryglint.dev/">tryglint.dev</a> ·
  <a href="https://tryglint.dev/install/">Install</a> ·
  <a href="https://tryglint.dev/changelog/">Release notes</a> ·
  <a href="mailto:hello@tryglint.dev">hello@tryglint.dev</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/content/guides/shots/chats-mac-dark.webp">
    <img src="site/content/guides/shots/chats-mac-light.webp" alt="Glint: the list of chats, and a chat in which the agent asks before it runs a command">
  </picture>
</p>

Glint runs the Claude Code and Codex you already have, several chats at once, each in its own Git
worktree if you like, and shows which of them wait for you. Around the chats is a whole editor:
language servers, search, a terminal and Git. It draws every pixel itself on the GPU through
[GPUI](https://www.gpui.rs), so it stays smooth on large files.

- **Agents beside your code.** ⌘L opens a chat with Claude Code, OpenAI Codex or another agent.
  Glint starts the program you have installed, signed in with your own subscription
  ([how that works](https://tryglint.dev/claude-code-gui/)).
- **You decide.** Read what an agent changed as a diff, comment on a line and send the comments
  back, then commit, merge or open a pull request.
- **A board of tasks.** One agent plans, one builds and one reviews. Approving the plan and
  merging stay yours.
- **VS Code at heart.** VS Code's keymap and command ids, `settings.json` and
  `keymap.json` in VS Code's format, `when` clauses, per-language and per-project
  settings. On first run Glint imports keybindings and settings from VS Code, Cursor,
  Zed, JetBrains IDEs or Sublime Text.
- **Islands.** The file tree, editors, terminal and tools sit in rounded panels around
  the editor; one popup (⌘P, ⇧⌘P, ⇧⌘F; Ctrl in place of ⌘ on Windows and Linux) goes to
  files, symbols, lines, actions and text.
- **Updates itself.** A released Glint finds, verifies and installs new versions in the
  background; one click restarts into them.

> Glint is early. The Windows and Linux builds are newer and less tried than the macOS one, and
> there is no debugger yet: see [Known limitations](#known-limitations). How it compares with
> [Conductor](https://tryglint.dev/compare/conductor/) and
> [Cursor](https://tryglint.dev/compare/cursor/) says who is better off with those.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/content/guides/shots/review-dark.webp">
    <img src="site/content/guides/shots/review-light.webp" alt="Glint: an open file, and beside it the changes with comments on their lines, ready to send to the agent">
  </picture>
</p>

## Features

**Agents**
- Claude Code, OpenAI Codex, and the agents of the
  [ACP registry](https://agentclientprotocol.com/get-started/registry), such as GitHub Copilot,
  Gemini CLI and OpenCode. Glint also starts Grok Build, formerly Cursor's agent, so far tried only
  up to its sign-in.
- Several chats side by side, each in its own tab, all of them back after a restart. The chats you
  had in the terminal are in Chats as well.
- A chat can work on its own branch in a worktree: review its changes, merge them, or open a GitHub
  pull request with a description the agent writes, and hand its failed checks back to the agent.
- Edits, commands and tool calls folded into readable steps; permission requests you answer
  inline; files, folders and pictures attached by drag and drop.
- Write while the agent works: a message waits in a queue or steers the turn. Edit an earlier
  message, go back to it or fork the chat from there.
- Send one request to several agents and compare what they did, or carry a chat on in another
  agent.
- Find Issues asks the agent to review the changes and puts what it finds beside the lines.
- [Several accounts](https://tryglint.dev/guides/two-accounts/) of Claude Code or Codex, each
  with its own sign-in, and how much of each one's limits is used.
- The project's dev servers from `.claude/launch.json`, started from a chat.
- Dictation with macOS speech recognition (macOS only).

**Work**
- A board and a list of the project's tasks, which live in its `.glint` folder. Each task shows
  whose turn it is.
- One agent plans, one builds and one reviews, each with the model you give it. The reviewer
  starts with a fresh context, fixes what it can and sends the rest back.
- New Task fills in a task from plain text. A task can come from a YouTrack issue (Glint only
  reads there) and can repeat on a schedule.
- Tasks run by themselves, as many at once as you allow: on this computer, or on a second one you
  pair by a code. A chat can work there too, which has so far been checked only by automated tests.

**Editor**
- A rope buffer with multiple cursors, undo grouping, find and replace, bracket matching,
  indent guides, code folding and soft wrap (⌥Z). Glint reads a 100 MB file in about 0.1 s and
  handles a keystroke in a 10,000-line file, frame included, in about 2 ms; the keyboard's and the
  display's own delays come on top ([how we measure](https://tryglint.dev/numbers/)).
- Tree-sitter highlighting for 61 languages, and comments, brackets and auto-pairs for 20 more. An
  extension can color others with TextMate grammars. Outline and breadcrumbs; VS Code's Seti file
  icons.
- Language servers the project already has (rust-analyzer, typescript-language-server, Pyright,
  gopls), or the one the store's TypeScript extension brings, which installs by itself when you open
  such a file without one: completion, hover, go to definition
  (⌘-click, F12), references, rename, quick fixes and formatting, and their problems beside the
  linters' (ESLint, Biome, Ruff, Clippy), in a trusted folder.
- ⌘-click on an import's path, a CSS or HTML path or a Markdown link opens its file,
  with no language server.
- Diffs inline or side by side, where the right side edits the file.
- A preview of Markdown files.
- Images, SVG, video (MP4, MOV, WebM, MKV) and audio open in a viewer tab. Video and
  the image formats that take a system decoder (HEIC, AVIF, camera RAW) are shown on
  macOS only so far; elsewhere the tab offers the default app.

**Project**
- A file tree that updates live and shows every file, dimmed when git ignores it or a setting
  excludes it, with drag and drop into editors and the agent chat.
- Fuzzy file search (nucleo), project-wide search and replace, symbols of every open
  file.
- Git through the `git` command: stage, commit (an agent can write the message), amend, branches
  and tags, stash, pull and push, blame, a file's history, and the history as a commit graph with
  each commit's details. GitHub Actions runs and their logs.
- A terminal (alacritty) that runs the shell you pick: zsh, bash, fish, PowerShell, or
  any profile.

**Extensions and connectors**
- Glint's own store: TypeScript, Prettier, Biome and Ruff, color themes and file icons, Excalidraw
  drawings, and MCP servers such as GitHub, Linear, Notion, Figma and Sentry, which every agent on
  this computer then uses.
- Thousands more servers from the open MCP Registry. We do not review those, so Glint shows what
  each one runs before you confirm.
- The color themes, file icon themes and snippets of VS Code extensions: those already
  installed in VS Code or Cursor, or installed from [Open VSX](https://open-vsx.org) or a
  `.vsix`. Glint runs none of their code. Snippets expand with Tab after their prefix,
  your VS Code snippets included.

**Look**
- shadcn/ui's Nova style and its seven others, JetBrains Mono for the whole UI
  (or a font of your own for the interface, apart from the code's), light and dark.
- Every Tailwind accent on five base grays (`Nova Violet Dark` on `slate`, …), or any
  shadcn theme saved as CSS from [ui.shadcn.com/themes](https://ui.shadcn.com/themes) or
  [tweakcn](https://tweakcn.com). Color Theme… (⌘K ⌘T) previews them as you move
  through the list.
- ⌘+ / ⌘− zoom the whole window, as in VS Code.

## Install

From [tryglint.dev](https://tryglint.dev); Glint updates itself from then on.

| System | How |
| --- | --- |
| macOS 11 or later, Apple Silicon and Intel | the disk image: drag Glint to Applications |
| Windows 10 or later, x64 | the installer: for the current user, no administrator rights (`%LOCALAPPDATA%\Programs\Glint`) |
| Linux, x86-64, glibc 2.35 or later | `curl -fsSL https://tryglint.dev/install.sh \| sh`: into `~/.local/glint.app`, with a `glint` command in `~/.local/bin` and an entry in the applications menu; no root |

The macOS app is not notarized by Apple yet and the Windows installer is not signed, so each system
asks once before the first run. [The install page](https://tryglint.dev/install/) says what to press
and how to check the file.

To build Glint from source instead you need Rust 1.100.0 (pinned in `rust-toolchain.toml`, so
`rustup` installs it on the first build) and:

- **macOS** 11 or later with Xcode (GPUI renders through Metal).
- **Linux**: a C toolchain and the headers of the libraries GPUI talks to. On Debian and
  Ubuntu:

  ```bash
  sudo apt-get install build-essential pkg-config libxcb1-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig-dev libfreetype-dev libasound2-dev
  ```

  Glint runs on Wayland and X11 and renders with wgpu (Vulkan).
- **Windows**: the MSVC build tools with a Windows SDK ("Desktop development with C++"
  in the Visual Studio installer). The SDK's `rc.exe` gives `Glint.exe` its icon, and
  its `fxc.exe` compiles GPUI's shaders in a release build. Rendering is Direct3D 11.

Glint carries its UI font, [JetBrains Mono](https://www.jetbrains.com/lp/mono/) (SIL Open
Font License, `assets/fonts/`), and uses an installed copy when there is one.

```bash
cargo run --release -p glint-app -- /path/to/project
```

`Glint` takes one optional argument: a folder, which opens as the workspace, or a file,
which opens in the nearest folder above it that contains `.git`. With no argument it
shows the welcome screen with recent workspaces.

For the agent chat, install [Claude Code](https://code.claude.com/docs/en/setup) or
[Codex](https://github.com/openai/codex). Glint finds the program on your `PATH`, and offers to
install it or to sign in when it is missing or signed out. "Agent: Add Agent…" in ⇧⌘P lists the
others.

## What Glint sends

Glint has no account and no server between you and an agent: each agent's own program talks to its
maker, as it does in the terminal. What Glint itself asks the network for:

| What | When | Where |
| --- | --- | --- |
| A new version | once an hour while Glint runs; `update.mode` says otherwise (`start`, `manual`, `none`) | `dl.tryglint.dev`, [the worker in this repository](infra/update-worker/README.md), or the same file on `github.com` while GitHub refuses that worker. It counts the version and the country of a check, and the versions and the system of an update, without the address they came from |
| Extensions and connectors | when the Extensions view opens; once a day while an extension from the store is installed (`extensions.autoCheckUpdates`); at most once an hour when you open a file in a trusted folder that Glint has no colors or no language server for (`glint.extensions.autoInstallLanguages`). It asks for the store's whole list and never names the file | `extensions.tryglint.dev`; `open-vsx.org` for the themes and snippets of VS Code extensions |
| An extension's programs: a language server, a formatter | when it is installed, or the first time its server starts | `registry.npmjs.org` or a release on `github.com`: the version and the checksum the extension names |
| The list of ACP agents | when you add one or start one of them | `cdn.agentclientprotocol.com` (`glint.agent.registry`) |
| An ACP agent's program | when you press Download or send it the first message; its size, when you pick it | the address its entry in that list names. One that comes as a package is fetched by `npx` or `uvx` |
| Pictures from the web | when a Markdown preview or an extension's page shows one. In an agent's reply or a language server's note a picture is a link, which opens your browser | the picture's own address |
| Your plan's limits | at most every 15 minutes while Glint is in front, if Claude Code is signed in (`glint.agent.usageLimits`: `fromChats` or `off` stops it) | `api.anthropic.com`, with Claude Code's own sign-in. For Codex, Glint asks Codex's own program |
| GitHub, YouTrack, MCP servers | once you connect them | their servers. A token you give is kept in the system's keychain |
| A second computer | while this one lets another Glint use it (`glint.host.enabled`, off by default) | it announces itself on the local network |
| Computers nearby | while the Machines page is open | the local network, and Glint's port on the computers of your Tailscale network |

A crash report stays on your computer. The next start offers to open it, or to put its first lines
into a new GitHub issue that you read and send yourself.

## Keys

The default keymap is VS Code's for the system Glint runs on; JetBrains, Sublime Text
and Zed presets are built in. The table is macOS. On Windows and Linux, Ctrl stands in
for ⌘ and Alt for ⌥, with VS Code's own differences there: replace is Ctrl+H, the
terminal copies and pastes with Ctrl+Shift+C and Ctrl+Shift+V, Delete moves a file to
the trash, F11 is full screen. Key labels in the interface are written the system's
way (`⇧⌘P`, `Ctrl+Shift+P`).

| Key | Action |
| --- | --- |
| ⌘P | Go to a file, symbol, action or text |
| ⇧⌘P | Actions (command palette) |
| ⌘T / ⇧⌘O | Symbols in the workspace / in the file |
| ⌃G | Go to line |
| F12 / ⌘-click | Go to definition |
| ⌃Space | Completion |
| ⌘K ⌘I | Hover |
| ⇧⌘F | Search in files |
| ⌘F / ⌥⌘F | Find / replace in the file |
| ⌘B / ⌘J / ⌥⌘B | Toggle the left / bottom / right panel |
| ⌃\` | Terminal |
| ⌘L | Agent chat |
| ⌘\\ | Split the editor |
| ⌥Z | Toggle word wrap |
| ⌘K ⌘T | Color theme |
| ⌘, | Settings |
| ⌘+ / ⌘− / ⌘0 | Zoom the window in / out / back |

Every command has its VS Code id (`workbench.action.quickOpen`,
`editor.action.formatDocument`, …), so entries from a VS Code `keymap.json`, `when`
clauses included, work as written.

## Configuration

Your configuration lives in `~/.config/glint/` (on Linux `$XDG_CONFIG_HOME/glint` when
that is set; on Windows `%USERPROFILE%\.config\glint`), the same path on every machine,
so it fits a dotfiles repository:

- `settings.json`: JSON with comments and VS Code's keys (`editor.fontSize`,
  `files.exclude`, `"[rust]": { … }` blocks, …), with completion from the schema;
- `keymap.json`: VS Code's format (`key`, `command`, `when`, `args`; `-command` removes a
  binding);
- `themes/*.css`: shadcn themes.

A project can add `.glint/settings.json` at its root. Settings that would run programs
or reach outside the project, such as the terminal's shell, are read from your own
settings only. ⌘, opens a settings UI that writes the same files, and changes to the
files apply while Glint runs.

The terminal's settings are per system, as in VS Code:
`terminal.integrated.profiles.osx`, `.linux` and `.windows` (and the same for
`defaultProfile` and `env`); Glint reads the ones of the system it runs on.

Glint keeps its own state apart from the configuration: each workspace's layout, recent
workspaces, agent chats and trusted folders. Git hooks and filters run only in folders
you trust.

| System | State | Cache (update downloads) |
| --- | --- | --- |
| macOS | `~/Library/Application Support/Glint` | `~/Library/Caches/Glint` |
| Linux | `~/.local/share/glint` (`$XDG_DATA_HOME`) | `~/.cache/glint` (`$XDG_CACHE_HOME`) |
| Windows | `%LOCALAPPDATA%\Glint` | `%LOCALAPPDATA%\Glint\Cache` |

| Variable | Effect |
| --- | --- |
| `GLINT_CONFIG_DIR` | Use this config directory instead of `~/.config/glint` |
| `GLINT_DATA_DIR` | Use this directory for the state (and, inside it, the cache) instead of the system's |
| `GLINT_TIMING=1` | Print startup timing to stderr |
| `RUST_LOG=info` | More logging (the default is `warn`) |

## Development

```bash
cargo install cargo-nextest --version 0.9.154 --locked   # once
cargo nextest run --workspace
cargo clippy --workspace --all-targets
```

The tests need cargo-nextest, which gives each of them a process of its own; under plain
`cargo test` some fail. On a pull request and a push to `main` that change what a crate reads,
`.github/workflows/ci.yml` runs the tests on Linux, Windows and macOS, and Clippy on Linux. The
site, `infra/` and `scripts/` have `.github/workflows/tools.yml`. How to contribute is in
[CONTRIBUTING.md](CONTRIBUTING.md).

| Crate | Contents |
| --- | --- |
| `glint-platform` | What differs between macOS, Windows and Linux, as a value; finding and starting programs |
| `glint-text` | Rope buffer, selections, transactions, undo, search, snippets |
| `glint-syntax` | Tree-sitter parsing, highlighting, outline, language registry |
| `glint-project` | File tree, watcher, fuzzy finder, project search, git |
| `glint-settings` | Settings and keymaps, `when` clauses, schemas, command ids, importers |
| `glint-l10n` | The interface's languages: the locale as a value, plurals, the Russian tables |
| `glint-theme` | Design tokens: palettes, themes, typography, spacing, motion; VS Code themes as Glint themes |
| `glint-extensions` | VS Code extensions without UI: manifests, color and icon themes, snippet files, `.vsix`, Open VSX; Glint's own extensions and their store |
| `glint-extension-host` | Runs an extension's WebAssembly code with its permissions and limits |
| `glint-previews` | The store's tool that draws samples of themes and icons for the website |
| `glint-ui` | Components: islands, tabs, lists, picker, icons |
| `glint-editor` | The editor view and its GPUI element |
| `glint-terminal` | The terminal view |
| `glint-tools` | Tool panels: Files, Search, Structure, Problems, Actions, Settings |
| `glint-base` | What every part of the app stands on: settings, saved state, notifications, commands, the project |
| `glint-extensions-ui` | Extensions: their list, the store, updates, reviews, MCP connectors |
| `glint-pickers` | The palette and the pickers |
| `glint-project-host` | A folder's documents, language servers, linters, formatters, links |
| `glint-tabs` | What a tab shows, the Chats list, the main chat, the preview |
| `glint-git-ui` | The Git tool, commits, the diff and its review |
| `glint-agent-ui` | The agent chats, and the Changes tool |
| `glint-work` | Work in a window: agents that take tasks, gates, loops, schedules, other machines, YouTrack |
| `glint-work-ui` | The Work tool: the list of tasks, the board, New Task, the task panel |
| `glint-agent` | The agent backend: Claude Code, Codex and ACP agents, the conversation model, worktrees, MCP servers |
| `glint-tasks` | The project's tasks: their files, numbers, stages and schedules |
| `glint-youtrack` | YouTrack, read only: a server's address, its issues, their files |
| `glint-github` | GitHub: the repository of a remote, the Actions API, a job's log |
| `glint-link` | Two Glints linked by a code: one runs programs and keeps files for the other |
| `glint-lint` | Linters: finds the ones a project uses, runs their CLIs, reads what they report |
| `glint-lsp` | Language servers: finds and starts them, JSON-RPC over stdio, document sync, completion, hover, definition |
| `glint-media` | Image decoding, audio, dictation |
| `glint-video` | Video playback |
| `glint-update` | Update feed, download, signature, install; the release tool |
| `glint-perf-macros` | The `#[perf]` attribute of the speed tests |
| `glint-app` | The application: windows, workspace, commands, keymap, persistence |

Crates without a UI never depend on GPUI. Every user action is a command with a stable
id and every behavior a settings key; that is what keeps the JSON configuration whole.

What differs between the systems by convention (default keys, key labels, the window's
buttons, the application menu, wording such as "Reveal in Finder") is a value,
`glint_platform::Platform`, that code takes as a parameter or reads from the app
(`glint_theme::platform(cx)`); `cfg` is kept for calls into a system's own API. So the
Windows and Linux behaviour is tested, and drawn, on any machine.

`glint-shot` renders scenes headlessly to PNGs from a sandboxed demo project, for
checking the UI without opening a window:

```bash
cargo run -p glint-shot -- /tmp/glint-shots
cargo run -p glint-shot -- /tmp/glint-shots win-     # the Windows scenes
cargo run -p glint-shot -- /tmp/glint-shots linux-   # the Linux scenes
```

It runs on macOS and on Linux, where it draws through Vulkan: with no graphics card, Mesa's
software driver is enough (`mesa-vulkan-drivers` on Debian and Ubuntu). The `win-*` and
`linux-*` scenes draw the title bar, the ☰ menu and the key labels of those systems on either.

`vendor/gpui-pre` is GPUI with a few small patches, wired in through
`[patch.crates-io]`; [vendor/README.md](vendor/README.md) lists the changes.

More:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the stack, crate contracts, GPUI notes;
- [docs/DESIGN.md](docs/DESIGN.md): the visual and UX rules;
- [docs/RELEASING.md](docs/RELEASING.md): packaging for the three systems, the release
  workflow, how Glint updates itself;
- [assets/brand/](assets/brand/README.md): the logo, the app icon and how they are built;
- [site/](site/README.md): the sources of tryglint.dev.

## Known limitations

- No debugger, and run configurations are a placeholder.
- Windows and Linux: x86-64 only, and newer than the macOS build. Video, HEIC, AVIF and
  camera RAW previews and dictation are macOS only. On Linux the window draws its own frame
  (client-side decorations) with square corners.
- The macOS app is not notarized and the Windows installer is not signed, so each system asks once
  before the first run.
- Glint does not open a folder on another machine. Only tasks and chats of Claude Code and Codex run
  on one, and it has to be paired by a code.
- Language servers: no signature help yet. The store installs TypeScript's; for other languages
  Glint uses the project's or your own.
- No extension of VS Code runs its code here.
- No hot exit: unsaved changes are not kept across a quit, so Glint asks before quitting. No pinned
  tabs.
- About twenty of VS Code's settings are kept and checked and do nothing yet, such as
  `files.autoSave`, `editor.stickyScroll.enabled` and `editor.inlayHints.enabled`. The settings
  page tags them Soon.
- A file over 4 MiB opens without highlighting, one over 8 MiB without the marks of changed lines,
  and Glint asks before it opens one over 64 MiB.
- The interface is in English and Russian.

## License

Glint is licensed under the [Apache License 2.0](LICENSE). [NOTICE](NOTICE) lists what it
includes from others, and [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) holds the licences of
that and of the Rust crates a release links. Every release carries all three. The licence covers
neither Glint's name and logo nor the agents' marks, which belong to their owners. Security issues:
[SECURITY.md](SECURITY.md).

Glint is an independent program. Anthropic, OpenAI and the makers of the other agents have no part
in it and do not endorse it.
