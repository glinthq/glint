# glint-extension-api

Write extensions for [Glint](https://tryglint.dev) in Rust.

An extension's code is a WebAssembly component built for Glint's extension API 0.1
(`glint:extension@0.1.0`, in `wit/v0.1/extension.wit`). Glint runs it in a sandbox: on its own
thread, 2 s of its own running for a language-server hook and 30 s for a command, 256 MB of
memory, no network, and no files but the project's when its manifest asks for them.

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
glint-extension-api = { git = "https://github.com/glinthq/extensions" }
```

```rust
use glint_extension_api::{Extension, Level, host};

struct WordCount;

impl Extension for WordCount {
    fn run_command(_id: String, _args: String) -> Result<(), String> {
        let document = host::active_document().ok_or("No document is open.")?;
        let words = document.text.split_whitespace().count();
        host::notify(Level::Info, &format!("{words} words"), &[]);
        Ok(())
    }
}

glint_extension_api::register!(WordCount);
```

```text
cargo build --release --target wasm32-wasip2
```

An extension that shows a file as a picture is built for API 0.2, which Glint 0.12 and newer
give. The crate's feature `v0_2` turns it on, and the manifest says `"api": "0.2"`:

```toml
glint-extension-api = { git = "https://github.com/glinthq/extensions", features = ["v0_2"] }
```

```rust
use glint_extension_api::{Extension, Picture, ViewFile};

struct Drawing;

impl Extension for Drawing {
    fn draw(_view: String, file: ViewFile) -> Result<Picture, String> {
        let color = if file.dark { "white" } else { "black" };
        let lines = file.text.lines().count();
        Ok(Picture {
            svg: format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="40">
                     <text x="10" y="25" fill="{color}">{lines} lines</text>
                   </svg>"#
            ),
        })
    }
}

glint_extension_api::register!(Drawing);
```

A picture may take 10 s of the extension's own running, and its SVG 32 MB. The SVG's text is
drawn with the fonts the manifest's view names, by the family name inside the font file.

An editing view uses feature `v0_3`, `"api": "0.3"` and `"edits": true` in its view.
Implement both `draw` for a read-only document and `edit` for a writable one.
The [board example](../examples/board) previews a drag by moving a layer and
returns a document edit at release. The [API](wit/v0.3/extension.wit) describes
events, layers, marks, the native text field and byte offsets.

To add a native tool panel, enable the `panels` feature. It includes API 0.2 and adds
the optional `update-panel` export in [panel.wit](wit/panels/panel.wit). Declare each
panel's command id, title and access in `contributes.panels`. Implement
`Extension::update_panel(id: String, input: String) -> Result<String, String>`.
The input is a JSON snapshot with an event. Return the next view as JSON or a short
error message. Each call has a fresh instance and two seconds of guest time. The host
draws the view, owns the controls and checks every target.

See the [panel example](../examples/panel) for filters, a status item, local state and
questions, [word-count](../examples/word-count) for a command and
[server-hook](../examples/server-hook) for a language server. Glint's
`docs/EXTENSIONS.md` describes the data format and each permission.

The registry builds an extension's component from its source with its own pinned
toolchain. Publish the source; an uploaded `.wasm` is never taken.

The WIT files here are the same as the ones in Glint (`crates/glint-extension-host/wit/`), and
a test there keeps them the same.
