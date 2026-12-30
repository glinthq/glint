//! `input`: a line to type in.
//!
//! ```ignore
//! Input::new(&self.name)
//!     .prefix(Icon::new(IconName::Search))
//!     .cleanable(true)
//!     .invalid(self.refused)
//! ```
//!
//! The text itself is gpui-base's `InputState`: the caller keeps it, reads it and listens to it.

use gpui_kit::base::input::{InputMode, InputState};
use gpui_kit::{
    AnyElement, App, Div, Entity, IntoElement, ParentElement as _, RenderOnce, Window, div,
};

use crate::input_group::{InputGroup, InputGroupAddon, InputGroupAddonAlign, InputGroupInput};
use crate::part::part;
use crate::typing::{Typing, typing_methods};

/// A line to type in, in a frame.
///
/// Styling it styles the frame; its padding is the room around the words.
///
/// shadcn: `Input`; with a prefix, a suffix or a button that empties it, an `InputGroup`.
#[derive(IntoElement)]
pub struct Input {
    base: Div,
    typing: Typing<InputMode>,
    prefix: Option<AnyElement>,
    suffix: Option<AnyElement>,
    cleanable: bool,
}
part!(Input, styled);
typing_methods!(Input);

impl Input {
    /// A field for the text in `state`.
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            base: div(),
            typing: Typing::new(state),
            prefix: None,
            suffix: None,
            cleanable: false,
        }
    }

    /// What stands before the text: an icon, a word.
    pub fn prefix(mut self, prefix: impl IntoElement) -> Self {
        self.prefix = Some(prefix.into_any_element());
        self
    }

    /// What stands after it.
    pub fn suffix(mut self, suffix: impl IntoElement) -> Self {
        self.suffix = Some(suffix.into_any_element());
        self
    }

    /// Whether there is a button that empties it, while there is something in it.
    pub fn cleanable(mut self, cleanable: bool) -> Self {
        self.cleanable = cleanable;
        self
    }
}

impl RenderOnce for Input {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let clears = self.cleanable && self.typing.can_be_cleared(cx);
        let state = self.typing.state.clone();
        let alone = self.prefix.is_none() && self.suffix.is_none() && !clears;
        let mut group = InputGroup::around(self.base, alone)
            .input(InputGroupInput::of(self.typing).in_one_piece());
        if let Some(prefix) = self.prefix {
            group = group.addon(InputGroupAddon::new().child(prefix));
        }
        let mut after = InputGroupAddon::new().align(InputGroupAddonAlign::InlineEnd);
        let has_after = self.suffix.is_some() || clears;
        if let Some(suffix) = self.suffix {
            after = after.child(suffix);
        }
        if clears {
            after = after.button(crate::input_group::clear_button(state, cx));
        }
        if has_after {
            group = group.addon(after);
        }
        group
    }
}
