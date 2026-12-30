# WASI 0.2.12

These files are the WASI 0.2.12 WIT packages exactly as the crate `wasmtime-wasi` 51.0.0
ships them (`src/p2/wit/deps/`, from crates.io). They come from the WebAssembly/WASI
repository and are under the Apache License 2.0 with the LLVM exception, as that crate is.

Glint does not depend on `wasmtime-wasi`, which needs tokio. It reads these files to generate the
host side of the interfaces it gives an extension, listed in `../given.wit`, and implements them
itself.

Change them only together with the wasmtime version, from the same crate.
