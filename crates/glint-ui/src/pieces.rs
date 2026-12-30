//! The small pieces a panel is put together from, each the kit's own component set up once for how
//! Glint uses it: a count on an icon, a count in a row, a line between two parts and the initials
//! that stand in for a picture.

use std::f32::consts::TAU;

use glint_kit::avatar::{Avatar, AvatarFallback};
use glint_kit::badge::Badge;
use glint_kit::separator::Separator;
use gpui_kit::base::Progress;
use gpui_kit::base::plot::shape::{Arc, ArcData};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ElementId, Hsla, IntoElement, ParentElement as _, Pixels, RenderOnce, Rgba,
    SharedString, Styled as _, Window, canvas, div, px, relative, white,
};

/// The largest count an icon shows; past it the badge reads "9+".
const MAX_COUNT: usize = 9;

/// The least contrast a badge's number keeps with its fill (WCAG AA for small text).
const READABLE: f32 = 4.5;

/// `control` with `count` at its corner on `color`, up to "9+", and nothing at zero.
///
/// shadcn: none. Its `Badge` stands in a line of text; it has no count on the corner of an icon.
pub fn count_badge(count: usize, color: Hsla, control: impl IntoElement) -> Div {
    let words = if count > MAX_COUNT {
        format!("{MAX_COUNT}+")
    } else {
        count.to_string()
    };
    div().relative().child(control).when(count > 0, |control| {
        // Each letter moves it out by as much, so what it says never covers the icon.
        let out = -px(3.) * words.len();
        control.child(
            div()
                .absolute()
                .top(px(-3.))
                .right(out)
                .min_w(px(12.25))
                .p(px(1.75))
                .flex()
                .justify_center()
                .rounded_full()
                .bg(under_white(color))
                .text_color(white())
                .text_size(px(10.))
                .line_height(relative(1.))
                .child(words),
        )
    })
}

/// How many things a row holds: the kit's `Badge`.
pub fn count_tag(count: usize) -> Badge {
    Badge::new()
        .secondary()
        .child(SharedString::from(count.to_string()))
}

/// The line between two parts, one above the other: the kit's `Separator`.
pub fn separator() -> Separator {
    Separator::new()
}

/// The line between two parts side by side, as high as their row unless it is given a height.
pub fn vertical_separator() -> Separator {
    Separator::vertical()
}

/// The initials of `name` in place of a picture: the kit's `Avatar` at its small size, unless
/// it is given another.
pub fn avatar(name: &str) -> Avatar {
    avatar_of(&initials(name))
}

/// The kit's `Avatar` with these very `letters`, two at most, for a name that has a mark of
/// its own ("VS" for VS Code).
pub fn avatar_of(letters: &str) -> Avatar {
    let letters = SharedString::from(letters.to_string());
    Avatar::new()
        .small()
        .fallback(AvatarFallback::new().child(letters))
}

/// How full something is, as a ring: a share of it in a color, over the whole faint.
///
/// shadcn: none: its `Progress` is a bar.
#[derive(IntoElement)]
pub struct ProgressRing {
    id: ElementId,
    share: f32,
    color: Hsla,
    size: Pixels,
}

impl ProgressRing {
    /// A ring `size` across, `share` of it (0 to 1) in `color`.
    pub fn new(id: impl Into<ElementId>, share: f32, color: Hsla, size: Pixels) -> Self {
        Self {
            id: id.into(),
            share: share.clamp(0., 1.),
            color,
            size,
        }
    }
}

impl RenderOnce for ProgressRing {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (share, color) = (self.share, self.color);
        let radius = self.size.as_f32() / 2.;
        let arc = Arc::new().inner_radius(radius * 0.7).outer_radius(radius);
        Progress::new(self.id)
            .value(share * 100.)
            .flex_none()
            .size(self.size)
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        let turn = |to| ArcData::new(&(), 0, to, 0., to * TAU);
                        arc.paint(&turn(1.), color.opacity(0.2), &bounds, window);
                        if share > 0. {
                            arc.paint(&turn(share), color, &bounds, window);
                        }
                    },
                )
                .size_full(),
            )
    }
}

/// Up to two letters for a name ("mail-gateway" → "MG", "ide" → "ID"): names here
/// are joined by dashes and dots as often as by spaces.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let letters: String = match words.as_slice() {
        [] => "?".to_string(),
        [one] => one.chars().take(2).collect(),
        [first, second, ..] => first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .collect(),
    };
    letters.to_uppercase()
}

/// `color`, darkened as far as white text on it needs: a theme's amber or a pale accent would swallow the number.
fn under_white(color: Hsla) -> Hsla {
    let mut color = color;
    while contrast_with_white(color) < READABLE && color.l > 0. {
        color.l = (color.l - 0.01).max(0.);
    }
    color
}

/// WCAG 2.1 contrast of white on `color`.
fn contrast_with_white(color: Hsla) -> f32 {
    let channel = |c: f32| {
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let rgb = Rgba::from(color);
    let luminance = 0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b);
    1.05 / (luminance + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_theme::Theme;

    #[test]
    fn initials_take_two_words_or_two_letters() {
        assert_eq!(initials("mail-gateway"), "MG");
        assert_eq!(initials("ide"), "ID");
        assert_eq!(initials("photo studio"), "PS");
        assert_eq!(initials("--"), "?");
    }

    #[test]
    fn a_badges_number_is_readable_on_every_fill() {
        for theme in [Theme::dark(), Theme::light()] {
            for color in [theme.accent.fill, theme.status.warning, theme.status.error] {
                let fill = under_white(color);
                assert!(contrast_with_white(fill) >= READABLE, "{color:?}");
                assert_eq!((fill.h, fill.s, fill.a), (color.h, color.s, color.a));
            }
        }
        // A fill that is dark enough stays as the theme has it.
        let dark = gpui_kit::hsla(0.6, 0.8, 0.2, 1.);
        assert_eq!(under_white(dark), dark);
    }
}
