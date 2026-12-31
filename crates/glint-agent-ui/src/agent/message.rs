//! The person's messages in the chat: a bubble at the right whose text can be selected,
//! and which folds when it is long, as in the Claude app, so a pasted log does not fill
//! the whole panel. Past
//! [`MESSAGE_LINES`] lines a bubble shows only those, fading out into the bubble, with
//! Show more under them; Show more shows all of it and becomes Show less. The choice is
//! kept for the chat's life.
//!
//! Whether a message is long goes by its text as laid out at the bubble's width, not by
//! its length: the same message in a chat wide enough for it fits and shows no button.
//! The text system wraps it at the width the conversation was drawn at last, in this
//! window (kept when another chat is opened in it), or else in any chat, where a new one
//! opens: in the usual case its first frame has the fold and the button it needs. Before
//! any width is known, a message of more lines than the fold shows is folded by its lines;
//! one of fewer is cut at the fold, with no button, until its height as laid out says
//! more. A conversation drawn at another width draws its messages again.
//!
//! The text is a text view, as a reply's is, so the window's selection takes a message and
//! the replies around it in the order they are in, and selects in it as in a reply: a drag
//! by character, a double-click by word. A message drawn whole is a code block styled as
//! plain text, so nothing in it is read as Markdown (one that fits with a carriage return
//! in it is drawn as folded text is: see [`Shape::Paragraph`]). A folded one is a
//! paragraph of the text in sight, written so that it shows and copies as sent and wraps as
//! the code block does (see [`as_paragraph`]), ended by an object with nothing drawn that
//! stands for the rest ([`REST`]): a selection that goes past the last character in sight
//! takes the object, and copies the rest with it, with nothing between the two. So a
//! selection that leaves a folded message copies it to its end, and once the message is
//! wrapped nothing of it but the twelve rows in sight is laid out for a selection to stop
//! in (see [`Cut`]). (Before then the text in sight is the lines that fit, and one of them
//! may wrap past the fold.) A folded message is as wide as all of it, so opening it does
//! not widen the bubble.
//!
//! A text view that can be selected costs more to draw the more rows and lines it has, and
//! far more with a selection in it (gpui-base 0.10 measures each row from its line's
//! start, and a selection goes over every line for every row): a step of a drag took
//! 0.14 s in a log of 1000 short lines, 0.33 s in one line of 20 KB, and a message of
//! 20 000 lines hung. A message drawn whole that costs a selection more than
//! [`SELECTION_BUDGET`] is drawn as it is, but cannot be selected: a limit, rather than a
//! change to gpui-base. Folded, it can, and copies all of it, as only its rows in sight are
//! laid out.
//!
//! A text view reads more than 4 KB of source in the background and shows what it had
//! until then: a message opened whole may well be that long, and so may the text in sight
//! of a folded one in a wide chat (escaped punctuation doubles JSON). Until it has read the
//! source it was given, the text stands in for it, plainly, as it will be shown; the button
//! and the fold do not wait, as they go by the wrapped rows, not by what the text view
//! shows.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use glint_agent::thread::EntryId;
use glint_kit::bubble::{Bubble, BubbleAlign, BubbleContent, BubbleVariant};
use glint_theme::Theme;
use gpui_kit::base::text::TextViewState;
use gpui_kit::base::{
    ElementExt as _, InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode,
    MarkdownParseContext, MarkdownPlugin, TextViewStyle, markdown_ast as mdast,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity, EntityId, HighlightStyle,
    Hsla, IndentAdjustment, InteractiveElement, IntoElement, LineFragment, ParentElement, Pixels,
    SharedString, StyleRefinement, Styled, Window, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px, rems, transparent_black,
};

use super::AgentView;

/// How many lines of its text a folded message shows.
pub(super) const MESSAGE_LINES: usize = 12;

/// How many of those lines the fade at the bottom of a folded message runs over.
const FADE_LINES: f32 = 3.;

/// The space at each side of a row of the conversation.
pub(super) const ROW_INSET: f32 = 14.;

/// How much of a row a bubble may take, at most: the kit's `Bubble` has it so.
pub(super) const BUBBLE_SHARE: f32 = 0.8;

/// The kit's padding at each side of a bubble's text (`px_3`), and its border.
const BUBBLE_PADDING: f32 = 10.5;
const BUBBLE_BORDER: f32 = 1.;

/// The name of the object that stands for the rest of a folded message, and of the image
/// that marks its place in the source (the message's own punctuation is escaped, so it
/// cannot write this).
const REST: &str = "glint-message-rest";

/// The names of the objects in a folded message's text that stand for a carriage return,
/// which no paragraph keeps ([`CR`]), and for a line break after an object ([`LF`]): a copy
/// leaves out a line break right after an object (gpui-base 0.10), so the object that
/// starts the row under it copies as the break. A drag to the end of a Windows line then
/// takes its return and not its break, as a drag to the end of any line does.
const CR: &str = "glint-message-cr";
const LF: &str = "glint-message-lf";

/// How much a selection in a message drawn whole may cost, at most, for it to be
/// selectable: its rows as wrapped times its lines, and for each row half the length of
/// its line in bytes (see the module's notes). Each costs a step of a drag about 0.14 µs
/// in a test build, and a frame with the selection about half that: at the limit, some 225
/// lines of a log, one line of some 3 KB or 26 paragraphs of 600 characters in a 900 px
/// chat, a step took 8 to 9 ms and a frame 4 to 5 ms.
const SELECTION_BUDGET: usize = 60_000;

thread_local! {
    /// How wide a conversation was drawn last, in any chat: a chat in a new tab or window
    /// opens where the last one was.
    static LAST_WIDTH: Cell<Option<Pixels>> = const { Cell::new(None) };
}

/// What one window keeps of the person's messages: each is laid out at that window's
/// width, so a chat drawn in two windows draws each message twice, each to its window.
#[derive(Default)]
pub(super) struct MessageCache {
    /// How wide the conversation was drawn last; `None` before it has been.
    width: Option<Pixels>,
    /// The interface's font the messages were wrapped in, and what draws the letters it
    /// lacks: a setting changes them.
    font: (SharedString, Vec<SharedString>),
    /// How each message wraps at that width, by entry.
    wrapped: HashMap<EntryId, Wrapped>,
    /// How tall a message drawn whole was laid out at that width, by entry.
    heights: HashMap<EntryId, Pixels>,
    /// The text view of each message, and the shape it was given.
    views: HashMap<EntryId, MessageView>,
}

impl MessageCache {
    /// Forgets the messages of the thread the chat showed: another thread's entries may
    /// have the same ids. The width stays: the window has not changed.
    pub(super) fn forget_messages(&mut self) {
        self.wrapped.clear();
        self.heights.clear();
        self.views.clear();
    }

    /// Forgets what was measured in another font than `family`, or with other `fallbacks`.
    fn keep_font(&mut self, family: &SharedString, fallbacks: &[SharedString]) {
        if self.font.0 != *family || self.font.1 != fallbacks {
            self.font = (family.clone(), fallbacks.to_vec());
            self.wrapped.clear();
            self.heights.clear();
        }
    }

    /// The message whose text has the keyboard in `window` (its text was clicked or selected): what
    /// the chat's message commands act on.
    pub(super) fn focused(&self, window: &Window, cx: &App) -> Option<EntryId> {
        self.views
            .iter()
            .find(|(_, kept)| kept.view.read(cx).focus_handle().is_focused(window))
            .map(|(id, _)| *id)
    }
}

/// One window's cache of the person's messages (see [`MessageCache`]).
pub(super) type Messages = Rc<RefCell<MessageCache>>;

/// The text view a window draws the person's message `id` with, once it has been drawn.
pub(super) fn view_of(messages: &Messages, id: EntryId) -> Option<Entity<TextViewState>> {
    messages
        .borrow()
        .views
        .get(&id)
        .map(|kept| kept.view.clone())
}

/// A message's text view, and what its source was made for.
struct MessageView {
    view: Entity<TextViewState>,
    shape: Shape,
    /// The folded message's rest (empty for one drawn whole).
    rest: Arc<str>,
    /// The source the text view was given.
    source: SharedString,
}

/// Where a folded message is cut, after the twelve rows it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cut {
    /// Where the text in sight ends and the rest begins: before the blanks the last row in
    /// sight ends with, and before the line break that ends it.
    at: usize,
    /// How wide the object that stands for the rest is: as wide as those blanks, so the
    /// row keeps the words it had with them, and a pixel without. A row with no room left
    /// for it gives its last character to the rest: the object would wrap under the fold.
    rest: Pixels,
}

/// How a message wraps at a width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Wrapped {
    /// How many rows it takes.
    rows: usize,
    /// Where it is cut when folded; `None` when it fits.
    cut: Option<Cut>,
    /// How wide all of it is laid out: its longest line, or the bubble's text when a line
    /// wraps. A folded message is that wide too, so opening it does not widen the bubble.
    width: Pixels,
    /// What a selection in all of it costs (see [`SELECTION_BUDGET`]).
    selection_cost: usize,
}

/// The line of a message's text: the chat's text size with the leading GPUI gives text by
/// default (1.618), rounded to a whole pixel — 19 px at the theme's 12 px. It is set on the
/// text rather than inherited: GPUI snaps an inherited line to device pixels (19.5 px on a
/// Retina screen), and a whole pixel puts the fold's cut between two lines on every screen.
pub(super) fn line_height(t: &glint_theme::Theme) -> Pixels {
    (t.font.ui_size * 1.618).round()
}

/// Whether text laid out `height` tall is taller than the fold (half a pixel of slack for
/// the layout's rounding).
fn taller(height: Pixels, fold: Pixels) -> bool {
    height > fold + px(0.5)
}

/// How wide a bubble's text may be in a conversation `chat_width` wide: the row, less its
/// insets, at the bubble's share, less the bubble's padding and border.
fn text_width(chat_width: Pixels) -> Pixels {
    (chat_width - px(2. * ROW_INSET)) * BUBBLE_SHARE - px(2. * (BUBBLE_PADDING + BUBBLE_BORDER))
}

/// How `text` wraps in a bubble of a conversation `chat_width` wide, as the text system
/// wraps it (a continued line starts at the left edge, as it is drawn), folded: a carriage
/// return is an object a pixel wide, and so is the line break after one (see
/// [`as_paragraph`]).
fn wrap(text: &str, chat_width: Pixels, t: &glint_theme::Theme, cx: &App) -> Option<Wrapped> {
    let width = text_width(chat_width);
    if width <= px(0.) {
        return None;
    }
    let font = gpui_kit::font(t.font.ui_family.clone());
    let text_system = cx.text_system();
    let font_id = text_system.resolve_font(&font);
    let mut wrapper = text_system.line_wrapper(font, t.font.ui_size);
    let mut char_widths = HashMap::new();
    // How wide `part` is: as the code block draws it, or with its returns folded.
    let mut measure = |part: &str, folded: bool| {
        part.chars()
            .map(|c| match c {
                '\r' if folded => OBJECT_SIZE,
                c => *char_widths
                    .entry(c)
                    .or_insert_with(|| text_system.layout_width(font_id, t.font.ui_size, c)),
            })
            .fold(px(0.), |sum, w| sum + w)
    };
    let mut rows = 0;
    let mut lines = 0;
    // The sum of each line's rows times its length.
    let mut weighted = 0usize;
    // Where the last row in sight starts, whether it starts with the object of a line
    // break, and where the row after it does.
    let mut last_row = (0, false);
    let mut fold = None;
    let mut widest = px(0.);
    let mut start = 0;
    // Whether the line starts with the object of a line break: what came before it ends
    // with an object.
    let mut after_object = false;
    let mut fragments = Vec::new();
    for line in text.split('\n') {
        let lf = after_object;
        if rows == MESSAGE_LINES - 1 {
            last_row = (start, lf);
        }
        if rows == MESSAGE_LINES && fold.is_none() {
            // The row after the fold starts a line: the break before it is the rest's.
            fold = Some(start - 1);
        }
        // The objects go to the wrapper as elements, each one byte long, as a return is.
        fragments.clear();
        if lf {
            fragments.push(LineFragment::element(OBJECT_SIZE, 1));
        }
        for (ix, piece) in line.split('\r').enumerate() {
            if ix > 0 {
                fragments.push(LineFragment::element(OBJECT_SIZE, 1));
            }
            if !piece.is_empty() {
                fragments.push(LineFragment::text(piece));
            }
        }
        let first = rows;
        rows += 1;
        for boundary in wrapper.wrap_line(&fragments, width, IndentAdjustment::NoIndent) {
            let at = start + boundary.ix.saturating_sub(usize::from(lf));
            if rows == MESSAGE_LINES - 1 {
                last_row = (at, false);
            }
            if rows == MESSAGE_LINES && fold.is_none() {
                fold = Some(at);
            }
            rows += 1;
        }
        if rows > first + 1 {
            widest = width;
        } else if widest < width {
            widest = widest.max(measure(line, false).min(width));
        }
        lines += 1;
        weighted = weighted.saturating_add((rows - first).saturating_mul(line.len()));
        if !line.is_empty() {
            after_object = line.ends_with('\r');
        }
        start += line.len() + 1;
    }
    let cut = fold.map(|fold| {
        let (last_row, lf) = last_row;
        let row = &text[last_row..fold];
        let mut end = row.trim_end_matches([' ', '\t']).len();
        let rest = measure(&row[end..], true).max(OBJECT_SIZE);
        let mut room = width - measure(&row[..end], true);
        if lf {
            room -= OBJECT_SIZE;
        }
        while room < rest
            && let Some(last) = row[..end].chars().next_back()
        {
            end -= last.len_utf8();
            room += measure(&row[end..end + last.len_utf8()], true);
        }
        Cut {
            at: last_row + end,
            rest,
        }
    });
    Some(Wrapped {
        rows,
        cut,
        width: widest,
        selection_cost: rows.saturating_mul(lines).saturating_add(weighted / 2),
    })
}

/// Where the fold cuts `text` before it is known how it wraps: after the lines that fit,
/// a line a row, the least each takes.
fn fold_by_lines(text: &str) -> Option<usize> {
    text.match_indices('\n')
        .nth(MESSAGE_LINES - 1)
        .map(|(at, _)| at)
}

/// `text` as a Markdown code block, which shows it exactly as written: its fence is longer
/// than any run of backticks in it.
fn fenced(text: &str) -> String {
    let longest = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{text}\n{fence}")
}

/// `text` as the text of a Markdown paragraph that shows it exactly as written and wraps
/// as plain text does: ASCII punctuation escaped, so nothing in it is read as Markdown; a
/// line break a hard break; and every run of spaces and tabs that a paragraph would drop
/// or fold to one space (at a line's start or end, two or more, a tab) an inline code span,
/// which a text view draws with all its spaces, styled as plain text (see
/// [`message_style`]). A carriage return, which no paragraph keeps, is an object that copies
/// as one, and a line break after it is followed by one that copies as the break (see
/// [`LF`]).
fn as_paragraph(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    // Whether what was written last is an object.
    let mut after_object = false;
    for (ix, line) in text.split('\n').enumerate() {
        if ix > 0 {
            out.push_str("\\\n");
            if after_object {
                out.push_str(&format!("![]({LF})"));
            }
        }
        let mut rest = line;
        let mut at_start = true;
        while let Some(c) = rest.chars().next() {
            let blanks = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            if blanks > 0 {
                let run = &rest[..blanks];
                rest = &rest[blanks..];
                if run == " " && !at_start && !rest.is_empty() {
                    out.push(' ');
                } else {
                    // A span strips a space from each end of text that starts and ends
                    // with one and is not all spaces: one added at each end is what it
                    // strips.
                    let pad = run.starts_with(' ') && run.ends_with(' ') && run.contains('\t');
                    let pad = if pad { " " } else { "" };
                    out.push_str(&format!("`{pad}{run}{pad}`"));
                }
                after_object = false;
            } else {
                match c {
                    '\r' => out.push_str(&format!("![]({CR})")),
                    c if c.is_ascii_punctuation() => {
                        out.push('\\');
                        out.push(c);
                    }
                    c => out.push(c),
                }
                after_object = c == '\r';
                rest = &rest[c.len_utf8()..];
            }
            at_start = false;
        }
    }
    out
}

/// How a message is drawn.
#[derive(Clone, Debug, PartialEq)]
enum Shape {
    /// All of it, as one code block (cut by the bubble while it is folded and not known
    /// to be long).
    Whole,
    /// All of it, as the paragraph a folded message is: a message with a carriage return in
    /// it that fits. It fits as [`wrap`] lays it out, with its returns as objects; the code
    /// block draws a return as a character, and could take a row more.
    Paragraph,
    /// Folded: the text in sight, then the object standing for the rest.
    Folded(Cut),
}

impl Shape {
    /// The text view's source, and the rest of the message.
    fn source(&self, text: &str) -> (String, Arc<str>) {
        match *self {
            Shape::Whole => (fenced(text), Arc::from("")),
            Shape::Paragraph => (as_paragraph(text), Arc::from("")),
            Shape::Folded(cut) => (
                format!("{}![]({REST})", as_paragraph(&text[..cut.at])),
                Arc::from(&text[cut.at..]),
            ),
        }
    }

    /// The text it shows.
    fn shown<'a>(&self, text: &'a str) -> &'a str {
        match *self {
            Shape::Whole | Shape::Paragraph => text,
            Shape::Folded(cut) => &text[..cut.at],
        }
    }
}

/// An object in a folded message's text that copies as `text`: the rest of the message,
/// at the end of the text in sight ([`REST`]), a carriage return ([`CR`]) or a line break
/// ([`LF`]). Nothing of it is drawn, and a selection takes it whole.
struct Literal {
    name: &'static str,
    text: Arc<str>,
    width: Pixels,
}

impl MarkdownPlugin for Literal {
    fn name(&self) -> &str {
        self.name
    }

    fn parse(&self, node: &mdast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        match node {
            mdast::Node::Image(image) if image.url == self.name => {
                Some(MarkdownNode::new(self.name, ()).text(self.text.to_string()))
            }
            _ => None,
        }
    }

    fn render(&self, _: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().w(self.width).h(OBJECT_SIZE)
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        // The text view takes an object of no size for one it could not measure, and
        // draws its text instead: all of the rest, on the row after.
        Some(InlineElement::new(self.render(node, window, cx)).with_baseline(OBJECT_SIZE))
    }
}

/// How big an object in a folded message's text is: a pixel, as little as the text view
/// takes for a size once layout has rounded it, so it fits on its row, on its baseline.
const OBJECT_SIZE: Pixels = px(1.);

/// The text view's extensions for a message: the objects that stand for its rest, for a
/// carriage return and for a line break.
fn extensions(shape: &Shape, rest: Arc<str>) -> MarkdownExtensions {
    // Another cut is another parse: the object holds the rest the parser read, at the width
    // it was made. (A message's text does not change, so where it is cut and how wide its
    // object is tell its rests apart.)
    let (revision, rest_width) = match *shape {
        Shape::Whole | Shape::Paragraph => (0, OBJECT_SIZE),
        Shape::Folded(cut) => (
            ((cut.at as u64) << 32) | u64::from(f32::from(cut.rest).to_bits()),
            cut.rest,
        ),
    };
    MarkdownExtensions::default()
        .parser_revision(revision)
        .plugin(Literal {
            name: REST,
            text: rest,
            width: rest_width,
        })
        .plugin(Literal {
            name: CR,
            text: Arc::from("\r"),
            width: OBJECT_SIZE,
        })
        .plugin(Literal {
            name: LF,
            text: Arc::from("\n"),
            width: OBJECT_SIZE,
        })
}

/// The style of a message's text: its code block and its inline code spans set as the
/// chat's plain text, with no box of their own, and no gap after a block.
fn message_style(t: &glint_theme::Theme, line: Pixels) -> TextViewStyle {
    let plain = StyleRefinement::default()
        .p_0()
        .border_0()
        .bg(transparent_black())
        .font_family(t.font.ui_family.clone())
        .text_size(t.font.ui_size)
        .text_color(t.text.primary);
    TextViewStyle::default()
        .with_foreground(t.text.primary)
        .with_selection(t.editor.selection)
        .with_paragraph_gap(rems(0.))
        .with_code_block(plain.clone().line_height(line))
        .with_inline_code(HighlightStyle {
            background_color: Some(transparent_black()),
            ..Default::default()
        })
        .with_inline_code_style(plain)
        .with_dark(t.appearance == glint_theme::Appearance::Dark)
}

/// Records how wide one window's conversation is drawn: its panel, or the most a chat takes of it
/// (see [`width`](super::width)). Another width (or the first) asks for the chat to be drawn
/// again, once this frame is done: its messages are wrapped anew, and what was measured at the old
/// width no longer counts.
pub(super) fn record_chat_width(
    messages: &Messages,
    bounds: Bounds<Pixels>,
    chat: EntityId,
    window: &mut Window,
    cx: &mut App,
) {
    let width = Some(super::width::within(bounds.size.width, cx));
    LAST_WIDTH.with(|last| last.set(width));
    let mut cache = messages.borrow_mut();
    if cache.width != width {
        cache.width = width;
        cache.wrapped.clear();
        cache.heights.clear();
        drop(cache);
        // GPUI drops a redraw asked for while the window draws.
        window.defer(cx, move |_, cx| cx.notify(chat));
    }
}

impl AgentView {
    /// Whether the person opened the long message `id` with Show more.
    pub fn is_message_open(&self, id: EntryId) -> bool {
        self.toggled.get(&id).copied().unwrap_or(false)
    }

    /// Opens the long message `id` (Show more), or folds it again (Show less).
    pub fn set_message_open(&mut self, id: EntryId, open: bool, cx: &mut Context<Self>) {
        self.toggled.insert(id, open);
        self.remeasure(cx);
    }

    /// This window's text view of the person's message `id` in `shape`, the rest of it when
    /// folded, and the source the text view was given: made the first time it is drawn,
    /// given its new source when its shape changed.
    fn message_view(
        &mut self,
        messages: &Messages,
        id: EntryId,
        text: &str,
        shape: &Shape,
        cx: &mut Context<Self>,
    ) -> (Entity<TextViewState>, Arc<str>, SharedString) {
        let mut cache = messages.borrow_mut();
        if let Some(kept) = cache.views.get(&id)
            && kept.shape == *shape
        {
            return (kept.view.clone(), kept.rest.clone(), kept.source.clone());
        }
        let (source, rest) = shape.source(text);
        let source = SharedString::from(source);
        let view = match cache.views.get(&id) {
            Some(kept) => {
                let view = kept.view.clone();
                view.update(cx, |view, cx| view.set_text(&source, cx));
                view
            }
            None => cx.new(|cx| TextViewState::markdown(&source, cx)),
        };
        cache.views.insert(
            id,
            MessageView {
                view: view.clone(),
                shape: shape.clone(),
                rest: rest.clone(),
                source: source.clone(),
            },
        );
        (view, rest, source)
    }

    /// The bubble of the person's message `id`.
    pub(super) fn render_message(
        &mut self,
        id: EntryId,
        text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let line = line_height(&t);
        let fold = line * MESSAGE_LINES as f32;
        let open = self.is_message_open(id);
        let messages = self.surface().messages.clone();
        let (measured, wrapped) = {
            let mut cache = messages.borrow_mut();
            cache.keep_font(&t.font.ui_family, &t.font.ui_fallbacks);
            let measured = cache.heights.get(&id).copied();
            let wrapped = match cache.wrapped.get(&id) {
                Some(wrapped) => Some(*wrapped),
                None => {
                    // Not drawn in this window yet: at the width a chat was drawn at last.
                    let width = cache.width.or_else(|| LAST_WIDTH.with(Cell::get));
                    let wrapped = width.and_then(|width| wrap(text, width, &t, cx));
                    if let (Some(wrapped), Some(_)) = (wrapped, cache.width) {
                        cache.wrapped.insert(id, wrapped);
                    }
                    wrapped
                }
            };
            (measured, wrapped)
        };
        // Long by its rows as wrapped; else by its height as laid out (only while the
        // text view has the whole message: one reading it in the background still shows
        // the fold); else by its lines, more of which than the fold shows is long at any
        // width.
        let long = match (wrapped, measured) {
            (Some(wrapped), _) => wrapped.rows > MESSAGE_LINES,
            (None, Some(height)) => taller(height, fold),
            (None, None) => text.lines().count() > MESSAGE_LINES,
        };
        let folded = !open;
        let cut = match (long && folded, wrapped) {
            (false, _) => None,
            (true, Some(Wrapped { cut: Some(cut), .. })) => Some(cut),
            (true, _) => fold_by_lines(text).map(|at| Cut {
                // The blanks the last line in sight ends with go with the rest: after
                // them, the object might not fit the row.
                at: text[..at].trim_end_matches([' ', '\t']).len(),
                rest: OBJECT_SIZE,
            }),
        };
        let shape = match cut {
            Some(cut) => Shape::Folded(cut),
            // Fits as wrapped, returns and all: drawn as wrapped.
            None if !long && wrapped.is_some() && text.contains('\r') => Shape::Paragraph,
            None => Shape::Whole,
        };
        let whole = shape == Shape::Whole;
        let (view, rest, source) = self.message_view(&messages, id, text, &shape, cx);
        // Drawn whole, a message that costs a selection too much cannot be selected (see
        // `SELECTION_BUDGET`); nor can one not wrapped yet, for the frame before it is.
        let selectable =
            !whole || wrapped.is_some_and(|wrapped| wrapped.selection_cost <= SELECTION_BUDGET);
        let message = glint_ui::markdown::view_of(&view)
            .selectable(selectable)
            .style(message_style(&t, line))
            .markdown_extensions(extensions(&shape, rest));
        // Until the text view has read its source, the text stands in for it. The text view
        // still lays out, unseen: it takes its extensions as it does.
        let read = view.read(cx).rendered_text().source() == source.as_ref();
        // The find bar's matches in it, and the line it scrolls to: once the text view shows the
        // message. A match in the folded part opens it first.
        let air = if read {
            self.find_drawn(id, &view, cut.map(|cut| cut.at), cx)
        } else {
            None
        };
        let message = if read {
            message.into_any_element()
        } else {
            div()
                .relative()
                .child(
                    div()
                        .font_family(t.font.ui_family.clone())
                        .text_size(t.font.ui_size)
                        .child(SharedString::from(shape.shown(text).to_string())),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .invisible()
                        .child(message),
                )
                .into_any_element()
        };
        let chat = cx.entity_id();
        let measured_in = messages.clone();
        let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            // Only a message drawn whole, not wrapped yet, goes by how tall it is.
            if !whole || wrapped.is_some() {
                return;
            }
            let height = bounds.size.height;
            measured_in.borrow_mut().heights.insert(id, height);
            // Laid out on the other side of the fold than drawn: drawn again, once this
            // frame is done (GPUI drops a redraw asked for while the window draws).
            if taller(height, fold) != long {
                window.defer(cx, move |_, cx| cx.notify(chat));
            }
        };
        let bubble = bubble_fill(&t);
        let shown = div()
            .debug_selector(move || format!("agent-message-shown-{}", id.0))
            .relative()
            .overflow_hidden()
            .when(folded, |this| this.max_h(fold))
            .child(
                div()
                    .debug_selector(move || format!("agent-message-text-{}", id.0))
                    .when_some(
                        wrapped.filter(|_| !whole).map(|wrapped| wrapped.width),
                        |this, width| this.min_w(width),
                    )
                    .child(message)
                    .on_prepaint(measure)
                    .when_some(air, |this, air| this.on_prepaint(air)),
            )
            // The last lines in sight fade into the bubble: there is more under them.
            .when(long && folded, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(line * FADE_LINES)
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(bubble.opacity(0.), 0.),
                            linear_color_stop(bubble, 1.),
                        )),
                )
            });
        let toggle = long.then(|| {
            let locale = glint_ui::locale(cx);
            let (label, name) = if open {
                (glint_l10n::tr!(locale, "Show less"), "less")
            } else {
                (glint_l10n::tr!(locale, "Show more"), "more")
            };
            div().flex().pt(px(4.)).child(
                div()
                    .debug_selector(move || format!("agent-message-{name}-{}", id.0))
                    .child(
                        glint_kit::button::Button::new(ElementId::NamedInteger(
                            "agent-message-toggle".into(),
                            id.0,
                        ))
                        .link()
                        // As every link of Glint: the accent is too dark for words on a dark theme.
                        .text_color(t.text.secondary)
                        .underline()
                        .xsmall()
                        .label(label)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.set_message_open(id, !open, cx)),
                        ),
                    ),
            )
        });
        Bubble::new()
            .variant(BubbleVariant::Muted)
            .align(BubbleAlign::End)
            .max_w(gpui_kit::relative(BUBBLE_SHARE))
            .content(
                BubbleContent::new()
                    .px(px(BUBBLE_PADDING))
                    .bg(bubble)
                    .text_size(t.font.ui_size)
                    .line_height(line)
                    .child(shown)
                    .children(toggle),
            )
            .into_any_element()
    }
}

/// The fill of a message's bubble: in Glint's own themes the color of the kit's `muted`. Not
/// `muted` itself: that is the theme's selection, which an imported VS Code theme may have
/// see-through, or strong under white text. A trace of the text's color on the panel is opaque
/// in every theme, so the fade ends in it, and the text reads on it.
fn bubble_fill(t: &Theme) -> Hsla {
    t.surface.panel.blend(t.text.primary.opacity(0.065))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bubble_is_seen_and_reads_in_a_theme_with_any_selection() {
        for mut theme in [Theme::dark(), Theme::light()] {
            let own = theme.surface.selected;
            // An imported theme's: see-through, then strong.
            for selected in [own, own.opacity(0.1), gpui_kit::hsla(0.6, 1., 0.4, 1.)] {
                theme.surface.selected = selected;
                let fill = bubble_fill(&theme);
                assert_eq!(fill.a, 1.);
                assert!((fill.l - own.l).abs() < 0.01, "{fill:?} beside {own:?}");
                assert!((fill.l - theme.surface.panel.l).abs() > 0.03);
            }
        }
    }

    #[test]
    fn before_it_is_wrapped_the_fold_comes_after_twelve_lines() {
        let lines = |n: usize| vec!["line"; n].join("\n");
        assert_eq!(fold_by_lines(&lines(MESSAGE_LINES)), None);
        let text = lines(MESSAGE_LINES + 3);
        let at = fold_by_lines(&text).expect("a fold");
        assert_eq!(&text[at..at + 1], "\n", "the break is the rest's");
        assert_eq!(text[..at].lines().count(), MESSAGE_LINES);
    }

    #[test]
    fn a_message_is_measured_anew_in_another_font() {
        let mut cache = MessageCache::default();
        cache.keep_font(&"JetBrains Mono".into(), &[]);
        cache.heights.insert(EntryId(1), Pixels::ZERO);
        cache.keep_font(&"JetBrains Mono".into(), &[]);
        assert_eq!(cache.heights.len(), 1, "the same font");
        cache.keep_font(&"JetBrains Mono".into(), &["Menlo".into()]);
        assert!(cache.heights.is_empty(), "other letters");
        cache.heights.insert(EntryId(1), Pixels::ZERO);
        cache.keep_font(&"Inter".into(), &["Menlo".into()]);
        assert!(cache.heights.is_empty());
    }

    /// What a text view is given for a message, so that it shows the message as it was typed:
    /// nothing in it is read as Markdown, no space is lost, and what is out of sight copies.
    #[test]
    fn the_source_of_a_message_shows_it_as_written() {
        let folded = |at| {
            let rest = OBJECT_SIZE;
            Shape::Folded(Cut { at, rest })
        };
        for (shape, text, source, rest) in [
            // Punctuation escaped: no heading, list, emphasis, code or link.
            (Shape::Paragraph, "# a *b* `c`", "\\# a \\*b\\* \\`c\\`", ""),
            // A single space between words stays; other runs of blanks are code spans.
            (Shape::Paragraph, "a b  c\td", "a b`  `c`\t`d", ""),
            (Shape::Paragraph, "  x ", "`  `x` `", ""),
            (Shape::Paragraph, " \t ", "`  \t  `", ""),
            // Lines: hard breaks, an empty one too; a carriage return an object, and a break
            // after an object one more, the next one too.
            (
                Shape::Paragraph,
                "a\r\n\nb\rc\r",
                &format!("a![]({CR})\\\n![]({LF})\\\n![]({LF})b![]({CR})c![]({CR})"),
                "",
            ),
            // Folded: the text in sight, then an object that copies as the rest.
            (
                folded(7),
                "one\ntwo\nthree",
                &format!("one\\\ntwo![]({REST})"),
                "\nthree",
            ),
            // Before it is wrapped: a block, whose fence outlasts the backticks in it.
            (Shape::Whole, "one\n`two`", "```\none\n`two`\n```", ""),
            (Shape::Whole, "```\nls\n```", "````\n```\nls\n```\n````", ""),
        ] {
            let (written, more) = shape.source(text);
            assert_eq!((written.as_str(), &*more), (source, rest), "{text:?}");
        }
    }
}
