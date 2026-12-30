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

Two examples are in `../examples`: `word-count` (a command) and `server-hook` (a language
server whose command depends on a file in the project). How to write the manifest, and what
each permission allows, is in Glint's `docs/EXTENSIONS.md`.

The registry builds an extension's component from its source with its own pinned
toolchain. Publish the source; an uploaded `.wasm` is never taken.

The WIT files here are the same as the ones in Glint (`crates/glint-extension-host/wit/`), and
a test there keeps them the same.
