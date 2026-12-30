//! The constants and types that Glint's perf runner and the `#[perf]` attribute
//! (glint-perf-macros) share. Only the macro crate and the runner should use them.
//!
//! For how to run it, see the runner's own documentation in `main.rs` and
//! docs/ARCHITECTURE.md, "Measuring speed".

mod implementation;
pub use implementation::*;
