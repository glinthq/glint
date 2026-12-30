//! Comments on a diff's lines: the "+" at the start of a row, the comment box under a line, the
//! cards of saved comments, and the bar with Send and Discard. What the comments are and the
//! message they make is [`super::comments`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_kit::button::Button;
use glint_kit::input_group::InputGroupTextarea;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::{tr, trn};
use glint_platform::num::saturate;
use glint_ui::Says as _;
use glint_ui::{IconButton, IconName, icon};
use gpui_kit::base::input::{self as kit_input, InputEvent, TextareaState};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, Focusable as _, Global,
    Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    div, prelude::FluentBuilder as _, px,
};

use super::comments::{Base, DraftKey, LineComment, ReviewComments, Side, find_lines};
use super::findings::{self, Finding, Findings, State as FindingState};
use super::{DiffEvent, DiffView, InlineRow, LineKind};

/// The comments a diff shows: its folder's, on its file.
pub(super) struct Review {
    pub(super) store: Entity<ReviewComments>,
    /// The file, relative to the store's folder.
    pub(super) path: PathBuf,
    /// The folder's findings: the open ones on the file show under their lines, after the comments.
    pub(super) findings: Entity<Findings>,
    _observe: Subscription,
    _observe_findings: Subscription,
}

/// The open comment box: the lines it is for, and its field.
pub(super) struct Composer {
    pub(super) key: DraftKey,
    quoted: Vec<String>,
    /// The comment it edits, if it is not a new one.
    editing: Option<u64>,
    /// What its field says while empty.
    placeholder: String,
    pub(super) input: Entity<TextareaState>,
    _events: Subscription,
}

/// Where the rows of each side are among the inline rows.
#[derive(Default)]
pub(super) struct RowIndex {
    new: BTreeMap<u32, usize>,
    old: BTreeMap<u32, usize>,
}

impl RowIndex {
    pub(super) fn of(rows: &[InlineRow]) -> Self {
        let mut index = Self::default();
        for (ix, row) in rows.iter().enumerate() {
            if let InlineRow::Line(line) = row {
                if let Some(row) = line.new_row {
                    index.new.insert(row, ix);
                }
                if let Some(row) = line.old_row {
                    index.old.insert(row, ix);
                }
            }
        }
        index
    }

    fn side(&self, side: Side) -> &BTreeMap<u32, usize> {
        match side {
            Side::New => &self.new,
            Side::Old => &self.old,
        }
    }

    /// The inline row of `row` on `side`, or of the nearest row above it that is shown.
    fn at_or_above(&self, side: Side, row: u32) -> Option<usize> {
        self.side(side)
            .range(..=row)
            .next_back()
            .or_else(|| self.side(side).iter().next())
            .map(|(_, ix)| *ix)
    }
}

/// What the bar of a folder's comments says. A diff draws it above its rows, a Changes tab
/// under its header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentBar {
    /// "3 comments", or "3 comments in 2 files".
    pub count: String,
    /// "Send to Claude Code", or "Send to Chat" when no chat is there yet.
    pub send: String,
    /// "Discard 3 comments?" while Discard waits for an answer.
    pub confirm: Option<String>,
    /// The key Send's tooltip names (⌘↵) in the inline layout. Side by side names none: its
    /// right side can be the file's own editor, which takes ⌘↵ itself.
    pub key: Option<String>,
    /// A faint word after the count on why this diff shows no comments: "Save the file to
    /// see and add comments" while its file has unsaved edits.
    pub note: Option<String>,
}

impl CommentBar {
    /// The bar of `store`, if it has comments. `target` names the agent of the chat Send
    /// gives them to.
    pub fn of(store: &ReviewComments, target: Option<&str>, cx: &App) -> Option<Self> {
        if store.is_empty() {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let n = store.len();
        let files = store.file_count();
        let mut count = trn!(locale, n, "{n} comment", "{n} comments");
        if files > 1 {
            count.push(' ');
            count.push_str(&trn!(locale, files, "in {n} file", "in {n} files"));
        }
        let send = match target {
            Some(agent) => tr!(locale, "Send to {agent}", agent = agent),
            None => tr!(locale, "Send to Chat").to_string(),
        };
        let confirm = store
            .confirming_discard()
            .then(|| trn!(locale, n, "Discard {n} comment?", "Discard {n} comments?"));
        let key = glint_theme::platform(cx)
            .pick("⌘↵", "Ctrl+Enter")
            .to_string();
        Some(Self {
            count,
            send,
            confirm,
            key: Some(key),
            note: None,
        })
    }

    /// Draws the bar: `send` gives the comments to the chat; Discard asks once, in the bar,
    /// then clears them.
    pub fn render(
        self,
        store: &Entity<ReviewComments>,
        send: impl Fn(&mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let bar = div()
            .id("diff-comments-bar")
            .debug_selector(|| "diff-comments-bar".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(10.))
            .border_b_1()
            .border_color(t.border.subtle)
            .bg(t.accent.soft)
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.secondary)
            .child(icon(IconName::MessageCircle, px(13.), t.accent.primary));
        match self.confirm {
            Some(question) => {
                let (yes, no) = (store.clone(), store.clone());
                bar.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .debug_selector(|| "diff-comments-question".into())
                        .child(question),
                )
                .child(
                    div()
                        .debug_selector(|| "diff-comments-discard-cancel".into())
                        .child(
                            Button::new("diff-comments-discard-cancel")
                                .ghost()
                                .xsmall()
                                .label(tr!(locale, "Cancel"))
                                .on_click(move |_, _, cx| {
                                    no.update(cx, |store, cx| store.ask_discard(false, cx))
                                }),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "diff-comments-discard-confirm".into())
                        .child(
                            Button::new("diff-comments-discard-confirm")
                                .danger()
                                .xsmall()
                                .label(tr!(locale, "Discard"))
                                .on_click(move |_, _, cx| {
                                    yes.update(cx, |store, cx| store.clear(cx))
                                }),
                        ),
                )
                .into_any_element()
            }
            None => {
                let ask = store.clone();
                bar.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .debug_selector(|| "diff-comments-count".into())
                        .child(div().flex_none().child(self.count))
                        .when_some(self.note, |row, note| {
                            row.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(t.text.faint)
                                    .debug_selector(|| "diff-comments-note".into())
                                    .child(note),
                            )
                        }),
                )
                .child(
                    div()
                        .debug_selector(|| "diff-comments-discard".into())
                        .child(
                            Button::new("diff-comments-discard")
                                .ghost()
                                .xsmall()
                                .label(tr!(locale, "Discard"))
                                .on_click(move |_, _, cx| {
                                    ask.update(cx, |store, cx| store.ask_discard(true, cx))
                                }),
                        ),
                )
                .child(
                    div().debug_selector(|| "diff-comments-send".into()).child(
                        Button::new("diff-comments-send")
                            .primary()
                            .xsmall()
                            .label(self.send)
                            .when_some(self.key, |button, key| button.says(key))
                            .on_click(move |_, window, cx| send(window, cx)),
                    ),
                )
                .into_any_element()
            }
        }
    }
}

/// "Lines 12–14" for the 0-based rows `first..=last`; nothing for one line.
fn lines_label(first: u32, last: u32, cx: &App) -> Option<String> {
    (first != last).then(|| {
        tr!(
            glint_ui::locale(cx),
            "Lines {first}–{last}",
            first = first + 1,
            last = last + 1
        )
    })
}

/// Names the agent of the chat a folder's comments would go to, from the window a diff is
/// drawn in. The app sets it ([`set_send_target`]); without it a bar says "Send to Chat".
type SendTargetFn = dyn Fn(AnyWindowHandle, &Path, &App) -> Option<SharedString>;

struct SendTarget(Rc<SendTargetFn>);

impl Global for SendTarget {}

/// Tells the diffs which chat a Send would reach: `name(window, folder)` is the agent of
/// the chat that would get `folder`'s comments from `window`, if there is one yet.
pub fn set_send_target(
    name: impl Fn(AnyWindowHandle, &Path, &App) -> Option<SharedString> + 'static,
    cx: &mut App,
) {
    cx.set_global(SendTarget(Rc::new(name)));
}

/// The agent a Send of `folder`'s comments from `window` would reach (see
/// [`set_send_target`]).
pub fn send_target(
    window: Option<AnyWindowHandle>,
    folder: &Path,
    cx: &App,
) -> Option<SharedString> {
    let name = cx.try_global::<SendTarget>()?.0.clone();
    name(window?, folder, cx)
}

impl DiffView {
    /// Shows the comments of a folder on this diff's lines, `path` being the file relative
    /// to the folder; `None` shows none and draws no "+" (a diff whose new side is not the
    /// working tree: a commit's, the staged one, two branches).
    pub fn set_review(
        &mut self,
        review: Option<(Entity<ReviewComments>, PathBuf)>,
        cx: &mut Context<Self>,
    ) {
        let same = match (&self.review, &review) {
            (Some(now), Some((store, path))) => {
                now.store.entity_id() == store.entity_id() && &now.path == path
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        // Another file (a Changes tab's other pick): the box's text stays its lines' draft,
        // there when that file and line come back.
        self.keep_draft(cx);
        self.close_box(cx);
        self.current_finding = None;
        self.review = review.map(|(store, path)| {
            let observe = cx.observe(&store, |this, _, cx| {
                this.rebuild(cx);
                cx.notify();
            });
            let folder = store.read(cx).folder().to_path_buf();
            let findings = findings::findings_of(&folder, cx);
            let observe_findings = cx.observe(&findings, |this, _, cx| {
                this.rebuild(cx);
                cx.notify();
            });
            Review {
                store,
                path,
                findings,
                _observe: observe,
                _observe_findings: observe_findings,
            }
        });
        self.rebuild(cx);
        cx.notify();
    }

    /// Tells the diff what its old side is (the Git tool's diff of unstaged changes: the
    /// index; a Changes tab: its base). Comments on removed lines belong to the old side
    /// they were written on: a diff shows and moves only those of its own. Say it before
    /// [`Self::set_texts`] gives the texts of that old side: it moves no comment itself,
    /// since the texts it has until then are the old ones.
    pub fn set_review_base(&mut self, base: Option<Base>, cx: &mut Context<Self>) {
        if self.review_base == base {
            return;
        }
        self.keep_draft(cx);
        self.close_box(cx);
        self.review_base = base;
        self.rebuild(cx);
        cx.notify();
    }

    /// The file's own document has unsaved edits (`true`), or they were saved. Its text is
    /// then this diff's new side, not the working tree the agent reads and the comments'
    /// lines are numbered in: the diff takes no comments, draws none and moves none until
    /// it is saved.
    pub(super) fn set_unsaved(&mut self, unsaved: bool, cx: &mut Context<Self>) {
        if self.unsaved == unsaved {
            return;
        }
        if unsaved {
            self.put_box_away(cx);
            self.picking = None;
        } else if !self.shows_saved_file(cx) {
            // Saved, but the diff still shows text from before the save (a save makes it
            // again): the comments wait for that diff (see `set_texts`).
            return;
        }
        self.unsaved = unsaved;
        if !unsaved {
            self.follow_comments(cx);
        }
        self.rebuild(cx);
        cx.notify();
    }

    /// Whether the new side is the file as saved: the diff has no document of its own, or
    /// one with no unsaved edits whose text the diff shows.
    pub(super) fn shows_saved_file(&self, cx: &App) -> bool {
        self.document.as_ref().is_none_or(|document| {
            let document = document.read(cx);
            !document.is_dirty() && self.model.new_side_is(&document.text().to_string())
        })
    }

    /// The folder's comments this diff shows, if it shows any.
    pub fn review_comments(&self) -> Option<&Entity<ReviewComments>> {
        self.review.as_ref().map(|review| &review.store)
    }

    /// Whether the diff draws the bar of its folder's comments above its rows (a Changes
    /// tab draws its own under its header).
    pub fn set_comment_bar(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.comment_bar = shown;
        cx.notify();
    }

    /// Scrolls the inline row `ix` into view.
    pub fn reveal_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.list.scroll_to_reveal_item(ix);
        cx.notify();
    }

    /// The inline row that shows `row` of `side`, if it is shown.
    pub fn row_index(&self, side: Side, row: u32) -> Option<usize> {
        self.row_index.side(side).get(&row).copied()
    }

    /// Whether the comment box is open, and the lines it is for: (side, first, last), as
    /// 0-based rows of that side.
    pub fn comment_box(&self) -> Option<(Side, u32, u32)> {
        self.composer
            .as_ref()
            .map(|composer| (composer.key.side, composer.key.first, composer.key.last))
    }

    /// The text in the comment box.
    pub fn comment_box_text(&self, cx: &App) -> Option<String> {
        self.composer
            .as_ref()
            .map(|composer| composer.input.read(cx).value().to_string())
    }

    /// What the open box's field says while it is empty ("Comment for Claude Code…").
    pub fn comment_box_placeholder(&self) -> Option<String> {
        self.composer
            .as_ref()
            .map(|composer| composer.placeholder.clone())
    }

    /// What the diff's own bar says now, if it draws one. Side by side draws it too: the
    /// folder's comments can be sent from either layout.
    pub fn comment_bar_text(&self, cx: &App) -> Option<CommentBar> {
        if !self.comment_bar {
            return None;
        }
        let review = self.review.as_ref()?;
        let store = review.store.read(cx);
        let target = send_target(self.window, store.folder(), cx);
        let mut bar = CommentBar::of(store, target.as_deref(), cx)?;
        if self.side_by_side {
            // The right side can be the file's own editor, where ⌘↵ adds a line: the key is
            // not named where it may not send.
            bar.key = None;
        }
        if self.unsaved {
            // The bar counts comments this diff does not draw: it says why.
            bar.note = Some(
                tr!(
                    glint_ui::locale(cx),
                    "Save the file to see and add comments"
                )
                .to_string(),
            );
        }
        Some(bar)
    }

    /// Whether this diff draws comments and takes new ones: the inline layout of a
    /// working-tree diff whose file has no unsaved edits.
    pub fn comments_shown(&self) -> bool {
        self.review.is_some() && !self.side_by_side && !self.unsaved
    }

    /// The width of the "+" column at the start of an inline row (none where comments are
    /// not taken).
    pub(super) fn comment_column_width(&self) -> Pixels {
        if self.comments_shown() {
            px(16.)
        } else {
            px(0.)
        }
    }

    /// The side of a pick that starts on inline row `anchor`: a removed line's is the old
    /// side, any other line's the working tree's.
    fn side_at(&self, anchor: usize) -> Option<Side> {
        match self.inline_rows.get(anchor)? {
            InlineRow::Line(line) if line.kind == LineKind::Deleted => Some(Side::Old),
            InlineRow::Line(_) => Some(Side::New),
            _ => None,
        }
    }

    /// Whether a pick from inline row `anchor` to `end` takes row `ix`. It takes the lines
    /// of the side it started on: from a removed line, the removed lines next to it in the
    /// pick's direction; from any other line, the working tree's lines (a removed line
    /// between them is not one).
    pub(super) fn pick_takes(&self, anchor: usize, end: usize, ix: usize) -> bool {
        let (from, to) = (anchor.min(end), anchor.max(end));
        if !(from..=to).contains(&ix) {
            return false;
        }
        let deleted = |row: usize| {
            matches!(self.inline_rows.get(row),
                Some(InlineRow::Line(line)) if line.kind == LineKind::Deleted)
        };
        match self.side_at(anchor) {
            Some(Side::Old) => (ix.min(anchor)..=ix.max(anchor)).all(deleted),
            Some(Side::New) => matches!(self.inline_rows.get(ix),
                Some(InlineRow::Line(line)) if line.new_row.is_some()),
            None => false,
        }
    }

    /// The side, the first and last row, and the quoted text of the lines a pick from
    /// inline row `anchor` to `end` takes (see [`Self::pick_takes`]).
    fn lines_of(&self, anchor: usize, end: usize) -> Option<(Side, u32, u32, Vec<String>)> {
        let side = self.side_at(anchor)?;
        let (from, to) = (
            anchor.min(end),
            anchor.max(end).min(self.inline_rows.len() - 1),
        );
        let mut rows: Vec<u32> = (from..=to)
            .filter(|&ix| self.pick_takes(anchor, end, ix))
            .filter_map(|ix| match &self.inline_rows[ix] {
                InlineRow::Line(line) => match side {
                    Side::New => line.new_row,
                    Side::Old => line.old_row,
                },
                _ => None,
            })
            .collect();
        rows.sort_unstable();
        rows.dedup();
        let (first, last) = (*rows.first()?, *rows.last()?);
        let lines = match side {
            Side::New => self.model.new_lines(),
            Side::Old => self.model.old_lines(),
        };
        let quoted = (first..=last)
            .map(|row| lines.get(row as usize).cloned().unwrap_or_default())
            .collect();
        Some((side, first, last, quoted))
    }

    /// Opens the comment box for a pick from inline row `anchor` to `end` (one line when
    /// they are the same; see [`Self::pick_takes`] for which lines a range takes), under
    /// its last line. A box already open keeps its text as its lines' draft.
    pub fn open_comment_box(
        &mut self,
        anchor: usize,
        end: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.review.as_ref().map(|review| review.path.clone()) else {
            return;
        };
        let Some((side, first, last, quoted)) = self.lines_of(anchor, end) else {
            return;
        };
        let key = DraftKey {
            path,
            side,
            first,
            last,
            base: match side {
                Side::Old => self.review_base.clone(),
                Side::New => None,
            },
        };
        self.keep_draft(cx);
        // The box has the draft now: a range made from it takes it along, and another box
        // keeps it again.
        let draft = self
            .review
            .as_ref()
            .map(|review| review.store.clone())
            .and_then(|store| store.update(cx, |store, _| store.take_draft(&key)))
            .unwrap_or_default();
        self.show_box(key, quoted, None, &draft, window, cx);
    }

    /// Opens the box on a saved comment, with its text (or an edit of it in progress), to
    /// change it.
    pub fn edit_comment(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.review.as_ref().map(|review| review.store.clone()) else {
            return;
        };
        let Some(comment) = store.read(cx).get(id).cloned() else {
            return;
        };
        self.keep_draft(cx);
        let text = store
            .update(cx, |store, _| store.take_edit_draft(id))
            .unwrap_or_else(|| comment.text.clone());
        let key = DraftKey {
            path: comment.path.clone(),
            side: comment.side,
            first: comment.first,
            last: comment.last,
            base: comment.base.clone(),
        };
        self.show_box(key, comment.quoted, Some(id), &text, window, cx);
    }

    fn show_box(
        &mut self,
        key: DraftKey,
        quoted: Vec<String>,
        editing: Option<u64>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let locale = glint_ui::locale(cx);
        // Named from what the last frame saw: the box can open while the app's own state,
        // which the answer comes from, is being updated (a command of the window).
        let placeholder = match &self.send_to {
            Some(agent) => tr!(locale, "Comment for {agent}…", agent = agent),
            None => tr!(locale, "Comment…").to_string(),
        };
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .placeholder(placeholder.clone())
                .submit_on_enter(true);
            if !text.is_empty() {
                input.insert(text.to_string(), window, cx);
            }
            input
        });
        let events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    // Enter saves; ⌘↵ (Ctrl+Enter) saves and sends every comment; Shift+Enter
                    // breaks the line.
                    InputEvent::PressEnter {
                        shift: false,
                        secondary,
                    } => {
                        let send = *secondary;
                        this.save_comment(send, window, cx);
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.composer = Some(Composer {
            key,
            quoted,
            editing,
            placeholder,
            input,
            _events: events,
        });
        self.rebuild(cx);
        // The keyboard is in the box's field: it comes into view. Until its row is drawn
        // with the box it is taken to be one line tall, so the row is revealed again once
        // a frame has measured it (see `render`).
        self.reveal_box(cx);
        self.reveal_box_later = true;
        cx.notify();
    }

    /// Scrolls the open box's row, the box included as far as it has been measured, into
    /// view.
    pub(super) fn reveal_box(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self
            .composer
            .as_ref()
            .and_then(|composer| self.anchor_of(composer.key.side, composer.key.last))
        else {
            return;
        };
        self.list.scroll_to_reveal_item(ix);
        cx.notify();
    }

    /// Keeps the open box's text as its lines' draft, or as its comment's edit in progress,
    /// before another box opens or the box closes without a word from the person.
    fn keep_draft(&mut self, cx: &mut Context<Self>) {
        let (Some(review), Some(composer)) = (&self.review, &self.composer) else {
            return;
        };
        let text = composer.input.read(cx).value().to_string();
        let key = composer.key.clone();
        let quoted = composer.quoted.clone();
        let editing = composer.editing;
        review.store.update(cx, |store, _| match editing {
            Some(id) if store.get(id).is_some() => store.set_edit_draft(id, &text),
            // An edit of a comment that went meanwhile is a new comment's draft now.
            _ => store.set_draft(key, quoted, &text),
        });
    }

    /// Closes the box without saving it (Esc, Cancel).
    pub fn cancel_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(review), Some(composer)) = (&self.review, &self.composer)
            && composer.editing.is_none()
        {
            let key = composer.key.clone();
            review
                .store
                .update(cx, |store, _| store.set_draft(key, Vec::new(), ""));
        }
        self.close_box(cx);
        window.focus(&self.focus_handle, cx);
    }

    /// Closes the box without a word from the person (the layout or the file changed under
    /// it): its text is kept (see [`Self::keep_draft`]), and the keyboard, if it was in the
    /// box, goes to the diff on the next frame.
    pub(super) fn put_box_away(&mut self, cx: &mut Context<Self>) {
        self.keep_draft(cx);
        self.refocus_from = self
            .composer
            .as_ref()
            .map(|composer| composer.input.read(cx).focus_handle(cx));
        self.close_box(cx);
    }

    fn close_box(&mut self, cx: &mut Context<Self>) {
        if self.composer.take().is_some() {
            self.rebuild(cx);
            cx.notify();
        }
    }

    /// Saves the box's comment (an empty one does not save, and the box stays); with
    /// `send`, then sends every comment of the folder.
    pub fn save_comment(&mut self, send: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(review), Some(composer)) = (&self.review, &self.composer) else {
            return;
        };
        let text = composer.input.read(cx).value().to_string();
        if text.trim().is_empty() {
            if send && !review.store.read(cx).is_empty() {
                self.close_box(cx);
                self.send_comments(cx);
            }
            return;
        }
        let key = composer.key.clone();
        let quoted = composer.quoted.clone();
        let editing = composer.editing;
        review.store.update(cx, |store, cx| match editing {
            Some(id) if store.get(id).is_some() => store.edit(id, &text, cx),
            // A new comment, or an edit of one that went meanwhile (sent or discarded from
            // another diff of the folder): what was typed is not lost.
            _ => {
                store.add_at(&key, quoted, &text, cx);
            }
        });
        self.close_box(cx);
        // A box whose lines are gone from the texts now (the agent rewrote them while it was
        // open) saves where it was: its card says so at once.
        self.follow_comments(cx);
        window.focus(&self.focus_handle, cx);
        if send {
            self.send_comments(cx);
        }
    }

    /// Deletes a saved comment (its card's ×).
    pub fn delete_comment(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(review) = &self.review {
            review.store.update(cx, |store, cx| store.remove(id, cx));
        }
    }

    /// Gives the folder's comments to the chat (the host does it), if there are any.
    pub fn send_comments(&mut self, cx: &mut Context<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        let store = review.store.read(cx);
        if store.is_empty() {
            return;
        }
        let folder = store.folder().to_path_buf();
        cx.emit(DiffEvent::SendComments { folder });
    }

    /// Discard: asks once in the bar, then clears the folder's comments.
    pub fn discard_comments(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = &self.review {
            review.store.update(cx, |store, cx| {
                if !store.is_empty() {
                    store.ask_discard(true, cx)
                }
            });
        }
    }

    /// "Review: Comment on Line": the box on the current change's first added line, or its
    /// first removed line when it only removes. Side by side takes no comments: the diff goes
    /// inline first, as its toolbar's switch does.
    pub fn comment_on_current_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_by_side && self.review.is_some() && !self.unsaved {
            self.set_side_by_side(false, cx);
        }
        if !self.comments_shown() {
            return;
        }
        let Some(hunk) = self
            .current_hunk
            .or(self.model.hunks().is_empty().then_some(0))
        else {
            return;
        };
        let first = |kind: LineKind| {
            self.inline_rows.iter().position(|row| {
                matches!(row, InlineRow::Line(line) if line.hunk == Some(hunk) && line.kind == kind)
            })
        };
        // The agent's new text first (the owner, 2026-12-12); a change that only removes
        // lines has its first removed one.
        let row = first(LineKind::Added).or_else(|| first(LineKind::Deleted));
        if let Some(row) = row {
            self.open_comment_box(row, row, window, cx);
        }
    }

    /// The diff was made again: the comments it shows on its file look for their lines, and
    /// so does the open box. Not while the new side is unsaved text (see
    /// [`Self::set_unsaved`]): the comments' lines are the saved file's.
    pub(super) fn follow_comments(&mut self, cx: &mut Context<Self>) {
        if self.unsaved {
            return;
        }
        let Some(review) = &self.review else {
            return;
        };
        let model = &self.model;
        let path = review.path.clone();
        let base = self.review_base.as_ref();
        review.store.update(cx, |store, cx| {
            store.follow(&path, base, model.new_lines(), model.old_lines(), cx);
        });
        // The findings on the file look for their lines in the working tree too.
        review.findings.update(cx, |store, cx| {
            store.follow(&path, model.new_lines(), cx);
        });
        let Some(composer) = &mut self.composer else {
            return;
        };
        let moved_to = match composer.editing {
            // The comment it edits has moved with the rest.
            Some(id) => review
                .store
                .read(cx)
                .get(id)
                .map(|comment| (comment.first, comment.last)),
            None => {
                let lines = match composer.key.side {
                    Side::New => self.model.new_lines(),
                    Side::Old => self.model.old_lines(),
                };
                find_lines(&composer.quoted, composer.key.first, lines)
                    .map(|first| (first, first + (composer.key.last - composer.key.first)))
            }
        };
        if let Some((first, last)) = moved_to {
            composer.key.first = first;
            composer.key.last = last;
        }
    }

    /// The folds to open so every comment's line, and the box's, shows.
    pub(super) fn folds_with_comments(&self, cx: &App) -> Vec<usize> {
        let Some(review) = &self.review else {
            return Vec::new();
        };
        let mut lines: Vec<(Side, u32)> = review
            .store
            .read(cx)
            .in_diff(&review.path, self.review_base.as_ref())
            .map(|comment| (comment.side, comment.last))
            .collect();
        if let Some(composer) = &self.composer {
            lines.push((composer.key.side, composer.key.last));
        }
        lines.extend(
            review
                .findings
                .read(cx)
                .open_in(&review.path)
                .map(|finding| (Side::New, finding.row)),
        );
        lines
            .into_iter()
            .filter_map(|(side, row)| self.model.fold_containing(side == Side::Old, row))
            .collect()
    }

    /// The inline row a comment's card sits under: its last line's, or the nearest shown
    /// line above it when that line is gone.
    fn anchor_of(&self, side: Side, last: u32) -> Option<usize> {
        self.row_index.at_or_above(side, last)
    }

    /// The comment column at the start of a line row: the "+" while the pointer is on the
    /// row, and a mark on the rows a box or a drag is for. `tint` is the line's own (added,
    /// removed), so the column does not cut it.
    pub(super) fn comment_column(
        &self,
        ix: usize,
        tint: Option<Hsla>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        // The rows a pick or the box takes, as the comment will: a removed row between
        // two lines of the working tree is not one of them.
        let picked = self
            .picking
            .is_some_and(|(anchor, end)| self.pick_takes(anchor, end, ix));
        let in_box = self.composer.as_ref().is_some_and(|composer| {
            let key = &composer.key;
            matches!(self.inline_rows.get(ix), Some(InlineRow::Line(line))
                if match key.side {
                    Side::New => line.new_row,
                    Side::Old if line.kind == LineKind::Deleted => line.old_row,
                    Side::Old => None,
                }
                .is_some_and(|row| (key.first..=key.last).contains(&row)))
        });
        let tip = SharedString::from(tr!(locale, "Comment on this line"));
        // The row's height comes from its line, so the column stretches to it: a percent
        // height of a row with no height of its own is no height to taffy 0.16, which
        // left the "+" at the row's top.
        let column = div()
            .flex_none()
            .w(px(16.))
            .self_stretch()
            .flex()
            .items_center()
            .justify_center()
            .when_some(tint, |this, tint| this.bg(tint))
            .when(picked || in_box, |this| this.bg(t.accent.soft));
        if self.hovered != Some(ix) && !picked {
            return column.into_any_element();
        }
        column
            .child(
                div()
                    .id(("diff-comment-plus", ix))
                    .debug_selector(move || format!("diff-comment-plus-{ix}"))
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .bg(t.accent.fill)
                    .cursor_pointer()
                    .child(icon(IconName::Plus, px(11.), t.accent.on_fill))
                    .tip(move |_, _| glint_ui::tooltip(tip.clone()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.press_plus(ix, event.modifiers.shift, window, cx);
                        }),
                    ),
            )
            .into_any_element()
    }

    /// A press on a row's "+": with Shift and a box open, the box takes the lines from its
    /// first to this one; otherwise a pick starts here (a drag makes it a range).
    fn press_plus(&mut self, ix: usize, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        if shift
            && let Some(composer) = &self.composer
            && let Some(first) = self.row_index(composer.key.side, composer.key.first)
        {
            let editing = composer.editing.is_some();
            if !editing {
                // The range's text so far goes with it.
                let text = composer.input.read(cx).value().to_string();
                self.composer = None;
                self.open_comment_box(first, ix, window, cx);
                if let Some(composer) = &self.composer
                    && !text.is_empty()
                {
                    composer.input.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        input.insert(text, window, cx);
                    });
                }
                return;
            }
        }
        self.picking = Some((ix, ix));
        cx.notify();
    }

    /// The pointer came onto inline row `ix` (its "+" shows) or left it. The rows call it;
    /// a screenshot shows a "+" with it, where there is no pointer.
    pub fn hover_row(&mut self, ix: usize, hovered: bool, cx: &mut Context<Self>) {
        let now = if hovered {
            Some(ix)
        } else if self.hovered == Some(ix) {
            None
        } else {
            self.hovered
        };
        if now != self.hovered {
            self.hovered = now;
            cx.notify();
        }
    }

    /// The pointer moved over row `ix`: while a pick is dragged, the pick reaches it.
    pub(super) fn pointer_over_row(
        &mut self,
        ix: usize,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let mut dirty = false;
        if let Some((from, to)) = self.picking
            && event.pressed_button == Some(MouseButton::Left)
            && to != ix
        {
            self.picking = Some((from, ix));
            dirty = true;
        }
        if self.hovered != Some(ix) {
            self.hovered = Some(ix);
            dirty = true;
        }
        if dirty {
            cx.notify();
        }
    }

    /// The button went up: a pick opens its box.
    pub(super) fn finish_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((from, to)) = self.picking.take() {
            self.open_comment_box(from, to, window, cx);
        }
    }

    /// The cards of the comments whose last line is row `ix`, and the box if it is there.
    pub(super) fn under_row(&mut self, ix: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(review) = &self.review else {
            return Vec::new();
        };
        let editing = self.composer.as_ref().and_then(|c| c.editing);
        let comments: Vec<LineComment> = review
            .store
            .read(cx)
            .in_diff(&review.path, self.review_base.as_ref())
            .filter(|c| Some(c.id) != editing && self.anchor_of(c.side, c.last) == Some(ix))
            .cloned()
            .collect();
        let mut out: Vec<AnyElement> = comments
            .iter()
            .map(|comment| self.render_card(comment, cx))
            .collect();
        if let Some(composer) = &self.composer
            && self.anchor_of(composer.key.side, composer.key.last) == Some(ix)
        {
            out.push(self.render_box(cx));
        }
        for (agent, finding) in self.findings_under(ix, cx) {
            out.push(self.render_finding(&agent, &finding, cx));
        }
        out
    }

    /// The open findings of the diff's file whose card sits under inline row `ix`, with the
    /// agent that found each, by line and then as their blocks list them.
    fn findings_under(&self, ix: usize, cx: &App) -> Vec<(String, Finding)> {
        let Some(review) = &self.review else {
            return Vec::new();
        };
        let mut under: Vec<(String, Finding)> = review
            .findings
            .read(cx)
            .reviews()
            .iter()
            .flat_map(|found| {
                found
                    .findings
                    .iter()
                    .map(move |finding| (found.agent.clone(), finding))
            })
            .filter(|(_, finding)| {
                finding.state == FindingState::Open
                    && finding.path == review.path
                    && self.anchor_of(Side::New, finding.row) == Some(ix)
            })
            .map(|(agent, finding)| (agent, finding.clone()))
            .collect();
        under.sort_by_key(|(_, finding)| (finding.row, finding.id));
        under
    }

    /// The open findings of the diff's file, by line: what ⌥F8 goes round.
    fn open_findings(&self, cx: &App) -> Vec<Finding> {
        let Some(review) = &self.review else {
            return Vec::new();
        };
        let mut open: Vec<Finding> = review
            .findings
            .read(cx)
            .open_in(&review.path)
            .cloned()
            .collect();
        open.sort_by_key(|finding| (finding.row, finding.id));
        open
    }

    /// The inline row the open finding `id` sits under, while the diff draws it.
    pub fn finding_row(&self, id: u64, cx: &App) -> Option<usize> {
        if !self.comments_shown() {
            return None;
        }
        let finding = self
            .open_findings(cx)
            .into_iter()
            .find(|finding| finding.id == id)?;
        self.anchor_of(Side::New, finding.row)
    }

    /// The finding ⌥F8 last went to.
    pub fn current_finding(&self) -> Option<u64> {
        self.current_finding
    }

    /// Goes to the next open finding of the file (`forward`) or the one before, round from
    /// the last to the first, and shows it. `false`: the file has none.
    pub fn go_to_finding(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let open = self.open_findings(cx);
        if open.is_empty() {
            return false;
        }
        let at = self
            .current_finding
            .and_then(|id| open.iter().position(|finding| finding.id == id));
        let next = match (at, forward) {
            (Some(at), true) => (at + 1) % open.len(),
            (Some(at), false) => (at + open.len() - 1) % open.len(),
            (None, true) => 0,
            (None, false) => open.len() - 1,
        };
        self.show_finding(open[next].id, cx)
    }

    /// Scrolls to the open finding `id` of the file and makes it the current one. `false`:
    /// the diff does not show it. Side by side draws no cards: the diff goes inline first,
    /// as for "Review: Comment on Line".
    pub fn show_finding(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(finding) = self
            .open_findings(cx)
            .into_iter()
            .find(|finding| finding.id == id)
        else {
            return false;
        };
        if self.side_by_side && !self.unsaved {
            self.set_side_by_side(false, cx);
        }
        self.current_finding = Some(id);
        if self.comments_shown()
            && let Some(ix) = self.anchor_of(Side::New, finding.row)
        {
            self.list.scroll_to_reveal_item(ix);
        }
        cx.notify();
        true
    }

    /// A finding card's Fix: the host gives the finding to a chat.
    pub fn fix_finding(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        let folder = review.findings.read(cx).folder().to_path_buf();
        cx.emit(DiffEvent::FixFindings {
            folder,
            ids: vec![id],
        });
    }

    /// A finding card's Dismiss: it leaves the diffs, and its chat's card says so.
    pub fn dismiss_finding(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(review) = &self.review {
            review.findings.update(cx, |store, cx| {
                store.mark(&[id], FindingState::Dismissed, cx)
            });
        }
    }

    /// Find Issues in the diff's bar (the Git tool's diff): the host asks a chat about the
    /// folder's changes.
    pub fn find_issues(&mut self, cx: &mut Context<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        if review.findings.read(cx).is_asking() {
            return;
        }
        let folder = review.findings.read(cx).folder().to_path_buf();
        cx.emit(DiffEvent::FindIssues { folder });
    }

    /// What the diff's Find Issues says, and whether it is dimmed while a chat finds issues
    /// in the folder; `None` where the diff has no such button (its new side is not the
    /// working tree, or a Changes tab has its own).
    pub fn find_issues_button(&self, cx: &App) -> Option<(String, bool)> {
        if !self.comment_bar {
            return None;
        }
        let review = self.review.as_ref()?;
        let locale = glint_ui::locale(cx);
        Some(if review.findings.read(cx).is_asking() {
            (tr!(locale, "Finding issues…").to_string(), true)
        } else {
            (tr!(locale, "Find Issues").to_string(), false)
        })
    }

    /// A finding's card under its line: the agent's mark, the severity, the title in bold,
    /// the detail, Fix and Dismiss; "This line changed" when its line's text is gone.
    fn render_finding(&self, agent: &str, finding: &Finding, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let id = finding.id;
        let mark = glint_tools::agents::find(agent, cx)
            .map(|agent| glint_tools::agents::mark(agent, px(14.), cx));
        let current = self.current_finding == Some(id);
        glint_ui::Card::new(("diff-finding", id))
            .debug_selector(move || format!("diff-finding-{id}"))
            .w_auto()
            .mx(px(10.))
            .my(px(4.))
            .when(current, |card| {
                card.border_color(t.accent.primary.opacity(0.6))
            })
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .line_height(px(18.))
            .whitespace_normal()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(div().flex_none().pt(px(2.)).children(mark))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(t.font.ui_size_xs)
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .text_color(finding.severity.color(&t))
                                            .child(finding.severity.label(locale)),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(t.text.primary)
                                            .child(findings::with_code(&finding.title, cx)),
                                    ),
                            )
                            .when(!finding.detail.is_empty(), |this| {
                                this.child(
                                    div()
                                        .text_color(t.text.secondary)
                                        .child(findings::with_code(&finding.detail, cx)),
                                )
                            })
                            .when(finding.changed, |this| {
                                this.child(
                                    div()
                                        .debug_selector(move || {
                                            format!("diff-finding-changed-{id}")
                                        })
                                        .text_size(t.font.ui_size_sm)
                                        .text_color(t.text.faint)
                                        .child(tr!(locale, "This line changed")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .debug_selector(move || format!("diff-finding-fix-{id}"))
                                    .child(
                                        Button::new(("diff-finding-fix", id))
                                            .ghost()
                                            .xsmall()
                                            .label(tr!(locale, "Fix"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.fix_finding(id, cx)
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .debug_selector(move || format!("diff-finding-dismiss-{id}"))
                                    .child(
                                        Button::new(("diff-finding-dismiss", id))
                                            .ghost()
                                            .xsmall()
                                            .label(tr!(locale, "Dismiss"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dismiss_finding(id, cx)
                                            })),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// What a card says over its text: "Lines 12–14" for a range, nothing for one line.
    pub fn card_lines(&self, id: u64, cx: &App) -> Option<String> {
        let review = self.review.as_ref()?;
        let comment = review.store.read(cx).get(id)?;
        lines_label(comment.first, comment.last, cx)
    }

    fn render_card(&self, comment: &LineComment, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let id = comment.id;
        let hovered = self.hovered_card == Some(id);
        let lines = lines_label(comment.first, comment.last, cx);
        glint_ui::Card::new(("diff-comment-card", id))
            .debug_selector(move || format!("diff-comment-card-{id}"))
            .w_auto()
            .mx(px(10.))
            .my(px(4.))
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .line_height(px(18.))
            .whitespace_normal()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let now = if *hovered {
                    Some(id)
                } else if this.hovered_card == Some(id) {
                    None
                } else {
                    this.hovered_card
                };
                if now != this.hovered_card {
                    this.hovered_card = now;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .when_some(lines, |this, lines| {
                                this.child(
                                    div()
                                        .debug_selector(move || format!("diff-comment-lines-{id}"))
                                        .text_size(t.font.ui_size_sm)
                                        .text_color(t.text.faint)
                                        .child(lines),
                                )
                            })
                            .child(
                                div()
                                    .text_color(t.text.primary)
                                    .child(SharedString::from(comment.text.clone())),
                            )
                            .when(comment.changed, |this| {
                                this.child(
                                    div()
                                        .debug_selector(move || {
                                            format!("diff-comment-changed-{id}")
                                        })
                                        .text_size(t.font.ui_size_sm)
                                        .text_color(t.text.faint)
                                        .child(tr!(locale, "This line changed")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .gap(px(2.))
                            // Laid out always, shown on hover: the card keeps its
                            // height.
                            .when(!hovered, |this| this.invisible())
                            .child(
                                div()
                                    .debug_selector(move || format!("diff-comment-edit-{id}"))
                                    .child(
                                        IconButton::new(
                                            ("diff-comment-edit", saturate::<usize>(id)),
                                            IconName::Pencil,
                                        )
                                        .size(glint_ui::IconButtonSize::Small)
                                        .tooltip(tr!(locale, "Edit", in "comment"))
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.edit_comment(id, window, cx)
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .debug_selector(move || format!("diff-comment-delete-{id}"))
                                    .child(
                                        IconButton::new(
                                            ("diff-comment-delete", saturate::<usize>(id)),
                                            IconName::X,
                                        )
                                        .size(glint_ui::IconButtonSize::Small)
                                        .tooltip(tr!(locale, "Delete"))
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.delete_comment(id, cx)
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let Some(composer) = &self.composer else {
            return div().into_any_element();
        };
        let empty = composer.input.read(cx).value().trim().is_empty();
        let range = lines_label(composer.key.first, composer.key.last, cx);
        glint_ui::Card::new("diff-comment-box")
            .debug_selector(|| "diff-comment-box".into())
            .w_auto()
            .mx(px(10.))
            .my(px(6.))
            .gap(px(6.))
            .border_color(t.accent.primary.opacity(0.6))
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .whitespace_normal()
            // Esc closes the box before the field sees it.
            .capture_action(cx.listener(|this, _: &kit_input::Escape, window, cx| {
                cx.stop_propagation();
                this.cancel_comment(window, cx);
            }))
            .when_some(range, |this, range| {
                this.child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(range),
                )
            })
            .child(InputGroupTextarea::new(&composer.input))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        div().debug_selector(|| "diff-comment-cancel".into()).child(
                            Button::new("diff-comment-cancel")
                                .ghost()
                                .xsmall()
                                .label(tr!(locale, "Cancel"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_comment(window, cx)
                                })),
                        ),
                    )
                    .child(
                        div().debug_selector(|| "diff-comment-save".into()).child(
                            Button::new("diff-comment-save")
                                .primary()
                                .xsmall()
                                .label(tr!(locale, "Comment"))
                                .disabled(empty)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_comment(false, window, cx)
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// The bar above the rows, when the diff draws its own.
    pub(super) fn render_comment_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.comment_bar_text(cx)?;
        let store = self.review.as_ref()?.store.clone();
        let this = cx.entity().downgrade();
        Some(bar.render(
            &store,
            move |_, cx| {
                this.update(cx, |this, cx| this.send_comments(cx)).ok();
            },
            cx,
        ))
    }
}
