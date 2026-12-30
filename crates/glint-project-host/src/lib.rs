//! # glint-project-host
//!
//! What belongs to a folder rather than to the window that shows it, and what an editor's text is
//! read with. Stands on `glint-base` and `glint-extensions-ui`; the tabs and the window use it and
//! are not named here.
//!
//! | Module | What it does |
//! |---|---|
//! | [`project_host`] | A folder's host, shared by its windows: language servers, linters, formatters, links |
//! | [`documents`], [`blame`] | The open files with their git gutters, and who changed a line |
//! | [`language`], [`language_picker`] | Which language a file is in, and choosing another |
//! | [`markdown`] | Markdown made ready for the preview, and where its links lead |
//! | [`extension_host`] | The code of extensions: what asks it, and what it asks Glint for |
//! | [`file_views`] | Which view of an extension a file opens in |

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod blame;
pub mod documents;
pub mod extension_host;
pub mod file_views;
pub mod language;
pub mod language_picker;
pub mod markdown;
mod problem_detail;
pub mod project_host;
