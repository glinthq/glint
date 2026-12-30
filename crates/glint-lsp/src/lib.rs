//! Language servers, without UI.
//!
//! Glint runs the language server a project or its person already has
//! (rust-analyzer, typescript-language-server, Pyright, gopls), or one an
//! extension brings with the program it downloads (see [`catalog`]), and
//! talks to it over its stdio with JSON-RPC, as the Language
//! Server Protocol says. Nothing here depends on GPUI: the app gives the
//! [`Manager`] the documents it opens and edits, and shows the [`Event`]s it
//! reports.
//!
//! | Piece | What it does |
//! |---|---|
//! | [`Manager`] | One server per known server and project root, started when a file of its languages opens; every open document synced to it; restarted after a crash (five in three minutes and it stays down). |
//! | [`Server`] | One session: `initialize`, `didOpen` / incremental `didChange` / `didSave` / `didClose`, answers to what the server asks (`workspace/configuration`, registrations, progress), completion, hover, definition, formatting. |
//! | [`Client`] | The connection: `Content-Length` framing, one ordered outbox held back until `initialize` is answered, requests that cancel when dropped, every server request answered. Three threads, no async runtime. |
//! | [`Encoding`] | Byte offsets against the server's columns (UTF-8, UTF-16 or UTF-32, as negotiated). |
//! | [`features`] | Completion items, hovers, locations and edits in Glint's terms: byte ranges, Markdown, paths. |
//! | [`fake`] | A stand-in server, in-process, for tests and screenshots. |
//!
//! Requests block on [`Response::wait`] or are awaited: either way, not on
//! the UI thread.
//!
//! ```no_run
//! use std::sync::Arc;
//! use glint_lsp::{Events, Manager, Signal, SystemLauncher};
//! use glint_text::Rope;
//!
//! let events = Events::new(Signal::new());
//! let manager = Manager::new(events.clone(), Arc::new(SystemLauncher));
//! let root = std::path::Path::new("/work/app");
//! let file = root.join("src/main.rs");
//! let text = Rope::from_str("fn main() {}\n");
//! manager.open(&file, "rust", root, &text);
//! // Later, off the UI thread:
//! if let Some(server) = manager.server_for(&file)
//!     && let Ok((answer, encoding)) = server.hover(&file, &text, 3)
//! {
//!     let hover = answer
//!         .wait(std::time::Duration::from_secs(5))
//!         .ok()
//!         .and_then(|value| glint_lsp::features::hover(value, &text, encoding));
//!     println!("{hover:?}");
//! }
//! for event in events.drain() {
//!     println!("{event:?}");
//! }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod catalog;
mod client;
mod event;
pub mod fake;
pub mod features;
mod framing;
pub mod links;
mod manager;
mod position;
pub mod rpc;
mod server;
mod signal;
pub mod uri;

/// The bodies of the fuzz targets (`fuzz/`): built for tests and with the `fuzzing` feature only.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing;

pub use client::{Client, Error, Exit, Incoming, Responder, Response, Transport};
pub use event::{
    Diagnostic, Event, Level, Progress, Remedy, ServerId, ServerState, Severity, Unavailable,
};
pub use gen_lsp_types as types;
pub use manager::{
    Config, DOWNLOAD_TOKEN, FetchError, Fetcher, LaunchError, Launcher, Manager, Status,
    StatusState, SystemLauncher, find_program, locate_on,
};
pub use position::Encoding;
pub use server::{
    Capabilities, CompletionCaps, FormattingOptions, Options, Server, Sync, read_text,
};
pub use signal::{Events, Signal, Wait, within};
