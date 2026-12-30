//! `textarea`: a few lines to type in.

use gpui_kit::base::input::{TextareaMode, TextareaState};
use gpui_kit::{App, Div, Entity, IntoElement, RenderOnce, Window, div};

use crate::input_group::{InputGroup, InputGroupTextarea};
use crate::part::part;
use crate::typing::{Typing, typing_methods};

/// A few lines to type in, in a frame. How many it shows and whether it grows with its text is
/// said to its state; a height it is given holds, and the text scrolls in it.
///
/// Styling it styles the frame; its padding is the room around the words.
///
/// shadcn: `Textarea`.
#[derive(IntoElement)]
pub struct Textarea {
    base: Div,
    typing: Typing<TextareaMode>,
}
part!(Textarea, styled);
typing_methods!(Textarea);

impl Textarea {
    /// A field for the text in `state`.
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self {
            base: div(),
            typing: Typing::new(state),
        }
    }
}

impl RenderOnce for Textarea {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        InputGroup::around(self.base, true)
            .textarea(InputGroupTextarea::of(self.typing).in_one_piece())
    }
}
