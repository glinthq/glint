//! Line annotations: a faint note after the end of a line's text (git blame).
//!
//! The host gives the notes with [`Editor::set_line_annotations`]. A note is drawn, not
//! written: it is not in the document, so it is never selected, copied or found, and the
//! text and caret never move for it. A click past it lands where it would without it: at
//! the line's end. With soft wrap it follows the line's last screen row. A note can carry
//! a card the host builds, shown while the pointer rests on the note.

use std::rc::Rc;

use gpui_kit::{
    AnyView, App, AppContext as _, Bounds, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use super::Editor;

/// Builds the card a note shows under the pointer.
pub type AnnotationCard = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// Spaces between a line's text and its note.
pub(crate) const ANNOTATION_GAP_CELLS: f32 = 4.;

/// A note after the end of one line's text.
#[derive(Clone)]
pub struct LineAnnotation {
    /// The buffer row (from 0).
    pub row: usize,
    /// What it says.
    pub text: SharedString,
    /// The card under the pointer, if it has one.
    pub card: Option<AnnotationCard>,
}

impl LineAnnotation {
    /// A note on `row` that says `text`.
    pub fn new(row: usize, text: impl Into<SharedString>) -> Self {
        Self {
            row,
            text: text.into(),
            card: None,
        }
    }

    /// With the card `build` makes under the pointer.
    pub fn with_card(mut self, build: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.card = Some(Rc::new(build));
        self
    }
}

impl std::fmt::Debug for LineAnnotation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LineAnnotation")
            .field("row", &self.row)
            .field("text", &self.text)
            .field("card", &self.card.is_some())
            .finish()
    }
}

impl PartialEq for LineAnnotation {
    /// Two notes are the same when they say the same on the same row (a card is rebuilt
    /// with each).
    fn eq(&self, other: &Self) -> bool {
        self.row == other.row && self.text == other.text
    }
}

impl Editor {
    /// Sets the notes drawn after the end of lines (replacing the earlier ones).
    pub fn set_line_annotations(
        &mut self,
        annotations: Vec<LineAnnotation>,
        cx: &mut Context<Self>,
    ) {
        let changed = annotations != self.annotations;
        // The cards are taken over either way: they are built from the host's newest state.
        self.annotations = annotations;
        if changed {
            cx.notify();
        }
    }

    /// The notes drawn after the end of lines.
    pub fn line_annotations(&self) -> &[LineAnnotation] {
        &self.annotations
    }

    /// Where the last frame drew each note: its row and bounds in the window.
    pub fn annotation_bounds(&self) -> &[(usize, Bounds<Pixels>)] {
        &self.annotation_bounds
    }

    /// The parts of the view over the drawn notes that show their cards: an empty area
    /// over each note with a card, which takes no click (a click there reaches the text).
    pub(crate) fn render_annotation_cards(&self) -> Vec<gpui_kit::AnyElement> {
        let Some(origin) = self.geometry.as_ref().map(|g| g.bounds.origin) else {
            return Vec::new();
        };
        self.annotation_bounds
            .iter()
            .filter_map(|(row, bounds)| {
                let bottom = bounds.bottom();
                let card = self
                    .annotations
                    .iter()
                    .find(|a| a.row == *row)?
                    .card
                    .clone()?;
                Some(
                    div()
                        .id(("glint-annotation", *row))
                        .absolute()
                        .left(bounds.left() - origin.x)
                        .top(bounds.top() - origin.y)
                        .w(bounds.size.width.max(px(1.)))
                        .h(bounds.size.height)
                        .hoverable_tooltip(move |window, cx| {
                            // GPUI opens a card just under the pointer; it starts below the
                            // note's row instead, so it never covers the note it is about.
                            let gap = card_gap(bottom, window.mouse_position().y);
                            let card = card(window, cx);
                            cx.new(|_| BelowTheRow { gap, card }).into()
                        })
                        .into_any_element(),
                )
            })
            .collect()
    }
}

/// How far below the pointer at `pointer_y` a card starts so that it clears the bottom of
/// the note's row at `row_bottom` (GPUI puts a card 1 px under the pointer).
fn card_gap(row_bottom: Pixels, pointer_y: Pixels) -> Pixels {
    (row_bottom - pointer_y - px(1.)).max(px(0.))
}

/// A note's card, with an empty band on top that reaches past the note's row. The band is
/// part of the card, so the pointer can move from the note onto the card.
struct BelowTheRow {
    gap: Pixels,
    card: AnyView,
}

impl Render for BelowTheRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pt(self.gap).child(self.card.clone())
    }
}
