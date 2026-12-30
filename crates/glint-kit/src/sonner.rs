//! `sonner`: the other look of a stack of toasts, smaller and closer than `toast`'s.
//!
//! ```ignore
//! let toaster = cx.new(sonner::toaster);
//! toaster.update(cx, |toaster, cx| {
//!     let undo = |_: &mut Window, cx: &mut App| sonner::action("undo", cx).label("Undo");
//!     toaster.show(1, sonner::toast("Event has been created").action(undo), cx);
//! });
//! ```
//!
//! The stack is [`Toaster`], as of `toast`: where it stands, how it opens under the pointer and how
//! long its toasts stay are told there. A toast of this one can also be thrown out, up or to the
//! right.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement, Styled as _, Window, div, hsla, px, white,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::Button;
use crate::moving::EASE;
use crate::part::{dressed, own_corner, part};
use crate::spinner::Spinner;
use crate::toast::{Look, Numbers, ToastOptions, ToastType, Toaster};
use crate::tokens::{self, colors};

/// `--width: 356px`
const WIDTH: Pixels = px(356.);
/// `--gap: 14px`
const GAP: Pixels = px(14.);
/// `duration = 4000`
const TIMEOUT: Duration = Duration::from_secs(4);
/// How far a toast has to be taken to go (`SWIPE_THRESHOLD`).
const FAR: f32 = 45.;
/// Or how fast, in pixels a millisecond.
const FAST: f32 = 0.11;

static LOOK: Look = Look {
    numbers: Numbers {
        width: WIDTH,
        gap: GAP,
        peek: GAP,
        shrink: 0.05,
        // It scales about its middle.
        pulls: 0.5,
        beyond: 1.,
        opacity_beyond: 0.,
        curve: EASE,
        // `transition: transform 400ms, opacity 400ms, height 400ms`
        moves: Duration::from_millis(400),
        grows: Duration::from_millis(400),
        words: Duration::from_millis(400),
        // `TIME_BEFORE_UNMOUNT`
        gone: Duration::from_millis(200),
    },
    row,
    close: |id, cx| close(id, cx),
    card: |base, children| SonnerToast { base, children }.into_any_element(),
    given,
    is_away,
};

/// A stack of toasts with this look, for the root of a window.
///
/// shadcn: `Toaster`.
pub fn toaster(cx: &mut Context<Toaster>) -> Toaster {
    Toaster::looking(Some(&LOOK), cx)
}

/// What a toast says, for four seconds.
pub fn toast(title: impl Into<SharedString>) -> ToastOptions {
    ToastOptions::new(title).timeout(Some(TIMEOUT))
}

/// How far a toast goes when it is taken `by` this much: all of it the way out, and the other way
/// less and less.
fn given(by: f32) -> f32 {
    if by >= 0. {
        by
    } else {
        by / (1.5 + by.abs() / 20.)
    }
}

/// Whether a toast that was let go of here goes.
fn is_away(by: f32, within: Duration) -> bool {
    let millis = (within.as_secs_f32() * 1000.).max(1.);
    by.abs() >= FAR || by.abs() / millis > FAST
}

/// The surface of a toast. [`row`] says what is in it.
///
/// shadcn: `Toaster`, a toast of it.
#[derive(IntoElement)]
pub struct SonnerToast {
    base: Stateful<Div>,
    children: SmallVec<[AnyElement; 2]>,
}
part!(SonnerToast, children);
impl StatefulInteractiveElement for SonnerToast {}

impl SonnerToast {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            children: SmallVec::new(),
        }
    }
}

impl RenderOnce for SonnerToast {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let corner = own_corner(&mut self.base, tokens::rounded_lg(cx), window);
        // GPUI paints an element's border over what is in it, and the × stands on this one.
        let line = div()
            .absolute()
            .inset(px(-1.))
            .rounded(corner)
            .border_1()
            .border_color(c.border);
        // `background: var(--normal-bg); border: 1px solid var(--normal-border); color:
        // var(--normal-text); border-radius: var(--border-radius); width: var(--width)`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .items_center()
                .justify_center()
                .w(WIDTH)
                .rounded(tokens::rounded_lg(cx))
                .border_1()
                .bg(c.popover)
                .text_color(c.popover_foreground)
                .shadow(tokens::shadow_of_sonner())
                .occlude()
        })
        .child(line)
        .children(self.children)
    }
}

/// The icon, the words and the buttons of a toast.
pub fn row(options: &ToastOptions, actions: Vec<AnyElement>) -> Div {
    let size = px(13.);
    // `padding: 16px; font-size: 13px; display: flex; align-items: center; gap: 6px`
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.))
        .p(px(16.))
        .text_size(size)
        .children(options.kind.map(SonnerIcon))
        .child(SonnerWords {
            title: options.title.clone(),
            description: options.description.clone(),
        })
        .when(!actions.is_empty(), |row| {
            row.child(
                div()
                    .debug_selector(|| "toast-buttons".into())
                    .flex()
                    .flex_none()
                    .gap(px(6.))
                    .children(actions),
            )
        })
}

/// What a toast says: the title, and more about it.
#[derive(IntoElement)]
struct SonnerWords {
    title: SharedString,
    description: Option<SharedString>,
}

impl RenderOnce for SonnerWords {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = px(13.);
        // `color: #3f3f3f`, in dark `hsl(0, 0%, 91%)`
        let faint = if tokens::is_dark(cx) {
            hsla(0., 0., 0.91, 1.)
        } else {
            hsla(0., 0., 63. / 255., 1.)
        };
        // `display: flex; flex-direction: column; gap: 2px; flex: 1; min-width: 0`
        div()
            .debug_selector(|| "sonner-content".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(
                // `font-weight: 500; line-height: 1.5`
                div()
                    .debug_selector(|| "sonner-title".into())
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(size * 1.5)
                    .child(self.title),
            )
            .children(self.description.map(|description| {
                // `font-weight: 400; line-height: 1.4`
                div()
                    .debug_selector(|| "sonner-description".into())
                    .line_height(size * 1.4)
                    .text_color(faint)
                    .child(description)
            }))
    }
}

/// What a toast is about. All of them are in the color of the words.
#[derive(IntoElement)]
struct SonnerIcon(ToastType);

impl RenderOnce for SonnerIcon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let icon = match self.0 {
            ToastType::Success => Some(IconName::CircleCheck),
            ToastType::Info => Some(IconName::Info),
            ToastType::Warning => Some(IconName::TriangleAlert),
            ToastType::Error => Some(IconName::OctagonX),
            ToastType::Loading => None,
        };
        // `height: 16px; width: 16px; flex-shrink: 0; margin-left: -3px; margin-right: 4px`, and
        // the picture in it `margin-left: -1px`, shadcn's own `size-4`
        div()
            .debug_selector(|| "sonner-icon".into())
            .flex()
            .flex_none()
            .items_center()
            .size(px(16.))
            .ml(-px(3.))
            .mr(px(4.))
            .child(div().flex_none().ml(-px(1.)).map(|place| match icon {
                Some(icon) => place.child(Icon::new(icon)),
                None => place.child(Spinner::new()),
            }))
    }
}

/// `height: 24px; padding: 0 8px; border-radius: 4px; font-size: 12px; font-weight: 500; border:
/// none`
fn button(id: impl Into<ElementId>, fill: Hsla, text: Hsla) -> Button {
    let size = px(12.);
    Button::new(id)
        .colors(fill, fill, text)
        .h(px(24.))
        .px(px(8.))
        .rounded(px(4.))
        .border_0()
        .text_size(size)
        .line_height(size * 1.5)
}

/// The button of a toast.
pub fn action(id: impl Into<ElementId>, cx: &App) -> Button {
    let c = colors(cx);
    // `color: var(--normal-bg); background: var(--normal-text)`
    button(id, c.popover_foreground, c.popover)
}

/// The button of a toast that only takes it away, before the [`action`].
pub fn cancel(id: impl Into<ElementId>, cx: &App) -> Button {
    // `background: rgba(0, 0, 0, 0.08)`, in dark `rgba(255, 255, 255, 0.3)`
    let fill = if tokens::is_dark(cx) {
        white().opacity(0.3)
    } else {
        hsla(0., 0., 0., 0.08)
    };
    button(id, fill, colors(cx).popover_foreground)
}

/// The × of a toast, on its corner.
pub fn close(id: impl Into<ElementId>, cx: &App) -> Button {
    let c = colors(cx);
    let size = px(20.);
    // Under the pointer `background: var(--gray2); border-color: var(--gray5)`, in dark
    // `hsl(0, 0%, 12%)` and `hsl(0, 0%, 25%)`
    let (over, line) = if tokens::is_dark(cx) {
        (hsla(0., 0., 0.12, 1.), hsla(0., 0., 0.25, 1.))
    } else {
        (hsla(0., 0., 0.973, 1.), hsla(0., 0., 0.909, 1.))
    };
    // `position: absolute; left: 0; top: 0; height: 20px; width: 20px; padding: 0; border: 1px
    // solid var(--normal-border); border-radius: 50%; transform: translate(-35%, -35%)`
    Button::new(id)
        .colors(c.popover, over, c.popover_foreground)
        .fills_border()
        .hover(move |button| button.border_color(line))
        .absolute()
        .left(size * -0.35)
        .top(size * -0.35)
        .w(size)
        .h(size)
        .p_0()
        .rounded(size / 2.)
        .border_color(c.border)
        .icon(Icon::new(IconName::X).size(px(12.)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn a_toast_goes_when_it_is_taken_far_or_fast() {
        let ms = Duration::from_millis;
        assert!(is_away(45., ms(1000)));
        assert!(is_away(-20., ms(100)));
        assert!(!is_away(20., ms(1000)));
        assert!(!is_away(0., Duration::ZERO));
    }

    #[test]
    fn a_toast_gives_in_the_way_out_only() {
        assert_eq!(given(30.), 30.);
        assert!((given(-30.) + 10.).abs() < 0.001);
        assert!(px(given(-1000.)) > px(-20.));
    }
}
