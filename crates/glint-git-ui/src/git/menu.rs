//! The "…" menu of the Git tool's header: the repository's commands in groups,
//! as Cursor's and VS Code's Source Control "More Actions" menu has them.
//!
//! Each row is a command id. A click asks the host to run it as its key would
//! ([`GitEvent::RunCommand`]): the tool's own commands come back to the tool,
//! and the host's (Checkout to…, Create Branch…) are the host's. Each row shows
//! its command's key from the keymap, written as the system writes keys.

use glint_kit::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{App, Context, WeakEntity, Window, px};

use glint_l10n::en;

use super::{GitEvent, GitTool};

/// A row of the menu.
#[derive(Clone, Copy, Debug)]
pub enum MenuEntry {
    /// A command: its label (English, marked with `en!`; drawn in the interface's language) and id.
    Command(&'static str, &'static str),
    /// A line between groups.
    Separator,
    /// A group behind its label.
    Submenu(&'static str, &'static [MenuEntry]),
}

use MenuEntry::{Command, Separator, Submenu};

/// The menu, top to bottom: the everyday commands, then the groups.
pub const MORE_ACTIONS: &[MenuEntry] = &[
    Command(en!("Pull"), "git.pull"),
    Command(en!("Push"), "git.push"),
    Command(en!("Checkout to…"), "git.checkout"),
    Command(en!("Fetch"), "git.fetch"),
    Separator,
    Submenu(
        en!("Commit", in "group"),
        &[
            Command(en!("Commit"), "git.commit"),
            Command(en!("Commit All"), "git.commitAll"),
            Command(en!("Undo Last Commit"), "git.undoCommit"),
            Separator,
            Command(en!("Amend Last Commit"), "git.commitAmendToggle"),
        ],
    ),
    Submenu(
        en!("Changes", in "group"),
        &[
            Command(en!("Stage All Changes"), "git.stageAll"),
            Command(en!("Unstage All Changes"), "git.unstageAll"),
            Separator,
            Command(en!("Discard All Changes…"), "git.cleanAll"),
        ],
    ),
    Submenu(
        en!("Pull, Push", in "group"),
        &[
            Command(en!("Sync"), "git.sync"),
            Command(en!("Pull"), "git.pull"),
            Command(en!("Push"), "git.push"),
            Command(en!("Fetch"), "git.fetch"),
        ],
    ),
    Submenu(
        en!("Branch", in "group"),
        &[
            Command(en!("Checkout to…"), "git.checkout"),
            Command(en!("Checkout to (Detached)…"), "git.checkoutDetached"),
            Separator,
            Command(en!("Create Branch…"), "git.branch"),
            Command(en!("Create Branch From…"), "git.branchFrom"),
        ],
    ),
    Submenu(
        en!("Stash", in "group"),
        &[
            Command(en!("Stash"), "git.stash"),
            Command(en!("Apply Latest Stash"), "git.stashApplyLatest"),
            Command(en!("Pop Latest Stash"), "git.stashPop"),
        ],
    ),
    Submenu(
        en!("History", in "group"),
        &[
            Command(
                en!("Select Branches to Show…"),
                "workbench.scm.action.graph.pickHistoryItemRefs",
            ),
            Command(
                en!("Go to Current Commit"),
                "workbench.scm.action.graph.revealCurrentHistoryItem",
            ),
        ],
    ),
    Separator,
    Command(en!("Refresh"), "git.refresh"),
];

/// Fills `menu` with `entries`; a row's click goes to `tool`.
pub(super) fn build(
    mut menu: PopupMenu,
    entries: &'static [MenuEntry],
    tool: WeakEntity<GitTool>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    menu = menu.min_w(px(240.));
    for entry in entries {
        menu = match *entry {
            Separator => menu.separator(),
            Command(label, id) => menu.item(row(label, id, tool.clone(), cx)),
            Submenu(label, children) => {
                let tool = tool.clone();
                let label = glint_l10n::translate_in(glint_ui::locale(cx), "group", label);
                menu.submenu(label, window, cx, move |menu, window, cx| {
                    build(menu, children, tool.clone(), window, cx)
                })
            }
        };
    }
    menu
}

/// A command's row: its label and its key; a click runs it.
fn row(
    label: &'static str,
    id: &'static str,
    tool: WeakEntity<GitTool>,
    cx: &App,
) -> PopupMenuItem {
    let label = glint_l10n::translate(glint_ui::locale(cx), label);
    glint_ui::menu::command_row(id, label, Some(id), cx).on_click(move |_, _, cx| {
        tool.update(cx, |_, cx| cx.emit(GitEvent::RunCommand(id)))
            .ok();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(entries: &[MenuEntry], out: &mut Vec<(&'static str, &'static str)>) {
        for entry in entries {
            match *entry {
                Command(label, id) => out.push((label, id)),
                Submenu(_, children) => commands(children, out),
                Separator => {}
            }
        }
    }

    #[test]
    fn every_row_is_a_command_glint_knows() {
        let registry = glint_settings::commands::CommandRegistry::global();
        let mut all = Vec::new();
        commands(MORE_ACTIONS, &mut all);
        assert!(all.len() > 20, "{}", all.len());
        for (label, id) in all {
            assert!(registry.contains(id), "{label}: {id} is not a command");
        }
    }
}
