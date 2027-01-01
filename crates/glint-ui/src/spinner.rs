//! The one loading spinner: shadcn's `Spinner` (Lucide `loader-circle` that turns), the
//! kit's [`Spinner`](glint_kit::spinner::Spinner).
//!
//! ```ignore
//! use glint_ui::spinner;
//! div().child(spinner(px(13.), t.text.faint, cx)).child("Assembling the task")
//! ```
//!
//! Every place that says "at work" uses this function, never a bare
//! `icon(IconName::LoaderCircle, …)`: a still loader reads as a hung one (the owner,
//! 2026-12-17, on loaders that did not turn). A rule of `tests/owner_rules.rs` keeps the icon out of
//! every other file.
//!
//! It turns in the picture that is already drawn, so a view whose words change with the time has a
//! [`Clock`](crate::Clock) for them.

use glint_kit::spinner::Spinner;
use gpui_kit::{AnyElement, App, Hsla, IntoElement, Pixels};

/// A `size` loader circle tinted `color` that turns while it is on screen.
///
/// With animations off (the theme's `workbench.reduceMotion` or the system's reduce motion)
/// it stands still: the same glyph, so the row keeps its look and width.
pub fn spinner(size: Pixels, color: Hsla, _: &App) -> AnyElement {
    Spinner::new().size(size).color(color).into_any_element()
}
