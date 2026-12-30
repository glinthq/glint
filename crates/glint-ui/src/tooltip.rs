//! Every tooltip in Glint: the kit's `Tooltip`, at most [`TOOLTIP_MAX_WIDTH`] wide.
//!
//! The width is Glint's own, a little more than shadcn's 20 rem: a long text (an agent's prompt
//! on a task row, a list of problems, a path) wraps onto several lines, and a short one keeps
//! its own width.
//!
//! ```ignore
//! use glint_kit::tooltip::TooltipTrigger as _;
//! div().id("row").tip(move |_, _| glint_ui::tooltip(text.clone()))
//! ```
//!
//! A raw `Tooltip::new` elsewhere would skip the limit; the test
//! `tests/owner_rules.rs` keeps them out.

use glint_kit::tooltip::{Tooltip, TooltipTrigger};
use gpui_kit::{App, IntoElement, Pixels, SharedString, Window, px};

/// The widest a tooltip gets; longer text wraps.
pub const TOOLTIP_MAX_WIDTH: Pixels = px(320.);

/// A text tooltip, the kit's, held to [`TOOLTIP_MAX_WIDTH`].
pub fn tooltip(text: impl Into<SharedString>) -> Tooltip {
    Tooltip::new(text).max_w(TOOLTIP_MAX_WIDTH)
}

/// A tooltip that draws its own content (several lines, a key, an icon), held
/// to [`TOOLTIP_MAX_WIDTH`] like a text one.
pub fn tooltip_element<E, F>(builder: F) -> Tooltip
where
    E: IntoElement,
    F: Fn(&mut Window, &mut App) -> E + 'static,
{
    Tooltip::element(builder).max_w(TOOLTIP_MAX_WIDTH)
}

/// The usual tooltip: a few words that never change while they are shown.
pub trait Says: TooltipTrigger {
    /// `text` at the element's side while the pointer rests on it, and as its description for
    /// assistive technology.
    fn says(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.aria_description(text.clone())
            .tip(move |_, _| tooltip(text.clone()))
    }
}

impl<E: TooltipTrigger> Says for E {}
