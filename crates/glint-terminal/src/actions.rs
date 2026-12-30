//! Terminal actions and their default key bindings on each platform.
//!
//! | Action | VS Code command id | macOS | Windows | Linux |
//! |---|---|---|---|---|
//! | [`CopySelection`] | `workbench.action.terminal.copySelection` | `cmd-c` | `ctrl-shift-c`, `ctrl-c` with a selection | `ctrl-shift-c` |
//! | [`Paste`] | `workbench.action.terminal.paste` | `cmd-v` | `ctrl-shift-v`, `ctrl-v` | `ctrl-shift-v` |
//! | [`Clear`] | `workbench.action.terminal.clear` | `cmd-k` | | |
//! | [`SelectAll`] | `workbench.action.terminal.selectAll` | `cmd-a` | | |
//! | [`ScrollLineUp`] | `workbench.action.terminal.scrollUp` | `alt-cmd-pageup` | `ctrl-alt-pageup` | `ctrl-shift-up` |
//! | [`ScrollLineDown`] | `workbench.action.terminal.scrollDown` | `alt-cmd-pagedown` | `ctrl-alt-pagedown` | `ctrl-shift-down` |
//! | [`ScrollPageUp`] | `workbench.action.terminal.scrollUpPage` | `shift-pageup` | `shift-pageup` | `shift-pageup` |
//! | [`ScrollPageDown`] | `workbench.action.terminal.scrollDownPage` | `shift-pagedown` | `shift-pagedown` | `shift-pagedown` |
//! | [`ScrollToTop`] | `workbench.action.terminal.scrollToTop` | `cmd-home` | `ctrl-home` | `shift-home` |
//! | [`ScrollToBottom`] | `workbench.action.terminal.scrollToBottom` | `cmd-end` | `ctrl-end` | `shift-end` |
//!
//! Off macOS the shell owns Ctrl: Ctrl+C interrupts, Ctrl+K and Ctrl+A are readline's,
//! so copy and paste take Shift as in every Linux terminal. Windows adds its own
//! habit: Ctrl+V pastes, and Ctrl+C copies while text is selected
//! ([`SELECTION_CONTEXT`]).
//!
//! Everything else typed into a focused terminal goes to the program.

use gpui_kit::{Action, App, KeyBinding};

/// Key context set on the terminal view (`"Terminal"`); the IDE maps it to the
/// `terminalFocus` when-clause key.
pub const KEY_CONTEXT: &str = "Terminal";

/// Identifier the terminal view adds to its key context while text is selected (VS
/// Code's `terminalTextSelected`).
pub const SELECTION_CONTEXT: &str = "terminalTextSelected";

gpui_kit::actions!(
    terminal,
    [
        /// Copy the selection to the clipboard (does nothing without a selection).
        CopySelection,
        /// Paste the clipboard (bracketed when the program asked for it).
        Paste,
        /// Clear the scrollback and the screen above the prompt.
        Clear,
        /// Select the whole scrollback.
        SelectAll,
        /// Scroll the viewport one line up.
        ScrollLineUp,
        /// Scroll the viewport one line down.
        ScrollLineDown,
        /// Scroll the viewport one page up.
        ScrollPageUp,
        /// Scroll the viewport one page down.
        ScrollPageDown,
        /// Scroll to the start of the history.
        ScrollToTop,
        /// Scroll back to the live screen.
        ScrollToBottom,
    ]
);

/// The VS Code command id of every action, in the table's order.
pub const COMMAND_IDS: [&str; 10] = [
    "workbench.action.terminal.copySelection",
    "workbench.action.terminal.paste",
    "workbench.action.terminal.clear",
    "workbench.action.terminal.selectAll",
    "workbench.action.terminal.scrollUp",
    "workbench.action.terminal.scrollDown",
    "workbench.action.terminal.scrollUpPage",
    "workbench.action.terminal.scrollDownPage",
    "workbench.action.terminal.scrollToTop",
    "workbench.action.terminal.scrollToBottom",
];

/// `(VS Code command id, action)` for every terminal command, for the IDE's command hub
/// (keys come from its keymap, bound in [`KEY_CONTEXT`]).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    let actions: [Box<dyn Action>; 10] = [
        Box::new(CopySelection),
        Box::new(Paste),
        Box::new(Clear),
        Box::new(SelectAll),
        Box::new(ScrollLineUp),
        Box::new(ScrollLineDown),
        Box::new(ScrollPageUp),
        Box::new(ScrollPageDown),
        Box::new(ScrollToTop),
        Box::new(ScrollToBottom),
    ];
    COMMAND_IDS.into_iter().zip(actions).collect()
}

/// Installs the default bindings of the application's platform in the [`KEY_CONTEXT`]
/// context. The IDE's keymap layer can replace these with user bindings.
pub fn bind_default_keys(cx: &mut App) {
    let p = glint_theme::platform(cx);
    let ctx = Some(KEY_CONTEXT);
    let mut bindings = vec![
        KeyBinding::new(p.pick("cmd-c", "ctrl-shift-c"), CopySelection, ctx),
        KeyBinding::new(p.pick("cmd-v", "ctrl-shift-v"), Paste, ctx),
        KeyBinding::new(
            p.pick3("alt-cmd-pageup", "ctrl-alt-pageup", "ctrl-shift-up"),
            ScrollLineUp,
            ctx,
        ),
        KeyBinding::new(
            p.pick3("alt-cmd-pagedown", "ctrl-alt-pagedown", "ctrl-shift-down"),
            ScrollLineDown,
            ctx,
        ),
        KeyBinding::new("shift-pageup", ScrollPageUp, ctx),
        KeyBinding::new("shift-pagedown", ScrollPageDown, ctx),
        KeyBinding::new(
            p.pick3("cmd-home", "ctrl-home", "shift-home"),
            ScrollToTop,
            ctx,
        ),
        KeyBinding::new(
            p.pick3("cmd-end", "ctrl-end", "shift-end"),
            ScrollToBottom,
            ctx,
        ),
    ];
    if p.is_mac() {
        bindings.push(KeyBinding::new("cmd-k", Clear, ctx));
        bindings.push(KeyBinding::new("cmd-a", SelectAll, ctx));
    }
    if p.is_windows() {
        bindings.push(KeyBinding::new("ctrl-v", Paste, ctx));
        // Without a selection Ctrl+C is not bound and reaches the program.
        bindings.push(KeyBinding::new(
            "ctrl-c",
            CopySelection,
            Some("Terminal && terminalTextSelected"),
        ));
    }
    cx.bind_keys(bindings);
}
