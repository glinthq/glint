//! glint-terminal: Glint's integrated terminal.
//!
//! Two layers:
//!
//! * **Model** ([`Terminal`], UI-independent): an `alacritty_terminal` emulator behind local
//!   types (no alacritty type is public, so the backend can be swapped). Either PTY-backed —
//!   [`Terminal::spawn`] starts the user's login shell with `TERM=xterm-256color`,
//!   `COLORTERM=truecolor` and a UTF-8 locale fallback, parses output on an I/O thread and
//!   wakes the UI through a [`Signal`] — or display-only ([`Terminal::display_only`]), fed
//!   with bytes by [`Terminal::feed`] (tests, screenshots, task output). The UI reads a
//!   lock-free [`Snapshot`] taken by [`Terminal::sync`]; resize, scrollback, selection
//!   (simple/block/word/line), title, focus reports and replies to queries live here too.
//! * **View** ([`TerminalView`], GPUI): focus, keys -> escape sequences (xterm table, see
//!   [`input::encode_key`]), text and IME through an input handler, bracketed paste, copy,
//!   mouse selection and mouse reporting, wheel scrollback, and a custom element that paints
//!   rows as batched text runs (`shape_line` on a fixed cell advance), merged background
//!   quads, geometric box/block glyphs and a block/beam/underline cursor, with ANSI 16, 256
//!   and truecolor mapped through `glint_theme::Theme::terminal`.
//!
//! Hosting notes for the app:
//!
//! * The view fills its parent (put it in an island body) and paints its own background.
//!   Font, size, line height (default theme code font, 13px, 1.45), padding, Option-as-Meta,
//!   cursor shape/blink and copy-on-select are [`TerminalStyle`] fields, set with
//!   [`TerminalView::set_style`] (map `terminal.integrated.*` settings onto them).
//! * Commands are GPUI actions in [`actions`] with their VS Code command ids
//!   ([`actions::COMMAND_IDS`]); [`bind_default_keys`] installs the platform's defaults in
//!   the [`KEY_CONTEXT`] (`"Terminal"`) key context. Everything else typed goes to the
//!   program.
//! * [`TerminalViewEvent`] reports title changes (tab title), the bell, a typed Ctrl+C and
//!   process exit.
//! * Task output without a shell: wrap [`Terminal::display_only`] in a view and stream the
//!   process output into it with [`TerminalView::feed`].
//! * Spawn PTYs on the main thread (`cx.new` closures are): see [`Terminal::spawn`].
//!
//! # Usage
//!
//! ```no_run
//! use glint_terminal::{SpawnOptions, TerminalView, TerminalViewEvent};
//! use gpui_kit::{AppContext as _, Focusable as _};
//!
//! gpui_kit::application().run(|cx| {
//!     gpui_kit::init(cx);
//!     glint_theme::init(cx);
//!     glint_terminal::bind_default_keys(cx);
//!     gpui_kit::open_window(Default::default(), cx, |window, cx| {
//!         // `cx.new` runs on the main thread, where the PTY must be spawned.
//!         let view = cx.new(|cx| {
//!             TerminalView::spawn(SpawnOptions::default(), window, cx).expect("spawn shell")
//!         });
//!         cx.subscribe(&view, |_, event: &TerminalViewEvent, cx| {
//!             if let TerminalViewEvent::Exited(_) = event {
//!                 cx.quit();
//!             }
//!         })
//!         .detach();
//!         window.focus(&view.focus_handle(cx), cx);
//!         view
//!     })
//!     // The window opens on a later turn of the event loop.
//!     .detach();
//! });
//! ```
//!
//! Display-only, e.g. in a test:
//!
//! ```
//! use glint_terminal::{GridSize, Terminal};
//!
//! let mut term = Terminal::display_only(GridSize::new(40, 5), 1000);
//! term.feed(b"\x1b[32mok\x1b[0m\r\nnext");
//! assert_eq!(term.visible_text(), "ok\nnext");
//! ```

#![warn(missing_docs)]

// GPUI's derive macros emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod actions;
mod boxdraw;
mod element;
pub mod input;
mod layout;
pub mod links;
pub mod model;
mod palette;
mod view;

pub use actions::{KEY_CONTEXT, bind_default_keys, command_actions};
pub use model::{
    Cell, CellExtra, CellFlags, CursorShape, CursorState, DEFAULT_SCROLLBACK, DefaultColors,
    GridPoint, GridSize, MAX_SCROLLBACK, Rgb, Scroll, SelectionKind, SelectionSpan, ShellCommand,
    Side, Signal, Snapshot, SpawnOptions, TermColor, TermModes, Terminal, TerminalEvent,
    default_env,
};
pub use palette::{Palette, hsla_to_rgb, rgb_to_hsla};
pub use view::{TerminalStyle, TerminalView, TerminalViewEvent};
