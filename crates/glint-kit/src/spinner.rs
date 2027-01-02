//! `spinner`.
//!
//! ```ignore
//! Spinner::new()
//! Spinner::new().size(rem(0.75))
//! ```

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::{
    App, Hsla, IntoElement, Pixels, RenderOnce, Styled as _, TimedTransformation, Transformation,
    Window, svg,
};

use crate::Icon;
use crate::tokens::{self, ICON};

/// `animate-spin` (`spin 1s linear infinite`): how long one turn takes.
const TURN: Duration = Duration::from_secs(1);
/// How many times a second the window is shown again for a wheel alone: a screen of 120 Hz shows
/// it turn as evenly with half the work.
const FRAMES: f32 = 60.;

/// How a wheel turns now; `None`: it stands still, as with Glint's animations off or the system's
/// motion reduced.
pub fn turn(cx: &App) -> Option<TimedTransformation> {
    tokens::animates(cx).then(|| {
        TimedTransformation::rotation(TURN, Transformation::default()).with_max_fps(FRAMES)
    })
}

/// A wheel that turns, once a second, in the color of the words it is among
/// (`size-4 animate-spin`). It stands still where the system asks for less motion.
///
/// It turns in the picture that is already drawn: an `Animation` would draw the view around it, a
/// whole chat or the window's tabs, with every frame of the screen for as long as it turns.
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
        let Some(turn) = turn(cx) else {
            return Icon::new(IconName::LoaderCircle)
                .size(size)
                .color(color)
                .into_any_element();
        };
        svg()
            .path(IconName::LoaderCircle.path())
            .flex_none()
            .size(size)
            .text_color(color)
            .with_timed_transformation(turn)
            .into_any_element()
    }
}
