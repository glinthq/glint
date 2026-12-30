//! `direction`: whether the interface reads from the left or from the right.
//!
//! ```ignore
//! direction::set(LayoutDirection::Rtl, cx);
//! if direction::current(cx).is_rtl() { … }
//! ```
//!
//! It is one for the whole application, and gpui-base takes it from the system's language at the
//! start. The kit's rows, paddings and arrow keys follow it.

use gpui_kit::App;
pub use gpui_kit::base::LayoutDirection;

/// Where the interface reads from.
///
/// shadcn: `useDirection`.
pub fn current(cx: &App) -> LayoutDirection {
    LayoutDirection::global(cx)
}

/// Turns the whole application, for one that has a language of its own.
pub fn set(direction: LayoutDirection, cx: &mut App) {
    direction.set_global(cx);
}
