//! `skeleton`: the shape of what is still on its way.
//!
//! ```ignore
//! Skeleton::new().w(rem(12.)).h(rem(1.))
//! Skeleton::new().size(rem(2.5)).rounded_full()
//! ```

use std::time::Duration;

use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::{
    Animation, AnimationExt as _, App, Div, IntoElement, RenderOnce, Styled as _, Window, div,
};

use crate::part::{dressed, part};
use crate::tokens::{self, colors};

/// `animate-pulse`: how long it takes to fade to a half and back.
pub const PULSE: Duration = Duration::from_secs(2);

/// A gray place in the size of what is still on its way. It fades and comes back, and stands
/// still where the system asks for less motion.
///
/// shadcn: `Skeleton`.
#[derive(IntoElement)]
pub struct Skeleton {
    base: Div,
}
part!(Skeleton);

impl Skeleton {
    /// One without a size: its owner gives it one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for Skeleton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `animate-pulse rounded-md bg-muted`
        let base = dressed(self.base, |base| {
            base.rounded(tokens::rounded_md(cx)).bg(colors(cx).muted)
        });
        if !tokens::animates(cx) {
            return base.into_any_element();
        }
        // `50% { opacity: 0.5 }`, each half by `cubic-bezier(0.4, 0, 0.6, 1)`.
        let ease = cubic_bezier(0.4, 0., 0.6, 1.);
        base.with_animation("pulse", Animation::new(PULSE).repeat(), move |base, at| {
            let away = if at < 0.5 { at * 2. } else { 2. - at * 2. };
            base.opacity(1. - ease(away) / 2.)
        })
        .into_any_element()
    }
}
