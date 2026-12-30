//! The UI-independent terminal model.
//!
//! [`Terminal`] wraps the emulator (`alacritty_terminal`), the PTY and the I/O thread. Every
//! emulator type stays inside this module (`terminal.rs`, `drain.rs`, `convert.rs`,
//! `selection_text.rs`); the rest of the crate sees only the local types
//! re-exported here, so the backend can be swapped later.

mod convert;
mod drain;
mod selection_text;
mod signal;
mod snapshot;
mod terminal;
mod types;

pub use signal::{Signal, Wait};
pub use snapshot::{CursorState, SelectionSpan, Snapshot};
pub use terminal::{
    DEFAULT_SCROLLBACK, MAX_SCROLLBACK, ShellCommand, SpawnOptions, Terminal, TerminalEvent,
    default_env,
};
pub use types::{
    Cell, CellExtra, CellFlags, CursorShape, DefaultColors, GridPoint, GridSize, Rgb, Scroll,
    SelectionKind, Side, TermColor, TermModes, dim, xterm_256,
};

#[cfg(test)]
mod tests;
