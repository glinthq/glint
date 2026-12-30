//! Shared helpers for the view tests: the tools' own, with the keys of Git and of the diff
//! bound too.

use gpui_kit::{AnyWindowHandle, Entity, Focusable, Render, TestAppContext, Window};

use glint_tools::test_support::views;
pub use glint_tools::test_support::views::*;

/// Opens `build` in a headless window, as [`views::open`] does.
pub fn open<V: Render + Focusable + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut gpui_kit::Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    let opened = views::open(cx, build);
    cx.update(glint_git_ui::init);
    opened
}
