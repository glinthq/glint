//! YouTrack for Glint, without any UI and read only: what `glint-app` builds "Take from YouTrack…"
//! on.
//!
//! - [`address`] — a server's base address from what people paste (with a path, an issue's
//!   link, a board's), and the issues a text links to.
//! - [`client`] — a blocking client of the server's REST API over `ureq`: who the token
//!   belongs to, a page of a query's issues, one issue whole, what became of linked issues,
//!   and a file's bytes. It sends `GET` and nothing else: Glint never changes YouTrack. The
//!   token goes only to the connected address.
//! - [`model`] — issues as Glint uses them, with custom fields as text.
//! - [`error`] — what goes wrong, in the kinds the UI treats differently.
//! - [`fake`] — a stand-in server for tests: no test talks to a real YouTrack.
//!
//! No GPUI and no tokio: the calls block, and the app runs them on a background thread.
//!
//! ```no_run
//! use glint_youtrack::{Address, Client, Token};
//! let address = Address::parse("https://yt.example.com/issue/ADM-12").expect("an address");
//! let client = Client::new(address, Token::new("perm:…").expect("a token"));
//! println!("Connected as {}", client.me()?.shown_name());
//! for row in client.issues("for: me #Unresolved", "", 0)? {
//!     println!("{} {}", row.id, row.title);
//! }
//! # Ok::<(), glint_youtrack::Error>(())
//! ```

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod address;
pub mod client;
pub mod error;
pub mod fake;
pub mod model;

pub use address::{Address, is_issue_id};
pub use client::{Asked, Client, Linked, MAX_FILE, PAGE, Token};
pub use error::Error;
pub use model::{Attachment, Comment, Field, Issue, IssueRow, User};
