//! `slider`: a value, or the two ends of a range, picked by moving a thumb along a line.
//!
//! ```ignore
//! Slider::new("volume")
//!     .value(self.volume)
//!     .accessibility_label("Volume")
//!     .on_change(cx.listener(|this, value: &SliderValue, _, cx| this.set_volume(value.end(), cx)))
//! ```
//!
//! The arrow keys move the thumb a step, Page Up and Page Down ten, Home and End to the ends.

use std::rc::Rc;

use gpui_kit::base::slider::{SliderEvent, SliderState};
use gpui_kit::base::{
    LayoutDirection, Slider as BaseSlider, SliderIndicator, SliderThumb,
    SliderTrack as BaseSliderTrack,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Axis, Div, ElementId, Entity, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, RenderOnce,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px, relative, transparent_black, white,
};

pub use gpui_kit::base::slider::SliderValue;

use crate::part::{dressed, part};
use crate::tokens::{Outline, colors, lines_while, mixed, rem};

/// Which way a slider goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliderOrientation {
    /// From the start of a line to its end.
    #[default]
    Horizontal,
    /// From the bottom up.
    Vertical,
}

/// `h-1`: how thick the line is.
const LINE: Pixels = rem(0.25);
/// `size-3`: the thumb.
const THUMB: Pixels = rem(0.75);
/// `after:-inset-2`: how much farther than the thumb itself a press takes hold of it.
const REACH: Pixels = rem(0.5);
/// `ring-3`.
const RING: Pixels = px(3.);

type Tell = Rc<dyn Fn(&SliderValue, &mut Window, &mut App)>;

/// What a slider keeps from one frame to the next.
struct Kept {
    state: Entity<SliderState>,
    /// The keyboard's places: the end's thumb, and the start's.
    focus: [FocusHandle; 2],
    on_change: Option<Tell>,
    on_commit: Option<Tell>,
    /// The value that was shown or told last: a drag that moves nothing says nothing.
    last: SliderValue,
    /// The start's thumb was moved last. Where the two meet it is over the other then, or nobody
    /// could take hold of it.
    start_last: bool,
    _told: Subscription,
}

/// A value, or the two ends of a range, picked by moving a thumb along a line.
///
/// It is as wide as the place it is in, and a vertical one as high.
///
/// shadcn: `Slider`.
#[derive(IntoElement)]
pub struct Slider {
    base: Div,
    id: ElementId,
    value: Option<SliderValue>,
    default_value: Option<SliderValue>,
    min: f32,
    max: f32,
    step: f32,
    orientation: SliderOrientation,
    disabled: bool,
    accessibility_label: Option<SharedString>,
    on_change: Option<Tell>,
    on_commit: Option<Tell>,
}

part!(Slider, styled);

impl Slider {
    /// From 0 to 100, by 1.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            value: None,
            default_value: None,
            min: 0.,
            max: 100.,
            step: 1.,
            orientation: SliderOrientation::Horizontal,
            disabled: false,
            accessibility_label: None,
            on_change: None,
            on_commit: None,
        }
    }

    /// Where it stands: a number, or two for a range. Its owner keeps it.
    pub fn value(mut self, value: impl Into<SliderValue>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Where it stands at first. It keeps by itself where it is moved after.
    pub fn default_value(mut self, value: impl Into<SliderValue>) -> Self {
        self.default_value = Some(value.into());
        self
    }

    /// The least it can be.
    pub fn min(mut self, min: f32) -> Self {
        self.min = min;
        self
    }

    /// The most it can be.
    pub fn max(mut self, max: f32) -> Self {
        self.max = max;
        self
    }

    /// From one value to the next.
    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    /// Which way it goes.
    pub fn orientation(mut self, orientation: SliderOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// It cannot be moved now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What it sets, for assistive technology.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }

    /// Told the value at every move.
    pub fn on_change(
        mut self,
        tell: impl Fn(&SliderValue, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(tell));
        self
    }

    /// Told the value once a move has ended (`onValueCommitted`).
    pub fn on_commit(
        mut self,
        tell: impl Fn(&SliderValue, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_commit = Some(Rc::new(tell));
        self
    }

    /// What it keeps, with what was said about it now.
    fn kept(&self, window: &mut Window, cx: &mut App) -> Entity<Kept> {
        let (min, max, step) = (self.min, self.max, self.step);
        let first = self.value.or(self.default_value);
        let first = first.unwrap_or(SliderValue::Single(min));
        let kept = window.use_keyed_state((self.id.clone(), "slider"), cx, |window, cx| {
            let state = cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(step)
                    .default_value(first)
            });
            let told = cx.subscribe_in(
                &state,
                window,
                |kept: &mut Kept, _, event: &SliderEvent, window, cx| {
                    let (tell, value) = match event {
                        SliderEvent::Change(value) => {
                            if std::mem::replace(&mut kept.last, *value) == *value {
                                return;
                            }
                            (kept.on_change.clone(), value)
                        }
                        SliderEvent::Release(value) => (kept.on_commit.clone(), value),
                    };
                    if let Some(tell) = tell {
                        tell(value, window, cx);
                    }
                },
            );
            Kept {
                state,
                focus: [cx.focus_handle(), cx.focus_handle()].map(|focus| focus.tab_stop(true)),
                on_change: None,
                on_commit: None,
                last: first,
                start_last: false,
                _told: told,
            }
        });
        kept.update(cx, |kept, _| {
            kept.on_change = self.on_change.clone();
            kept.on_commit = self.on_commit.clone();
        });
        let state = kept.read(cx).state.clone();
        let now = state.read(cx);
        let bounds = (now.min_value(), now.max_value(), now.step_value()) != (min, max, step);
        let moved = self.value.filter(|value| *value != now.value());
        if bounds || moved.is_some() {
            state.update(cx, |state, cx| {
                if bounds {
                    state.set_min(min, window, cx);
                    state.set_max(max, window, cx);
                    state.set_step(step, window, cx);
                }
                if let Some(value) = moved {
                    state.set_value(value, window, cx);
                }
            });
        }
        let shown = state.read(cx).value();
        kept.update(cx, |kept, _| kept.last = shown);
        kept
    }
}

/// Where along a slider something is, from its start: `at` is 0 to 1.
fn from_start(element: Div, at: f32, axis: Axis, rtl: bool) -> Div {
    match axis {
        Axis::Vertical => element.bottom(relative(at)),
        Axis::Horizontal if rtl => element.right(relative(at)),
        Axis::Horizontal => element.left(relative(at)),
    }
}

/// How far a key moves a thumb of a range, as [`BaseSlider`] moves the only one.
fn moved_by(event: &KeyDownEvent, back: &str, step: f32, whole: f32) -> Option<f32> {
    if event.keystroke.modifiers.modified() {
        return None;
    }
    Some(match event.keystroke.key.as_str() {
        key @ ("left" | "right") => {
            if key == back {
                -step
            } else {
                step
            }
        }
        "up" => step,
        "down" => -step,
        "pageup" => step * 10.,
        "pagedown" => step * -10.,
        "home" => -whole,
        "end" => whole,
        _ => return None,
    })
}

/// What the thumbs of a slider have in common.
struct Thumbs {
    kept: Entity<Kept>,
    state: Entity<SliderState>,
    axis: Axis,
    rtl: bool,
    disabled: bool,
    label: Option<SharedString>,
}

impl Thumbs {
    /// The thumb at `at`. In a range each has the keyboard for itself; the only thumb of a slider
    /// leaves it to the slider, and only shows that it is there.
    fn thumb(&self, start: bool, at: f32, focus: &FocusHandle, cx: &App) -> AnyElement {
        let c = colors(cx);
        let state = self.state.read(cx);
        let range = state.value().is_range();
        let ring = c.ring.opacity(0.5);
        // `disabled:opacity-50` is of the whole slider: a thumb that let the line through would
        // show it, so it is painted as it is seen.
        let seen = |color: Hsla| {
            if self.disabled {
                mixed(color, c.background, 0.5)
            } else {
                color
            }
        };
        let outline = Outline::from(THUMB / 2.);
        // The original's own ring never shows in a browser: Base UI gives the focus to an `<input>` inside the thumb. Without it nobody sees which thumb the keys move.
        let focused = focus.clone();
        let focus_line = lines_while(outline, vec![(RING, ring)], None, move |window| {
            focused.is_focused(window) && window.last_input_was_keyboard()
        });
        // `size-3 rounded-full border border-ring bg-white`
        let dot = div()
            .relative()
            .flex_none()
            .size(THUMB)
            .rounded_full()
            .border_1()
            .border_color(seen(c.ring))
            .bg(seen(white()))
            .debug_selector(|| if start { "slider-start" } else { "slider-end" }.into())
            .child(focus_line);
        // `hover:ring-3 active:ring-3 ring-ring/50`
        let halo = div()
            .id("ring")
            .absolute()
            .top(REACH - RING)
            .left(REACH - RING)
            .size(THUMB + RING * 2.)
            .rounded_full()
            .border(RING)
            .border_color(transparent_black())
            .when(!self.disabled, |halo| {
                halo.group_hover("thumb", |halo| halo.border_color(ring))
                    .group_active("thumb", |halo| halo.border_color(ring))
            });
        let middle = -(THUMB / 2. + REACH);
        let place = from_start(div().absolute(), at, self.axis, self.rtl);
        let place = match self.axis {
            Axis::Vertical => place.left(LINE / 2. + middle).mb(middle),
            Axis::Horizontal if self.rtl => place.top(LINE / 2. + middle).mr(middle),
            Axis::Horizontal => place.top(LINE / 2. + middle).ml(middle),
        };
        let thumb = SliderThumb::new(&self.state)
            .axis(self.axis)
            .start(start)
            .disabled(self.disabled)
            .group("thumb")
            .capture_any_mouse_down({
                let kept = self.kept.clone();
                move |_, _, cx| kept.update(cx, |kept, _| kept.start_last = start)
            })
            .size(THUMB + REACH * 2.)
            .flex()
            .items_center()
            .justify_center()
            .child(halo)
            .child(dot);
        if !range {
            return place.child(thumb).into_any_element();
        }
        let (min, max) = (state.min_value(), state.max_value());
        let step = state.accessibility_step();
        let value = state.value();
        // The other thumb is where this one stops.
        let (value, least, most) = if start {
            (value.start(), min, value.end())
        } else {
            (value.end(), value.start(), max)
        };
        let back = if self.rtl { "right" } else { "left" };
        let thumb = thumb
            .role(Role::Slider)
            .when_some(self.label.clone(), |thumb, label| thumb.aria_label(label))
            .aria_numeric_value(value.into())
            .aria_min_numeric_value(least.into())
            .aria_max_numeric_value(most.into())
            .aria_numeric_value_step(step.into());
        if self.disabled {
            return place.child(thumb).into_any_element();
        }
        let state = self.state.clone();
        let thumb = thumb
            .track_focus(focus)
            .on_key_down(move |event, window, cx| {
                let Some(by) = moved_by(event, back, step, max - min) else {
                    return;
                };
                // gpui-base stops it at the other thumb.
                state.update(cx, |state, cx| state.step_thumb(start, by, window, cx));
                cx.stop_propagation();
            });
        place.child(thumb).into_any_element()
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let kept = self.kept(window, cx);
        let (state, [end_focus, start_focus]) = {
            let kept = kept.read(cx);
            (kept.state.clone(), kept.focus.clone())
        };
        let axis = match self.orientation {
            SliderOrientation::Horizontal => Axis::Horizontal,
            SliderOrientation::Vertical => Axis::Vertical,
        };
        let rtl = LayoutDirection::global(cx).is_rtl();
        let range = state.read(cx).value().is_range();
        let at = state.read(cx).percentage();
        let c = colors(cx);
        let half = THUMB / 2.;

        // `rounded-full bg-muted`, `h-1 w-full`, `w-1 h-full`
        let track = div()
            .absolute()
            .map(|track| match axis {
                Axis::Horizontal => track.left_0().right_0().top(half - LINE / 2.).h(LINE),
                Axis::Vertical => track.top_0().bottom_0().left(half - LINE / 2.).w(LINE),
            })
            .rounded_full()
            .bg(c.muted)
            .debug_selector(|| "slider-track".into())
            .when(self.disabled, |track| track.opacity(0.5));
        // `bg-primary`: from the line's own start, or from one thumb to the other. The line cuts
        // it round there (`overflow-hidden rounded-full`), so it is round by itself; its other end
        // is under a thumb.
        let primary = if self.disabled {
            mixed(c.primary, c.background, 0.5)
        } else {
            c.primary
        };
        let bar = div()
            .absolute()
            .bg(primary)
            .debug_selector(|| "slider-bar".into());
        let bar = match axis {
            Axis::Horizontal => bar.top_0().bottom_0(),
            Axis::Vertical => bar.left_0().right_0(),
        };
        let bar = if range {
            from_start(bar, at.start, axis, rtl)
        } else {
            match axis {
                Axis::Vertical => bar.bottom(-half),
                Axis::Horizontal if rtl => bar.right(-half),
                Axis::Horizontal => bar.left(-half),
            }
            .rounded_full()
        };
        let bar = match axis {
            Axis::Vertical => bar.top(relative(1. - at.end)),
            Axis::Horizontal if rtl => bar.left(relative(1. - at.end)),
            Axis::Horizontal => bar.right(relative(1. - at.end)),
        };

        // At the end of the line only the start's thumb can be moved.
        let start_over =
            at.start >= at.end && at.end > 0. && (at.end >= 1. || kept.read(cx).start_last);
        let thumbs = Thumbs {
            kept,
            state: state.clone(),
            axis,
            rtl,
            disabled: self.disabled,
            label: self.accessibility_label.clone(),
        };
        // `thumbAlignment="edge"`: the thumbs go from edge to edge, so their middles stop half a
        // thumb before.
        let inside = SliderIndicator::new(&state)
            .absolute()
            .map(|inside| match axis {
                Axis::Horizontal => inside.left(half).right(half).top(half - LINE / 2.).h(LINE),
                Axis::Vertical => inside.top(half).bottom(half).left(half - LINE / 2.).w(LINE),
            })
            .child(bar)
            .children(
                (range && !start_over).then(|| thumbs.thumb(true, at.start, &start_focus, cx)),
            )
            .child(thumbs.thumb(false, at.end, &end_focus, cx))
            .children(
                (range && start_over).then(|| thumbs.thumb(true, at.start, &start_focus, cx)),
            );
        // One can press beside the line as far as a thumb goes.
        let area = BaseSliderTrack::new(&state)
            .axis(axis)
            .disabled(self.disabled)
            .absolute()
            .map(|area| match axis {
                Axis::Horizontal => area.left_0().right_0().top(LINE / 2. - half).h(THUMB),
                Axis::Vertical => area.top_0().bottom_0().left(LINE / 2. - half).w(THUMB),
            })
            // The keyboard stays where it is, as with every control that is pressed.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(track)
            .child(inside);

        // `data-horizontal:w-full data-vertical:h-full data-vertical:min-h-40`
        let base = dressed(self.base, |base| {
            let base = base.relative().flex_none();
            match axis {
                Axis::Horizontal => base.w_full().h(LINE),
                Axis::Vertical => base.h_full().min_h(rem(10.)).w(LINE),
            }
        });
        base.child(
            BaseSlider::new(&state)
                .axis(axis)
                .disabled(self.disabled)
                .size_full()
                .when_some(self.accessibility_label, |slider, label| {
                    slider.accessibility_label(label)
                })
                .when(!range && !self.disabled, |slider| {
                    slider.track_focus(&end_focus)
                })
                .child(area),
        )
    }
}
