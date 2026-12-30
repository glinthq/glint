//! Comments on changed lines: what a folder's comments are, where each one sits, how it follows its
//! lines when the diff is made again, and the one message they make for an agent's chat.
//!
//! The comments of a folder (a project, or a chat's worktree) live in one
//! [`ReviewComments`], found by the folder with [`comments_of`]: every diff of that
//! folder's working tree shows the same ones. The app keeps them across a restart through
//! a [`Keeper`] ([`set_keeper`]).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use glint_platform::num::saturate;
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global};
use serde::{Deserialize, Serialize};

/// At most this many lines of a comment are quoted in the message; "> …" follows them.
pub const MAX_QUOTED: usize = 20;

/// The first line of the message.
pub const MESSAGE_HEADING: &str = "Comments on the changes:";

/// Which side of a diff a comment's lines are on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// The working tree: an added or an unchanged line, by its number there.
    New,
    /// A removed line, by its number in the old text.
    Old,
}

/// What a diff compares the working tree with: its old side. Every diff of a folder shares
/// the new side (the working tree), but not the old one, so a comment on a removed line
/// belongs to the old side it was written on and shows only in diffs with the same one.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Base {
    /// The index: the Git tool's diff of unstaged changes.
    Index,
    /// A branch or a commit as a Changes tab names it ("main"): the old text is where the
    /// working tree's branch left it.
    Rev(String),
}

/// A comment on one line, or on a run of lines, of a changed file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineComment {
    /// Its id within its folder.
    pub id: u64,
    /// The file, relative to the folder.
    pub path: PathBuf,
    /// The side its lines are on.
    pub side: Side,
    /// Its first line, as a 0-based row of `side`.
    pub first: u32,
    /// Its last line, as a 0-based row of `side` (the card sits under it).
    pub last: u32,
    /// The lines' text as the diff showed it when the comment was written: what the
    /// message quotes, and what the comment looks for when the diff is made again.
    pub quoted: Vec<String>,
    /// What the person wrote.
    pub text: String,
    /// Its lines were not found when the diff was made again: it stays at its old place
    /// and its card says so.
    #[serde(default)]
    pub changed: bool,
    /// For a removed line, the old side it was written on: it shows, and follows its
    /// lines, only in diffs with the same one. `None` for a line of the working tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Base>,
}

/// Where the lines `quoted`, last seen from row `first`, are in `lines` now: still at
/// `first`, else the copy nearest it (the earlier of two as near), else `None`. No lines
/// are nowhere to look for: they stay where they were.
pub fn find_lines(quoted: &[String], first: u32, lines: &[String]) -> Option<u32> {
    let count = quoted.len();
    if count == 0 {
        return Some(first);
    }
    let at = |start: usize| {
        lines
            .get(start..start + count)
            .is_some_and(|found| found == quoted)
    };
    let old = first as usize;
    if at(old) {
        return Some(first);
    }
    (0..lines.len().saturating_sub(count - 1))
        .filter(|&start| at(start))
        .min_by_key(|&start| (start.abs_diff(old), start))
        .and_then(|start| u32::try_from(start).ok())
}

impl LineComment {
    /// Looks for its lines in `lines`, the text of its side as the diff has it now: where
    /// they still are it stays, else it moves to where they are nearest its old place,
    /// else it stays and is [`changed`](Self::changed).
    pub fn follow(&mut self, lines: &[String]) {
        if self.quoted.is_empty() {
            return;
        }
        match find_lines(&self.quoted, self.first, lines) {
            Some(start) if start == self.first => self.changed = false,
            Some(start) => {
                self.first = start;
                self.last = start + (saturate::<u32>(self.quoted.len()) - 1);
                self.changed = false;
            }
            None => self.changed = true,
        }
    }

    /// Its lines as the message writes them, 1-based: "42", or "10-12".
    fn lines_text(&self) -> String {
        if self.first == self.last {
            (self.first + 1).to_string()
        } else {
            format!("{}-{}", self.first + 1, self.last + 1)
        }
    }
}

/// The message `comments` make, for a chat that works in `chat_folder`; `folder` is the
/// comments' own folder (their paths are relative to it).
///
/// Files come in `order` (as Changes lists them), and a comment on a file not in it says
/// "(file no longer changed)"; without an order, files come by path. Lines come in order in
/// each file. A path is relative to the chat's folder where the file is inside it.
pub fn message(
    comments: &[LineComment],
    folder: &Path,
    chat_folder: &Path,
    order: Option<&[PathBuf]>,
) -> String {
    let rank = |path: &Path| match order {
        Some(order) => order
            .iter()
            .position(|listed| listed == path)
            .unwrap_or(order.len()),
        None => 0,
    };
    let mut sorted: Vec<&LineComment> = comments.iter().collect();
    sorted.sort_by(|a, b| {
        (rank(&a.path), &a.path, a.first, a.side == Side::Old, a.id).cmp(&(
            rank(&b.path),
            &b.path,
            b.first,
            b.side == Side::Old,
            b.id,
        ))
    });
    let mut out = String::from(MESSAGE_HEADING);
    for comment in sorted {
        let file = folder.join(&comment.path);
        let shown = file.strip_prefix(chat_folder).unwrap_or(&file);
        out.push_str("\n\n");
        out.push_str(&format!("{}:{}", shown.display(), comment.lines_text()));
        if comment.side == Side::Old {
            out.push_str(" (removed)");
        }
        if order.is_some_and(|order| !order.contains(&comment.path)) {
            out.push_str(" (file no longer changed)");
        }
        for line in comment.quoted.iter().take(MAX_QUOTED) {
            out.push_str("\n> ");
            out.push_str(line);
        }
        if comment.quoted.len() > MAX_QUOTED {
            out.push_str("\n> …");
        }
        out.push('\n');
        out.push_str(comment.text.trim());
    }
    out
}

/// The lines a comment box is for: what a new comment is on, and what the text typed in
/// the box is kept under when another box opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DraftKey {
    /// The file, relative to the folder.
    pub path: PathBuf,
    /// The side of its lines.
    pub side: Side,
    /// Its first line, a 0-based row of `side`.
    pub first: u32,
    /// Its last line.
    pub last: u32,
    /// For removed lines, the old side they are on (see [`LineComment::base`]).
    pub base: Option<Base>,
}

/// Text typed in a box that another one replaced, kept for its lines.
struct Draft {
    text: String,
    /// The lines' text, to find them when the diff is made again.
    quoted: Vec<String>,
}

/// The comments of one folder, shared by every diff of its working tree.
pub struct ReviewComments {
    folder: PathBuf,
    comments: Vec<LineComment>,
    drafts: HashMap<DraftKey, Draft>,
    /// Text typed in a box that edits a saved comment (✎), kept by the comment's id while
    /// another box is open.
    edit_drafts: HashMap<u64, String>,
    next_id: u64,
    keeper: Option<Rc<dyn Keeper>>,
    /// Discard asked once and waits for an answer, in every bar of the folder.
    confirming: bool,
}

/// A folder's comments changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentsChanged;

impl EventEmitter<CommentsChanged> for ReviewComments {}

impl ReviewComments {
    /// The comments of `folder`, with what was kept of them.
    fn new(folder: PathBuf, keeper: Option<Rc<dyn Keeper>>) -> Self {
        let comments = keeper
            .as_ref()
            .map(|keeper| keeper.load(&folder))
            .unwrap_or_default();
        let next_id = comments.iter().map(|c| c.id + 1).max().unwrap_or(1);
        Self {
            folder,
            comments,
            drafts: HashMap::new(),
            edit_drafts: HashMap::new(),
            next_id,
            keeper,
            confirming: false,
        }
    }

    /// The folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Every comment, in the order they were written.
    pub fn comments(&self) -> &[LineComment] {
        &self.comments
    }

    /// The comments on `path` (relative to the folder).
    pub fn of_file<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a LineComment> + 'a {
        self.comments.iter().filter(move |c| c.path == path)
    }

    /// The comments a diff of `path` whose old side is `base` shows: those on the working
    /// tree's lines, and those on removed lines of the same old side.
    pub fn in_diff<'a>(
        &'a self,
        path: &'a Path,
        base: Option<&'a Base>,
    ) -> impl Iterator<Item = &'a LineComment> + 'a {
        self.of_file(path)
            .filter(move |c| c.side == Side::New || c.base.as_ref() == base)
    }

    /// One comment by its id.
    pub fn get(&self, id: u64) -> Option<&LineComment> {
        self.comments.iter().find(|c| c.id == id)
    }

    /// How many comments there are.
    pub fn len(&self) -> usize {
        self.comments.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.comments.is_empty()
    }

    /// How many files have comments.
    pub fn file_count(&self) -> usize {
        let mut paths: Vec<&Path> = self.comments.iter().map(|c| c.path.as_path()).collect();
        paths.sort();
        paths.dedup();
        paths.len()
    }

    /// Adds a comment and returns its id. An empty text adds nothing. A comment on removed
    /// lines added this way belongs to no old side in particular: see [`Self::add_at`].
    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &mut self,
        path: &Path,
        side: Side,
        first: u32,
        last: u32,
        quoted: Vec<String>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let key = DraftKey {
            path: path.to_path_buf(),
            side,
            first,
            last,
            base: None,
        };
        self.add_at(&key, quoted, text, cx)
    }

    /// Adds a comment on the lines of a box (`key`, its old side included) and returns its
    /// id; the box's draft goes. An empty text adds nothing.
    pub fn add_at(
        &mut self,
        key: &DraftKey,
        quoted: Vec<String>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.drafts.remove(key);
        self.comments.push(LineComment {
            id,
            path: key.path.clone(),
            side: key.side,
            first: key.first.min(key.last),
            last: key.last.max(key.first),
            quoted,
            text: text.to_string(),
            changed: false,
            base: match key.side {
                Side::Old => key.base.clone(),
                Side::New => None,
            },
        });
        self.changed(cx);
        Some(id)
    }

    /// Changes a comment's text; an empty text leaves it as it was.
    pub fn edit(&mut self, id: u64, text: &str, cx: &mut Context<Self>) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if let Some(comment) = self.comments.iter_mut().find(|c| c.id == id) {
            comment.text = text.to_string();
            self.changed(cx);
        }
    }

    /// Deletes a comment, and an edit of it in progress.
    pub fn remove(&mut self, id: u64, cx: &mut Context<Self>) {
        self.edit_drafts.remove(&id);
        let before = self.comments.len();
        self.comments.retain(|c| c.id != id);
        if self.comments.len() != before {
            self.changed(cx);
        }
    }

    /// Deletes every comment, and the drafts (Send and Discard).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.drafts.clear();
        self.edit_drafts.clear();
        self.confirming = false;
        if !self.comments.is_empty() {
            self.comments.clear();
        }
        self.changed(cx);
    }

    /// Discard asks "Discard 3 comments?" in the bar (`true`), or stops asking.
    pub fn ask_discard(&mut self, ask: bool, cx: &mut Context<Self>) {
        let ask = ask && !self.comments.is_empty();
        if self.confirming != ask {
            self.confirming = ask;
            cx.emit(CommentsChanged);
            cx.notify();
        }
    }

    /// Whether Discard waits for an answer.
    pub fn confirming_discard(&self) -> bool {
        self.confirming
    }

    /// A diff of `path` whose old side is `base` was made again: the comments it shows (see
    /// [`Self::in_diff`]) look for their lines in its texts now, `new` and `old`. A comment
    /// on another old side's removed lines is left alone: those lines are not in `old`.
    pub fn follow(
        &mut self,
        path: &Path,
        base: Option<&Base>,
        new: &[String],
        old: &[String],
        cx: &mut Context<Self>,
    ) {
        let lines = |side: Side| match side {
            Side::New => new,
            Side::Old => old,
        };
        let mut moved = false;
        for comment in self
            .comments
            .iter_mut()
            .filter(|c| c.path == path && (c.side == Side::New || c.base.as_ref() == base))
        {
            let before = (comment.first, comment.last, comment.changed);
            comment.follow(lines(comment.side));
            moved |= before != (comment.first, comment.last, comment.changed);
        }
        // Drafts go with their lines too; one whose lines are gone stays where it was.
        let rekeyed: Vec<(DraftKey, DraftKey)> = self
            .drafts
            .iter()
            .filter(|(key, _)| {
                key.path == path && (key.side == Side::New || key.base.as_ref() == base)
            })
            .filter_map(|(key, draft)| {
                let start = find_lines(&draft.quoted, key.first, lines(key.side))?;
                (start != key.first).then(|| {
                    let to = DraftKey {
                        first: start,
                        last: start + (key.last - key.first),
                        ..key.clone()
                    };
                    (key.clone(), to)
                })
            })
            .collect();
        // All are taken out before any goes back: one may move to where another was.
        let taken: Vec<(DraftKey, Draft)> = rekeyed
            .into_iter()
            .filter_map(|(from, to)| self.drafts.remove(&from).map(|draft| (to, draft)))
            .collect();
        self.drafts.extend(taken);
        if moved {
            self.changed(cx);
        }
    }

    /// The text kept for a box's lines.
    pub fn draft(&self, key: &DraftKey) -> Option<&str> {
        self.drafts.get(key).map(|draft| draft.text.as_str())
    }

    /// Takes the text kept for a box's lines: the box that opens with it has it now, and
    /// keeps it again if another box replaces it.
    pub fn take_draft(&mut self, key: &DraftKey) -> Option<String> {
        self.drafts.remove(key).map(|draft| draft.text)
    }

    /// Keeps `text` typed in a box that edits comment `id`, for its ✎ to open with. A text
    /// that is empty or the comment's own keeps nothing.
    pub fn set_edit_draft(&mut self, id: u64, text: &str) {
        let unchanged = self
            .get(id)
            .is_none_or(|comment| comment.text == text.trim());
        if unchanged || text.trim().is_empty() {
            self.edit_drafts.remove(&id);
        } else {
            self.edit_drafts.insert(id, text.to_string());
        }
    }

    /// Takes the text kept for an edit of comment `id` (see [`Self::set_edit_draft`]).
    pub fn take_edit_draft(&mut self, id: u64) -> Option<String> {
        self.edit_drafts.remove(&id)
    }

    /// Keeps `text` for a box's lines, `quoted` being their text (it finds them when the
    /// diff is made again). An empty text keeps nothing.
    pub fn set_draft(&mut self, key: DraftKey, quoted: Vec<String>, text: &str) {
        if text.trim().is_empty() {
            self.drafts.remove(&key);
        } else {
            self.drafts.insert(
                key,
                Draft {
                    text: text.to_string(),
                    quoted,
                },
            );
        }
    }

    /// The message the comments make (see [`message`]).
    pub fn message(&self, chat_folder: &Path, order: Option<&[PathBuf]>) -> String {
        message(&self.comments, &self.folder, chat_folder, order)
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        // Discard's question is about comments that are there: once the last one is gone
        // (sent, or each deleted with its ×), the bar stops asking.
        if self.comments.is_empty() {
            self.confirming = false;
        }
        if let Some(keeper) = &self.keeper {
            keeper.save(&self.folder, &self.comments);
        }
        cx.emit(CommentsChanged);
        cx.notify();
    }
}

/// Keeps folders' comments across a restart (the app's own files).
pub trait Keeper {
    /// The comments kept for `folder`.
    fn load(&self, folder: &Path) -> Vec<LineComment>;
    /// Keeps `comments` for `folder` (none: forget them).
    fn save(&self, folder: &Path, comments: &[LineComment]);
}

#[derive(Default)]
struct Registry {
    stores: HashMap<PathBuf, Entity<ReviewComments>>,
    keeper: Option<Rc<dyn Keeper>>,
}

impl Global for Registry {}

/// Keeps every folder's comments with `keeper` from now on (the app, at start).
pub fn set_keeper(keeper: impl Keeper + 'static, cx: &mut App) {
    cx.default_global::<Registry>().keeper = Some(Rc::new(keeper));
}

/// The comments of `folder`, made (with what was kept of them) the first time.
pub fn comments_of(folder: &Path, cx: &mut App) -> Entity<ReviewComments> {
    let folder = tidy(folder);
    if let Some(store) = cx
        .try_global::<Registry>()
        .and_then(|registry| registry.stores.get(&folder))
    {
        return store.clone();
    }
    let keeper = cx.default_global::<Registry>().keeper.clone();
    let store = cx.new(|_| ReviewComments::new(folder.clone(), keeper));
    cx.default_global::<Registry>()
        .stores
        .insert(folder, store.clone());
    store
}

/// The comments of `folder` if any diff of it was shown, without making them.
pub fn existing_comments(folder: &Path, cx: &App) -> Option<Entity<ReviewComments>> {
    cx.try_global::<Registry>()?
        .stores
        .get(&tidy(folder))
        .cloned()
}

/// A folder as the registry keys it: `.` parts and a trailing separator gone.
pub fn tidy(folder: &Path) -> PathBuf {
    folder
        .components()
        .filter(|part| !matches!(part, Component::CurDir))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A comment stays where its lines still are, else it moves to the copy of them nearest its
    /// old place, the earlier of two as near. Where they are gone it stays and says so, until
    /// they are back. No lines are looked for nowhere.
    #[test]
    #[rustfmt::skip]
    fn lines_are_found_where_they_went() {
        let lines = |text: &str| text.split(' ').map(String::from).collect::<Vec<_>>();
        for (quoted, (first, last), text, now) in [
            ("b", (1, 1), "a b c", (1, 1, false)),
            ("x y", (2, 3), "a b new new x y z", (4, 5, false)),
            ("x y", (5, 6), "x y new new x y z", (4, 5, false)),
            ("x y", (2, 3), "x y new new x y z", (0, 1, false)),
            ("b", (1, 1), "a B c", (1, 1, true)),
            ("x y", (1, 2), "a x z", (1, 2, true)),
        ] {
            let mut comment = LineComment {
                id: 1,
                path: PathBuf::from("a.rs"),
                side: Side::New,
                first,
                last,
                quoted: lines(quoted),
                text: "Why?".into(),
                changed: !now.2,
                base: None,
            };
            comment.follow(&lines(text));
            assert_eq!((comment.first, comment.last, comment.changed), now, "{quoted} in {text}");
        }
        assert_eq!(find_lines(&[], 7, &lines("a")), Some(7));
    }

    /// One message: the files in the order Changes lists them, else by path; the lines in order in
    /// each, a removed one after a new one; at most twenty quoted lines; a path as the chat's
    /// folder sees it; the words without the space around them. A file Changes does not list any
    /// more says so.
    #[test]
    #[rustfmt::skip]
    fn what_a_message_says() {
        let comment = |id, path: &str, side, (first, last), quoted: &str, text: &str| LineComment {
            id,
            path: path.into(),
            side,
            first,
            last,
            quoted: quoted.lines().map(String::from).collect(),
            text: text.into(),
            changed: false,
            base: None,
        };
        let long: String = (1..=21).map(|n| format!("line {n}\n")).collect();
        let comments = [
            comment(1, "src/lib.rs", Side::Old, (9, 11), "fn legacy() {\n    old_call();\n}", "Why was this removed?"),
            comment(2, "src/main.rs", Side::New, (41, 41), "let total = sum(items);", "  Use the cached total here.  "),
            comment(3, "src/lib.rs", Side::New, (9, 9), "// Gone", "No."),
            comment(4, "src/lib.rs", Side::New, (3, 23), &long, "Long"),
        ];
        let folder = Path::new("/work/project");
        let order = ["src/main.rs", "src/lib.rs"].map(PathBuf::from);
        let twenty: String = (1..=20).map(|n| format!("> line {n}\n")).collect();
        assert_eq!(
            message(&comments, folder, folder, Some(&order)),
            [
                "Comments on the changes:",
                "src/main.rs:42\n> let total = sum(items);\nUse the cached total here.",
                &format!("src/lib.rs:4-24\n{twenty}> …\nLong"),
                "src/lib.rs:10\n> // Gone\nNo.",
                "src/lib.rs:10-12 (removed)\n> fn legacy() {\n>     old_call();\n> }\nWhy was this removed?",
            ]
            .join("\n\n")
        );

        let files = |chat: &str, order: Option<&[PathBuf]>| -> Vec<String> {
            let text = message(&comments, folder, Path::new(chat), order);
            let parts = text.split("\n\n").skip(1);
            parts.map(|part| part.lines().next().unwrap_or_default().to_string()).collect()
        };
        assert_eq!(
            files("/work/project/src", None),
            ["lib.rs:4-24", "lib.rs:10", "lib.rs:10-12 (removed)", "main.rs:42"]
        );
        let main = folder.join("src/main.rs");
        assert_eq!(
            files("/elsewhere", Some(&order[..1])).first(),
            Some(&format!("{}:42", main.display()))
        );
        assert_eq!(
            files("/work/project", Some(&order[1..])).last().map(String::as_str),
            Some("src/main.rs:42 (file no longer changed)")
        );
    }

    /// Drafts follow their lines as comments do, also onto the place another draft left.
    #[gpui_kit::test]
    fn drafts_follow_their_lines(cx: &mut gpui_kit::TestAppContext) {
        let key = |first: u32| DraftKey {
            path: PathBuf::from("a.rs"),
            side: Side::New,
            first,
            last: first,
            base: None,
        };
        let names = ["a", "b", "c", "d", "e"];
        let store = cx.new(|cx| {
            let mut store = ReviewComments::new(PathBuf::from("/work"), None);
            for (row, name) in (0..).zip(names) {
                store.set_draft(key(row), vec![name.to_string()], &format!("On {name}"));
            }
            // One line put above them all.
            let new: Vec<String> = ["new"].into_iter().chain(names).map(String::from).collect();
            store.follow(Path::new("a.rs"), None, &new, &[], cx);
            store
        });
        store.read_with(cx, |store, _| {
            let drafts: Vec<_> = (0..6).map(|row| store.draft(&key(row))).collect();
            let on = ["On a", "On b", "On c", "On d", "On e"].map(Some);
            assert_eq!((drafts[0], &drafts[1..]), (None, &on[..]));
        });
    }
}
