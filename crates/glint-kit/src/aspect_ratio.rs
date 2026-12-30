//! `aspect-ratio`: a place that is as high as its width asks for.
//!
//! ```ignore
//! AspectRatio::new(16. / 9.).w_full().child(picture)
//! ```

use gpui_kit::{App, Div, IntoElement, RenderOnce, Styled as _, Window, div};

use crate::part::{dressed, part};

/// A place whose width and height keep one ratio.
///
/// shadcn: `AspectRatio`.
#[derive(IntoElement)]
pub struct AspectRatio {
    base: Div,
    ratio: f32,
}
part!(AspectRatio);

impl AspectRatio {
    /// `ratio` times as wide as it is high.
    pub fn new(ratio: f32) -> Self {
        Self { base: div(), ratio }
    }
}

impl RenderOnce for AspectRatio {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `relative aspect-(--ratio)`
        dressed(self.base, |base| base.relative().aspect_ratio(self.ratio))
    }
}
