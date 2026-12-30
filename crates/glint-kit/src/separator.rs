//! `separator`.

use gpui_kit::{App, Axis, Div, IntoElement, RenderOnce, Styled as _, Window, div, px};

use crate::part::{dressed, part};
use crate::tokens::colors;

/// A thin line between two things.
///
/// shadcn: `Separator`.
#[derive(IntoElement)]
pub struct Separator {
    base: Div,
    orientation: Axis,
}
part!(Separator, styled);

impl Separator {
    /// A line across, as wide as there is room.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            orientation: Axis::Horizontal,
        }
    }

    /// A line down, as high as the row it is in.
    pub fn vertical() -> Self {
        Self::new().orientation(Axis::Vertical)
    }

    /// Which way it goes.
    pub fn orientation(mut self, orientation: Axis) -> Self {
        self.orientation = orientation;
        self
    }
}

impl RenderOnce for Separator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).border;
        // `shrink-0 bg-border`
        dressed(self.base, |line| {
            let line = line.flex_none().bg(color);
            match self.orientation {
                // `data-horizontal:h-px data-horizontal:w-full`
                Axis::Horizontal => line.h(px(1.)).w_full(),
                // `data-vertical:w-px data-vertical:self-stretch`
                Axis::Vertical => line.w(px(1.)).self_stretch(),
            }
        })
    }
}
