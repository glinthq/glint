//! Gives what a diff gathered to a chat: a person's review comments, or an agent's findings.

use std::path::PathBuf;

use gpui_kit::{App, Entity, Window};

use super::AgentView;
use glint_git_ui::diff::comments::ReviewComments;
use glint_git_ui::diff::findings::{Findings, State, fix_all_message};

/// Gives `store`'s comments to `chat` as one message (see [`ReviewComments::message`]),
/// paths written from the chat's folder, files in `order`: sent as if the person typed it,
/// or put after the field's text when `into_field` (`glint.review.send` = `"field"`). Then
/// the comments are cleared. A blank chat that was to go to another machine starts here for them.
/// A chat that takes no messages (its worktree is gone) gets nothing, the comments stay, and the
/// answer is `false`.
pub fn comments(
    store: &Entity<ReviewComments>,
    chat: &Entity<AgentView>,
    order: Option<&[PathBuf]>,
    into_field: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let (ended, folder) = {
        let chat = chat.read(cx);
        // The comments on a chat's work on another machine are kept by its name, no folder here.
        let there = chat
            .branch_key()
            .filter(|key| store.read(cx).folder() == key.as_path());
        (
            chat.worktree_ended().is_some(),
            there.unwrap_or_else(|| chat.session().cwd().to_path_buf()),
        )
    };
    if ended || store.read(cx).is_empty() {
        return false;
    }
    let message = store.read(cx).message(&folder, order);
    chat.update(cx, |chat, cx| {
        // The lines are here, and another machine does not have them.
        chat.use_this_computer(cx);
        if into_field {
            chat.append_to_prompt(&message, window, cx);
        } else {
            // The person's own comments: their message.
            super::chats_list::wrote(cx.entity_id(), cx);
            chat.send_text(&message, cx);
        }
    });
    store.update(cx, |store, cx| store.clear(cx));
    true
}

/// Gives the open findings among `ids` of `store` to `chat` as one message, sent as the
/// person ([`fix_all_message`], in the app's language), and marks them sent: Fix and Fix All
/// of a diff, whose host picks the chat. A blank chat works in the project for it, where the
/// findings' lines are. A chat that takes no messages (its worktree is gone) gets nothing
/// and they stay open: `false`, as when none of them is open.
pub fn findings(
    store: &Entity<Findings>,
    ids: &[u64],
    chat: &Entity<AgentView>,
    cx: &mut App,
) -> bool {
    if chat.read(cx).worktree_ended().is_some() {
        return false;
    }
    let open = store.read(cx).open_among(ids);
    if open.is_empty() {
        return false;
    }
    let message = fix_all_message(&open.iter().collect::<Vec<_>>(), glint_ui::locale(cx));
    chat.update(cx, |chat, cx| chat.send_about_folder(&message, cx));
    let sent: Vec<u64> = open.iter().map(|finding| finding.id).collect();
    store.update(cx, |store, cx| store.mark(&sent, State::Sent, cx));
    true
}
