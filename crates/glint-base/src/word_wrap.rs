//! ⌥Z (`editor.action.toggleWordWrap`): soft wrap on or off for every editor of the
//! session, on top of `editor.wordWrap`.
//!
//! The setting (per language too: Markdown wraps by default) decides until ⌥Z is
//! pressed; from then on the toggle decides, until it is pressed again or the
//! app restarts. Settings are never written, as with zoom.

use glint_editor::{EditorOptions, SoftWrap};
use gpui_kit::{App, Global};

/// The session's ⌥Z choice (`None`: follow the settings). Observe it to re-apply
/// editor options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordWrapToggle {
    on: Option<bool>,
}

impl Global for WordWrapToggle {}

/// Flips soft wrap relative to what the active editor shows now (`wrapping`).
pub fn toggle(wrapping: bool, cx: &mut App) {
    cx.set_global(WordWrapToggle {
        on: Some(!wrapping),
    });
}

/// Applies the session's choice to options built from the settings: on keeps a
/// configured column (`wordWrapColumn`, `bounded`) and otherwise wraps at the view
/// width; off turns wrapping off.
pub fn apply(options: &mut EditorOptions, cx: &App) {
    match cx.try_global::<WordWrapToggle>().and_then(|t| t.on) {
        Some(true) if options.soft_wrap == SoftWrap::Off => options.soft_wrap = SoftWrap::Viewport,
        Some(false) => options.soft_wrap = SoftWrap::Off,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn the_toggle_overrides_the_setting(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            let mut plain = EditorOptions::default();
            apply(&mut plain, cx);
            assert_eq!(
                plain.soft_wrap,
                SoftWrap::Off,
                "the setting decides at first"
            );

            toggle(false, cx);
            let mut on = EditorOptions::default();
            apply(&mut on, cx);
            assert_eq!(on.soft_wrap, SoftWrap::Viewport);
            let mut column = EditorOptions {
                soft_wrap: SoftWrap::Column(80),
                ..EditorOptions::default()
            };
            apply(&mut column, cx);
            assert_eq!(
                column.soft_wrap,
                SoftWrap::Column(80),
                "a configured column stays"
            );

            toggle(true, cx);
            let mut off = EditorOptions {
                soft_wrap: SoftWrap::Viewport,
                ..EditorOptions::default()
            };
            apply(&mut off, cx);
            assert_eq!(off.soft_wrap, SoftWrap::Off);
        });
    }
}
