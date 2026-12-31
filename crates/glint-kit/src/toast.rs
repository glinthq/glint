//! `toast`: what the application says by itself, as cards in a corner that lie one on another.
//!
//! ```ignore
//! let toaster = cx.new(|cx| Toaster::new(cx));
//! toaster.update(cx, |toaster, cx| {
//!     toaster.show(1, ToastOptions::new("Saved").kind(ToastType::Success), cx);
//! });
//! // At the root of the window, where its corner is:
//! div().absolute().top_4().right_4().child(toaster)
//! ```
//!
//! The newest lies in front. Behind it the edges of two more show, each a tenth narrower, and
//! under the pointer the stack opens. shadcn's stands at the bottom and grows upwards; this one
//! hangs from the top and is its mirror image. `sonner` is this stack with another look.
//!
//! In shadcn's the icon, the button and the × stand in the middle of a toast's height. Here they are
//! level with the first line, as in shadcn's `Alert`, and a button that would make the words narrow
//! goes under them: Glint's toasts say more than a line or two.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, ElementId, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, Window, canvas, div, point, px, size,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::moving::{Curve, EASE, EASE_OUT, Moving, OUT};
use crate::part::{dressed, part};
use crate::spinner::Spinner;
use crate::tokens::{self, TEXT_SM, colors, rem};

/// How wide a toast is (`max-w-sm`).
pub const TOAST_WIDTH: Pixels = rem(24.);
/// Between two in an open stack (`--gap`).
pub const TOAST_GAP: Pixels = rem(0.75);
/// How far one shows from behind the next in a closed stack (`--peek`).
pub const TOAST_PEEK: Pixels = rem(0.75);
/// How much narrower each is than the one before it (`--scale`).
const SHRINK: f32 = 0.1;
/// The height of the × (`size-7`). The icon's place is as high, so that the two are level.
const BESIDE: Pixels = rem(1.75);
/// The margin with which that is level with a line of the words (`text-sm`), over it and under it.
const OVER_LINE: Pixels = rem(-0.25);
/// From the words to the buttons under them.
const UNDER_WORDS: Pixels = rem(0.5);
/// A toast of one line, without the border: `p-4` around the ×.
const LOWEST: Pixels = rem(3.75);
/// `transform_500ms_cubic-bezier(0.22,1,0.36,1),opacity_500ms`.
const MOVES: Duration = Duration::from_millis(500);
/// `height_150ms`.
const GROWS: Duration = Duration::from_millis(150);
/// The words of one that is behind go in `duration-250`.
const WORDS: Duration = Duration::from_millis(250);
/// How many are seen at once (the original's `limit`).
pub const MAX_TOASTS: usize = 3;
/// How long one stays, unless told otherwise (the original's `timeout`).
const TIMEOUT: Duration = Duration::from_secs(5);

/// The numbers in which the looks of a stack differ.
pub(crate) struct Numbers {
    pub(crate) width: Pixels,
    pub(crate) gap: Pixels,
    /// How far each shows from behind the next in a closed stack.
    pub(crate) peek: Pixels,
    /// How much narrower each is than the one before it.
    pub(crate) shrink: f32,
    /// How much of what one loses in height it loses at the edge the stack hangs from.
    pub(crate) pulls: f32,
    /// How far beyond the edge one comes from and goes to, in its own heights.
    pub(crate) beyond: f32,
    /// What one that comes and goes shows of itself there.
    pub(crate) opacity_beyond: f32,
    pub(crate) curve: Curve,
    pub(crate) moves: Duration,
    pub(crate) grows: Duration,
    pub(crate) words: Duration,
    /// How long after it was sent away one is forgotten.
    pub(crate) gone: Duration,
}

const TOAST: Numbers = Numbers {
    width: TOAST_WIDTH,
    gap: TOAST_GAP,
    peek: TOAST_PEEK,
    shrink: SHRINK,
    // The original scales about the edge the stack stands on, then moves it by its peek and by
    // what it lost.
    pulls: 1.,
    // `translateY(150%)`
    beyond: 1.5,
    opacity_beyond: 1.,
    curve: OUT,
    moves: MOVES,
    grows: GROWS,
    words: WORDS,
    gone: MOVES,
};

/// Another look of the stack, which the component of that name hands over: this one knows nothing
/// of it.
pub(crate) struct Look {
    pub(crate) numbers: Numbers,
    /// The icon, the words and the buttons of a toast.
    pub(crate) row: fn(&ToastOptions, Vec<AnyElement>) -> Div,
    pub(crate) close: fn(ElementId, &App) -> Button,
    /// The surface around them: the first says where it stands and what a press on it does.
    pub(crate) card: fn(Stateful<Div>, SmallVec<[AnyElement; 2]>) -> AnyElement,
    /// How far a toast goes when it is taken by this much.
    pub(crate) given: fn(f32) -> f32,
    /// Whether one that was taken this far, in this time, goes when it is let go of.
    pub(crate) is_away: fn(f32, Duration) -> bool,
}

/// What a toast is about: its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastType {
    /// A tick.
    Success,
    /// An i.
    Info,
    /// A triangle.
    Warning,
    /// A red cross.
    Error,
    /// A wheel that turns.
    Loading,
}

type Action = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// What a toast says.
#[derive(Clone)]
pub struct ToastOptions {
    pub(crate) kind: Option<ToastType>,
    pub(crate) title: SharedString,
    pub(crate) description: Option<SharedString>,
    actions: SmallVec<[Action; 1]>,
    changes: bool,
    timeout: Option<Duration>,
}

impl ToastOptions {
    /// A title, for five seconds.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            kind: None,
            title: title.into(),
            description: None,
            actions: SmallVec::new(),
            changes: false,
            timeout: Some(TIMEOUT),
        }
    }

    /// What it is about.
    pub fn kind(mut self, kind: ToastType) -> Self {
        self.kind = Some(kind);
        self
    }

    /// More about it, under the title.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// A button, [`toast_action`]. One stands beside the words, if each of their lines has room
    /// there; else it stands under them, as several do, for which the original has no place, and
    /// as one does under words that change ([`Self::changing`]).
    pub fn action<E: IntoElement>(
        mut self,
        action: impl Fn(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.actions.push(Rc::new(move |window, cx| {
            action(window, cx).into_any_element()
        }));
        self
    }

    /// Its description changes while it stands. The button keeps its place all the while, under the
    /// pointer that is about to press it: it is under the words, however short they are, and the
    /// description is one line, cut where the toast ends.
    pub fn changing(mut self) -> Self {
        self.changes = true;
        self
    }

    /// How long it stays; with none, until it is closed.
    pub fn timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }
}

/// The toast with this id has closed: its time was up, or its × was pressed. It is not said of
/// one that [`Toaster::close`] closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToastClosed(pub u64);

/// A toast under a pressed pointer, which may take it away.
struct Swipe {
    from: Point<Pixels>,
    since: Instant,
    /// Whether it goes up and down, once it is known.
    upright: Option<bool>,
    by: f32,
}

/// How a toast lies: each number is on its way to the next.
struct Pose {
    /// From the stack's edge, in pixels.
    shift: Moving,
    /// Its size, as a part of its own.
    scale: Moving,
    /// Its height before it is scaled.
    height: Moving,
    opacity: Moving,
    /// Of what is in it.
    words: Moving,
    /// How far the pointer has it.
    across: Moving,
    along: Moving,
}

impl Pose {
    fn all(&self) -> [&Moving; 7] {
        [
            &self.shift,
            &self.scale,
            &self.height,
            &self.opacity,
            &self.words,
            &self.across,
            &self.along,
        ]
    }
}

/// Whether the toasts move: unless the person asked for less motion. The theme's switch, which
/// stills what a picture is taken of, does not count here: a toast on its way in or out is a
/// state of the window with its own time.
fn moves(cx: &App) -> bool {
    !cx.reduce_motion()
}

/// What assistive technology reads of a toast.
fn said(options: &ToastOptions) -> SharedString {
    match &options.description {
        Some(description) => format!("{}\n{description}", options.title).into(),
        None => options.title.clone(),
    }
}

/// How one goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Leaves {
    /// Back beyond the edge.
    Slides,
    /// Where it lies: there are too many.
    Fades,
    /// On, the way the pointer took it.
    Swiped,
}

struct Shown {
    id: u64,
    options: ToastOptions,
    /// How long it still stays, counted while the stack is closed.
    left: Option<Duration>,
    leaving: Option<(Leaves, Instant)>,
    /// How high its own words make it, known after it was laid out once.
    own_height: Rc<Cell<Option<Pixels>>>,
    /// Whether the button of a title by itself had no room beside it when it was laid out last.
    button_went_under: Rc<Cell<bool>>,
    /// None until its height is known.
    pose: Option<Pose>,
    swipe: Option<Swipe>,
}

/// The toasts of a window, drawn from the top right corner of what they are in.
///
/// It has no size, and covers nothing but the toasts themselves. While the pointer or the
/// keyboard is in the stack, no toast's time runs.
///
/// shadcn: `Toaster`, with `ToastProvider` and `ToastViewport`; `toast.add` is [`Self::show`].
pub struct Toaster {
    /// Another look than this component's own.
    look: Option<&'static Look>,
    /// Whether toasts of another look have a ×.
    close_button: bool,
    /// The newest last.
    shown: Vec<Shown>,
    focus: FocusHandle,
    hovered: bool,
    focused: bool,
    /// Up to when the time of the toasts was counted.
    counted: Instant,
    clock: Option<Task<()>>,
    close_label: SharedString,
}

impl EventEmitter<ToastClosed> for Toaster {}

impl Toaster {
    /// One with nothing to say.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::looking(None, cx)
    }

    /// One with nothing to say, which looks and moves as `look` has it.
    pub(crate) fn looking(look: Option<&'static Look>, cx: &mut Context<Self>) -> Self {
        Self {
            look,
            close_button: false,
            shown: Vec::new(),
            focus: cx.focus_handle(),
            hovered: false,
            focused: false,
            counted: cx.background_executor().now(),
            clock: None,
            close_label: "Close toast".into(),
        }
    }

    /// What assistive technology calls the ×: "Close toast", unless said in another language.
    pub fn set_close_label(&mut self, label: impl Into<SharedString>) {
        self.close_label = label.into();
    }

    /// Whether the toasts of sonner have a × (`closeButton`). Those of `toast` always do.
    pub fn set_close_button(&mut self, shows: bool, cx: &mut Context<Self>) {
        self.close_button = shows;
        cx.notify();
    }

    fn numbers(&self) -> &'static Numbers {
        self.look.map_or(&TOAST, |look| &look.numbers)
    }

    /// Around the toasts, to know whether the keyboard is in one.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Whether the stack is open: each toast by itself.
    pub fn is_open(&self) -> bool {
        self.hovered || self.focused || self.shown.iter().any(|toast| toast.swipe.is_some())
    }

    /// Says `options` in a new toast in front of the others, or in the one that already has this
    /// `id`, where it lies. The time of a changed one starts anew.
    pub fn show(&mut self, id: u64, options: ToastOptions, cx: &mut Context<Self>) {
        self.count(cx);
        // sonner waits for as long as what it tells of does.
        let waits = self.look.is_some() && options.kind == Some(ToastType::Loading);
        let left = options.timeout.filter(|_| !waits);
        match self.live_mut(id) {
            Some(toast) => {
                toast.options = options;
                toast.left = left;
            }
            None => self.shown.push(Shown {
                id,
                options,
                left,
                leaving: None,
                own_height: Rc::default(),
                button_went_under: Rc::default(),
                pose: None,
                swipe: None,
            }),
        }
        let live = self.live().count();
        let now = self.counted;
        // The original leaves them there unseen; here they have made room, and are gone.
        let too_many: SmallVec<[u64; 1]> = self
            .live()
            .take(live.saturating_sub(MAX_TOASTS))
            .map(|toast| toast.id)
            .collect();
        for id in too_many {
            self.leave(id, Leaves::Fades, now, cx);
        }
        self.wake(cx);
    }

    /// Takes the toast `id` away.
    pub fn close(&mut self, id: u64, cx: &mut Context<Self>) {
        self.count(cx);
        self.leave(id, Leaves::Slides, self.counted, cx);
        self.wake(cx);
    }

    /// Takes away one that made room for a newer: it fades where it lies.
    pub fn make_room(&mut self, id: u64, cx: &mut Context<Self>) {
        self.count(cx);
        self.leave(id, Leaves::Fades, self.counted, cx);
        self.wake(cx);
    }

    /// The toasts that are not on their way out, the newest last.
    pub fn toasts(&self) -> impl Iterator<Item = u64> + '_ {
        self.live().map(|toast| toast.id)
    }

    fn live(&self) -> impl Iterator<Item = &Shown> {
        self.shown.iter().filter(|toast| toast.leaving.is_none())
    }

    fn live_mut(&mut self, id: u64) -> Option<&mut Shown> {
        self.shown
            .iter_mut()
            .find(|toast| toast.id == id && toast.leaving.is_none())
    }

    /// Sends one away.
    fn leave(&mut self, id: u64, how: Leaves, now: Instant, cx: &App) {
        let numbers = self.numbers();
        let is_sonner = self.look.is_some();
        let open = self.is_open();
        let front = self.live().last().is_some_and(|toast| toast.id == id);
        let time = |time: Duration| if moves(cx) { time } else { Duration::ZERO };
        let Some(toast) = self.live_mut(id) else {
            return;
        };
        toast.leaving = Some((how, now));
        if let (Some(pose), Some(own)) = (&mut toast.pose, toast.own_height.get()) {
            let own = own.as_f32();
            let slides = time(numbers.moves);
            match how {
                // `translateY(40%)`, `transform 500ms, opacity 200ms`
                Leaves::Slides if is_sonner && !front && !open => {
                    let time_out = time(Duration::from_millis(500));
                    pose.shift.go_along(EASE, own * 0.4, time_out, now);
                    let fades = time(Duration::from_millis(200));
                    pose.opacity.go_along(EASE, 0., fades, now);
                }
                Leaves::Slides => {
                    // One in an open stack of sonner's goes up from where it lies.
                    let from = if is_sonner { pose.shift.goal() } else { 0. };
                    let to = from - own * numbers.beyond;
                    pose.shift.go_along(numbers.curve, to, slides, now);
                    pose.scale.go_along(numbers.curve, 1., slides, now);
                    pose.opacity
                        .go_along(numbers.curve, numbers.opacity_beyond, slides, now);
                }
                Leaves::Fades => pose.opacity.go_along(numbers.curve, 0., slides, now),
                Leaves::Swiped => {
                    // `swipe-out-right`, 200 ms `ease-out`
                    let time_out = time(numbers.gone);
                    let width = numbers.width.as_f32();
                    for (way, size) in [(&mut pose.across, width), (&mut pose.along, own)] {
                        let by = way.value(now);
                        if by != 0. {
                            way.go_along(EASE_OUT, by + size * by.signum(), time_out, now);
                        }
                    }
                    pose.opacity.go_along(EASE_OUT, 0., time_out, now);
                }
            }
        }
        if self.live().next().is_none() {
            // The next one comes to a closed stack, wherever the pointer was left.
            self.hovered = false;
        }
    }

    /// The person pressed ×.
    fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        self.close(id, cx);
        cx.emit(ToastClosed(id));
    }

    /// The pointer went down on a toast that can be pulled away.
    fn grab(&mut self, id: u64, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.count(cx);
        let now = cx.background_executor().now();
        if let Some(toast) = self.live_mut(id) {
            // What it waits for is not over.
            toast.swipe = (toast.options.kind != Some(ToastType::Loading)).then_some(Swipe {
                from: at,
                since: now,
                upright: None,
                by: 0.,
            });
        }
    }

    /// The pointer that holds a toast went elsewhere.
    fn drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(look) = self.look else {
            return;
        };
        let now = cx.background_executor().now();
        for toast in &mut self.shown {
            let (Some(swipe), Some(pose)) = (&mut toast.swipe, &mut toast.pose) else {
                continue;
            };
            let gone = at - swipe.from;
            let (across, along) = (gone.x.as_f32(), gone.y.as_f32());
            if swipe.upright.is_none() && across.abs().max(along.abs()) > 1. {
                swipe.upright = Some(along.abs() >= across.abs());
            }
            let Some(upright) = swipe.upright else {
                continue;
            };
            // From the top right corner it goes up and to the right; the other ways it gives in
            // less and less.
            let (by, way) = if upright {
                (-(look.given)(-along), &mut pose.along)
            } else {
                ((look.given)(across), &mut pose.across)
            };
            swipe.by = by;
            *way = Moving::at(by, now);
            cx.notify();
        }
    }

    /// The pointer let go of a toast: it is away, or back.
    fn drop(&mut self, cx: &mut Context<Self>) {
        let Some(look) = self.look else {
            return;
        };
        if !self.shown.iter().any(|toast| toast.swipe.is_some()) {
            return;
        }
        // While it was held no time went by.
        self.count(cx);
        let now = cx.background_executor().now();
        let time = if moves(cx) {
            self.numbers().moves
        } else {
            Duration::ZERO
        };
        let mut away = None;
        for toast in &mut self.shown {
            let Some(swipe) = toast.swipe.take() else {
                continue;
            };
            if toast.leaving.is_some() {
                continue;
            }
            if (look.is_away)(swipe.by, now.saturating_duration_since(swipe.since)) {
                away = Some(toast.id);
            } else if let Some(pose) = &mut toast.pose {
                pose.across.go_along(EASE, 0., time, now);
                pose.along.go_along(EASE, 0., time, now);
            }
            cx.notify();
        }
        if let Some(id) = away {
            self.leave(id, Leaves::Swiped, now, cx);
            cx.emit(ToastClosed(id));
        }
        self.wake(cx);
    }

    /// Takes the time that has passed from every toast that has some left.
    fn count(&mut self, cx: &Context<Self>) {
        let now = cx.background_executor().now();
        let past = now.saturating_duration_since(self.counted);
        self.counted = now;
        if self.is_open() {
            return;
        }
        for toast in &mut self.shown {
            if let Some(left) = &mut toast.left {
                *left = left.saturating_sub(past);
            }
        }
    }

    /// Closes those whose time is up, forgets those that are gone, and sleeps until the next.
    fn wake(&mut self, cx: &mut Context<Self>) {
        self.count(cx);
        let now = self.counted;
        let gone = if moves(cx) {
            self.numbers().gone
        } else {
            Duration::ZERO
        };
        let done: SmallVec<[u64; 2]> = self
            .live()
            .filter(|toast| toast.left == Some(Duration::ZERO))
            .map(|toast| toast.id)
            .collect();
        for id in done {
            self.leave(id, Leaves::Slides, now, cx);
            cx.emit(ToastClosed(id));
        }
        let going = |since: Instant| (since + gone).saturating_duration_since(now);
        self.shown.retain(|toast| {
            toast
                .leaving
                .is_none_or(|(_, since)| going(since) > Duration::ZERO)
        });
        let open = self.is_open();
        let next = self
            .shown
            .iter()
            .filter_map(|toast| match toast.leaving {
                Some((_, since)) => Some(going(since)),
                None => toast.left.filter(|_| !open),
            })
            .min();
        self.clock = next.map(|next| {
            cx.spawn(async move |toaster, cx| {
                cx.background_executor().timer(next).await;
                // The window may have closed meanwhile.
                toaster.update(cx, Self::wake).ok();
            })
        });
        cx.notify();
    }

    fn set_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.hovered != hovered {
            self.count(cx);
            self.hovered = hovered;
            self.wake(cx);
        }
    }

    /// Tells every toast where to go.
    fn arrange(&mut self, now: Instant, moves: bool) {
        let open = self.is_open();
        let numbers = self.numbers();
        let front = self
            .shown
            .iter()
            .rev()
            .filter(|toast| toast.leaving.is_none())
            .find_map(|toast| toast.own_height.get());
        let time = |time: Duration| if moves { time } else { Duration::ZERO };
        let mut index = 0_u8;
        let mut above = px(0.);
        for toast in self.shown.iter_mut().rev() {
            let Some(own) = toast.own_height.get() else {
                continue;
            };
            let pose = toast.pose.get_or_insert_with(|| Pose {
                shift: Moving::at(own.as_f32() * -numbers.beyond, now),
                scale: Moving::at(1., now),
                height: Moving::at(own.as_f32(), now),
                opacity: Moving::at(numbers.opacity_beyond, now),
                words: Moving::at(1., now),
                across: Moving::at(0., now),
                along: Moving::at(0., now),
            });
            if toast.leaving.is_some() {
                continue;
            }
            let behind = f32::from(index);
            let (height, scale, shift) = if open {
                (own, 1., above)
            } else {
                let height = front.unwrap_or(own);
                let shrink = numbers.shrink * behind;
                let shift = numbers.peek * behind + height * shrink * numbers.pulls;
                (height, 1. - shrink, shift)
            };
            let (curve, moves) = (numbers.curve, time(numbers.moves));
            pose.height
                .go_along(curve, height.as_f32(), time(numbers.grows), now);
            pose.scale.go_along(curve, scale, moves, now);
            pose.shift.go_along(curve, shift.as_f32(), moves, now);
            pose.opacity.go_along(curve, 1., moves, now);
            let words = if open || index == 0 { 1. } else { 0. };
            pose.words.go_along(curve, words, time(numbers.words), now);
            above += own + numbers.gap;
            index += 1;
        }
    }

    /// The height of the stack as it lies now.
    fn height(&self, now: Instant) -> Pixels {
        self.live()
            .filter_map(|toast| toast.pose.as_ref())
            .map(|pose| px(pose.shift.value(now) + pose.height.value(now) * pose.scale.value(now)))
            .fold(px(0.), Pixels::max)
    }

    fn render_toast(
        &self,
        ix: usize,
        width: Pixels,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toast = &self.shown[ix];
        let id = toast.id;
        let of = |part: fn(&Pose) -> &Moving, unless: f32| {
            toast
                .pose
                .as_ref()
                .map_or(unless, |pose| part(pose).value(now))
        };
        let scale = of(|pose| &pose.scale, 1.);
        let height = of(|pose| &pose.height, 0.);
        let measure = {
            let own = toast.own_height.clone();
            let went_under = toast.button_went_under.clone();
            let laid_for = went_under.get();
            let toaster = cx.weak_entity();
            move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
                // The words without the border. The original measures with `offsetHeight`, a whole
                // number.
                let height = (bounds.size.height + px(2.)).round();
                // A button that turned out to stand elsewhere has other space around the words, and
                // the toast its height in the next frame.
                let settled = went_under.get() == laid_for;
                if !settled || own.replace(Some(height)) != Some(height) {
                    let toaster = toaster.clone();
                    // Drawn already: where it goes is for the next frame.
                    cx.defer(move |cx| {
                        toaster.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            }
        };
        let inside = width - px(2.);
        // Out of sight before it is known how high it is, and so where it comes from.
        let top = px(of(|pose| &pose.shift, -10_000.) + of(|pose| &pose.along, 0.));
        let left = width * ((1. - scale) / 2.) + px(of(|pose| &pose.across, 0.));
        let words = of(|pose| &pose.words, 1.);
        let opacity = of(|pose| &pose.opacity, 1.);
        let laid = toast.pose.is_some();
        if let Some(look) = self.look {
            let actions = toast
                .options
                .actions
                .iter()
                .map(|action| action(window, cx))
                .collect();
            let row = (look.row)(&toast.options, actions)
                .id(("toast", id))
                .role(gpui_kit::Role::Label)
                .aria_label(said(&toast.options))
                .w(inside)
                .flex_none()
                .opacity(words)
                .on_prepaint(measure)
                .test_support();
            let loads = toast.options.kind == Some(ToastType::Loading);
            let closes = (self.close_button && !loads).then(|| {
                (look.close)("close".into(), cx)
                    .opacity(words)
                    .accessibility_label(self.close_label.clone())
                    .debug_selector(|| "toast-close".into())
                    .on_click(cx.listener(move |toaster, _, _, cx| toaster.dismiss(id, cx)))
            });
            let place = div()
                .id(("toast-card", id))
                .debug_selector(move || format!("toast-card {id}"))
                .absolute()
                .top(top)
                .left(left)
                .w(width * scale)
                .when(laid, |card| card.h(px(height * scale)))
                .opacity(opacity)
                .rounded(tokens::rounded_lg(cx) * scale)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |toaster, press: &MouseDownEvent, window, cx| {
                        // A button in it says that the press was its own.
                        if !window.default_prevented() {
                            toaster.grab(id, press.position, cx);
                            window.prevent_default();
                        }
                    }),
                );
            let children = std::iter::once(row.into_any_element())
                .chain(closes.map(IntoElement::into_any_element))
                .collect();
            return (look.card)(place, children);
        }
        let content = self
            .content(toast, window, cx)
            .w(inside)
            .flex_none()
            .opacity(words)
            .on_prepaint(measure);
        Toast::new(("toast-card", id))
            .debug_selector(move || format!("toast-card {id}"))
            .top(top)
            .left(left)
            .w(width * scale)
            .when(laid, |card| card.h(px(height * scale)))
            .opacity(opacity)
            .rounded(tokens::rounded_2xl(cx) * scale)
            .child(content)
            .into_any_element()
    }

    fn content(&self, toast: &Shown, window: &mut Window, cx: &mut Context<Self>) -> ToastContent {
        let id = toast.id;
        let options = &toast.options;
        let actions: SmallVec<[AnyElement; 1]> = options
            .actions
            .iter()
            .map(|action| action(window, cx))
            .collect();
        let under = options.changes || actions.len() > 1;
        // The row is as high as the words, and what is beside them stands out over it. Only a title
        // by itself may be lower than the button beside it, and there the row is as high as the
        // button.
        let may_be_lower = actions.len() == 1 && !under && options.description.is_none();
        let over = if may_be_lower && !toast.button_went_under.get() {
            px(0.)
        } else {
            OVER_LINE
        };
        let around = over - OVER_LINE;
        let words = toast_words()
            .id(("toast", id))
            .debug_selector(|| "toast-words".into())
            .role(gpui_kit::Role::Label)
            .aria_label(said(options))
            // As wide as their longest line, if there is room for it.
            .flex_auto()
            .my(around)
            .child(
                ToastTitle::new()
                    .debug_selector(|| "toast-title".into())
                    .child(options.title.clone()),
            )
            .children(options.description.clone().map(|description| {
                ToastDescription::new()
                    .when(options.changes, |line| line.truncate())
                    .child(description)
            }))
            .test_support();
        let buttons = (!actions.is_empty()).then(|| {
            div()
                .debug_selector(|| "toast-buttons".into())
                .flex()
                .flex_none()
                .flex_wrap()
                .gap(rem(0.375))
                .mt(over)
                // A line of their own.
                .when(under, |buttons| buttons.w_full())
                .children(actions)
        });
        let icon = options.kind.map(|kind| {
            ToastIcon::new(kind)
                .debug_selector(|| "toast-icon".into())
                .flex()
                .items_center()
                .h(BESIDE)
                .my(over)
        });
        let close = toast_close("close", cx)
            .my(over)
            .accessibility_label(self.close_label.clone())
            .debug_selector(|| "toast-close".into())
            .on_click(cx.listener(move |toaster, _, _, cx| toaster.dismiss(id, cx)));
        // A single line, lower than the ×, stands in the middle of a toast that is as high as the
        // original's.
        ToastContent::new().min_h(LOWEST).child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(rem(0.75))
                .children(icon)
                .child(
                    // A button that leaves a line of the words no room goes under them.
                    div()
                        .flex()
                        .flex_1()
                        .flex_wrap()
                        .min_w_0()
                        .items_start()
                        .gap_x(rem(0.75))
                        .gap_y(UNDER_WORDS - around - over)
                        .when(may_be_lower, |row| {
                            let went_under = toast.button_went_under.clone();
                            row.on_children_prepainted(move |parts, _, _| {
                                if let [words, button] = parts[..] {
                                    went_under.set(button.top() >= words.bottom());
                                }
                            })
                        })
                        .child(words)
                        .children(buttons),
                )
                .child(close),
        )
    }

    /// Follows the pointer over the whole stack, the gaps in it too.
    fn follow_pointer(&self, width: Pixels, now: Instant, cx: &Context<Self>) -> impl IntoElement {
        let height = self.height(now);
        let toaster = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |corner, (), window, _| {
                let stack = Bounds::new(corner.origin - point(width, px(0.)), size(width, height));
                let (leaves, drops) = (toaster.clone(), toaster.clone());
                window.on_mouse_event(move |event: &MouseUpEvent, _, _, cx| {
                    if event.button == MouseButton::Left {
                        drops.update(cx, Self::drop).ok();
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                    let over = stack.contains(&event.position);
                    toaster
                        .update(cx, |toaster, cx| {
                            toaster.drag(event.position, cx);
                            toaster.set_hovered(over, cx);
                        })
                        .ok();
                });
                window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
                    leaves
                        .update(cx, |toaster, cx| toaster.set_hovered(false, cx))
                        .ok();
                });
            },
        )
        .absolute()
        .size_0()
    }
}

impl Render for Toaster {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.contains_focused(window, cx);
        if focused != self.focused {
            self.count(cx);
            self.focused = focused;
            let toaster = cx.weak_entity();
            cx.defer(move |cx| {
                toaster.update(cx, Self::wake).ok();
            });
        }
        let now = cx.background_executor().now();
        self.arrange(now, moves(cx));
        let moving = self
            .shown
            .iter()
            .filter_map(|toast| toast.pose.as_ref())
            .flat_map(Pose::all)
            .any(|part| part.is_moving(now));
        if moving {
            window.request_animation_frame();
        }
        // `inset-x-4 w-auto max-w-sm`
        let width = self
            .numbers()
            .width
            .min(window.viewport_size().width - rem(2.));
        let cards: Vec<_> = (0..self.shown.len())
            .map(|ix| self.render_toast(ix, width, now, window, cx))
            .collect();
        let (text, line) = TEXT_SM;
        div()
            .relative()
            .size_0()
            .track_focus(&self.focus)
            .text_size(text)
            .line_height(line)
            .child(self.follow_pointer(width, now, cx))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .w(width)
                    .h_0()
                    .children(cards),
            )
    }
}

/// The surface of a toast. It lies where it is put.
///
/// shadcn: `Toast`.
#[derive(IntoElement)]
pub struct Toast {
    base: gpui_kit::Stateful<Div>,
}
part!(Toast);
impl gpui_kit::StatefulInteractiveElement for Toast {}

impl Toast {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { base: div().id(id) }
    }
}

impl RenderOnce for Toast {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `absolute w-full rounded-2xl border bg-popover text-popover-foreground shadow-lg`
        dressed(self.base, |base| {
            base.absolute()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .w_full()
                .rounded(tokens::rounded_2xl(cx))
                .border_1()
                .border_color(colors(cx).border)
                .bg(colors(cx).popover)
                .text_color(colors(cx).popover_foreground)
                .shadow(tokens::shadow_lg())
                .overflow_hidden()
                .occlude()
        })
        // A press leaves the keyboard where it is.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }
}

/// The icon, the words and the buttons of a toast, in a row.
///
/// shadcn: `ToastContent`.
#[derive(IntoElement)]
pub struct ToastContent {
    base: Div,
}
part!(ToastContent);

impl ToastContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ToastContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex h-full items-center gap-3 overflow-hidden p-4`
        dressed(self.base, |base| {
            base.w_full()
                .flex()
                .items_center()
                .gap(rem(0.75))
                .p(rem(1.))
        })
    }
}

/// The column of the title and the description, which takes what the buttons leave.
pub fn toast_words() -> Div {
    // `flex min-w-0 flex-1 flex-col gap-1`
    div().flex().flex_col().flex_1().min_w_0().gap(rem(0.25))
}

/// What a toast is about.
///
/// shadcn: `ToastIcon`, which its file keeps to itself.
#[derive(IntoElement)]
pub struct ToastIcon {
    base: Div,
    kind: ToastType,
}
part!(ToastIcon, styled);

impl ToastIcon {
    /// The icon of `kind`.
    pub fn new(kind: ToastType) -> Self {
        Self { base: div(), kind }
    }
}

impl RenderOnce for ToastIcon {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon = match self.kind {
            ToastType::Success => Icon::new(IconName::CircleCheck),
            ToastType::Info => Icon::new(IconName::Info),
            ToastType::Warning => Icon::new(IconName::TriangleAlert),
            // `text-destructive`
            ToastType::Error => Icon::new(IconName::OctagonX).color(colors(cx).destructive),
            ToastType::Loading => {
                return dressed(self.base, |base| base.flex_none()).child(Spinner::new());
            }
        };
        // `shrink-0 [&_svg:not([class*='size-'])]:size-4`
        dressed(self.base, |base| base.flex_none()).child(icon)
    }
}

/// What a toast says.
///
/// shadcn: `ToastTitle`.
#[derive(IntoElement)]
pub struct ToastTitle {
    base: Div,
}
part!(ToastTitle);

impl ToastTitle {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ToastTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `text-sm font-medium`
        dressed(self.base, |base| {
            base.text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
        })
    }
}

/// More about it, under the title.
///
/// shadcn: `ToastDescription`.
#[derive(IntoElement)]
pub struct ToastDescription {
    base: Div,
}
part!(ToastDescription);

impl ToastDescription {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ToastDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `text-sm text-muted-foreground`
        dressed(self.base, |base| {
            base.text_size(size)
                .line_height(line)
                .text_color(colors(cx).muted_foreground)
        })
    }
}

/// The button of a toast.
///
/// shadcn: `ToastAction`.
pub fn toast_action(id: impl Into<ElementId>) -> Button {
    // `<Button variant="outline" size="sm" />`
    Button::new(id)
        .variant(ButtonVariant::Outline)
        .size(ButtonSize::Sm)
}

/// The × of a toast.
///
/// shadcn: `ToastClose`.
pub fn toast_close(id: impl Into<ElementId>, cx: &App) -> Button {
    // `<Button variant="ghost" size="icon-sm" />` with `text-muted-foreground
    // hover:text-foreground`
    Button::new(id)
        .variant(ButtonVariant::Ghost)
        .size(ButtonSize::IconSm)
        .icon(IconName::X)
        .text_color(colors(cx).muted_foreground)
}
