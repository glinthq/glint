//! Comments on changed lines: the "+" on a row of a working-tree diff, the box under a line, the
//! cards, the bar with Send and Discard, the message they make, how they follow their lines, and
//! the commands. In a diff of its own and in a Changes tab.

extern crate gpui_kit as gpui;

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
use glint_agent_ui::changes::{ChangesEvent, ChangesTool};
use glint_editor::{Document, SaveOptions};
use glint_git_ui::diff::comments::{self, Base, ReviewComments, Side};
use glint_git_ui::diff::{
    AddComment, DiffEvent, DiffView, DiscardComments, ExpandAllUnchanged, SendComments,
};
use glint_project::git::Repository;
use glint_tools::test_support::{TempDir, git, git_options, init_repo, write};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, MouseButton, Pixels,
    TestAppContext, VisualTestContext, Window, point, px,
};

/// The file the comments are on, relative to the folder.
const FILE: &str = "src/lib.rs";

/// The comments' folder (a project's, never read or written here).
fn folder() -> PathBuf {
    PathBuf::from("/work/project")
}

/// Thirty lines, `let vN = N;`.
fn old_text() -> String {
    (1..=30).map(|n| format!("let v{n} = {n};\n")).collect()
}

/// Line 3 changed, lines 12–14 changed, line 25 removed (the old 26–30 are 25–29 now).
fn new_text() -> String {
    (1..=30)
        .filter(|n| *n != 25)
        .map(|n| match n {
            3 => "let v3 = 33;\n".to_string(),
            12..=14 => format!("let v{n} = {};\n", n * 10),
            n => format!("let v{n} = {n};\n"),
        })
        .collect()
}

/// A diff of [`FILE`] whose new side is the working tree, with the folder's comments.
struct Review {
    window: AnyWindowHandle,
    diff: Entity<DiffView>,
    store: Entity<ReviewComments>,
}

fn open_review(cx: &mut TestAppContext) -> Review {
    let (window, diff) = open(cx, |window, cx| {
        let mut diff = DiffView::new(window, cx);
        let store = comments::comments_of(&folder(), cx);
        diff.set_review(Some((store, PathBuf::from(FILE))), cx);
        diff.set_texts(&old_text(), &new_text(), Some(Path::new(FILE)), cx);
        diff
    });
    let store = cx.update(|cx| comments::comments_of(&folder(), cx));
    settle(cx, window);
    Review {
        window,
        diff,
        store,
    }
}

fn bounds(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: String,
) -> Option<Bounds<Pixels>> {
    VisualTestContext::from_window(window, cx).debug_bounds(Box::leak(selector.into_boxed_str()))
}

/// The inline row of `line` (1-based) of `side`.
fn row(diff: &Entity<DiffView>, cx: &mut TestAppContext, side: Side, line: u32) -> usize {
    cx.update(|cx| diff.read(cx).row_index(side, line - 1))
        .unwrap_or_else(|| panic!("line {line} of {side:?} is shown"))
}

/// Scrolls row `ix` of `diff` into view and puts the pointer on it.
fn hover_row(cx: &mut TestAppContext, window: AnyWindowHandle, diff: &Entity<DiffView>, ix: usize) {
    diff.update(cx, |diff, cx| diff.reveal_row(ix, cx));
    frame(cx, window);
    frame(cx, window);
    hover(cx, window, ix);
}

/// Puts the pointer on row `ix` (drawn).
fn hover(cx: &mut TestAppContext, window: AnyWindowHandle, ix: usize) {
    let at = bounds(cx, window, format!("diff-line-{ix}"))
        .unwrap_or_else(|| panic!("row {ix} is drawn"))
        .center();
    VisualTestContext::from_window(window, cx).simulate_mouse_move(at, None, Modifiers::none());
    frame(cx, window);
}

/// Puts the pointer somewhere off the rows (the toolbar).
fn hover_off(cx: &mut TestAppContext, window: AnyWindowHandle) {
    VisualTestContext::from_window(window, cx).simulate_mouse_move(
        point(px(450.), px(4.)),
        None,
        Modifiers::none(),
    );
    frame(cx, window);
}

fn plus(cx: &mut TestAppContext, window: AnyWindowHandle, ix: usize) -> Option<Bounds<Pixels>> {
    bounds(cx, window, format!("diff-comment-plus-{ix}"))
}

/// Clicks the "+" of row `ix` of `diff` (it shows once the pointer is on the row).
fn click_plus(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    diff: &Entity<DiffView>,
    ix: usize,
    modifiers: Modifiers,
) {
    hover_row(cx, window, diff, ix);
    let at = plus(cx, window, ix)
        .unwrap_or_else(|| panic!("the + of row {ix} shows under the pointer"))
        .center();
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_down(at, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(at, MouseButton::Left, modifiers);
    frame(cx, window);
}

/// Clicks what `selector` draws.
fn click(cx: &mut TestAppContext, window: AnyWindowHandle, selector: String) {
    let at = bounds(cx, window, selector.clone())
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    VisualTestContext::from_window(window, cx).simulate_click(at, Modifiers::none());
    frame(cx, window);
}

/// Opens a box on `line` (1-based) of `side` with its "+" and types `text`.
fn write_on(cx: &mut TestAppContext, r: &Review, side: Side, line: u32, text: &str) {
    let ix = row(&r.diff, cx, side, line);
    click_plus(cx, r.window, &r.diff, ix, Modifiers::none());
    type_text(cx, r.window, text);
    frame(cx, r.window);
}

/// Writes a comment on `line` (1-based) of `side`, as [`write_on`] and Enter do. Its id.
fn comment_on(cx: &mut TestAppContext, r: &Review, side: Side, line: u32, text: &str) -> u64 {
    write_on(cx, r, side, line, text);
    press(cx, r.window, "enter");
    frame(cx, r.window);
    last_id(&r.store, cx)
}

/// Makes the diff again with `new` as its new side, as the tool around it does once the file
/// changed.
fn show_new_text(cx: &mut TestAppContext, r: &Review, new: &str) {
    r.diff.update(cx, |diff, cx| {
        diff.set_texts(&old_text(), new, Some(Path::new(FILE)), cx)
    });
    settle(cx, r.window);
}

/// Runs the command `action` in the diff's window.
fn dispatch(cx: &mut TestAppContext, r: &Review, action: impl gpui_kit::Action) {
    cx.update_window(r.window, |_, window, cx| {
        window.dispatch_action(Box::new(action), cx)
    })
    .expect("window");
    frame(cx, r.window);
}

/// Puts the pointer on comment `id`'s card, which shows its ✎ and ×, and clicks `button`
/// ("edit", "delete").
fn press_on_card(cx: &mut TestAppContext, r: &Review, id: u64, button: &str) {
    let card = bounds(cx, r.window, format!("diff-comment-card-{id}")).expect("the card");
    VisualTestContext::from_window(r.window, cx).simulate_mouse_move(
        card.center(),
        None,
        Modifiers::none(),
    );
    frame(cx, r.window);
    click(cx, r.window, format!("diff-comment-{button}-{id}"));
}

/// Every comment as (side, first line, last line, text), lines 1-based.
fn saved(store: &Entity<ReviewComments>, cx: &mut TestAppContext) -> Vec<(Side, u32, u32, String)> {
    cx.update(|cx| {
        store
            .read(cx)
            .comments()
            .iter()
            .map(|c| (c.side, c.first + 1, c.last + 1, c.text.clone()))
            .collect()
    })
}

fn last_id(store: &Entity<ReviewComments>, cx: &mut TestAppContext) -> u64 {
    cx.update(|cx| store.read(cx).comments().last().map(|c| c.id))
        .expect("a comment")
}

/// The box: (side, first line, last line), lines 1-based.
fn the_box(diff: &Entity<DiffView>, cx: &mut TestAppContext) -> Option<(Side, u32, u32)> {
    cx.update(|cx| diff.read(cx).comment_box())
        .map(|(side, first, last)| (side, first + 1, last + 1))
}

fn box_text(diff: &Entity<DiffView>, cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| diff.read(cx).comment_box_text(cx))
}

/// A repository on `main` with two files committed; the work tree changes both (Changes
/// compares it with `main`), and branch `other` changed `src/main.rs` as committed.
fn repo_with_changes(dir: &Path) -> Arc<Repository> {
    init_repo(dir).expect("init");
    write(dir, FILE, &old_text()).expect("write");
    write(dir, "src/main.rs", "fn main() {}\n").expect("write");
    git(dir, &["add", "-A"]).expect("add");
    git(dir, &["commit", "-q", "-m", "base"]).expect("commit");
    git(dir, &["checkout", "-q", "-b", "other"]).expect("branch");
    write(dir, "src/main.rs", "fn main() { other(); }\n").expect("write");
    git(dir, &["commit", "-q", "-am", "other"]).expect("commit");
    git(dir, &["checkout", "-q", "main"]).expect("checkout");
    write(dir, FILE, &new_text()).expect("write");
    write(dir, "src/main.rs", "fn main() { run(); }\n").expect("write");
    Arc::new(
        Repository::discover_with(dir, git_options())
            .expect("discover")
            .expect("a repository"),
    )
}

/// A Changes tab on `repo`, compared once.
fn open_changes(
    cx: &mut TestAppContext,
    repo: Arc<Repository>,
) -> (AnyWindowHandle, Entity<ChangesTool>) {
    let (window, tool) = open(cx, move |window, cx| {
        let mut tool = ChangesTool::new(window, cx);
        tool.set_repository(Some(repo), cx);
        tool
    });
    settle(cx, window);
    (window, tool)
}

/// The "+" of the row under the pointer, in a diff whose new side is the working tree; none in a
/// diff of a commit, and none in a Changes tab comparing a branch as committed. (The Git tool's
/// staged diff is checked in `glint-app/tests/review_comments.rs::one_folder_one_set_of_comments`.)
#[gpui_kit::test]
fn plus_only_where_the_new_side_is_the_working_tree(cx: &mut TestAppContext) {
    let dir = TempDir::new("comments-plus").expect("temp dir");
    let repo = repo_with_changes(dir.path());
    let (window, tool) = open_changes(cx, repo);
    let diff = cx.update(|cx| tool.read(cx).diff().clone());
    assert!(
        cx.update(|cx| tool.read(cx).review_comments().is_some()),
        "a work-tree comparison takes comments"
    );
    // The list starts on src/lib.rs.
    let added = row(&diff, cx, Side::New, 12);
    let removed = row(&diff, cx, Side::Old, 25);
    let unchanged = row(&diff, cx, Side::New, 10);
    assert_eq!(
        plus(cx, window, added),
        None,
        "no + before the pointer comes"
    );
    for ix in [added, removed, unchanged] {
        hover_row(cx, window, &diff, ix);
        assert!(plus(cx, window, ix).is_some(), "the + of row {ix}");
        let line = bounds(cx, window, format!("diff-line-{ix}")).expect("the row");
        let at = plus(cx, window, ix).expect("the +");
        assert!(
            at.left() >= line.left() && at.right() <= line.left() + px(16.),
            "the + is in the 16px column at the row's start: {at:?} in {line:?}"
        );
    }
    hover_row(cx, window, &diff, added);
    assert_eq!(
        plus(cx, window, removed),
        None,
        "only the row under the pointer"
    );
    hover_off(cx, window);
    assert_eq!(plus(cx, window, added), None, "the pointer left the rows");

    // A branch as committed: its newer side is not the files the agent works on.
    tool.update(cx, |tool, cx| tool.pick_target(Some("other".into()), cx));
    settle(cx, window);
    assert!(cx.update(|cx| tool.read(cx).review_comments().is_none()));
    assert!(cx.update(|cx| diff.read(cx).review_comments().is_none()));
    let shown = cx.update(|cx| diff.read(cx).row_count());
    assert!(shown > 0, "other's change is shown");
    for ix in 0..shown {
        if bounds(cx, window, format!("diff-line-{ix}")).is_some() {
            panic!("row {ix} of a branch as committed takes comments");
        }
    }

    // A commit's diff: a diff with no comments, no + on any row.
    let (window, commit) = open(cx, |window, cx| {
        let mut diff = DiffView::new(window, cx);
        diff.set_labels("a1b2c3d^", "a1b2c3d", cx);
        diff.set_texts(&old_text(), &new_text(), Some(Path::new(FILE)), cx);
        diff
    });
    settle(cx, window);
    let ix = row(&commit, cx, Side::New, 12);
    VisualTestContext::from_window(window, cx).simulate_mouse_move(
        point(px(200.), px(60.)),
        None,
        Modifiers::none(),
    );
    frame(cx, window);
    assert_eq!(plus(cx, window, ix), None);
    assert_eq!(bounds(cx, window, format!("diff-line-{ix}")), None);
}

/// "+" opens a box under the row; Enter saves a card under the line, Shift+Enter breaks the line,
/// Esc closes without a card, an empty comment does not save.
#[gpui_kit::test]
fn the_box_saves_and_cancels(cx: &mut TestAppContext) {
    let r = open_review(cx);
    let ix = row(&r.diff, cx, Side::New, 12);
    click_plus(cx, r.window, &r.diff, ix, Modifiers::none());
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 12, 12)));
    let line = bounds(cx, r.window, format!("diff-line-{ix}")).expect("the row");
    let comment_box = bounds(cx, r.window, "diff-comment-box".into()).expect("the box");
    assert!(
        comment_box.top() >= line.bottom() - px(0.5),
        "the box is under its row: {comment_box:?} under {line:?}"
    );

    // Empty: Enter saves nothing and the box stays.
    press(cx, r.window, "enter");
    frame(cx, r.window);
    assert!(saved(&r.store, cx).is_empty());
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 12, 12)));

    type_text(cx, r.window, "Rename this");
    press(cx, r.window, "shift-enter");
    type_text(cx, r.window, "and cache it");
    frame(cx, r.window);
    assert_eq!(
        box_text(&r.diff, cx).as_deref(),
        Some("Rename this\nand cache it")
    );
    press(cx, r.window, "enter");
    frame(cx, r.window);
    assert_eq!(the_box(&r.diff, cx), None, "Enter saved and closed the box");
    assert_eq!(
        saved(&r.store, cx),
        [(Side::New, 12, 12, "Rename this\nand cache it".to_string())]
    );
    let id = last_id(&r.store, cx);
    let card = bounds(cx, r.window, format!("diff-comment-card-{id}")).expect("the card");
    let line = bounds(cx, r.window, format!("diff-line-{ix}")).expect("the row");
    assert!(
        card.top() >= line.bottom() - px(0.5),
        "the card is under its line"
    );
    assert_eq!(
        cx.update(|cx| r.diff.read(cx).card_lines(id, cx)),
        None,
        "one line: no range over the text"
    );

    // Esc closes a box without a card.
    let other = row(&r.diff, cx, Side::Old, 25);
    click_plus(cx, r.window, &r.diff, other, Modifiers::none());
    assert_eq!(the_box(&r.diff, cx), Some((Side::Old, 25, 25)));
    type_text(cx, r.window, "Why was this removed?");
    press(cx, r.window, "escape");
    frame(cx, r.window);
    assert_eq!(the_box(&r.diff, cx), None);
    assert_eq!(saved(&r.store, cx).len(), 1, "Esc saved nothing");
    assert_eq!(bounds(cx, r.window, "diff-comment-box".into()), None);
}

/// A Shift-click on a second row's "+", and a drag along the column, make one comment on the range;
/// its card says "Lines 12–14" and stands under the last of them. A range takes the lines of the
/// side its first row is on: from a line of the work tree the work tree's lines (a removed row
/// between them is not one of them), from a removed line the removed lines next to it.
#[gpui_kit::test]
fn a_range_of_lines(cx: &mut TestAppContext) {
    let r = open_review(cx);
    let last = row(&r.diff, cx, Side::New, 14);
    write_on(cx, &r, Side::New, 12, "One function");
    click_plus(cx, r.window, &r.diff, last, Modifiers::shift());
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 12, 14)));
    assert_eq!(
        box_text(&r.diff, cx).as_deref(),
        Some("One function"),
        "the text typed goes with the range"
    );
    press(cx, r.window, "enter");
    frame(cx, r.window);
    assert_eq!(
        saved(&r.store, cx),
        [(Side::New, 12, 14, "One function".to_string())]
    );
    let id = last_id(&r.store, cx);
    assert_eq!(
        cx.update(|cx| r.diff.read(cx).card_lines(id, cx))
            .as_deref(),
        Some("Lines 12–14")
    );
    assert!(bounds(cx, r.window, format!("diff-comment-lines-{id}")).is_some());
    let card = bounds(cx, r.window, format!("diff-comment-card-{id}")).expect("the card");
    let line = bounds(cx, r.window, format!("diff-line-{last}")).expect("the last row");
    assert!(
        card.top() >= line.bottom() - px(0.5),
        "the card is under the range's last line"
    );

    // A drag along the column from line 9 down to line 11.
    let from = row(&r.diff, cx, Side::New, 9);
    let to = row(&r.diff, cx, Side::New, 11);
    hover_row(cx, r.window, &r.diff, from);
    let start = plus(cx, r.window, from).expect("the + of line 9").center();
    let end = bounds(cx, r.window, format!("diff-line-{to}"))
        .expect("line 11")
        .center();
    let mut visual = VisualTestContext::from_window(r.window, cx);
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    frame(cx, r.window);
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 9, 11)));
    type_text(cx, r.window, "Context");
    press(cx, r.window, "enter");
    frame(cx, r.window);
    assert_eq!(saved(&r.store, cx)[1], (Side::New, 9, 11, "Context".into()));

    // The old line 25 was removed, so the new 25 is the old 26. Lines 12 to 14 are three removed
    // rows, then three added ones.
    for (from, to, picked) in [
        ((Side::New, 23), (Side::Old, 25), (Side::New, 23, 24)),
        ((Side::Old, 25), (Side::New, 25), (Side::Old, 25, 25)),
        ((Side::Old, 12), (Side::New, 14), (Side::Old, 12, 14)),
        ((Side::New, 14), (Side::Old, 12), (Side::New, 12, 14)),
        ((Side::New, 11), (Side::New, 13), (Side::New, 11, 13)),
    ] {
        let anchor = row(&r.diff, cx, from.0, from.1);
        let end = row(&r.diff, cx, to.0, to.1);
        with_window(cx, r.window, &r.diff, |diff, window, cx| {
            diff.open_comment_box(anchor, end, window, cx)
        });
        frame(cx, r.window);
        assert_eq!(the_box(&r.diff, cx), Some(picked), "{from:?} to {to:?}");
        press(cx, r.window, "escape");
        frame(cx, r.window);
    }
}

/// ✎ puts a card's text into the box, which stands in for the card, and Enter saves it; × deletes
/// the comment at once. An edit in progress is kept when another box opens, and ✎ brings it back;
/// Esc drops it. An edit whose comment went meanwhile (sent or discarded from another diff of the
/// folder) is saved as a new comment.
#[gpui_kit::test]
fn a_card_is_edited_and_deleted(cx: &mut TestAppContext) {
    let r = open_review(cx);
    let id = comment_on(cx, &r, Side::New, 12, "Rename");
    press_on_card(cx, &r, id, "edit");
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 12, 12)));
    assert_eq!(box_text(&r.diff, cx).as_deref(), Some("Rename"));
    let card = format!("diff-comment-card-{id}");
    assert_eq!(
        bounds(cx, r.window, card),
        None,
        "the box stands in for the card"
    );

    // Another box opens meanwhile.
    type_text(cx, r.window, " it to total");
    write_on(cx, &r, Side::New, 13, "");
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 13, 13)));
    press_on_card(cx, &r, id, "edit");
    assert_eq!(
        box_text(&r.diff, cx).as_deref(),
        Some("Rename it to total"),
        "the edit was kept"
    );
    assert_eq!(
        saved(&r.store, cx),
        [(Side::New, 12, 12, "Rename".to_string())],
        "and not saved"
    );
    press(cx, r.window, "escape");
    frame(cx, r.window);
    press_on_card(cx, &r, id, "edit");
    assert_eq!(
        box_text(&r.diff, cx).as_deref(),
        Some("Rename"),
        "Esc dropped it"
    );
    type_text(cx, r.window, " it");
    press(cx, r.window, "enter");
    frame(cx, r.window);
    assert_eq!(
        saved(&r.store, cx),
        [(Side::New, 12, 12, "Rename it".to_string())]
    );

    // The comment goes while it is edited.
    press_on_card(cx, &r, id, "edit");
    type_text(cx, r.window, " now");
    r.store.update(cx, |store, cx| store.clear(cx));
    frame(cx, r.window);
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 12, 12)));
    press(cx, r.window, "enter");
    frame(cx, r.window);
    assert_eq!(
        saved(&r.store, cx),
        [(Side::New, 12, 12, "Rename it now".to_string())]
    );

    let id = last_id(&r.store, cx);
    press_on_card(cx, &r, id, "delete");
    assert!(saved(&r.store, cx).is_empty(), "× deleted it at once");
    assert_eq!(
        bounds(cx, r.window, format!("diff-comment-card-{id}")),
        None
    );
}

/// The bar shows the count, Send to <agent> and Discard; in a Changes tab it counts every file and
/// stands under the tab's header, in a diff of its own above the rows. Discard asks once, then
/// clears.
#[gpui_kit::test]
fn the_bar_counts_and_discards(cx: &mut TestAppContext) {
    let dir = TempDir::new("comments-bar").expect("temp dir");
    let repo = repo_with_changes(dir.path());
    let (window, tool) = open_changes(cx, repo);
    let store = cx
        .update(|cx| tool.read(cx).review_comments().cloned())
        .expect("a work-tree comparison takes comments");
    let bar = |cx: &mut TestAppContext| cx.update(|cx| tool.read(cx).comment_bar(cx));
    assert_eq!(bar(cx), None);
    assert_eq!(
        bounds(cx, window, "diff-comments-bar".into()),
        None,
        "no bar without comments"
    );
    let add = |cx: &mut TestAppContext, path: &str, row: u32| {
        store.update(cx, |store, cx| {
            store.add(Path::new(path), Side::New, row, row, vec![], "Why?", cx)
        });
        frame(cx, window);
    };
    add(cx, FILE, 11);
    let one = bar(cx).expect("the bar");
    assert_eq!(
        (one.count.as_str(), one.send.as_str()),
        ("1 comment", "Send to Chat"),
        "no chat named yet"
    );

    // Two more, one on another file of the comparison.
    add(cx, FILE, 2);
    add(cx, "src/main.rs", 0);
    cx.update(|cx| glint_git_ui::diff::set_send_target(|_, _, _| Some("Claude Code".into()), cx));
    frame(cx, window);
    let all = bar(cx).expect("the bar");
    assert_eq!(
        (all.count.as_str(), all.send.as_str(), all.confirm),
        ("3 comments in 2 files", "Send to Claude Code", None)
    );
    let header = bounds(cx, window, "changes-header".into()).expect("the header");
    let drawn = bounds(cx, window, "diff-comments-bar".into()).expect("the bar is drawn");
    assert!(drawn.top() >= header.bottom() - px(0.5), "under the header");
    let diff = cx.update(|cx| tool.read(cx).diff().clone());
    assert_eq!(
        cx.update(|cx| diff.read(cx).comment_bar_text(cx)),
        None,
        "one bar: the tab's, not the diff's own"
    );
    for part in ["count", "send", "discard"] {
        let part = format!("diff-comments-{part}");
        assert!(bounds(cx, window, part.clone()).is_some(), "{part}");
    }

    // Discard asks once, in the bar; Cancel keeps them.
    click(cx, window, "diff-comments-discard".into());
    assert_eq!(
        bar(cx).and_then(|bar| bar.confirm).as_deref(),
        Some("Discard 3 comments?")
    );
    click(cx, window, "diff-comments-discard-cancel".into());
    assert_eq!(cx.update(|cx| store.read(cx).len()), 3);
    assert_eq!(bar(cx).and_then(|bar| bar.confirm), None);
    click(cx, window, "diff-comments-discard".into());
    click(cx, window, "diff-comments-discard-confirm".into());
    assert!(
        cx.update(|cx| store.read(cx).is_empty()),
        "Discard cleared them"
    );
    assert_eq!(bar(cx), None);
    assert_eq!(bounds(cx, window, "diff-comments-bar".into()), None);

    // A diff of its own draws its own bar above its rows.
    let r = open_review(cx);
    comment_on(cx, &r, Side::New, 12, "One");
    comment_on(cx, &r, Side::New, 13, "Two");
    let own = cx
        .update(|cx| r.diff.read(cx).comment_bar_text(cx))
        .expect("the diff's own bar");
    assert_eq!(
        (own.count.as_str(), own.send.as_str()),
        ("2 comments", "Send to Claude Code")
    );
    let drawn = bounds(cx, r.window, "diff-comments-bar".into()).expect("drawn");
    let line_1 = row(&r.diff, cx, Side::New, 1);
    let first = bounds(cx, r.window, format!("diff-line-{line_1}")).expect("the first line");
    assert!(drawn.bottom() <= first.top() + px(0.5), "above the rows");
}

/// The agent edits the file, and a comment goes with its line's text, as an open box and a draft
/// do. One whose line is gone stays and says "This line changed", and Send quotes the text it was
/// written on; so does one saved from a box whose line the agent rewrote.
#[gpui_kit::test]
fn comments_follow_their_lines(cx: &mut TestAppContext) {
    let r = open_review(cx);
    let rename = comment_on(cx, &r, Side::New, 12, "Rename");
    let keep = comment_on(cx, &r, Side::New, 10, "Keep");
    let why = comment_on(cx, &r, Side::Old, 25, "Why?");
    write_on(cx, &r, Side::New, 16, "Later");
    write_on(cx, &r, Side::New, 13, "Total?");

    // The agent put two lines at the top and changed line 10.
    let edited = format!("// a\n// b\n{}", new_text()).replace("let v10 = 10;", "let v10 = 100;");
    show_new_text(cx, &r, &edited);
    let says_changed = |cx: &mut TestAppContext, id: u64| {
        bounds(cx, r.window, format!("diff-comment-changed-{id}")).is_some()
    };
    for (id, now, changed) in [(rename, 14, false), (keep, 10, true), (why, 25, false)] {
        let comment = cx.update(|cx| r.store.read(cx).get(id).cloned());
        let comment = comment.expect("kept");
        assert_eq!((comment.first + 1, comment.changed), (now, changed));
        assert_eq!(says_changed(cx, id), changed, "the card of {comment:?}");
    }
    assert_eq!(
        the_box(&r.diff, cx),
        Some((Side::New, 15, 15)),
        "moved down with its line"
    );
    assert_eq!(box_text(&r.diff, cx).as_deref(), Some("Total?"));
    let card = format!("diff-comment-card-{rename}");
    for (drawn, line) in [(card, 14), ("diff-comment-box".to_string(), 15)] {
        let ix = row(&r.diff, cx, Side::New, line);
        let under = bounds(cx, r.window, format!("diff-line-{ix}")).expect("its line");
        let at = bounds(cx, r.window, drawn.clone()).expect("drawn");
        assert!(
            at.top() >= under.bottom() - px(0.5),
            "{drawn} is under {line}"
        );
    }
    let message = cx.update(|cx| r.store.read(cx).message(&folder(), None));
    assert!(
        message.contains("src/lib.rs:10\n> let v10 = 10;\nKeep"),
        "the text it was written on: {message}"
    );
    press(cx, r.window, "enter");
    frame(cx, r.window);
    assert_eq!(
        saved(&r.store, cx).last(),
        Some(&(Side::New, 15, 15, "Total?".to_string()))
    );
    let id = last_id(&r.store, cx);
    assert!(!says_changed(cx, id));
    write_on(cx, &r, Side::New, 18, "");
    assert_eq!(box_text(&r.diff, cx).as_deref(), Some("Later"));
    press(cx, r.window, "escape");
    frame(cx, r.window);

    // The agent rewrites the line of an open box.
    write_on(cx, &r, Side::New, 16, "Why 140?");
    show_new_text(cx, &r, &edited.replace("let v14 = 140;", "let v14 = 141;"));
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 16, 16)), "it stays");
    press(cx, r.window, "enter");
    frame(cx, r.window);
    let id = last_id(&r.store, cx);
    let comment = cx.update(|cx| r.store.read(cx).get(id).cloned());
    let comment = comment.expect("saved");
    assert_eq!(
        (comment.first + 1, comment.changed, comment.quoted),
        (16, true, vec!["let v14 = 140;".to_string()]),
        "on the text it was written on, which is gone"
    );
    assert!(says_changed(cx, id));
}

/// "Review: Comment on Line" opens the box on the current change's first added line, the agent's
/// text, and on a change that only removes lines on its first removed one (the owner, 2026-12-12).
/// ⌘↵ sends from the diff in focus, as the bar's Send does, and from the box it saves first;
/// Discard asks in the bar, and stops asking once the last comment is gone.
#[gpui_kit::test]
fn commands_act_on_the_current_hunk(cx: &mut TestAppContext) {
    let r = open_review(cx);
    let events = record::<_, DiffEvent>(cx, &r.diff);
    for on in [(Side::New, 3), (Side::New, 12), (Side::Old, 25)] {
        dispatch(cx, &r, AddComment);
        assert_eq!(the_box(&r.diff, cx), Some((on.0, on.1, on.1)));
        press(cx, r.window, "escape");
        frame(cx, r.window);
        press(cx, r.window, "f7");
    }
    comment_on(cx, &r, Side::New, 12, "Rename");
    assert!(events.borrow().is_empty(), "nothing is sent yet");

    // With the diff in focus and no box, then with a box open, then a click.
    let sent = [DiffEvent::SendComments { folder: folder() }];
    press(cx, r.window, "cmd-enter");
    assert_eq!(events.take(), sent);
    write_on(cx, &r, Side::New, 13, "And this");
    press(cx, r.window, "cmd-enter");
    frame(cx, r.window);
    assert_eq!(the_box(&r.diff, cx), None);
    assert_eq!(saved(&r.store, cx).len(), 2, "the box was saved");
    assert_eq!(events.take(), sent, "and sent once");
    click(cx, r.window, "diff-comments-send".into());
    assert_eq!(events.take(), sent);

    let question = |cx: &mut TestAppContext| {
        cx.update(|cx| r.diff.read(cx).comment_bar_text(cx))
            .expect("the bar")
            .confirm
    };
    dispatch(cx, &r, DiscardComments);
    for asks in ["Discard 2 comments?", "Discard 1 comment?"] {
        assert_eq!(question(cx).as_deref(), Some(asks));
        let id = last_id(&r.store, cx);
        press_on_card(cx, &r, id, "delete");
    }
    comment_on(cx, &r, Side::New, 13, "Fresh");
    assert_eq!(question(cx), None);
    assert_eq!(bounds(cx, r.window, "diff-comments-question".into()), None);
}

/// A Changes tab's Send gives the host the files in the list's order (as Changes lists them). With
/// no base yet ("Pick a base") it compares nothing and gives no order, so that no file is said to
/// be no longer changed.
#[gpui_kit::test]
fn changes_send_in_the_lists_order(cx: &mut TestAppContext) {
    let dir = TempDir::new("comments-order").expect("temp dir");
    let repo = repo_with_changes(dir.path());
    let work = comments::tidy(repo.work_dir());
    let send = |cx: &mut TestAppContext| {
        let (window, tool) = open_changes(cx, repo.clone());
        let events = record::<_, ChangesEvent>(cx, &tool);
        let store = cx.update(|cx| tool.read(cx).review_comments().cloned());
        store.expect("comments").update(cx, |store, cx| {
            store.add(Path::new(FILE), Side::New, 11, 11, vec![], "Rename", cx);
        });
        frame(cx, window);
        click(cx, window, "diff-comments-send".into());
        events.take()
    };
    let listed = [FILE, "src/main.rs"].map(PathBuf::from).to_vec();
    let asked = |order| {
        let folder = work.clone();
        [ChangesEvent::SendComments { folder, order }]
    };
    assert_eq!(send(cx), asked(Some(listed)));
    // No branch a base is found by.
    git(dir.path(), &["branch", "-m", "main", "work"]).expect("rename");
    assert_eq!(send(cx), asked(None));
}

/// Where the work tree's branch left main: `fn legacy` is there.
const LEFT_MAIN: &str =
    "fn keep() {\n    a();\n}\n\nfn legacy() {\n    old_call();\n}\n\nfn other() {\n    b();\n}\n";
/// The index: a commit on the branch removed `fn legacy` and grew `fn other`.
const INDEX: &str = "fn keep() {\n    a();\n}\n\nfn other() {\n    b();\n    b2();\n}\n";
/// The work tree: one more edit, not staged.
const WORK_TREE: &str =
    "fn keep() {\n    a();\n}\n\nfn other() {\n    b();\n    b2();\n    c();\n}\n";

/// A diff of [`FILE`] in `folder`, from `old` to [`WORK_TREE`], whose old side is `base`.
fn diff_from(
    folder: PathBuf,
    old: &'static str,
    base: Base,
) -> impl FnOnce(&mut Window, &mut gpui_kit::Context<DiffView>) -> DiffView + 'static {
    move |window, cx| {
        let mut diff = DiffView::new(window, cx);
        let store = comments::comments_of(&folder, cx);
        diff.set_review(Some((store, PathBuf::from(FILE))), cx);
        diff.set_review_base(Some(base), cx);
        diff.set_texts(old, WORK_TREE, Some(Path::new(FILE)), cx);
        diff
    }
}

/// Two old sides: every diff of a folder shares the work tree, but a Changes tab's old side is
/// where the branch left its base and the Git tool's diff's is the index. A comment on a removed
/// line belongs to the old side it was written on: another diff of the folder neither draws it nor
/// moves it, and it still counts and goes with Send.
#[gpui_kit::test]
fn a_removed_lines_comment_keeps_to_its_old_side(cx: &mut TestAppContext) {
    let folder = PathBuf::from("/work/old-sides");
    let main = Base::Rev("main".into());
    let (changes, in_changes) = open(cx, diff_from(folder.clone(), LEFT_MAIN, main.clone()));
    settle(cx, changes);
    for (line, text) in [(5, "Why was this removed?"), (7, "And this brace?")] {
        let ix = row(&in_changes, cx, Side::Old, line);
        click_plus(cx, changes, &in_changes, ix, Modifiers::none());
        type_text(cx, changes, text);
        press(cx, changes, "enter");
        frame(cx, changes);
    }
    let store = cx.update(|cx| comments::comments_of(&folder, cx));
    let written = cx.update(|cx| store.read(cx).comments().to_vec());
    assert_eq!(
        written
            .iter()
            .map(|c| (c.side, c.first + 1, c.base.clone()))
            .collect::<Vec<_>>(),
        [
            (Side::Old, 5, Some(main.clone())),
            (Side::Old, 7, Some(main))
        ],
        "written on the old side where the branch left main"
    );

    // The Git tool's diff of the same file: `fn legacy` is not in the index, and a "}" is
    // elsewhere.
    let (git, in_git) = open(cx, diff_from(folder, INDEX, Base::Index));
    settle(cx, git);
    assert_eq!(
        cx.update(|cx| store.read(cx).comments().to_vec()),
        written,
        "drawing another diff of the folder moved nothing"
    );
    for comment in &written {
        assert_eq!(
            bounds(cx, git, format!("diff-comment-card-{}", comment.id)),
            None,
            "not drawn on the index's lines"
        );
    }
    assert_eq!(
        cx.update(|cx| in_git.read(cx).comment_bar_text(cx))
            .map(|bar| bar.count),
        Some("2 comments".to_string()),
        "still the folder's: counted, and sent with the rest"
    );

    // Made again, the Changes tab's diff has them where they were written, under their
    // lines.
    in_changes.update(cx, |diff, cx| {
        diff.set_texts(LEFT_MAIN, WORK_TREE, Some(Path::new(FILE)), cx)
    });
    settle(cx, changes);
    assert_eq!(cx.update(|cx| store.read(cx).comments().to_vec()), written);
    for comment in &written {
        let card = bounds(cx, changes, format!("diff-comment-card-{}", comment.id))
            .expect("drawn in the Changes tab's diff");
        let ix = row(&in_changes, cx, Side::Old, comment.last + 1);
        let line = bounds(cx, changes, format!("diff-line-{ix}")).expect("its line");
        assert!(card.top() >= line.bottom() - px(0.5), "under its line");
    }
}

/// The text typed in a box stays its line's draft while another box opens, or another file of the
/// Changes tab is picked, and saves nothing. It goes with the box it opens in: a range made from
/// that box takes it, and once the range is saved the line has no draft left.
#[gpui_kit::test]
fn a_boxs_text_is_kept_as_its_lines_draft(cx: &mut TestAppContext) {
    let dir = TempDir::new("comments-drafts").expect("temp dir");
    let (window, tool) = open_changes(cx, repo_with_changes(dir.path()));
    let r = cx.update(|cx| {
        let tool = tool.read(cx);
        let store = tool.review_comments().cloned().expect("comments");
        let diff = tool.diff().clone();
        Review {
            window,
            diff,
            store,
        }
    });
    let pick = |cx: &mut TestAppContext, ix: usize, file: &str| {
        tool.update(cx, |tool, cx| tool.select(ix, cx));
        settle(cx, window);
        let picked = cx.update(|cx| tool.read(cx).selected_file().map(|file| file.path.clone()));
        assert_eq!(picked, Some(PathBuf::from(file)));
    };
    write_on(cx, &r, Side::New, 12, "Half a thought");
    write_on(cx, &r, Side::New, 16, "");
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 16, 16)));
    assert_eq!(box_text(&r.diff, cx).as_deref(), Some(""));
    assert!(
        saved(&r.store, cx).is_empty(),
        "opening another box saves nothing"
    );
    write_on(cx, &r, Side::New, 12, "");
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 12, 12)));
    assert_eq!(box_text(&r.diff, cx).as_deref(), Some("Half a thought"));

    pick(cx, 1, "src/main.rs");
    assert_eq!(the_box(&r.diff, cx), None, "the box closed with its file");
    pick(cx, 0, FILE);
    write_on(cx, &r, Side::New, 12, "");
    assert_eq!(box_text(&r.diff, cx).as_deref(), Some("Half a thought"));

    let line_14 = row(&r.diff, cx, Side::New, 14);
    click_plus(cx, window, &r.diff, line_14, Modifiers::shift());
    press(cx, window, "enter");
    frame(cx, window);
    assert_eq!(
        saved(&r.store, cx),
        [(Side::New, 12, 14, "Half a thought".to_string())]
    );
    write_on(cx, &r, Side::New, 12, "");
    assert_eq!(
        box_text(&r.diff, cx).as_deref(),
        Some(""),
        "the text was used once"
    );
}

/// Side by side takes no comments: the open box closes and its text stays its line's draft, which
/// Send leaves out. The right side is the file's editor, where ⌘↵ adds a line, so Send's tooltip
/// names no key. "Review: Comment on Line" turns the diff inline, as its toolbar's switch does
/// (the layout is remembered), and opens the box there.
#[gpui_kit::test]
fn side_by_side_takes_no_comments(cx: &mut TestAppContext) {
    let r = open_review(cx);
    let events = record::<_, DiffEvent>(cx, &r.diff);
    let key = |cx: &mut TestAppContext| {
        cx.update(|cx| r.diff.read(cx).comment_bar_text(cx))
            .expect("the bar")
            .key
    };
    comment_on(cx, &r, Side::New, 11, "One");
    assert!(key(cx).is_some(), "inline, ⌘↵ sends");
    write_on(cx, &r, Side::New, 3, "maybe?");
    r.diff
        .update(cx, |diff, cx| diff.set_side_by_side(true, cx));
    frame(cx, r.window);
    assert_eq!(the_box(&r.diff, cx), None);
    assert_eq!(key(cx), None);

    events.borrow_mut().clear();
    dispatch(cx, &r, SendComments);
    assert_eq!(
        events.take(),
        [DiffEvent::SendComments { folder: folder() }]
    );
    assert_eq!(
        saved(&r.store, cx),
        [(Side::New, 11, 11, "One".to_string())],
        "the box drawn nowhere was not sent"
    );

    dispatch(cx, &r, AddComment);
    let side_by_side = false;
    assert_eq!(events.take(), [DiffEvent::ModeChanged { side_by_side }]);
    assert!(!cx.update(|cx| r.diff.read(cx).is_side_by_side()));
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 3, 3)));
    assert!(bounds(cx, r.window, "diff-comment-box".into()).is_some());
    assert_eq!(box_text(&r.diff, cx).as_deref(), Some("maybe?"));
}

/// Runs what the window was asked to do once a frame is drawn (a test has no frame loop),
/// then draws the next frame.
fn next_frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.simulate_next_frame(cx);
    })
    .expect("window");
    frame(cx, window);
}

/// A Changes tab that picks another file while its base changes says the base before the
/// texts: the picked file's comments are not looked for in the texts of the file it showed.
#[gpui_kit::test]
fn a_new_base_moves_no_comment_before_its_texts(cx: &mut TestAppContext) {
    let folder = PathBuf::from("/work/new-base");
    let (window, diff) = open(cx, {
        let folder = folder.clone();
        move |window, cx| {
            let mut diff = DiffView::new(window, cx);
            let store = comments::comments_of(&folder, cx);
            diff.set_review(Some((store, PathBuf::from("a.rs"))), cx);
            diff.set_review_base(Some(Base::Rev("main".into())), cx);
            diff.set_texts(
                "fn a() {\n    x();\n}\n",
                "fn a() {\n    y();\n}\n",
                Some(Path::new("a.rs")),
                cx,
            );
            diff
        }
    });
    settle(cx, window);
    let store = cx.update(|cx| comments::comments_of(&folder, cx));
    store.update(cx, |store, cx| {
        store.add(
            Path::new("b.rs"),
            Side::New,
            39,
            39,
            vec!["}".into()],
            "This brace",
            cx,
        );
    });
    // b.rs: forty lines, with a "}" at line 5 and at line 40.
    let b: String = (1..=40)
        .map(|n| match n {
            5 | 40 => "}\n".to_string(),
            n => format!("let b{n} = {n};\n"),
        })
        .collect();
    let b_old = b.replace("let b20 = 20;", "let b20 = 0;");
    diff.update(cx, |diff, cx| {
        diff.set_review(Some((store.clone(), PathBuf::from("b.rs"))), cx);
        diff.set_review_base(Some(Base::Rev("develop".into())), cx);
        diff.set_texts(&b_old, &b, Some(Path::new("b.rs")), cx);
    });
    settle(cx, window);
    assert_eq!(
        saved(&store, cx),
        [(Side::New, 40, 40, "This brace".to_string())]
    );
}

/// 120 lines, `let vN = N;`.
fn long_old() -> String {
    (1..=120).map(|n| format!("let v{n} = {n};\n")).collect()
}

/// Line 3 and line 100 changed.
fn long_new() -> String {
    long_old()
        .replace("let v3 = 3;\n", "let v3 = 33;\n")
        .replace("let v100 = 100;\n", "let v100 = 1000;\n")
}

/// At the edges of the view: a box opened on the last row in sight, or by "Review: Comment on Line"
/// on a change scrolled out of sight, comes into view whole, and what is typed goes into it.
#[gpui_kit::test]
fn the_box_opens_in_sight(cx: &mut TestAppContext) {
    let (window, diff) = open(cx, |window, cx| {
        let mut diff = DiffView::new(window, cx);
        let store = comments::comments_of(&folder(), cx);
        diff.set_review(Some((store, PathBuf::from(FILE))), cx);
        diff.set_texts(&long_old(), &long_new(), Some(Path::new(FILE)), cx);
        diff
    });
    settle(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(ExpandAllUnchanged), cx)
    })
    .expect("window");
    settle(cx, window);
    let height = cx
        .update_window(window, |_, window, _| window.viewport_size().height)
        .expect("window");
    let in_sight = |cx: &mut TestAppContext| {
        bounds(cx, window, "diff-comment-box".into())
            .is_some_and(|drawn| drawn.top() >= px(0.) && drawn.bottom() <= height)
    };

    // Nothing is folded: 120 lines, two of them also as they were, and two headers.
    let count = cx.update(|cx| diff.read(cx).row_count());
    assert_eq!(count, 124);
    // The last row drawn whole.
    let last = (0..count)
        .filter(|ix| {
            bounds(cx, window, format!("diff-line-{ix}")).is_some_and(|row| row.bottom() <= height)
        })
        .last()
        .expect("rows are drawn");
    assert!(last + 1 < count, "the diff is longer than the view");
    click_plus(cx, window, &diff, last, Modifiers::none());
    next_frame(cx, window);
    assert!(the_box(&diff, cx).is_some());
    assert!(in_sight(cx), "the box under the last row came into view");
    type_text(cx, window, "Seen");
    frame(cx, window);
    assert_eq!(box_text(&diff, cx).as_deref(), Some("Seen"));
    press(cx, window, "escape");
    frame(cx, window);

    // Scrolled to the second change, the command opens the box on the first.
    let far = row(&diff, cx, Side::New, 100);
    diff.update(cx, |diff, cx| diff.reveal_row(far, cx));
    frame(cx, window);
    frame(cx, window);
    let first = row(&diff, cx, Side::Old, 3);
    assert_eq!(
        bounds(cx, window, format!("diff-line-{first}")),
        None,
        "the first change is out of sight"
    );
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(AddComment), cx)
    })
    .expect("window");
    frame(cx, window);
    next_frame(cx, window);
    assert_eq!(the_box(&diff, cx), Some((Side::New, 3, 3)));
    assert!(in_sight(cx), "the box came into view");
    type_text(cx, window, "Typed");
    frame(cx, window);
    assert_eq!(box_text(&diff, cx).as_deref(), Some("Typed"));
}

/// The Git tool's diff of a file open with unsaved edits diffs the edited text. Comments are on
/// the file as saved: that diff draws none, takes none and moves none, and the bar says to save.
/// Once the file is saved and the diff shows the saved text, they find their lines there, not in
/// text the file never had.
#[gpui_kit::test]
fn comments_wait_for_the_saved_file(cx: &mut TestAppContext) {
    let dir = TempDir::new("comments-unsaved").expect("temp dir");
    let r = open_review(cx);
    let document = cx.update(|cx| cx.new(|cx| Document::new(&new_text(), None, cx)));
    r.diff
        .update(cx, |diff, cx| diff.set_document(Some(document.clone()), cx));
    let id = comment_on(cx, &r, Side::New, 12, "Rename");
    let shown = |cx: &mut TestAppContext| {
        let shown = cx.update(|cx| r.diff.read(cx).comments_shown());
        let card = bounds(cx, r.window, format!("diff-comment-card-{id}"));
        assert_eq!(card.is_some(), shown, "the card is drawn as said");
        shown
    };
    let place = |cx: &mut TestAppContext| {
        let comment = cx.update(|cx| r.store.read(cx).get(id).cloned());
        comment.map(|comment| (comment.first + 1, comment.changed))
    };
    let note = |cx: &mut TestAppContext| {
        let bar = cx.update(|cx| r.diff.read(cx).comment_bar_text(cx));
        let note = bar.expect("the bar").note;
        let drawn = bounds(cx, r.window, "diff-comments-note".into());
        assert_eq!(drawn.is_some(), note.is_some());
        note
    };
    let type_in = |cx: &mut TestAppContext, text: &str| {
        document.update(cx, |document, cx| document.set_text(text, cx));
    };
    let save = |cx: &mut TestAppContext| {
        let task = document.update(cx, |document, cx| {
            document.save_as(dir.path().join("lib.rs"), SaveOptions::default(), cx)
        });
        cx.run_until_parked();
        cx.foreground_executor().block_test(task).expect("saved");
        settle(cx, r.window);
    };
    assert!(shown(cx));

    // A line typed at the top, not saved: the diff shows the typed text.
    let typed = format!("// note\n{}", new_text());
    type_in(cx, &typed);
    show_new_text(cx, &r, &typed);
    assert!(!shown(cx));
    let line_14 = row(&r.diff, cx, Side::New, 14);
    VisualTestContext::from_window(r.window, cx).simulate_mouse_move(
        point(px(200.), px(60.)),
        None,
        Modifiers::none(),
    );
    frame(cx, r.window);
    for what in ["diff-comment-plus", "diff-line"] {
        let drawn = bounds(cx, r.window, format!("{what}-{line_14}"));
        assert_eq!(drawn, None, "no comment column: {what}");
    }
    assert_eq!(place(cx), Some((12, false)), "not moved by text not saved");
    assert_eq!(
        note(cx).as_deref(),
        Some("Save the file to see and add comments")
    );
    save(cx);
    assert!(shown(cx));
    assert_eq!(place(cx), Some((13, false)));
    assert_eq!(note(cx), None);

    // Another line at the top, taken out again; the comment's line is rewritten and the file
    // saved before the diff is made again.
    let typed_more = format!("// a\n{typed}");
    type_in(cx, &typed_more);
    show_new_text(cx, &r, &typed_more);
    let rewritten = typed.replace("let v12 = 120;", "let v12 = 121;");
    type_in(cx, &rewritten);
    save(cx);
    assert!(!shown(cx), "the diff still shows text from before the save");
    assert_eq!(place(cx), Some((13, false)), "not moved by that text");
    show_new_text(cx, &r, &rewritten);
    assert!(shown(cx));
    assert_eq!(place(cx), Some((13, true)));
}

/// The box names the chat's agent from what the last frame saw. Opening it while the app's
/// own state is being updated (a step of a scene, a command the window runs) reads nothing
/// that is busy: the app answers "which chat" from such state, as a workspace does.
#[gpui_kit::test]
fn a_box_opens_while_the_app_is_busy(cx: &mut TestAppContext) {
    let r = open_review(cx);
    let app_state = cx.update(|cx| cx.new(|_| "Claude Code".to_string()));
    let reader = app_state.clone();
    cx.update(|cx| {
        glint_git_ui::diff::set_send_target(
            move |_, _, cx| Some(reader.read(cx).clone().into()),
            cx,
        )
    });
    r.diff.update(cx, |_, cx| cx.notify());
    frame(cx, r.window);
    let ix = row(&r.diff, cx, Side::New, 12);
    cx.update_window(r.window, |_, window, cx| {
        app_state.update(cx, |_, cx| {
            r.diff
                .update(cx, |diff, cx| diff.open_comment_box(ix, ix, window, cx))
        })
    })
    .expect("the window");
    frame(cx, r.window);
    assert_eq!(the_box(&r.diff, cx), Some((Side::New, 12, 12)));
    assert_eq!(
        cx.update(|cx| r.diff.read(cx).comment_box_placeholder())
            .as_deref(),
        Some("Comment for Claude Code…")
    );
}
