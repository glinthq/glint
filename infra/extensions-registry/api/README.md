# glint-extension-api

Write extensions for [Glint](https://tryglint.dev) in Rust.

An extension's code is a WebAssembly component built for Glint's extension API 0.1
(`glint:extension@0.1.0`, in `wit/extension.wit`). Glint runs it in a sandbox: on its own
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

Two examples are in `../examples`: `word-count` (a command) and `server-hook` (a language
server whose command depends on a file in the project). How to write the manifest, and what
each permission allows, is in Glint's `docs/EXTENSIONS.md`.

The registry builds an extension's component from its source with its own pinned
toolchain. Publish the source; an uploaded `.wasm` is never taken.

The WIT file here is the same as the one in Glint (`crates/glint-extension-host/wit/v0.1/`),
and a test there keeps them the same.
