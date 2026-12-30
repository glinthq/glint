//! # glint-work
//!
//! Work in a window: what the Work tool, the board and the task panel show and ask for is done
//! here. Agents take tasks from the queue and are held at the gates, a loop goes on until its check
//! passes, templates run on their schedules, tasks go to other machines and back, and issues come
//! from YouTrack. The views are `glint-work-ui`'s.
//!
//! No window is named here: Work's functions are written for any that answers
//! [`host::work_asks::WorkWindow`], and only `glint-app` has one. Stands on `glint-tabs` and what is
//! below it.
//!
//! | Module | What it does |
//! |---|---|
//! | [`host`] | The tasks of a window: [`host::work_asks`] is what Work and its window ask of each other |
//! | [`loops`] | Which loops run in the whole app |
//! | [`youtrack`] | The connection to YouTrack, and what is taken from it |
//! | [`task_news`] | What the person is told of a task |

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod host;
pub mod loops;
pub mod task_news;
pub mod youtrack;
