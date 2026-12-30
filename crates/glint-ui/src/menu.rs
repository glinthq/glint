//! The rows of Glint's menus, which are the kit's [`PopupMenu`].
//!
//! ```ignore
//! use glint_ui::menu::{command_row, dimmed_row};
//! menu.item(command_row(("tab-menu", 0), "Close", Some("workbench.action.closeActiveEditor"), cx)
//!         .on_click(|_, window, cx| { /* close it */ }))
//!     .item(dimmed_row(("tab-menu", 1), "Open File History", "Not in git"))
//! ```
//!
//! The kit knows no commands. Glint's rows are commands with an id, and their key comes from
//! `keymap.json`, written as the application's platform writes it: that is added here. How a row
//! and its key look is the kit's.

use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_kit::tokens;
use glint_kit::tooltip::TooltipTrigger as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, App, Div, ElementId, FocusHandle, InteractiveElement as _, IntoElement,
    OperatingSystem, ParentElement as _, Pixels, SharedString, Stateful, Styled as _,
    TestSupportExt as _, Window, div,
};

/// A menu's row: `label`, and at the right the key the keymap gives `command`, written as the
/// application's platform writes it. The caller adds `.on_click(…)`, and an `.icon(…)` if the
/// menu has them. `id` names the row's content (tests click it).
pub fn command_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    command: Option<&str>,
    cx: &App,
) -> PopupMenuItem {
    let row = plain_row(id, label);
    // Read as the menu opens: a menu lives for one choice.
    match command.and_then(|command| crate::command_key_text(command, cx)) {
        Some(key) => row.shortcut(key),
        None => row,
    }
}

/// A row that does `action` where `focus` is, and shows the key bound to it there. For a tool
/// whose keys are GPUI bindings of its own, not commands of the keymap.
pub fn action_row(
    label: impl Into<SharedString>,
    action: Box<dyn Action>,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> PopupMenuItem {
    let key = window
        .highest_precedence_binding_for_action_in(action.as_ref(), focus)
        .and_then(|binding| {
            let keystroke = binding.keystrokes().first()?;
            // Spelled as GPUI does on a Mac; the platform's own way of writing comes after.
            Some(crate::key_text(
                &keystroke.unparse(OperatingSystem::Mac),
                cx,
            ))
        });
    let focus = focus.clone();
    let row = PopupMenuItem::new(label).on_click(move |_, window, cx| {
        focus.focus(window, cx);
        window.dispatch_action(action.boxed_clone(), cx);
    });
    match key {
        Some(key) => row.shortcut(key),
        None => row,
    }
}

/// A row whose command has no key: `label` alone, as [`command_row`].
pub fn plain_row(id: impl Into<ElementId>, label: impl Into<SharedString>) -> PopupMenuItem {
    let (id, label) = (id.into(), label.into());
    let name = label.clone();
    PopupMenuItem::element(move |_, _| content(id.clone(), label.clone()).test_support())
        .accessibility_label(name)
}

/// A row that removes something: in the kit's destructive color, as [`plain_row`].
pub fn danger_row(id: impl Into<ElementId>, label: impl Into<SharedString>) -> PopupMenuItem {
    plain_row(id, label).danger()
}

/// A row that cannot be chosen now, by pointer or by key; `reason` is its tooltip.
pub fn dimmed_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    reason: impl Into<SharedString>,
) -> PopupMenuItem {
    let (id, label, reason) = (id.into(), label.into(), reason.into());
    let name = label.clone();
    PopupMenuItem::element(move |_, _| {
        let reason = reason.clone();
        content(id.clone(), label.clone())
            .tip(move |_, _| {
                let reason = reason.clone();
                crate::tooltip_element(move |_, _| {
                    let selector = format!("reason: {reason}");
                    div().debug_selector(move || selector).child(reason.clone())
                })
            })
            .test_support()
    })
    .accessibility_label(name)
    .disabled(true)
}

/// What a row of two lines holds: `label`, and under it `description`, smaller and muted, as
/// shadcn's menus write what a choice means. For [`PopupMenuItem::element`]. The row is as much
/// higher as the second line is.
pub fn described(label: impl IntoElement, description: impl Into<SharedString>, cx: &App) -> Div {
    let description = description.into();
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(label)
        .when(!description.is_empty(), |column| {
            column.child(note(description, cx))
        })
}

/// A word beside a row's label or under it that says more about it: smaller and muted, as the
/// key of a row is.
pub fn note(words: impl Into<SharedString>, cx: &App) -> Div {
    let (size, line) = tokens::TEXT_XS;
    div()
        .text_size(size)
        .line_height(line)
        .text_color(tokens::colors(cx).muted_foreground)
        .child(words.into())
}

/// A menu without submenus, never higher than `room`: past it the rows scroll, and ↑ and ↓
/// bring the chosen one into sight. (A submenu of a menu that scrolls is clipped with it.)
pub fn fit_menu(menu: PopupMenu, room: Pixels) -> PopupMenu {
    menu.scrollable(true).max_h(room)
}

/// The label over the whole width of the row, so that its tooltip answers anywhere on it.
fn content(id: ElementId, label: SharedString) -> Stateful<Div> {
    div().id(id).w_full().truncate().child(label)
}
