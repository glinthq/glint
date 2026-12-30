//! `spinner`.
//!
//! ```ignore
//! Spinner::new()
//! Spinner::new().size(rem(0.75))
//! ```

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::{
    Animation, AnimationExt as _, App, Hsla, IntoElement, Pixels, RenderOnce, Styled as _,
    Transformation, Window, percentage, svg,
};

use crate::Icon;
use crate::tokens::{self, ICON};

/// A wheel that turns, once a second, in the color of the words it is among
/// (`size-4 animate-spin`). It stands still where the system asks for less motion.
///
/// shadcn: `Spinner`.
#[derive(IntoElement, Clone, Copy, Debug, Default)]
pub struct Spinner {
    size: Option<Pixels>,
    color: Option<Hsla>,
}

impl Spinner {
    /// A wheel of 14 px.
    pub fn new() -> Self {
        Self::default()
    }

    /// A size of its own.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
    }

    /// A color of its own.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = self.size.unwrap_or(ICON);
        let color = self.color.unwrap_or_else(|| window.text_style().color);
        if !tokens::animates(cx) {
            return Icon::new(IconName::LoaderCircle)
                .size(size)
                .color(color)
                .into_any_element();
        }
        svg()
            .path(IconName::LoaderCircle.path())
            .flex_none()
            .size(size)
            .text_color(color)
            .with_animation(
                "spin",
                Animation::new(Duration::from_secs(1)).repeat(),
                |wheel, turn| wheel.with_transformation(Transformation::rotate(percentage(turn))),
            )
            .into_any_element()
    }
}
