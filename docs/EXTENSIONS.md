# Writing a Glint extension

A Glint extension is a folder with a manifest, `glint-extension.json`, and the files it names.
Version 1 of the manifest describes data: language servers, formatters and the programs they
download, the programs of tools Glint drives, color themes, icon themes, grammars and snippets. For these
Glint's own code does the work. What data cannot say, code can: a server whose command depends on
the project, a command of your own or a panel (see “Code” below). Linters Glint does not drive
come later. Extensions are published in Glint's store (see "Publishing" below).

## Try it

1. Make a folder with a `glint-extension.json` (below).
2. In Glint, run **Extensions: Install Extension from Location…** and choose the folder.
   Glint checks the manifest and links the folder: it reads it where it is.
3. Edit the folder, then run the command again. Glint reads it again, restarts its
   language servers, and fetches what its tools and formatters download.

A manifest that fails its checks is not installed. The notification gives the first error
with its line and column: ``glint-extension.json:12:5: unknown field `languageServer` ``.
The Installed tab (**Extensions: Show Installed Extensions**) lists the extension first,
under *Glint Extensions*, with what it may do, in sentences Glint writes from the
manifest, in the language of the person's interface. Your names (the formatter's, a
theme's label) are shown as you write them.

## The manifest

JSON, as Glint's settings are: comments and trailing commas are allowed. Every field this
Glint does not know is an error, at any level, so a typo is never quietly ignored. A
manifest written for a newer Glint is refused by its `glint` range instead.

```jsonc
// glint-extension.json — the TypeScript extension
{
  "id": "typescript",
  "name": "TypeScript and JavaScript",
  "version": "1.0.0",
  "publisher": "glint",
  "description": "Completions, problems, go to definition and rename for TypeScript and JavaScript, with TypeScript 7.",
  "license": "Apache-2.0",
  "repository": "https://github.com/glinthq/extensions",
  "glint": ">=0.5.0",
  "keywords": ["javascript", "tsx", "jsx", "node"],
  "contributes": {
    "languageServers": [
      {
        "id": "typescript",
        "name": "TypeScript",
        "languages": ["typescript", "typescriptreact", "javascript", "javascriptreact"],
        // the project's own TypeScript 7, as Node.js finds it from the project's `typescript`
        "programs": [
          { "resolve": "@typescript/typescript-{npm-os}-{npm-cpu}/lib/tsc", "from": "typescript", "args": ["--lsp", "--stdio"] }
        ],
        "download": { "from": "tsc", "args": ["--lsp", "--stdio"] }
      }
    ]
  },
  "downloads": {
    "tsc": {
      "npm": "@typescript/typescript-{npm-os}-{npm-cpu}",
      "version": "7.0.2",
      "program": "lib/tsc",
      "integrity": {
        "macos-aarch64": "sha512-gowzar9MwS/aRWp6f3a4KUqzRjAZjOsmGNCM6LcTgXum+dBfgsBVMN+AgvOCCbguXyick6LJhpBszxMebJ8syA==",
        "windows-x86_64": "sha512-0BQ3HkAHHlKLSp1qRvf3SUhGpGsDuhB/jgFw75guyqbxJqEaS0Cw/VFO8i2nHglJUzQCRtMMR/IBAKE3ETMC4g=="
      }
    }
  }
}
```

The whole file is in `crates/glint-extensions/tests/fixtures/glint/typescript/`.

| Field | Needed | What it is |
|---|---|---|
| `id` | yes | 2 to 40 lower-case letters, digits and dashes, starting with a letter or digit, and not a name Windows keeps for devices (`con`, `prn`, `aux`, `nul`, `com1`–`com9`, `lpt1`–`lpt9`). The folder's name and the prefix of its commands and settings keys. |
| `name`, `description` | yes | For people. The description is one line. |
| `version` | yes | A semantic version: `1.0.0`. |
| `publisher` | yes | Who publishes it. |
| `license` | yes | An SPDX id: `MIT`, `Apache-2.0`. |
| `repository` | yes | The `https://` address of its source. |
| `glint` | yes | The Glint versions it works with, as a semver range: `>=0.5.0`. Outside it, Glint refuses the extension with "Needs Glint 0.7.0 or newer". |
| `icon` | no | A square PNG or SVG in the folder, at most 256 px. |
| `keywords` | no | Words search finds it by. |
| `standsInFor` | no | The Open VSX ids (lower case) whose work it does. |
| `contributes` | no | `languageServers`, `tools`, `formatters`, `themes`, `iconThemes`, `grammars`, `snippets`, `mcpServers`; with `code`, `commands`, `configuration`, `views` and `panels`. |
| `downloads` | no | The programs it fetches, by name. |
| `code` | no | `{ "wasm": "extension.wasm", "api": "0.1" }`: its code, and the API it was built for, `0.1` or `0.2` ("Code" below). |
| `permissions` | no | What its code may do beyond its sandbox; only with `code`. |

Paths in the manifest are relative to the extension's folder, written with `/`. A path
with `..` or one that starts at a root or a drive is an error.

## Language servers

```jsonc
"languageServers": [
  {
    "id": "marksman",
    "name": "Marksman",
    "languages": ["markdown"],
    "programs": [
      { "name": "marksman", "args": ["server"], "project": "none" }
    ],
    "download": { "from": "marksman", "args": ["server"] },
    "settings": { "marksman": { "toc": true } },
    "initializationOptions": {}
  }
]
```

| Field | What it is |
|---|---|
| `id` | Its id in `glint.lsp.servers.<id>`. The id of a server Glint knows (`typescript`, `python`, `rust-analyzer`, `gopls`) adds this extension's programs and download to it; a new id is a new server. |
| `name` | For people: the title bar, the ⚡ tooltip, messages. |
| `languages` | The LSP language ids it serves. Each must be one Glint detects (`markdown`, `toml`, `zig` …); an unknown one is an error. |
| `programs` | Where a project or its person may have it (see below). |
| `download` | `{ "from": "<download>", "args": [...] }`: the program to fetch when none of `programs` is found. `from` must name an entry of `downloads`. |
| `settings` | What it reads through `workspace/configuration`, by section. The person's `glint.lsp.servers.<id>.settings` are merged over it. |
| `initializationOptions` | Its `initializationOptions`; the person's are merged over them. |

A program is one of:

- `{ "name": "marksman", "args": [...], "project": "node" | "python" | "none" }`: a
  command. With `node` it is looked for in the project's `node_modules/.bin` first, with
  `python` in its `.venv` and `venv` (and `node_modules/.bin`), then on `PATH`.
- `{ "path": "tools/marksman", "args": [...] }`: a file searched from the opened file's
  folder up to the project's root.
- `{ "resolve": "<package>/<path in it>", "from": "<package>", "args": [...] }`: a file of a
  package found as Node.js would find it from the project's package `from`, after
  following links, so npm's, pnpm's and Yarn's layouts all work.

On Windows a program is looked for with the system's suffixes (`.exe`, `.cmd`), as on
`PATH`.

**Which program runs**, in order: the person's `glint.lsp.servers.<id>.path`; the
project's own install (Glint's own programs for the server first, then the extension's);
the extension's download; `PATH` and the toolchains' folders. The arguments and defaults
belong to the program that is found: an extension's program keeps its own `args` and the
manifest's `settings` and `initializationOptions`; the person's `args` reach it only
together with `path`.

**When.** A server from an extension runs only in a trusted folder, with `glint.smartMode`
and `glint.lsp.enabled` on, as every language server in Glint does. Its download is
fetched on the server's first start, so opening files in a folder that is not trusted
downloads nothing.

A file gets one server. A new server serves the languages no server serves yet; when two
extensions serve one language, the one installed first does.

## Formatters

A program that reads a file's text on its input and writes it formatted on its output
(`"glint": ">=0.7.0"`):

```jsonc
"formatters": [{
  "id": "shfmt",                         // what "editor.defaultFormatter" names
  "name": "shfmt",
  "languages": ["shellscript"],
  "program": { "download": "shfmt" },    // or { "name": "shfmt" }
  "args": ["-filename", "${file}", "-"]  // reads its input, writes its output
}]
```

| Field | What it is |
|---|---|
| `id` | Its id in `editor.defaultFormatter`: 2 to 40 lower-case letters, digits and dashes. Glint's own names (`prettier`, `biome`, `ruff` and the language servers' ids) come first, so choose another. |
| `name` | For people: Format Document With…, messages, the ⚡ tooltip. |
| `languages` | The LSP language ids it formats. Each must be one Glint detects. |
| `program` | `{ "download": "<download>" }`, or `{ "name": "<command>", "project": "node" \| "python" \| "none" }`, found as a language server's command is. |
| `args` | Its arguments, with `${file}` (the file's path), `${fileDirname}`, `${tabSize}` and `${insertSpaces}`. |

It is **used only where `editor.defaultFormatter` names it**, `"[language]"` blocks
included, as in VS Code. Format Document With… lists it for its languages where its
program is found, and Configure Default Formatter… can make it the default. It formats
whole files only: Format Selection says so. It runs on the file's unsaved text, in the
project root, only in a trusted folder with `glint.smartMode` on; its output replaces the
text in one undo step. A non-zero exit or a timeout is said as Prettier's are, with the
first line it wrote to its error output.

## Tools

Prettier, Biome and Ruff are tools Glint's own code drives; an extension gives one's
program and nothing changes in how Glint uses it (`"glint": ">=0.7.0"`):

```jsonc
"tools": [{ "id": "ruff", "download": "ruff" }]
```

`id` is `prettier`, `biome` or `ruff` (another is refused: "Glint has no tool named …"),
and `download` names an entry of `downloads`. Prettier's download is a script with
`"runsWith": "node"`; Biome's and Ruff's are programs. Glint looks for a tool's program in
`prettier.prettierPath` (Prettier only), then the project's own install, then the
extension's download, then `PATH`.

## Downloads

A download names one program, at one pinned version, with a checksum for each system it
has a build for. The checksum is in the manifest, so what is checked is what the author
pinned, not what a registry says today.

```jsonc
"downloads": {
  // npm: one package per system, each with npm's dist.integrity (SHA-512) of that version
  "tsc": {
    "npm": "@typescript/typescript-{npm-os}-{npm-cpu}",
    "version": "7.0.2",
    "program": "lib/tsc",
    "integrity": { "macos-aarch64": "sha512-…", "windows-x86_64": "sha512-…" }
  },
  // a GitHub release: each asset with its SHA-256, since a release's assets can be replaced
  "ruff": {
    "github": "astral-sh/ruff",
    "tag": "0.17.6",
    "assets": {
      "macos-aarch64": { "file": "ruff-aarch64-apple-darwin.tar.gz", "sha256": "…", "program": "ruff-aarch64-apple-darwin/ruff" },
      "windows-x86_64": { "file": "ruff-x86_64-pc-windows-msvc.zip", "sha256": "…", "program": "ruff.exe" }
    }
  }
}
```

- **Systems** are `macos-aarch64`, `macos-x86_64`, `linux-x86_64`, `linux-aarch64`,
  `windows-x86_64`, `windows-aarch64`. A system with no entry has no build: Glint says
  "No build for this system (linux-aarch64)" and looks on `PATH` instead.
- **Placeholders** in npm names and paths: `{npm-os}` (`darwin`, `linux`, `win32`),
  `{npm-cpu}` (`arm64`, `x64`), `{os}` (`macos`, `linux`, `windows`), `{arch}`
  (`aarch64`, `x86_64`), `{rust-target}` (`aarch64-apple-darwin`,
  `x86_64-pc-windows-msvc`, …).
- **`program`** is the path inside the unpacked download (an npm tarball's `package/`
  folder is dropped).
- **`"runsWith": "node"`** marks a script Node.js runs. Without Node.js, Glint says the
  server "needs Node.js" with Node.js's Install Guide.
- **Archives**: `.tgz` and `.tar.gz`, `.zip`, `.gz` (one file), or a plain file. Nothing
  is unpacked outside the download's folder: a path with `..`, an absolute path or a link
  that points out is refused.
- **When**: the store fetches every download at install; a folder's server downloads are
  fetched on the server's first start, and its tools' and formatters' when the folder is
  linked.
- **Where**: `<data>/extensions/<id>/downloads/<name>/<version>/` (`folder-downloads/` for
  an extension installed from a folder), through a `.download-*` folder renamed into
  place, so a stopped or failed download leaves nothing. A download that does not match
  its checksum is deleted. A new version goes beside the old one; the old one is removed
  once nothing runs it.
- The network is HTTPS only.

To pin an npm package's integrity, read it from the registry:
`npm view @typescript/typescript-darwin-arm64@7.0.2 dist.integrity`.

## Color themes, file icon themes, snippets

The shapes are VS Code's, so a VS Code theme or snippet file works as it is:

```jsonc
"contributes": {
  "themes": [{ "label": "Dusk", "uiTheme": "vs-dark", "path": "themes/dusk.json" }],
  "iconThemes": [{ "id": "dusk-icons", "label": "Dusk Icons", "path": "icons/theme.json" }],
  "snippets": [{ "language": "rust", "path": "snippets/rust.json" }]
}
```

`uiTheme` is `vs`, `vs-dark`, `hc-black` or `hc-light`. A theme without a `label` takes its
`id`. A snippets file without a `language` serves the languages its snippets' `scope`
names. They appear in Color Theme…, File Icon Theme… and the snippet list under the
extension's name.

## Language packs

Glint 0.13 reads TextMate grammars in JSON. A pack is data. Its only files are the
manifest, its grammars and its licence and notices. Here is a complete manifest.

```json
{
  "id": "routes-syntax",
  "name": "Routes Syntax",
  "version": "1.0.0",
  "publisher": "sample",
  "description": "Highlights route definitions.",
  "license": "MIT",
  "repository": "https://github.com/sample/routes-syntax",
  "glint": ">=0.13.0",
  "contributes": {
    "grammars": [{
      "language": "routes",
      "label": "Routes",
      "scopeName": "source.routes",
      "path": "routes.tmLanguage.json",
      "extensions": [".routes", ".api.routes"],
      "filenames": ["Routesfile"],
      "comments": { "lineComment": "#" }
    }]
  }
}
```

Put the following in `routes.tmLanguage.json`.

```json
{
  "scopeName": "source.routes",
  "patterns": [
    { "match": "#.*", "name": "comment.line" },
    { "match": "\\b(GET|POST|PATCH|DELETE)\\b", "name": "keyword.control" },
    { "begin": "\"", "end": "\"", "name": "string.quoted.double" }
  ]
}
```

Give each language a stable `language` id, a `label` for Select Language Mode and
at least one file name or suffix. Suffixes include the first dot. A file name is
literal. A pack can give up to 256 names and suffixes per language. Its scopes and
language ids must be unique within the pack. For an embedded grammar, declare
only `scopeName` and `path`. A pattern can then include that scope. Each pack has
its own registry, so an include cannot load a file or reach another pack.

`comments` names the tokens that Toggle Line Comment and Toggle Block Comment write, as in a VS
Code language configuration: `lineComment`, and `blockComment` with the opening and the closing
token. Give at least one of them. Without `comments` the two commands do nothing in the language,
unless Glint knows it by the same id.

The scope in a file must match its declaration. A pack can name up to 32 grammar
files, at most 2 MiB each and 4 MiB together. Glint checks them before replacing
an installed version. The editor tokenizes lines in the background. Very long
lines (over 20,000 bytes) keep their incoming state. An unsupported regular
expression gives no matches. A pack supplies syntax colors. Structural selection,
outline and folding still come from built-in parsers.

Select Language Mode and `files.associations` can choose a language by id or
`plaintext` to turn highlighting off. Otherwise a built-in parser takes priority.
Among packs, a file name wins over a suffix, then the longest suffix wins. A tie
goes to the first installed pack. The editor applies changes to open files.

### Automatic installation

Opening a file in a trusted folder can install a matching language pack or a
language server from Glint's own publisher. Glint uses its signed store index to
match the file locally. It sends no file name, path or contents to the store.
Only a compatible, available version marked as published by Glint can qualify.
Extensions with code, connectors or unrelated contributions require manual
installation. A server still needs Smart Mode and language servers enabled.
The file stays open if the store is unavailable. A server the project or the person
already has is used as it is, and nothing is installed for it.

After a successful installation a notification names the file kind and the
extension. Uninstalling it opts out for that id. To stop automatic installations
altogether, set `"glint.extensions.autoInstallLanguages": false` in your user
settings. `"extensions.ignoreRecommendations": true` stops them too, with every offer;
a project's settings can say so for its folder. A project cannot turn either back on.

## MCP servers (connectors)

A connector gives agents an MCP server. It runs nothing of its own in Glint: Glint adds its server
to the list it gives every agent (MCP Servers), where it shows as From the store. A remote one:

```jsonc
"contributes": {
  "mcpServers": [{
    "name": "linear",
    "remote": { "url": "https://mcp.linear.app/mcp" },   // "type": "sse" for an SSE server
    "signIn": {
      "oauth": true,                                     // the agents sign in themselves
      "token": {                                         // or a token kept in the keychain
        "header": "Authorization",
        "value": "Bearer {token}",
        "label": "Linear API key",
        "create": "https://linear.app/settings/account/security"
      }
    },
    "settings": [{ "id": "team", "label": "Team", "required": true, "header": "X-Team" }],
    "tools": [{ "name": "list_issues", "description": "Lists issues." }]
  }]
}
```

A local one runs a package at an exact version, with npx (`"npx": "@playwright/mcp@0.0.87"`),
uvx (`"uvx": "mcp-server-git==2025.1.14"`) or one of the extension's downloads (`"from":
"<download>"`), with `args`; its settings are `env` variables. The rules, which the store's
check also applies:

- A server is `remote` or `local`, not both. A remote address is `https://`.
- No text has `${…}`: a connector cannot name your environment or your secrets.
- `signIn` is for a remote server, and names `oauth`, `token` or both; `value` holds
  `{token}`.
- A setting's `id` is lower-case letters, digits and dashes. A `secret` one has no
  `default`; its value goes to the keychain unless the person unticks it.
- `name` is the server's name in every agent: two extensions cannot give the same one.
- `"glint": ">=0.8.0"`: older Glints do not read `mcpServers`.

The person's changes (`enabled`, `disabledTools`, a token's header, a setting's value) go to
`glint.mcp.servers.<name>` as an entry with neither `command` nor `url`, merged over the
connector's server. Uninstalling removes the server, that entry and the secrets kept for it.

## Code

An extension can have code: a WebAssembly component, written in Rust, which Glint runs in a
sandbox. It can supply a language server's command, options and settings, run commands,
show a file as a picture and describe a native panel. It has no network and no way to write
files or start programs itself. Use code only for what the manifest cannot express.

```jsonc
"glint": ">=0.10.0",                                  // older Glints run no code
"code": { "wasm": "extension.wasm", "api": "0.1" },
"permissions": {
  "programs": ["lua-language-server"],                // names it may find and have Glint run
  "files": ["project"]                                // read the open project's files
},
"contributes": {
  "languageServers": [{
    "id": "lua", "name": "Lua Language Server", "languages": ["lua"],
    "hooks": ["command", "initializationOptions", "workspaceConfiguration"]
  }],
  "commands": [{
    "id": "lua-tools.sortRequires", "title": "Sort Requires", "category": "Lua",
    "l10n": { "ru": { "title": "Сортировать require" } }
  }],
  "configuration": {
    "lua-tools.style": {
      "type": "string", "enum": ["std", "compact"], "default": "std",
      "description": "How the requires are written."
    }
  }
}
```

### Write and try it

1. Beside the manifest make a crate, a library with `crate-type = ["cdylib"]`, that depends on
   `glint-extension-api` from [glinthq/extensions](https://github.com/glinthq/extensions). Its
   README has a whole extension in twenty lines. This checkout includes examples of
   [a command](../infra/extensions-registry/examples/word-count),
   [a server hook](../infra/extensions-registry/examples/server-hook) and
   [a panel](../infra/extensions-registry/examples/panel).
2. Build it and put the component where `code.wasm` says:

   ```bash
   rustup target add wasm32-wasip2
   cargo build --release --target wasm32-wasip2
   cp target/wasm32-wasip2/release/lua_tools.wasm extension.wasm
   ```

3. Install the folder with **Extensions: Install Extension from Location…**. After a new build
   run the command again.

What the code prints, and its `host::log` lines, are in Glint's log under the extension's id.

Do not commit the component: the registry builds it from your source and takes no `.wasm` file.
Commit `Cargo.lock`, which the build needs.

### Hooks

A server that lists `hooks` asks the extension instead of the manifest:

- `command`: which program to start, with which arguments and environment. It replaces
  `programs` and `download`. The program must be one of the extension's downloads
  (`host::download`), or a name in `permissions.programs` that `host::which` found: the project's
  own copy, then `PATH`. Glint refuses any other, and refuses environment variables that make a
  program load other code (`LD_*`, `DYLD_*`, `PATH`, `NODE_OPTIONS`, `PYTHONPATH` and others it
  knows).
- `initializationOptions` and `workspaceConfiguration`: the server's options and settings, as
  JSON text. The person's `glint.lsp.servers.<id>` are merged over them.

Everything said under "Language servers" holds: the folder is trusted, and nothing is asked until
a file of its languages opens. When one of your settings changes, your servers with hooks start
again.

### Commands

A command's id starts with the extension's id and a dot. The person finds it in ⇧⌘P
(Ctrl+Shift+P) as "Category: Title"; the category is the extension's name when you give none. It can have a key in
`keymap.json`, and the key's `args` reach `run_command` as JSON text (`null` without). As a
server, a command runs only in a trusted folder and with `glint.smartMode` on:

```jsonc
{ "key": "ctrl+alt+w", "command": "lua-tools.sortRequires", "args": { "all": true } }
```

From a command, and only from one, the code can use:

- `active_document`: the open file's path, language, text and selections;
- `apply_edits`: changes to an open document, as one step of its undo. Only a document this same
  command got from `active_document`, or a file it read with `read_file`. The offsets are bytes of
  the text it got there. If the document changed since, the edits are refused: read it again;
- `open`: a file of an open project, with the `files` permission;
- `pick`: a list to choose from. In a hook it answers `None` at once.

`notify` shows a notification, from a hook too. A notification with buttons and a list both wait
for the person, and `None` means they closed it. A notification shows at most three buttons; when
it leaves the screen unanswered it waits in the bell's list.

The extension has one thread. While it waits for an answer, its other commands and hooks wait
too, so ask only in a command, and only when you cannot go on without the answer.

### Views: a file as a picture

A view shows files of a kind as a picture instead of their text. It needs the API 0.2, which is 0.1
with `draw` added; an extension built for 0.1 goes on working.

```jsonc
"glint": ">=0.12.0",                                  // older Glints have no views
"code": { "wasm": "extension.wasm", "api": "0.2" },
"contributes": {
  "views": [{
    "id": "flow.diagram", "title": "Diagram",         // the button says "Open as Diagram"
    "files": ["*.flow", "*.flow.json"],               // patterns of a file's name
    "fonts": ["fonts/Hand.ttf"],                      // TTF or OTF, in the extension's folder
    "l10n": { "ru": { "title": "схему" } }            // «Открыть как схему»
  }]
}
```

The id starts with the extension's id and a dot. In the crate, turn on the feature `v0_2` of
`glint-extension-api` and write `draw`:

```rust
fn draw(view: String, file: ViewFile) -> Result<Picture, String> {
    // file.name, file.text (saved or not) and file.dark (whether the theme is dark)
    Ok(Picture { svg: diagram(&file.text)? })
}
```

- The extension gets the file's name and text, not its path, and needs no `files` permission for
  it. While it draws, and while it starts for a drawing, only
  `log`, `setting` and `platform` answer.
- It gives an SVG, of at most 32 MB. Glint draws it: its texts in the view's `fonts` first, then in
  the system's, so do not write fonts into it. A picture in it must be written into it (`data:`):
  Glint opens no file and no address an SVG names.
- The picture lies on the window: what it leaves free shows the window's background, and a copied
  picture has that background too. So draw one only where the file asks for a color of its own.
- An `Err` is a sentence for the person. When there is a picture of an earlier text it stays, with
  the sentence above it.
- One drawing runs at a time, and of the changes that come meanwhile only the last is drawn. A
  drawing has 10 seconds.
- A view works in a folder that is not trusted too: it starts nothing and reads only the file that
  is open. With `glint.smartMode` off the file opens as text.

A file whose name fits opens in the view of the extension that was installed first.
`workbench.editorAssociations` in the person's settings decides otherwise: `"default"` is the text,
and another view is named by its id.

```jsonc
"workbench.editorAssociations": { "*.flow": "default", "*.chart": "flow.diagram" }
```

#### Let the view edit its file (API 0.3)

The [board example](../infra/extensions-registry/examples/board) shows the whole extension.
Run `scripts/build-extension-fixtures.sh`, install the folder `target/extension-fixtures/board`
with **Extensions: Install Extension from Location…**, and open the example's `example.board`. Click a box to
select it. Drag the box or its bottom right handle. Double-click or press Enter to rename it,
and click beside it when the name is done. Backspace deletes it. Undo, Redo and Save act on the open document.

Use the guest crate's `v0_3` feature and set `code.api` to `"0.3"`. Keep `draw` for a read-only
file. Add these fields to the view that can edit the file.

```json
"edits": true,
"actions": [
  { "id": "board.rename", "title": "Rename Box", "key": "enter", "icon": "pencil",
    "l10n": { "ru": { "title": "Переименовать блок" } } }
]
```

Glint asks about editing at install time and again when an update adds it. Each action is
a command with an id starting with the extension's id and a dot. It appears in the command
palette while the view is in front. A binding in `keymap.json` can replace the default.
Default keys apply only with the keyboard on the canvas. Glint's keys take precedence,
apart from `ctrl+g` and `ctrl+shift+g`, which Go to Line and the Git tab leave to a view
with an action on them. A symbol or digit with Shift is written by its key: `shift+1`,
`cmd+shift+.`.

An action with `"toolbar": true` needs an `icon`. Glint collects those buttons above
the canvas in manifest order. Give a choice a `group` instead to put it in the style
menu. Use `l10n.ru.group` for a Russian heading. To make a row of colors, give each
choice a `swatch` of `#RRGGBB` or `transparent`. Return `enabled` and `on` with each
action state. The view decides what a click changes and which choices are active.

```json
"actions": [
  { "id": "board.box", "title": "Box", "icon": "square", "toolbar": true,
    "key": "r", "alternateKeys": ["2"], "l10n": { "ru": { "title": "Блок" } } },
  { "id": "board.blue", "title": "Blue", "group": "Background", "swatch": "#a5d8ff",
    "l10n": { "ru": { "title": "Голубой", "group": "Фон" } } }
]
```

`alternateKeys` lists other defaults for the same action. Rebinding the command
replaces all its defaults. Glint maps `cmd` to Ctrl on Windows and Linux. A tool can
use bare 0 and 1 in place of the viewer's zoom keys. An enabled `escape` action may
finish a series of clicks between presses. Losing a drag still sends `Cancelled`.

The canvas has keys of its own, which an action of the view may take over:

| Key | What it does |
|---|---|
| `cmd+=`, `cmd+-`, `cmd+0` | Zoom in, zoom out, 100% (always the canvas's) |
| `shift+1` | Show the whole drawing |
| `shift+2`, `shift+3` | Show what the marks are around. `shift+3` also brings a small shape closer |
| `pageup`, `pagedown`, with Shift | Move by a page up and down, with Shift left and right |
| `s`, `g` | Open the style menu, when an action has a `group` |

Implement `Extension::edit(view: String, session: u64, event: Event) -> Result<Answer, String>`.
See [the types](../crates/glint-extension-host/wit/v0.3/extension.wit). One instance serves
several tabs. Keep a selection or a drag by session and forget it on `Closed`.

- `Opened` gives the name, text and theme. It starts a session, including after a restart.
  Return the whole picture, its bounds and the order of its layers from back to front.
- `TextChanged` gives the new text after an outside change, including Undo and Redo. Abandon
  unfinished gestures. Glint does not echo the view's own edits. `Dark` changes the theme.
- Pointer positions and bounds are in drawing units. Multiply a distance in screen pixels by
  `units_per_pixel` to hit a handle. A newer move can take the place of an earlier move.
  Glint handles scrolling, Space-drag and the middle button. While the answer's cursor is
  `Grab` a left drag moves the camera too, which makes a hand tool. `Cancelled` ends a gesture.
- Give a layer a stable id and a standalone SVG with a size. Send only changed layers.
  Leave out its SVG when only its position changed. List the ids that went away in `removed`
  and send the full `order` only when it changes. Glint draws the marks above the layers.
- Each answer describes the cursor, marks, action states and any text field as they are now.
  A field has an upright rectangle, a font family, size, line height, alignment and a color in
  `#RRGGBB`. It may have several lines: Enter and Shift+Enter start a new one, and Escape,
  Cmd+Enter (Ctrl+Enter) or a click elsewhere ends the typing. Tab and Shift+Tab move the selected
  lines by four spaces. Give `wrap` a width to break long lines at it, for example in a shape. The
  lines stand together as `align` says, and each starts at the left while the person types.
  `Typed` gives the whole field, and comes only when the text has changed. Finish the edit on
  `TypingEnded`.
- To handle Glint's own clipboard commands, enable the special action states
  `edit.copy`, `edit.cut` and `edit.paste` in the answer. They need no manifest entries.
  Only a user paste sends text to the view, with the visible center in drawing units.
  Only `Copy` and `Cut` can return `clipboard` text (up to 32 MiB). Copy cannot edit the
  file. Returning no text on Copy asks Glint to copy the picture. A Cut that changes
  the document must supply the text in the same answer. Glint validates both together.
  A native text field handles its own clipboard commands.
- Preview a gesture with layers alone. At release send `edits` for the text you were given,
  including your own earlier edits. They are ordered, disjoint ranges of UTF-8 bytes.
  Glint checks the whole list against the same document version before applying it in one
  undo step. There is no path in an edit. The only host calls while editing are `platform`,
  `log` and `setting`.

### Panels

A panel is a tool tab. The extension chooses the sections, rows, labels and actions.
Glint builds the controls with Glint Kit and handles focus, navigation and replies.
A panel needs Glint 0.12, API 0.2 and the SDK feature `panels`. The feature adds the
optional export in [panel.wit](../crates/glint-extension-host/wit/panels/panel.wit).
Existing commands, hooks and file views need no changes. A filter's `count`, an action's
`icon`, the `key` of a menu choice and a section's `tone` need Glint 0.13. Glint 0.12
refuses a view that has any of them, so ask for `>=0.13.0` when you use them.

```jsonc
"glint": ">=0.12.0",
"code": { "wasm": "extension.wasm", "api": "0.2" },
"contributes": {
  "panels": [{
    "id": "progress.show", "title": "Progress",
    "l10n": { "ru": { "title": "Ход работы" } },
    "statusBar": true, "access": ["tasks"]
  }]
}
```

Each panel id is a command id, starting with the extension id and a dot. Here the
extension id is `progress`. Use the command in the palette or bind it in `keymap.json`.
It opens the panel on the right and finds it again even after it moves. An extension
can have up to eight panels. Leave out `statusBar` for a panel with no status item.
The status item opens the same command. Until first use it shows the manifest title.

#### Build and try the example

[Activity](../infra/extensions-registry/examples/panel) is a standalone Rust example.
In a Glint checkout with the pinned toolchain, run

```bash
rustup target add wasm32-wasip2
scripts/build-extension-fixtures.sh
```

The script builds the examples and checks them against the store rules offline.
In a build of this checkout, use **Extensions: Install Extension from Location…** on
`target/extension-fixtures/panel`. Open a trusted project with Smart Mode on, then
click **Activity** in the status bar. Review the access, try the filters, open a
task and hide a row until it changes. The local copy uses the checkout's version so it
also works before release day. Keep the 0.13 minimum in the source you submit: the
example uses `count` and `icon`.

To make your own, use `features = ["panels"]` on `glint-extension-api`, add
`serde_json` and implement `Extension::update_panel`. For the manifest above the
whole guest can be as small as this.

```rust
use glint_extension_api::Extension;
use serde_json::{Value, json};

struct Progress;

impl Extension for Progress {
    fn update_panel(_id: String, input: String) -> Result<String, String> {
        let input: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        let tasks = input["tasks"].as_array().ok_or("Expected tasks.")?;
        let caption = if input["locale"] == "ru" { "Задачи" } else { "Tasks" };
        let rows: Vec<_> = tasks.iter().take(40).map(|task| json!({
            "id": task["id"], "target": task["id"],
            "title": task["title"], "detail": task["project"]
        })).collect();
        Ok(json!({
            "status": {"text": format!("{} {}", caption, tasks.len())},
            "sections": [{"id":"work", "title":caption, "count":tasks.len(), "rows":rows}]
        }).to_string())
    }
}

glint_extension_api::register!(Progress);
```

#### Access and lifetime

The manifest lists access **per panel**. The first time someone opens a panel with
access, Glint asks for it before sending data. Each change to the requested access
is checked at install or update. A linked folder that adds access must be installed
again. Use the smallest set that works.

| Access | What the panel gets |
| --- | --- |
| `chats` | Titles and activity of live chats, their relationships and pending questions |
| `tasks` | Work summaries, stages, activity and available review status |
| `reply` | With `chats`, the option to display Glint's answer controls on a current question |
| `storage` | An independent local JSON value for this panel across restarts |
| `notifications` | A plain message in Glint under the extension's name, at most once every 30 seconds |

One active panel has a shared view across eligible project windows. The person can
see titles and questions from **all** open, trusted projects that allow the extension
and have Smart Mode on. Titles and questions may contain sensitive text. Closing a tab
leaves an activated panel available in the session. Disabling it in a project removes
that project's tab, status item and sources. With no eligible window, updates and timers
stop. Disabling the extension globally or removing it drops its sessions and queued
replies. A new session needs a new grant. Local state belongs to the extension id and
panel id on the device. It can outlive the installation. Store preferences and opaque
keys there, and avoid saving project content.

Each call gets a fresh instance. Only `platform`, `log` and the extension's own
`setting` work during the call. A panel reads the user's value or the declared default. Project overrides stay in their own project. It cannot run a Glint command, edit a document, open a
URL or fetch a file. Do not print user data. The host writes log output to disk.

#### Input

The second argument is JSON text. Keys absent from a future version should be
handled like unknown fields. All times except `offsetSeconds` use Unix milliseconds.

| Key | Meaning |
| --- | --- |
| `version` | The panel JSON format, currently `1` |
| `now`, `offsetSeconds`, `locale` | Current time, local UTC offset in seconds and `en` or `ru` |
| `event` | One of the events below |
| `memory`, `state` | The last successful response's temporary and saved values, initially `null` |
| `chats`, `tasks` | Current arrays, empty without the corresponding access |
| `partial` | A source failed or the input reached a limit. Keep unseen entries when reconciling saved data. |

Glint projects the live chat list and the latest Work snapshots. When Work has
not started, an authorized panel reads the task index in the background without
starting the runner or scanning chat history. The snapshot has at most 1,024 chats and tasks combined, 512 tasks
per folder, 16 question groups per chat and 3 MiB of source data. The complete call
is limited to 4 MiB.

- Both arrays have `id`, `title`, `project` (folder name), `projectId`, `status`,
  `machine`, `updatedAt` and `pullRequest`. Use opaque ids to join rows. Labels can
  repeat. A pull request has `number` and `state` when available. Unavailable fields
  such as `machine` or `pullRequest` are `null`.
- A chat also has `agent`, `session` (an opaque key when known), `parent` (chat id),
  `task` (task id when both sources are allowed), `main`, `terminal`, `offline`,
  `startedAt`, `questions`, `permissionCount` and `formCount`. Its status is
  `waiting`, `working`, `finished` or `idle`. Its live id lasts only for this run.
  `updatedAt` is the ordering time used by the chat list.
- A question group has `id`, `acceptsText` and `items`. Each item has `text`,
  `choices`, parallel `descriptions`, `multiple` and the optional zero-based
  `recommended` index. Use a group's id as a row target for a reply. The guest gets
  no protocol request ids, tool arguments, form contents or submitted answers.
- `projectId`, `session` and a task's `id` stay the same after a restart and in later
  versions of Glint, so saved preferences can refer to them.
- A task also has `number`, `stage`, `ready`, `reviewed`, `template` and `created`
  (the date as written). Its status is `waiting`, `working`, `queued`, `idle` or
  `done`. Its pull request can include `checks`. Use the task id across folders.
  A number belongs to one task directory in one project. Changing
  `glint.work.folder` can give a new task the same number and a different id.

Glint calls the panel when its sources change. Repeated source updates coalesce.
Until the next view is in, the last one stays, without the rows of chats and tasks that
are gone. It goes at once when a folder closes or no longer allows the extension.
Each gesture arrives with the latest snapshot. Read `event.type` to tell them apart.

| Type | Other fields |
| --- | --- |
| `open`, `sync`, `refresh`, `settings`, `timer` | None |
| `filter`, `expand`, `collapse` | `id` of the filter or row |
| `section` | `id`, `open` |
| `action` | `id`, `owner` (section or row id, empty at the top) and `option` for a menu choice |
| `reply` | Question group `id` and `sent` after the host tries to send an answer |

#### Return value

Return one complete JSON object, or a short error sentence. An empty object is
valid. Unknown properties and invalid targets reject the whole response, including
its state and timer. Return the previous state again to keep it. Glint validates
the [view and its limits](../crates/glint-extensions/src/glint/panel.rs) before showing it.

| Optional key | Value |
| --- | --- |
| `title`, `description`, `empty` | The header's two lines and the label when there are no sections |
| `status` | With `statusBar`, a tag with `text`, optional `tooltip` and `tone` of `neutral`, `warning`, `danger` or `success` |
| `filters` | Up to 64 objects with `id`, `label`, optional `selected` (at most one), optional `target` to use a chat's mark and optional `count` |
| `actions` | Buttons with `id`, `label`, an optional `icon` and an optional letter `key` or menu `options` with `id`, `label` and an optional letter `key` |
| `sections` | Up to 32 objects with `id`, `title`, optional `collapsed`, `count`, `tone`, `actions` and `rows` |
| `memory`, `state` | JSON of up to 64 KiB each. Omission resets the value. Only `state` needs `storage`. |
| `wakeAt` | Request a `timer` event at a Unix millisecond timestamp. The interval is clamped to one second through one day. Return a later deadline again if needed. |
| `notify` | With `notifications`, a short message for Glint's notification list |

Section and row ids share a namespace. Each row has a unique `id` and a `title`. It may also have
`detail`, `meta`, a `badge` (a tag), `target`, `body`, `details` (folds with
`title` and `text`), `actions` and `reply`. Return at most 256 rows. Use stable ids
of 1–128 ASCII letters, digits, dots, underscores, colons or hyphens. A target must
come from this snapshot. It lets the person open the corresponding chat or task.

- A filter's `count` stands after its label, zero too, or on the corner of a chat's mark, where
  zero is not drawn and more than nine is "9+". A press on the selected filter sends the `id` of the first one, so put the
  filter that shows everything first.
- An action's `icon` is `clock`, `check`, `undo` or `archive`. A row's action with an icon
  stands in the row's corner, seen on an open row, under the pointer and under the cursor.
  An action without one is a button at the bottom of an open row.
- A section's `tone` is a tag's, drawn as a dot before the heading.

Glint draws an open row in place, with the icon that opens its `target` and your icons in
its corner. While the list has focus these keys work, and `?` lists the ones that do
something at that moment, yours after Glint's.

| Key | What it does |
| --- | --- |
| J, K, arrows up and down | Move between rows |
| Enter | Sends what the person marked or wrote in the open row, or else the recommended answer, which it only marks where several can be given. Opens or closes a row that has neither |
| Space, arrows left and right, Escape | Open and close a row |
| 1–9 | Choose an answer of the open row by its number |
| C | Opens the row's chat or task |
| ? | Shows the shortcuts |
| ⌘Z (Ctrl+Z on Windows and Linux) | Takes back the latest reply that has not gone yet |

A `key` is an ASCII letter other than J or K, or `?`. An extension that takes C or `?` for
one of its own actions keeps it. An action with a menu has no `key` of its own. Each choice
of the menu can have one, which works with the menu closed. A row's keys must differ from
each other. A row shortcut takes precedence over a panel shortcut. No key typed in a
question input is forwarded to the extension.
Bind `glint.extensions.refreshPanel` in `keymap.json` to refresh the focused panel, and
`glint.extensions.undoPanelReply` to take back a pending reply with another key.
Use `glint.extensions.openPanelSource` to open the selected chat or task.

With `reply` access, set `"reply": {"undoMs": 3000}` on a question row to allow
three seconds for Undo. The default is zero and the maximum is one minute. Glint
draws the chat's actual question, choices and text input.

- With time to undo, one press on a choice answers. The row then says what is being sent
  and has Undo. Several rows can wait at once, each with its own Undo. A closed row with a
  single question offers its recommended answer under the pointer and the cursor.
- The second line of a closed row is the question and then `detail`, "Where should it stop? ·
  glint". An open row has the question over its choices, so its second line is `detail` alone.
  Leave the question out of `detail`, or it stands there twice.
- With `undoMs` at zero nothing could be taken back, so a press only marks a choice, a
  button sends it, and a closed row offers nothing.
- Several questions are asked one after the other, and the reply goes after the last one.
- Under the choices Glint shows the agent's last words before it asked, or what a waiting
  permission is for. They come from the chat and are not in the panel's input.

Glint checks the project, permissions, live chat and original request again before
sending. The extension
cannot supply a reply. The host limits each typed answer to 4096 UTF-8 bytes and
keeps checked options alongside extra text on multiple-choice questions. A reply
counts as sent only after the agent's input accepts the complete line. A failed
write returns a still-current question to the person. A resumable session
on another computer can appear as waiting. Open that chat to reply so its
own queue can handle a disconnect. Commands, permission requests, special
forms and merges stay in their usual interfaces.

### Settings

`configuration` adds settings. A key starts with the extension's id and a dot, and has a `type`
(`string`, `number`, `integer`, `boolean`, `array`), a `default` and a `description`; `enum`,
`minimum`, `maximum` and `items` are optional. The keys are checked in `settings.json` as Glint's
own are and have a section on the Settings page. `host::setting("lua-tools.style")` gives the
value as JSON text. An extension reads its own keys only.

### Limits, and when it fails

Glint loads the code at its first call. A hook or panel update has 2 seconds of its own
running, a command 30 and a drawing 10. An editing view has 2 seconds for a pointer's move and 10
for every other event. Waiting for the person or a download does not count.
The memory limit is 256 MiB. A panel can return up to 1 MiB of JSON or 4 KiB of error text.

A call that fails, crashes or runs past a limit is said once, for example "The Lua Tools
extension stopped: it ran past its time." The code starts afresh at its next call, so keep
nothing important in memory. After the third stop in ten minutes it stays off until Glint
restarts. Return an `Err` with a sentence for the person when something is missing: say what, and
what to do about it.

## What an extension may do

Glint writes what an extension may do from its manifest, and shows it in the Installed
tab before anything runs:

- "Downloads typescript-darwin-arm64 7.0.2 from registry.npmjs.org, SHA-512 checked"
- "Runs it as the language server of TypeScript, TypeScript JSX, JavaScript and JavaScript
  JSX files, in trusted folders, with your user's rights"
- "Runs shfmt as the formatter of Shell Script files, in trusted folders, with your user's
  rights"
- "Runs it as the formatter and linter of Python files, in trusted folders, with your
  user's rights" (a tool)
- "Shows .flow files in a view of its own"
- "Reads live chat titles, questions and activity in trusted projects"
- "Keeps panel data on this device"
- "Color themes: Dusk, Dusk Soft"
- "Connects your agents to mcp.linear.app" and "Signs in through Glint (OAuth), once for every agent, or with
  a Linear API key kept in your keychain." (a connector)

An extension with code says so and names each thing its code may do beyond the sandbox:

- "Runs code in Glint's sandbox"
- "May run lua-language-server"
- "May read the project's files"

Without the last one the code still sees the file you run its command on.

The programs an extension starts are not sandboxed: a language server runs with your
rights, as in every editor. Whatever its manifest says, an extension never runs a program
other than its downloads or the programs its manifest names, never runs anything in a
folder that is not trusted or with `glint.smartMode` off, and never reaches the network
except for its downloads. Glint manages downloads and the panel's optional saved state.
An extension starts when a file of its languages opens or you invoke its command or panel.

## Turning an extension off

**Extensions: Disable Extension** (`glint.extensions.disable`, `{"id": "…", "scope":
"user" | "project"}`) and **Extensions: Enable Extension** (`glint.extensions.enable`)
write `glint.extensions.disabled`: in your settings it is off everywhere, in a project's
`.glint/settings.json` it is off in that project too (and for everyone who opens the
project, if the file is committed). A disabled extension gives nothing; its files and
downloads stay. In the Installed tab, ⌥↵ (Alt+Enter) disables or enables the selected
one, and ⌘↵ (Ctrl+Enter) uninstalls it.

## Publishing

Glint's store is built from the public repository
[glinthq/extensions](https://github.com/glinthq/extensions), whose README says every step;
its first contents are in this repository's `infra/extensions-registry/`. In short:

1. Put the extension in a public GitHub repository, with a licence file (`LICENSE`,
   `LICENCE` or `COPYING`) and an OSI-approved licence in `license`.
2. Set `publisher` to the repository's GitHub owner, in lower case.
3. Open a pull request on `glinthq/extensions` that adds `entries/<id>.json`:

   ```json
   { "repository": "https://github.com/you/your-extension", "commit": "<the full SHA>", "path": "" }
   ```

4. CI checks it with `glint-store check`, the same code Glint uses: the manifest's checks,
   the id free or yours, a newer version, a `glint` range no lower than the first Glint that
   reads the fields you use, the licence, every download against the checksum you pinned,
   and an archive of at most 20 MB and 2,000 files with no links. If the extension has code, CI
   builds it from its source with `cargo build --release --locked`, on a machine that holds
   no secret. The bot comments the
   permission sentences Glint will show, in English, and marks **needs review** each one
   that asks for
   something new.
5. The team reviews it: the source and manifest of a first version, the bot's comment for an
   update. When it is merged, CI builds the archive from your source at that commit, uploads
   it, and signs a new index. Glint installs it from the Glint tab, and updates to your next
   version by itself unless it asks for a new permission, which waits for the person.

You can run the checks yourself before the pull request, from the Glint repository:

```bash
cargo run -p glint-extensions --bin glint-store -- check path/to/your-extension --owner your-github-name
```

For an extension with code this runs its `cargo build`, build scripts included.

The store never takes an uploaded archive or binary, and publishing needs no account in it. A version that
turns out to be malicious or dangerous is withdrawn: every Glint removes it at its next
check and says why.

## Installs, ratings and reviews

Glint shows how often an extension of the store was installed and how people rate it. Both are
hints. An install counts once a day for each internet address, so one computer cannot run a count
up, but many can; updates do not count.

Anyone with a GitHub account at least 30 days old can rate an extension from its page in Glint: one
to five stars and, if they like, up to 1,000 characters. One account has one review of an
extension, and can change or delete it. The extension's publisher cannot rate it. A list shows the
average once there are three ratings. Anyone signed in can report a review, and Glint's team reads
the reports by hand and hides what is spam, abuse or not about the extension.

What the store keeps about people:

- **For counts:** nothing about a person. It keeps the number of installs for each extension and
  day. To count an address once, it keeps a hash of it, made with a random value that changes every
  day; both are deleted when the day is over. It never stores the address.
- **For a review:** the GitHub account's id, its login and the day it was created, the stars, the
  text, and when it was written and changed. Everyone sees the login with the review. Deleting the
  review deletes all of it, unless the team hid it: then what is said of the account stays, without the
  stars and the text, so that the account cannot post another.
- **For a report:** the account that reported, the reason and the date. Only the team sees them.

Glint signs in to the store with GitHub's own page, apart from the sign-in for GitHub Actions. It
gets a token that can only read a public profile, sends it once to `extensions.tryglint.dev`, which
reads the login and discards it, and keeps the store's own session in the system's keychain for 90
days. Someone who does not sign in sends the store nothing about themselves: only which archive they
download, and whether it is an install or an update.
