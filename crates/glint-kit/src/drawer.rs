//! `drawer`: a sheet that one can drag away. It comes from any edge, stops at heights of its own if
//! it is told to, and steps back behind a drawer that opens from it.
//!
//! ```ignore
//! Drawer::new("goal")
//!     .show_swipe_handle(true)
//!     .trigger(DrawerTrigger::new(Button::new("open").outline().label("Open")))
//!     .content(
//!         DrawerContent::new()
//!             .child(DrawerHeader::new().child(DrawerTitle::new().child("Move goal")))
//!             .child(DrawerFooter::new().child(DrawerClose::new(Button::new("ok").label("Done")))),
//!     )
//! ```
//!
//! With the mouse it is dragged by its [`DrawerSwipeHandle`], as in the original: a press in its
//! content is the content's. Half of its size, or a quick flick, closes it. The numbers of the
//! drag are Base UI's.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::ElementExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, CursorStyle, Div, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, RenderOnce, SharedString, Styled as _, WeakEntity, Window,
    black, canvas, div, px, relative,
};
use smallvec::SmallVec;

pub use crate::layer::LayerHandle as DrawerHandle;

use crate::collapsible::{Openness, opens};
use crate::context::{current, provide};
use crate::layer::{
    self, Layer, Manner, Standing, Ways, Within, closes, pressed, presses, toggles,
};
use crate::moving::{Curve, Moving, OUT, takes};
use crate::part::{dressed, part};
use crate::sheet::{description, title};
use crate::tokens::{self, TEXT_SM, colors, rem};

/// `duration-450 ease-[cubic-bezier(0.22,1,0.36,1)]`.
const COMES: Duration = Duration::from_millis(450);
/// `ease-[cubic-bezier(0.32,0.72,0,1)]`: the window behind it darkens so.
const DARKENS: Curve = [0.32, 0.72, 0., 1.];
/// `calc(var(--drawer-swipe-strength)*400ms)`: how long it takes to leave.
const LEAVES: Duration = Duration::from_millis(400);
/// `transition-opacity duration-300 ease-[cubic-bezier(0.45,1.005,0,1.005)]`: the words of one
/// that steps back.
const WORDS: (Curve, Duration) = ([0.45, 1.005, 0., 1.005], Duration::from_millis(300));
/// `100%+2px`: how far beyond the edge a closed one is.
const BEYOND: f32 = 2.;
/// `--bleed:3rem`: how far it goes on beyond the edge, for a drag the other way.
const BLEED: Pixels = rem(3.);
/// `--peek:1rem`: how far one shows from behind the next.
const PEEK: Pixels = rem(1.);
/// `--stack-step:0.05`: how much smaller each is than the one before it.
const STEP: f32 = 0.05;
/// `brightness-95`, as a black of this opacity over it.
const DIM: f32 = 0.05;
/// `--drawer-overlay-min-opacity:0.5`, of one that has heights to stop at.
const LEAST_VEIL: f32 = 0.5;

/// Base UI's `MIN_SWIPE_THRESHOLD`.
const LEAST_DRAG: f32 = 10.;
/// `FAST_SWIPE_VELOCITY` and `SNAP_VELOCITY_THRESHOLD`, in pixels a millisecond.
const FAST: f32 = 0.5;
/// `SNAP_VELOCITY_MULTIPLIER`: how far a flick carries, in milliseconds of its speed.
const CARRIES: f32 = 300.;
/// `MAX_SNAP_VELOCITY`, `MAX_SWIPE_RELEASE_VELOCITY`.
const MOST_SPEED: f32 = 4.;
/// `MIN_SWIPE_RELEASE_VELOCITY`.
const LEAST_SPEED: f32 = 0.2;
/// `MIN_SWIPE_RELEASE_DURATION_MS`, `MAX_SWIPE_RELEASE_DURATION_MS`.
const RELEASE: (f32, f32) = (80., 360.);
/// `MIN_SWIPE_RELEASE_SCALAR`.
const LEAST_STRENGTH: f32 = 0.1;
/// `MIN_VELOCITY_DURATION_MS`: a drag shorter than this is taken for as long.
const SHORTEST: f32 = 50.;
/// `MIN_RELEASE_VELOCITY_DURATION_MS`: the least time between two places of the pointer.
const SAMPLE: f32 = 4.;
/// `MAX_RELEASE_VELOCITY_AGE_MS`: a pointer that rested longer has no speed any more.
const RESTED: Duration = Duration::from_millis(80);

/// Where a drawer goes when one drags it away: the edge it stands along.
///
/// shadcn: `swipeDirection`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawerDirection {
    /// It stands at the bottom.
    #[default]
    Down,
    /// It stands at the top.
    Up,
    /// It stands at the left.
    Left,
    /// It stands at the right.
    Right,
}

impl DrawerDirection {
    /// Whether it is as wide as the window: `data-swipe-axis=y`.
    fn is_vertical(self) -> bool {
        matches!(self, Self::Down | Self::Up)
    }

    /// How much of `moved` leads out of the window.
    fn along(self, moved: Point<Pixels>) -> f32 {
        match self {
            Self::Down => moved.y.as_f32(),
            Self::Up => -moved.y.as_f32(),
            Self::Left => -moved.x.as_f32(),
            Self::Right => moved.x.as_f32(),
        }
    }
}

/// A height a drawer from the top or the bottom stops at.
///
/// shadcn: an entry of `snapPoints`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawerSnapPoint {
    /// This part of the window's height, up to 1.
    Part(f32),
    /// This high.
    Height(Pixels),
}

type OnSnap = Rc<dyn Fn(&DrawerSnapPoint, &mut Window, &mut App)>;

/// A drawer over the window while it is open, and what opens it.
///
/// shadcn: `Drawer`.
#[derive(IntoElement)]
pub struct Drawer {
    id: ElementId,
    opens: Openness,
    handle: Option<DrawerHandle>,
    label: Option<SharedString>,
    trigger: Option<DrawerTrigger>,
    content: Option<DrawerContent>,
    direction: DrawerDirection,
    modal: bool,
    swipe_handle: bool,
    snap_points: Vec<DrawerSnapPoint>,
    snap_point: Option<DrawerSnapPoint>,
    on_snap_point_change: Option<OnSnap>,
}
opens!(Drawer);

impl Drawer {
    /// A closed one at the bottom, until its trigger, its handle or its owner says otherwise.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            opens: Openness::default(),
            handle: None,
            label: None,
            trigger: None,
            content: None,
            direction: DrawerDirection::Down,
            modal: true,
            swipe_handle: false,
            snap_points: Vec::new(),
            snap_point: None,
            on_snap_point_change: None,
        }
    }

    /// What opens and closes it from elsewhere.
    pub fn handle(mut self, handle: DrawerHandle) -> Self {
        self.handle = Some(handle);
        self
    }

    /// The name assistive technology reads: its title.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The button that opens it, drawn where the drawer is written.
    pub fn trigger(mut self, trigger: DrawerTrigger) -> Self {
        self.trigger = Some(trigger);
        self
    }

    /// What it shows.
    pub fn content(mut self, content: DrawerContent) -> Self {
        self.content = Some(content);
        self
    }

    /// Where it is dragged away to, and so the edge it stands along (`swipeDirection`).
    pub fn swipe_direction(mut self, direction: DrawerDirection) -> Self {
        self.direction = direction;
        self
    }

    /// Whether it darkens the window and keeps it out of reach while it is open. One that does not
    /// closes on a press beside it all the same.
    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    /// Whether it has the bar one drags it by (`showSwipeHandle`).
    pub fn show_swipe_handle(mut self, show: bool) -> Self {
        self.swipe_handle = show;
        self
    }

    /// The heights it stops at, for one at the top or the bottom. It opens at the first.
    pub fn snap_points(mut self, points: impl IntoIterator<Item = DrawerSnapPoint>) -> Self {
        self.snap_points = points.into_iter().collect();
        self
    }

    /// The height it stops at now, for an owner that keeps it (`snapPoint`).
    pub fn snap_point(mut self, point: DrawerSnapPoint) -> Self {
        self.snap_point = Some(point);
        self
    }

    /// Told as it stops at another height.
    pub fn on_snap_point_change(
        mut self,
        tell: impl Fn(&DrawerSnapPoint, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_snap_point_change = Some(Rc::new(tell));
        self
    }
}

/// The pointer that holds a drawer.
#[derive(Clone, Copy)]
struct Held {
    from: Point<Pixels>,
    since: Instant,
    /// How far it has gone, out of the window being more than nothing.
    moved: f32,
    /// When it moved last, and how fast.
    last: Instant,
    speed: f32,
}

/// What a drawer keeps beside its [`Layer`].
struct Pulled {
    held: Option<Held>,
    /// As it was laid out last, without what a stack makes of it: its height, or its width.
    size: Rc<Cell<Option<Pixels>>>,
    snap: Option<DrawerSnapPoint>,
    /// How much of its time it takes to leave (`--drawer-swipe-strength`).
    strength: f32,
    open: bool,
    /// How far it is dragged away, for the one behind it.
    progress: f32,
    /// A drawer that was opened from this one.
    inner: Option<WeakEntity<Self>>,
    /// How many are in front of it, on its way there.
    behind: Moving,
    height: Option<Moving>,
    words: Moving,
    /// Where its trigger was pressed last: that is no press beside the drawer.
    own_press: Rc<Cell<Option<Point<Pixels>>>>,
}

/// What is in front of a drawer.
#[derive(Clone, Copy, Default)]
struct Front {
    count: u8,
    size: Option<Pixels>,
    progress: f32,
    held: bool,
}

impl Pulled {
    fn new(cx: &mut Context<Self>) -> Self {
        let now = cx.background_executor().now();
        Self {
            held: None,
            size: Rc::default(),
            snap: None,
            strength: 1.,
            open: false,
            progress: 0.,
            inner: None,
            own_press: Rc::default(),
            behind: Moving::at(0., now),
            height: None,
            words: Moving::at(1., now),
        }
    }

    /// The drawers in front of this one, itself not counted.
    fn front(&self, cx: &App) -> Front {
        let inner = self.inner.as_ref().and_then(WeakEntity::upgrade);
        let Some(inner) = inner.as_ref().map(|inner| inner.read(cx)) else {
            return Front::default();
        };
        if !inner.open {
            return Front::default();
        }
        let next = inner.front(cx);
        Front {
            count: next.count.saturating_add(1),
            size: next.size.or_else(|| inner.size.get()),
            progress: inner.progress,
            held: inner.held.is_some(),
        }
    }
}

/// Where a drawer with heights to stop at stands, in pixels from fully open.
struct Snaps {
    /// Each height with how much of the drawer is out of the window then.
    points: SmallVec<[(DrawerSnapPoint, f32); 3]>,
    /// The drawer's own height.
    size: f32,
}

impl Snaps {
    /// None for a drawer that has nowhere to stop.
    fn new(points: &[DrawerSnapPoint], size: f32, window: f32) -> Option<Self> {
        let mut found: SmallVec<[(DrawerSnapPoint, f32); 3]> = SmallVec::new();
        // From the last on: of two that are a pixel apart, the last counts.
        for point in points.iter().rev() {
            let height = match *point {
                DrawerSnapPoint::Part(part) => part * window,
                DrawerSnapPoint::Height(height) => height.as_f32(),
            };
            let offset = size - height.min(window).min(size).max(0.);
            if !found.iter().any(|(_, other)| (other - offset).abs() <= 1.) {
                found.push((*point, offset));
            }
        }
        found.reverse();
        (!found.is_empty()).then_some(Self {
            points: found,
            size,
        })
    }

    /// How much is out of the window at `point`, or at the height nearest to it.
    fn offset(&self, point: Option<DrawerSnapPoint>) -> f32 {
        let same = point.and_then(|point| self.points.iter().find(|(other, _)| *other == point));
        same.or(self.points.first())
            .map_or(0., |(_, offset)| *offset)
    }

    fn nearest(&self, offset: f32) -> Option<(DrawerSnapPoint, f32)> {
        let far = |(_, other): &(DrawerSnapPoint, f32)| (other - offset).abs();
        self.points
            .iter()
            .copied()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    /// How far a drawer at `offset` is from its greatest height to the next one.
    fn progress(&self, offset: f32) -> Option<f32> {
        let mut offsets: SmallVec<[f32; 3]> =
            self.points.iter().map(|(_, offset)| *offset).collect();
        offsets.sort_by(f32::total_cmp);
        let [most, next, ..] = offsets[..] else {
            return None;
        };
        Some(((offset - most) / (next - most)).clamp(0., 1.))
    }

    /// Where a drag that began at `from` and went by `moved` lets go: at a height, or nowhere.
    fn lets_go(&self, from: f32, moved: f32, speed: f32) -> Option<DrawerSnapPoint> {
        let carried = if speed.abs() >= FAST {
            speed.clamp(-MOST_SPEED, MOST_SPEED) * CARRIES
        } else {
            0.
        };
        let dragged = (from + moved).min(self.size).max(0.);
        let target = (dragged + carried).min(self.size).max(0.);
        let (point, offset) = self.nearest(target)?;
        let flung = speed >= FAST && moved > 0.;
        let nearer_the_edge = (target - self.size).abs() < (target - offset).abs();
        (!flung && !nearer_the_edge).then_some(point)
    }
}

/// What a drag of `moved` does to a drawer that rests at `offset`: past its place it gives way less
/// and less.
fn gives_way(offset: f32, moved: f32) -> f32 {
    let next = offset + moved;
    if next >= 0. { next } else { -(-next).sqrt() }
}

/// `--drawer-swipe-strength`: how much of its time a drawer that is let go takes for the way that
/// is `left`, at its `speed`.
fn strength(left: f32, speed: f32) -> f32 {
    if left <= 0. || speed <= LEAST_SPEED {
        return 1.;
    }
    let (least, most) = RELEASE;
    let takes = (left / speed.min(MOST_SPEED)).clamp(least, most);
    LEAST_STRENGTH + (takes - least) / (most - least) * (1. - LEAST_STRENGTH)
}

/// What the parts of a drawer know of it.
struct Pull {
    layer: Entity<Layer>,
    state: Entity<Pulled>,
    direction: DrawerDirection,
    /// How it lies among the drawers in front of it; none when nothing is or was there.
    behind: f32,
    height: Option<f32>,
    words: f32,
    stacked: bool,
}

impl RenderOnce for Drawer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let layer = layer::state(&self.id, window, cx);
        let state =
            window.use_keyed_state((self.id.clone(), "pulled"), cx, |_, cx| Pulled::new(cx));
        let handle = layer::handle_of(&layer, self.handle, self.opens, cx);
        let around = current::<Pull>();
        let viewport = window.viewport_size();
        let vertical = self.direction.is_vertical();
        // `h-[100dvh]` under `max-h-[calc(100dvh-6rem)]`
        let snapping = vertical && !self.snap_points.is_empty();
        let tall = (viewport.height - rem(6.)).max(px(0.));
        let size = if snapping {
            Some(tall)
        } else {
            state.read(cx).size.get()
        };
        let whole = size.map_or_else(
            || {
                if vertical {
                    viewport.height
                } else {
                    viewport.width
                }
                .as_f32()
            },
            |size| size.as_f32(),
        );
        let snaps = snapping
            .then(|| Snaps::new(&self.snap_points, whole, viewport.height.as_f32()))
            .flatten();

        let open = handle.is_open();
        let was = state.read(cx).open;
        if open != was {
            let inner = state.downgrade();
            if let Some(around) = &around {
                // Only remembered here: the one around is told once this frame is drawn.
                #[cfg_attr(dylint_lib = "lints", allow(entity_update_in_render))]
                around.state.update(cx, |outer, cx| {
                    let known = outer.inner.as_ref() == Some(&inner);
                    if !known {
                        outer.inner = Some(inner);
                        cx.observe_release(&state, |_, _, cx| cx.notify()).detach();
                    }
                });
                // It was drawn before this one, and steps back in the next frame.
                let outer = around.state.clone();
                cx.defer(move |cx| outer.update(cx, |_, cx| cx.notify()));
            }
        }
        let rest = snaps.as_ref().map_or(0., |snaps| {
            snaps.offset(self.snap_point.or(state.read(cx).snap))
        });
        let far = whole + BEYOND;
        let veil = |progress: f32| {
            let least = if snapping { LEAST_VEIL } else { 0. };
            (1. - progress).max(least)
        };
        let rests = snaps.as_ref().and_then(|snaps| snaps.progress(rest));
        let held = state.update(cx, |state, _| {
            if open && !was {
                // The next one leaves in its own time, whatever threw the last one out.
                state.strength = 1.;
                state.snap = None;
            }
            state.open = open;
            if !open {
                state.held = None;
                state.progress = 0.;
            }
            state.held
        });
        if let Some(held) = held {
            let offset = gives_way(rest, held.moved);
            let progress = snaps
                .as_ref()
                .and_then(|snaps| snaps.progress(offset.max(0.)))
                .unwrap_or_else(|| (held.moved / whole).clamp(0., 1.));
            // Where the pointer holds it, for this very frame: nobody is told.
            #[cfg_attr(dylint_lib = "lints", allow(entity_update_in_render))]
            state.update(cx, |state, _| state.progress = progress);
            // The same.
            #[cfg_attr(dylint_lib = "lints", allow(entity_update_in_render))]
            layer.update(cx, |layer, cx| {
                let now = cx.background_executor().now();
                layer.shown = Moving::at(1. - offset / far, now);
                layer.veil = Moving::at(veil(progress), now);
            });
        }
        let out = LEAVES.mul_f32(state.read(cx).strength);
        let ways = Ways {
            surface: (OUT, if open { COMES } else { out }),
            veil: (DARKENS, if open { COMES } else { out }),
            rest: (1. - rest / far, veil(rests.unwrap_or(0.))),
            held: held.is_some(),
        };
        let standing = Standing::new(layer.clone(), handle.clone(), ways, window, cx);

        let own_press = state.read(cx).own_press.clone();
        let trigger = self.trigger.map(|trigger| {
            let own_press = own_press.clone();
            pressed(trigger.button, trigger.on_click, toggles(handle.clone()))
                .open(standing.open)
                .capture_any_mouse_down(move |event, _, _| own_press.set(Some(event.position)))
        });
        let content = self.content.filter(|_| !standing.is_gone(cx));
        let drawer = content.map(|mut content| {
            content.direction = self.direction;
            content.swipe_handle = self.swipe_handle;
            content.snaps = snapping;
            if !self.modal {
                content.focus = Some(layer.read(cx).focus.clone());
            }
            let pull = steps_back(&state, layer, self.direction, vertical, window, cx);
            let follow = held.map(|_| {
                let release = Release {
                    state: state.clone(),
                    handle: handle.clone(),
                    direction: self.direction,
                    whole,
                    rest,
                    snaps,
                    tell: self.on_snap_point_change,
                };
                follow_pointer(release)
            });
            let surface = div()
                .absolute()
                .inset_0()
                .child(provide(Rc::new(pull), content))
                .children(follow);
            let manner = Manner {
                modal: self.modal,
                label: self.label,
                own_press,
            };
            let overlay = DrawerOverlay::new().opacity(standing.veil);
            layer::over_the_window(
                &self.id,
                &standing,
                manner,
                overlay.into_any_element(),
                surface.into_any_element(),
                window,
                cx,
            )
        });
        // By itself it takes no room.
        div()
            .when(trigger.is_none(), |div| div.absolute())
            .children(trigger)
            .children(drawer)
    }
}

/// How the drawer of `state` lies behind those that were opened from it.
fn steps_back(
    state: &Entity<Pulled>,
    layer: Entity<Layer>,
    direction: DrawerDirection,
    vertical: bool,
    window: &mut Window,
    cx: &mut App,
) -> Pull {
    let front = state.read(cx).front(cx);
    let now = cx.background_executor().now();
    // `data-nested-drawer-swiping:duration-0`
    let time = |time: Duration, cx: &App| {
        if front.held {
            Duration::ZERO
        } else {
            takes(time, cx)
        }
    };
    let (moves, words) = (time(COMES, cx), time(WORDS.1, cx));
    let (pull, moving) = state.update(cx, |state, _| {
        let behind = (f32::from(front.count) - front.progress).max(0.);
        state.behind.go(behind, moves, now);
        // `group-data-nested-drawer-open:opacity-0 group-data-nested-drawer-swiping:opacity-100`
        let seen = front.count == 0 || front.held;
        state
            .words
            .go_along(WORDS.0, if seen { 1. } else { 0. }, words, now);
        let own = state.size.get().filter(|_| vertical);
        let goal = front.size.filter(|_| vertical).or(own);
        if let (Some(own), Some(goal)) = (own, goal) {
            let height = state
                .height
                .get_or_insert_with(|| Moving::at(own.as_f32(), now));
            height.go(goal.as_f32(), moves, now);
        }
        let moving = state.behind.is_moving(now)
            || state.words.is_moving(now)
            || state.height.is_some_and(|height| height.is_moving(now));
        let stacked = front.count > 0 || moving;
        if !stacked {
            // As high as what is in it again, also when that changes.
            state.height = None;
        }
        let pull = |state_: &Pulled| {
            (
                state_.behind.value(now),
                state_.height.map(|height| height.value(now)),
                state_.words.value(now),
                stacked,
            )
        };
        (pull(state), moving)
    });
    if moving {
        window.request_animation_frame();
    }
    let (behind, height, words, stacked) = pull;
    Pull {
        layer,
        state: state.clone(),
        direction,
        behind,
        height,
        words,
        stacked,
    }
}

/// What letting go of a drawer asks for.
struct Release {
    state: Entity<Pulled>,
    handle: DrawerHandle,
    direction: DrawerDirection,
    whole: f32,
    rest: f32,
    snaps: Option<Snaps>,
    tell: Option<OnSnap>,
}

impl Release {
    /// The pointer came to `position`.
    fn moved(&self, position: Point<Pixels>, cx: &mut App) {
        let direction = self.direction;
        self.state.update(cx, |state, cx| {
            let now = cx.background_executor().now();
            if let Some(held) = &mut state.held {
                let moved = direction.along(position - held.from);
                if (moved - held.moved).abs() < 1. {
                    // Its last move is still what says how fast it goes.
                    return;
                }
                let past = millis(now.saturating_duration_since(held.last)).max(SAMPLE);
                held.speed = (moved - held.moved) / past;
                held.moved = moved;
                held.last = now;
                cx.notify();
            }
        });
    }

    /// The pointer let go.
    fn let_go(&self, window: &mut Window, cx: &mut App) {
        let now = cx.background_executor().now();
        let Some(held) = self.state.update(cx, |state, cx| {
            state.progress = 0.;
            cx.notify();
            state.held.take()
        }) else {
            return;
        };
        if held.moved.abs() < 1. {
            // A press, not a drag: it stays where it is.
            return;
        }
        let lasted = millis(now.saturating_duration_since(held.since)).max(SHORTEST);
        let whole_way = held.moved / lasted;
        let rested = now.saturating_duration_since(held.last) > RESTED;
        let mut speed = if rested { 0. } else { held.speed };
        let closes = match &self.snaps {
            None => {
                let half = (self.whole * 0.5).max(LEAST_DRAG);
                held.moved > 0. && (whole_way >= FAST || held.moved > half)
            }
            Some(snaps) => {
                if speed * held.moved < 0. && held.moved.abs() >= LEAST_DRAG {
                    // A hand that trembled as it let go does not turn the drawer round.
                    speed = whole_way;
                }
                let stops = snaps.lets_go(self.rest, held.moved, speed);
                if let Some(point) = stops {
                    self.state.update(cx, |state, _| state.snap = Some(point));
                    if let Some(tell) = &self.tell {
                        tell(&point, window, cx);
                    }
                }
                stops.is_none()
            }
        };
        if closes {
            let left = self.whole - (self.rest + held.moved);
            let speed = if speed.abs() > 0. { speed } else { whole_way };
            self.state
                .update(cx, |state, _| state.strength = strength(left, speed));
            self.handle.close(window, cx);
        }
    }
}

fn millis(time: Duration) -> f32 {
    time.as_secs_f32() * 1000.
}

/// Listens to the pointer that holds the drawer, wherever it goes.
fn follow_pointer(release: Release) -> impl IntoElement {
    let release = Rc::new(release);
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let moves = release.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                if event.dragging() {
                    moves.moved(event.position, cx);
                } else {
                    // It was let go of where nobody heard of it.
                    moves.let_go(window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.capture() && event.button == MouseButton::Left {
                    release.moved(event.position, cx);
                    release.let_go(window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

presses! {
    /// The button that opens a drawer ([`Drawer::trigger`]).
    ///
    /// shadcn: `DrawerTrigger`.
    DrawerTrigger
}

presses! {
    /// A button that closes the drawer it is in.
    ///
    /// shadcn: `DrawerClose`.
    DrawerClose
}

impl RenderOnce for DrawerTrigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // Outside of a drawer it has nothing to open.
        pressed(self.button, self.on_click, Rc::new(|_, _| {}))
    }
}

impl RenderOnce for DrawerClose {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        pressed(self.button, self.on_click, closes())
    }
}

/// The darkened window behind a drawer.
///
/// shadcn: `DrawerOverlay`.
#[derive(IntoElement)]
pub struct DrawerOverlay {
    base: Div,
}
part!(DrawerOverlay);

impl DrawerOverlay {
    /// One as large as what it is in.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DrawerOverlay {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `fixed inset-0 z-50 min-h-dvh bg-black/10 select-none`
        dressed(self.base, |base| {
            base.absolute().inset_0().bg(tokens::scrim(cx)).occlude()
        })
    }
}

/// The bar one drags a drawer by.
///
/// shadcn: `DrawerSwipeHandle`.
#[derive(IntoElement)]
pub struct DrawerSwipeHandle {
    base: Div,
    direction: Option<DrawerDirection>,
}
part!(DrawerSwipeHandle, styled);

impl DrawerSwipeHandle {
    /// The bar of the drawer it is in.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            direction: None,
        }
    }

    /// Which drawer it is the bar of, for one outside of a [`Drawer`].
    pub fn swipe_direction(mut self, direction: DrawerDirection) -> Self {
        self.direction = Some(direction);
        self
    }
}

impl RenderOnce for DrawerSwipeHandle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let pull = current::<Pull>();
        let direction = self
            .direction
            .or(pull.as_ref().map(|pull| pull.direction))
            .unwrap_or_default();
        let held = pull
            .as_ref()
            .is_some_and(|pull| pull.state.read(cx).held.is_some());
        // `after:shrink-0 after:rounded-full after:bg-muted`, and by the axis `h-1 w-24` or
        // `h-24 w-1`
        let bar = div()
            .debug_selector(|| "drawer-handle-bar".into())
            .flex_none()
            .rounded_full()
            .bg(colors(cx).muted)
            .map(|bar| {
                if direction.is_vertical() {
                    bar.h(rem(0.25)).w(rem(6.))
                } else {
                    bar.w(rem(0.25)).h(rem(6.))
                }
            });
        // `relative z-10 flex shrink-0 cursor-grab active:cursor-grabbing`, by the axis `h-3 w-full
        // justify-center` or `w-3 h-full items-center`, and the bar toward the drawer's content
        let handle = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .map(|base| match direction {
                    DrawerDirection::Down => {
                        base.h(rem(0.75)).w_full().justify_center().items_end()
                    }
                    DrawerDirection::Up => {
                        base.h(rem(0.75)).w_full().justify_center().items_start()
                    }
                    DrawerDirection::Left => {
                        base.w(rem(0.75)).h_full().items_center().justify_start()
                    }
                    DrawerDirection::Right => {
                        base.w(rem(0.75)).h_full().items_center().justify_end()
                    }
                })
                .cursor(if held {
                    CursorStyle::ClosedHand
                } else {
                    CursorStyle::OpenHand
                })
        })
        .child(bar);
        let Some(pull) = pull else {
            return handle;
        };
        let opacity = pull.words;
        handle
            .opacity(opacity)
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                // The keyboard stays where it is.
                window.prevent_default();
                let layer = pull.layer.read(cx);
                let open = layer.open;
                pull.state.update(cx, |state, cx| {
                    if !open || state.front(cx).count > 0 {
                        return;
                    }
                    let now = cx.background_executor().now();
                    state.held = Some(Held {
                        from: event.position,
                        since: now,
                        moved: 0.,
                        last: now,
                        speed: 0.,
                    });
                    cx.notify();
                });
            })
    }
}

/// The surface of a drawer, along its edge.
///
/// shadcn: `DrawerContent`.
#[derive(IntoElement)]
pub struct DrawerContent {
    base: Div,
    children: SmallVec<[AnyElement; 3]>,
    direction: DrawerDirection,
    swipe_handle: bool,
    snaps: bool,
    /// Where a press on it brings the keyboard, in a window that stays in reach.
    focus: Option<FocusHandle>,
}
part!(DrawerContent, children);

impl DrawerContent {
    /// An empty one at the bottom.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
            direction: DrawerDirection::Down,
            swipe_handle: false,
            snaps: false,
            focus: None,
        }
    }

    /// Which edge it stands along, for content outside of a [`Drawer`].
    pub fn swipe_direction(mut self, direction: DrawerDirection) -> Self {
        self.direction = direction;
        self
    }

    /// Whether it has the bar one drags it by, for content outside of a [`Drawer`].
    pub fn show_swipe_handle(mut self, show: bool) -> Self {
        self.swipe_handle = show;
        self
    }
}

impl RenderOnce for DrawerContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = current::<Within>().map_or(1., |within| within.shown);
        let pull = current::<Pull>();
        let direction = self.direction;
        let vertical = direction.is_vertical();
        let viewport = window.viewport_size();
        let tall = (viewport.height - rem(6.)).max(px(0.));
        let own = pull
            .as_ref()
            .and_then(|pull| pull.state.read(cx).size.get());
        let (behind, words) = pull
            .as_ref()
            .map_or((0., 1.), |pull| (pull.behind, pull.words));
        let stacked = pull.as_ref().is_some_and(|pull| pull.stacked);
        let scale = (1. - behind * STEP).clamp(0., 1.);
        let height = pull.as_ref().and_then(|pull| pull.height).map(px);

        // Until it is known how large it is, it is out of sight: as far away as the window is large.
        let size = own.unwrap_or(if vertical {
            viewport.height
        } else {
            viewport.width
        });
        let stack = if vertical {
            height.unwrap_or(size)
        } else {
            size
        };
        // `--translate-y`: out of the window by what is not shown, and back into it by its place in
        // the stack.
        let away = if shown == 1. {
            px(0.)
        } else {
            (size + px(BEYOND)) * (1. - shown)
        };
        let lifted = PEEK * behind + stack * (1. - scale);
        let edge = lifted - away;

        let corner = tokens::rounded_xl(cx);
        let border = colors(cx).border;
        let popover = colors(cx).popover;
        let (text, line) = TEXT_SM;
        let measure = pull.as_ref().map(|pull| {
            let (size, state) = (pull.state.read(cx).size.clone(), pull.state.downgrade());
            // Its border is not in what is measured.
            move |bounds: gpui_kit::Bounds<Pixels>, _: &mut Window, cx: &mut App| {
                let own = if vertical {
                    bounds.size.height
                } else {
                    bounds.size.width
                } + px(1.);
                if size.replace(Some(own)) != Some(own) {
                    // Drawn already: where it goes is for the next frame.
                    let state = state.clone();
                    cx.defer(move |cx| {
                        state.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            }
        });

        // `flex min-h-0 flex-1 flex-col overflow-hidden rounded-[inherit]`
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .opacity(words)
            .children(self.children);
        let handle = self.swipe_handle.then(|| {
            DrawerSwipeHandle::new()
                .swipe_direction(direction)
                .debug_selector(|| "drawer-swipe-handle".into())
        });
        // `order-last`
        let last = matches!(direction, DrawerDirection::Up | DrawerDirection::Left);
        let (first, last) = if last { (None, handle) } else { (handle, None) };
        let inside = div()
            .flex()
            .flex_none()
            .map(|inside| {
                if vertical {
                    inside
                        .flex_col()
                        .when(stacked, |inside| inside.w(viewport.width))
                        .when(!stacked, |inside| inside.w_full())
                        .map(|inside| {
                            if self.snaps {
                                inside.h(tall - px(1.))
                            } else {
                                inside.max_h(tall - px(1.))
                            }
                        })
                } else {
                    // `flex-row`
                    inside
                        .h_full()
                        .when(stacked, |inside| inside.w((size - px(1.)).max(px(0.))))
                        .when(!stacked, |inside| inside.w_full())
                }
            })
            .children(first)
            .child(content)
            .children(last)
            .when_some(measure.filter(|_| !stacked), |inside, measure| {
                inside.on_prepaint(measure)
            });

        // `w-(--drawer-content-width)`: 75%, and `sm:` 24 rem
        let wide = tokens::is_wide(window, 40.);
        // `after:bg-popover`: the drawer goes on beyond the edge it stands along.
        let bleed = div().absolute().bg(popover).map(|bleed| match direction {
            DrawerDirection::Down => bleed.left_0().right_0().top_full().h(BLEED),
            DrawerDirection::Up => bleed.left_0().right_0().bottom_full().h(BLEED),
            DrawerDirection::Left => bleed.top_0().bottom_0().right_full().w(BLEED),
            DrawerDirection::Right => bleed.top_0().bottom_0().left_full().w(BLEED),
        });
        let narrower = |full: Pixels| full * ((1. - scale) / 2.);
        // `fixed z-50 flex flex-col bg-popover text-sm text-popover-foreground`, and by the
        // direction `inset-x-0 bottom-0 rounded-t-xl border-t` and the like
        dressed(self.base, |base| {
            base.absolute()
                .flex()
                .flex_col()
                .items_center()
                .bg(popover)
                .text_color(colors(cx).popover_foreground)
                .text_size(text)
                .line_height(line)
                .border_color(border)
                .map(|base| match direction {
                    DrawerDirection::Down => base
                        .bottom(edge)
                        .rounded_tl(corner)
                        .rounded_tr(corner)
                        .border_t_1(),
                    DrawerDirection::Up => base
                        .top(edge)
                        .rounded_bl(corner)
                        .rounded_br(corner)
                        .border_b_1(),
                    DrawerDirection::Left => base
                        .left(edge)
                        .rounded_tr(corner)
                        .rounded_br(corner)
                        .border_r_1(),
                    DrawerDirection::Right => base
                        .right(edge)
                        .rounded_tl(corner)
                        .rounded_bl(corner)
                        .border_l_1(),
                })
                .map(|base| match (vertical, stacked) {
                    (true, false) => base.left_0().right_0(),
                    (false, false) => base
                        .top_0()
                        .bottom_0()
                        .when(wide, |base| base.w(rem(24.)))
                        .when(!wide, |base| base.w(relative(0.75))),
                    (true, true) => base
                        .left(narrower(viewport.width))
                        .w(viewport.width * scale)
                        .h(stack * scale),
                    (false, true) => base
                        .top(narrower(viewport.height))
                        .h(viewport.height * scale)
                        .w(size * scale),
                })
        })
        .occlude()
        // `data-nested-drawer-open:overflow-hidden`
        .when(stacked, |drawer| drawer.overflow_hidden())
        .child(inside)
        .when(!stacked && pull.is_some(), |drawer| drawer.child(bleed))
        // `data-nested-drawer-open:brightness-95`
        .when(behind > 0., |drawer| {
            drawer.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(black().opacity(DIM * behind.min(1.))),
            )
        })
        .when_some(self.focus, |drawer, focus| {
            drawer.on_any_mouse_down(move |_, window, cx| {
                if !window.default_prevented() && !focus.contains_focused(window, cx) {
                    focus.focus(window, cx);
                    window.prevent_default();
                }
            })
        })
    }
}

/// The title and the description of a drawer.
///
/// shadcn: `DrawerHeader`.
#[derive(IntoElement)]
pub struct DrawerHeader {
    base: Div,
}
part!(DrawerHeader);

impl DrawerHeader {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DrawerHeader {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let vertical = current::<Pull>().is_none_or(|pull| pull.direction.is_vertical());
        // `flex shrink-0 flex-col gap-0.5 p-4 pb-0 group-data-[swipe-axis=y]:text-center
        // md:text-left`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .flex_col()
                .gap(rem(0.125))
                .p(rem(1.))
                .pb_0()
                .when(vertical && !tokens::is_wide(window, 48.), |base| {
                    base.text_center()
                })
        })
    }
}

/// The buttons of a drawer, at its end.
///
/// shadcn: `DrawerFooter`.
#[derive(IntoElement)]
pub struct DrawerFooter {
    base: Div,
}
part!(DrawerFooter);

impl DrawerFooter {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DrawerFooter {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `mt-auto flex shrink-0 flex-col gap-2 p-4 pt-0`
        dressed(self.base, |base| {
            base.mt_auto()
                .flex()
                .flex_none()
                .flex_col()
                .gap(rem(0.5))
                .p(rem(1.))
                .pt_0()
        })
    }
}

/// What a drawer is.
///
/// shadcn: `DrawerTitle`.
#[derive(IntoElement)]
pub struct DrawerTitle {
    base: Div,
}
part!(DrawerTitle);

impl DrawerTitle {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DrawerTitle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        title(self.base, cx)
    }
}

/// A sentence or two under the title.
///
/// shadcn: `DrawerDescription`.
#[derive(IntoElement)]
pub struct DrawerDescription {
    base: Div,
}
part!(DrawerDescription);

impl DrawerDescription {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DrawerDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        description(self.base, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snaps() -> Snaps {
        let points = [
            DrawerSnapPoint::Height(px(200.)),
            DrawerSnapPoint::Part(0.5),
            DrawerSnapPoint::Part(1.),
        ];
        Snaps::new(&points, 900., 1000.).expect("three heights")
    }

    #[test]
    fn a_drawer_stops_at_the_height_it_is_let_go_near() {
        let snaps = snaps();
        let offsets: Vec<f32> = snaps.points.iter().map(|(_, offset)| *offset).collect();
        assert_eq!(offsets, [700., 400., 0.], "of a drawer 900 high");
        let half = DrawerSnapPoint::Part(0.5);
        assert_eq!(snaps.lets_go(700., -200., 0.), Some(half));
        assert_eq!(
            snaps.lets_go(400., -100., -1.),
            Some(DrawerSnapPoint::Part(1.)),
            "flung up"
        );
        assert_eq!(snaps.lets_go(700., 150., 0.), None, "nearer to the edge");
        assert_eq!(snaps.lets_go(0., 30., 0.6), None, "flung away");
        assert_eq!(snaps.lets_go(0., 30., 0.1), Some(DrawerSnapPoint::Part(1.)));
    }

    #[test]
    fn a_drawer_past_its_place_gives_way_less() {
        assert_eq!(gives_way(0., 40.), 40.);
        assert_eq!(gives_way(0., -100.), -10.);
        assert_eq!(gives_way(50., -150.), -10.);
    }

    #[test]
    fn a_flung_drawer_leaves_faster() {
        assert_eq!(strength(300., 0.1), 1., "it was let go, not flung");
        assert_eq!(strength(300., 10.), LEAST_STRENGTH, "80 ms is the least");
        assert_eq!(strength(3000., 1.), 1., "360 ms the most");
        assert!(strength(200., 1.) < 0.6);
    }
}
