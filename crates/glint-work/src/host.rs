//! The tasks of a window. The files name each other, so they are one module of the crate.

mod work;
mod work_activity;
pub mod work_asks;
mod work_cleanup;
mod work_fix;
pub mod work_loop;
mod work_machines;
mod work_picker;
mod work_runner;
mod work_schedule;
mod work_send;
mod work_youtrack;
pub mod youtrack_form;
pub mod youtrack_picker;

pub use work::WorkHost;
pub use work_cleanup::{SHOW_KEPT_COMMAND, UNDO_COMMAND};
pub use work_schedule::set_start_clock as set_schedule_start_clock;
