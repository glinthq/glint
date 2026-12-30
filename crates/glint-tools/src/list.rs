//! Keyboard navigation shared by every list-like tool (Files, Git, Search,
//! Structure, Problems, Welcome): GPUI actions mapped to VS Code's `list.*`
//! command ids, and a helper for clamped selection movement.
//!
//! Each tool handles these actions in its own key context (`Files`, `Git`, …);
//! [`crate::bind_default_keys`] binds the default keys in every context.

use glint_theme::Platform;
use gpui_kit::{Action, KeyBinding};

gpui_kit::actions!(
    glint_tools,
    [
        /// Move the selection down (`list.focusDown`).
        SelectNext,
        /// Move the selection up (`list.focusUp`).
        SelectPrevious,
        /// Select the first row (`list.focusFirst`).
        SelectFirst,
        /// Select the last row (`list.focusLast`).
        SelectLast,
        /// Move one page down (`list.focusPageDown`).
        SelectPageDown,
        /// Move one page up (`list.focusPageUp`).
        SelectPageUp,
        /// Expand the selected node, or step into it (`list.expand`).
        ExpandSelected,
        /// Collapse the selected node, or step to its parent (`list.collapse`).
        CollapseSelected,
        /// Open / activate the selected row (`list.select`).
        OpenSelected,
        /// Preview the selected row, or toggle it (`list.toggleExpand`).
        PreviewSelected,
        /// Cancel the current inline edit, confirmation or filter (`list.clear`).
        Cancel,
    ]
);

/// Rows moved by one page step.
pub const PAGE: isize = 10;

/// VS Code command ids of the shared list actions.
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("list.focusDown", Box::new(SelectNext)),
        ("list.focusUp", Box::new(SelectPrevious)),
        ("list.focusFirst", Box::new(SelectFirst)),
        ("list.focusLast", Box::new(SelectLast)),
        ("list.focusPageDown", Box::new(SelectPageDown)),
        ("list.focusPageUp", Box::new(SelectPageUp)),
        ("list.expand", Box::new(ExpandSelected)),
        ("list.collapse", Box::new(CollapseSelected)),
        ("list.select", Box::new(OpenSelected)),
        ("list.toggleExpand", Box::new(PreviewSelected)),
        ("list.clear", Box::new(Cancel)),
    ]
}

/// Default keys of the list actions in `context` on `platform`. The Emacs keys
/// Ctrl+N / Ctrl+P move through a list on macOS only: elsewhere they are New File and
/// Go to File, and a list's own binding would take them from the workspace.
pub fn key_bindings(context: &'static str, platform: Platform) -> Vec<KeyBinding> {
    let ctx = Some(context);
    // Tab goes to the buttons and the boxes of a tool and of its question: these keys press and
    // tick them.
    let rows = format!(
        "({context}) && !{} && !{}",
        glint_kit::button::KEY_CONTEXT,
        glint_kit::checkbox::KEY_CONTEXT
    );
    let mut bindings = vec![
        KeyBinding::new("down", SelectNext, ctx),
        KeyBinding::new("up", SelectPrevious, ctx),
        KeyBinding::new("home", SelectFirst, ctx),
        KeyBinding::new("end", SelectLast, ctx),
        KeyBinding::new("pagedown", SelectPageDown, ctx),
        KeyBinding::new("pageup", SelectPageUp, ctx),
        KeyBinding::new("right", ExpandSelected, ctx),
        KeyBinding::new("left", CollapseSelected, ctx),
        KeyBinding::new("enter", OpenSelected, Some(&rows)),
        KeyBinding::new("space", PreviewSelected, Some(&rows)),
        KeyBinding::new("escape", Cancel, ctx),
    ];
    if platform.is_mac() {
        bindings.push(KeyBinding::new("ctrl-n", SelectNext, ctx));
        bindings.push(KeyBinding::new("ctrl-p", SelectPrevious, ctx));
    }
    bindings
}

/// Moves a selection by `delta` rows in a list of `len` rows, clamping at both
/// ends (trees do not wrap). With no selection, down selects the first row and
/// up the last one.
pub fn step(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    Some(match current {
        None if delta >= 0 => 0,
        None => last,
        Some(ix) => ix.min(last).saturating_add_signed(delta).min(last),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_clamp_and_start_at_the_ends() {
        assert_eq!(step(None, 1, 0), None);
        assert_eq!(step(None, 1, 5), Some(0));
        assert_eq!(step(None, -1, 5), Some(4));
        assert_eq!(step(Some(0), -1, 5), Some(0));
        assert_eq!(step(Some(4), 1, 5), Some(4));
        assert_eq!(step(Some(2), PAGE, 5), Some(4));
        assert_eq!(step(Some(9), -1, 5), Some(3));
    }
}
