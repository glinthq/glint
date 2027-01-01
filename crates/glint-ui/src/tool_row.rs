//! A row of a tool's list: Work's tasks and chats, Chats, Extensions. One line or two, never three.
//!
//! The mark is a square of [`MARK`], whatever is in it, and the words start [`GAP`] after it: so in
//! every row of a tool they stand on one vertical. What ends the first line is the row's state, its
//! age or its button.
//!
//! ```ignore
//! ToolRow::new(("agents-row", ix))
//!     .mark(agent_mark)
//!     .title(div().truncate().child("Fix the parser"))
//!     .end("5m")
//!     .second("glint · main")
//!     .selected(true)
//!     .on_click(open)
//! ```

use gpui_kit::{
    AnyElement, App, Div, ElementId, InteractiveElement, Interactivity, IntoElement, ParentElement,
    Pixels, RenderOnce, Stateful, StatefulInteractiveElement, StyleRefinement, Styled, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use smallvec::SmallVec;

use crate::style::selected_hover;

/// The mark's square.
const MARK: Pixels = px(18.);
/// From the mark to the words.
const GAP: Pixels = px(8.);
/// Inside the row, at its sides.
const PADDING: Pixels = px(8.);
/// How far in a row under another one stands.
const INDENT: Pixels = px(16.);
/// A row of one line, and of two.
const ONE_LINE: Pixels = px(28.);
const TWO_LINES: Pixels = px(46.);
/// The lines of a row of two, set so that with the gap they fill it: at the text's own line height
/// they are taller than the row, and the lower one lost its descenders.
const FIRST_LINE: Pixels = px(18.);
const SECOND_LINE: Pixels = px(16.);
/// How much of the second line what ends it can take: in a narrow panel the words need the rest.
const SECOND_END: f32 = 0.6;

/// A row of a tool's list. See the [module docs](self).
///
/// What is styled, listened to or put in with `child` is the row itself: a child stands after its
/// words.
///
/// shadcn: kit `Item`. Not used: a row of a dense list has no border, and one of two fixed heights.
#[derive(IntoElement)]
pub struct ToolRow {
    id: ElementId,
    base: Stateful<Div>,
    mark: Option<AnyElement>,
    indent: usize,
    title: SmallVec<[AnyElement; 3]>,
    end: SmallVec<[AnyElement; 3]>,
    second: Option<AnyElement>,
    second_end: Option<AnyElement>,
    selected: bool,
    flat: bool,
    children: SmallVec<[AnyElement; 2]>,
}

impl ToolRow {
    /// The height of a row of one line, for a list that needs it ahead.
    pub const ONE_LINE: Pixels = ONE_LINE;
    /// The height of a row of two lines.
    pub const TWO_LINES: Pixels = TWO_LINES;

    /// A row with nothing in it.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: div().id(id.clone()),
            id,
            mark: None,
            indent: 0,
            title: SmallVec::new(),
            end: SmallVec::new(),
            second: None,
            second_end: None,
            selected: false,
            flat: false,
            children: SmallVec::new(),
        }
    }

    /// What stands in the mark's square, in its middle: a logo, two letters, an icon.
    pub fn mark(mut self, mark: impl IntoElement) -> Self {
        self.mark = Some(mark.into_any_element());
        self
    }

    /// How many rows it stands under: each moves it in by a step.
    pub fn indent(mut self, indent: usize) -> Self {
        self.indent = indent;
        self
    }

    /// A part of the first line, after those before it. The name itself is `flex_1` and gives way.
    pub fn title(mut self, part: impl IntoElement) -> Self {
        self.title.push(part.into_any_element());
        self
    }

    /// Something at the end of the first line, after what is there: a state, an age, a button.
    pub fn end(mut self, part: impl IntoElement) -> Self {
        self.end.push(part.into_any_element());
        self
    }

    /// The second line, small and quiet. With it the row has two lines.
    pub fn second(mut self, line: impl IntoElement) -> Self {
        self.second = Some(line.into_any_element());
        self
    }

    /// Something at the end of the second line: a state, a button, up to 20 px high. It takes its
    /// room from the second line, up to [`SECOND_END`] of it, so the name above keeps the whole
    /// first one.
    pub fn second_end(mut self, part: impl IntoElement) -> Self {
        self.second_end = Some(part.into_any_element());
        self
    }

    /// The row the person is on.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// It is the head of something open under it, on one surface with it: whoever draws that
    /// surface gives it its fill, and the row has none of its own, under the pointer either.
    pub fn flat(mut self, flat: bool) -> Self {
        self.flat = flat;
        self
    }
}

impl Styled for ToolRow {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for ToolRow {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for ToolRow {}

impl ParentElement for ToolRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ToolRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let hover = if self.selected {
            selected_hover(t, t.surface.selected)
        } else {
            t.surface.hover
        };
        let two = self.second.is_some();
        let ends = !self.end.is_empty();
        let mut indent = px(0.);
        for _ in 0..self.indent {
            indent += INDENT;
        }
        let first = div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(two, |line| line.h(FIRST_LINE).line_height(FIRST_LINE))
            .children(self.title)
            .when(ends, |line| {
                line.child(
                    div()
                        .flex()
                        .flex_shrink(1.)
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .children(self.end),
                )
            });
        let second_end = self.second_end;
        let second = self.second.map(|second| {
            let words = div()
                .min_w_0()
                .truncate()
                .line_height(SECOND_LINE)
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(second);
            // Without the height of its own the part at the end would make the line higher, and
            // the words would move as it comes and goes.
            div()
                .flex_none()
                .w_full()
                .h(SECOND_LINE)
                .flex()
                .items_center()
                .gap(px(6.))
                .child(words.flex_1())
                .children(second_end.map(|end| {
                    // Laid out as a row: what is in it gives way when it is wider than its room.
                    let room = div().flex().flex_none().max_w(relative(SECOND_END));
                    room.child(end)
                }))
        });
        // A test finds each row's mark and words by the row's id.
        let (mark_id, words_id) = (self.id.clone(), self.id);
        self.base
            .relative()
            .flex_none()
            .w_full()
            .h(if two { TWO_LINES } else { ONE_LINE })
            .flex()
            .gap(GAP)
            .pl(PADDING + indent)
            .pr(PADDING)
            .rounded(t.radius.md)
            .whitespace_nowrap()
            .map(|row| {
                if two {
                    // The mark beside the first line.
                    row.items_start().pt(px(5.))
                } else {
                    row.items_center()
                }
            })
            .when(!self.flat, |row| {
                row.when(self.selected, |row| row.bg(t.surface.selected))
                    .hover(move |style| style.bg(hover))
            })
            .children(self.mark.map(|mark| {
                div()
                    .debug_selector(move || format!("{mark_id}-mark"))
                    .flex_none()
                    .size(MARK)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(mark)
            }))
            .child(
                div()
                    .debug_selector(move || format!("{words_id}-words"))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(first)
                    .children(second),
            )
            .children(self.children)
    }
}
