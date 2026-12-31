//! `tooltip`: a few words about what is under the pointer.
//!
//! ```ignore
//! // `says` is a `Tooltip` with the word "Notifications".
//! div().id("bell").child(bell).tip(move |_, _| says.clone())
//! ```
//!
//! When a tooltip shows and when it goes is the window's: after half a second under a pointer
//! that rests, until it leaves, scrolls or presses a button of the mouse, the right one too, so
//! no tooltip stays over a menu. Where it stands is the kit's: at the trigger's side, with an
//! arrow at its middle.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, Placement, Positioner};
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Bounds, Context, Div, Hsla, InteractiveElement as _,
    IntoElement, ParentElement, PathBuilder, Pixels, Point, Render, RenderOnce, Role, SharedString,
    Size, Stateful, StatefulInteractiveElement, Styled as _, Window, canvas, div, point, px, size,
};
use smallvec::SmallVec;

use crate::kbd::Kbd;
use crate::part::{From, comes_in, dressed, part};
use crate::tokens::{self, TEXT_XS, colors, rem};

/// Between the trigger and the tooltip (`sideOffset = 4`).
const SIDE_OFFSET: Pixels = px(4.);
/// `max-w-xs`.
const MAX_WIDTH: Pixels = rem(20.);
/// The arrow is a square that stands on its corner (`size-2.5 rotate-45 rounded-[2px]`).
const ARROW: Pixels = rem(0.625);
/// How far the arrow's middle is inside the tooltip's edge, over, under and beside the trigger.
const ARROW_INSET: (Pixels, Pixels, Pixels) = (px(2.), px(1.5), px(0.875));
/// The arrow keeps this far from a corner.
const ARROW_MARGIN: Pixels = px(12.);

type Content = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// What is said about a trigger, and on which side of it.
///
/// shadcn: `Tooltip`.
#[derive(Clone)]
pub struct Tooltip {
    content: Content,
    side: Placement,
    max_width: Pixels,
    trigger: Option<Bounds<Pixels>>,
    kbd: Option<Rc<dyn Fn() -> Kbd>>,
    /// Where it stands, known once it is laid out.
    placed: Rc<Cell<Option<Placed>>>,
}

#[derive(Clone, Copy)]
struct Placed {
    side: Placement,
    trigger: Bounds<Pixels>,
}

impl Tooltip {
    /// Words, over the trigger.
    pub fn new(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self::element(move |_, _| text.clone())
    }

    /// More than words: a key beside them, several lines. What is in it is on the tooltip's
    /// fill, which is the color of the page's text.
    pub fn element<E: IntoElement>(content: impl Fn(&mut Window, &mut App) -> E + 'static) -> Self {
        Self {
            content: Rc::new(move |window, cx| content(window, cx).into_any_element()),
            side: Placement::Top,
            max_width: MAX_WIDTH,
            trigger: None,
            kbd: None,
            placed: Rc::default(),
        }
    }

    /// The key of what it is about, after its words.
    pub fn kbd(mut self, key: impl Fn() -> Kbd + 'static) -> Self {
        self.kbd = Some(Rc::new(key));
        self
    }

    /// The side it is on where it fits there, and across from it where it does not.
    pub fn side(mut self, side: Placement) -> Self {
        self.side = side;
        self
    }

    /// The widest it gets: longer words wrap.
    pub fn max_w(mut self, width: Pixels) -> Self {
        self.max_width = width;
        self
    }

    /// What it is about: it stands at its side, with an arrow to it. A trigger longer than a
    /// tooltip gets has its middle far from the pointer, and there the tooltip follows the
    /// pointer.
    pub fn trigger(mut self, trigger: Bounds<Pixels>, window: &Window) -> Self {
        self.trigger = Some(near_pointer(
            trigger,
            window.mouse_position(),
            self.max_width,
        ));
        self
    }

    /// At the pointer, for a trigger whose place is not known.
    pub fn at_pointer(mut self, window: &Window) -> Self {
        self.trigger = Some(Bounds::new(window.mouse_position(), Size::default()));
        self
    }

    /// The view that GPUI's own `tooltip` shows. Without a trigger it is where it is put, and
    /// has no arrow.
    pub fn build(self, _: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|_| self).into()
    }
}

/// `trigger`, but only the pointer's place along a side that is longer than `longest`.
fn near_pointer(
    trigger: Bounds<Pixels>,
    pointer: Point<Pixels>,
    longest: Pixels,
) -> Bounds<Pixels> {
    let mut near = trigger;
    if trigger.size.width > longest {
        near.origin.x = pointer.x;
        near.size.width = px(0.);
    }
    if trigger.size.height > longest {
        near.origin.y = pointer.y;
        near.size.height = px(0.);
    }
    near
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = (self.content)(window, cx);
        let side = self.placed.get().map_or(self.side, |placed| placed.side);
        let surface = TooltipContent {
            placed: self.placed.clone(),
            pointed: self.trigger.is_some(),
            kbd: self.kbd.as_ref().map(|key| key().in_tooltip(true)),
            ..TooltipContent::new()
                .debug_selector(|| "tooltip".into())
                .side(side)
                .max_w(self.max_width)
                .child(content)
        };
        let Some(trigger) = self.trigger else {
            return surface.into_any_element();
        };
        Positioner::side(trigger)
            .placement(self.side)
            .offset(SIDE_OFFSET)
            .margin(SIDE_OFFSET)
            .on_position({
                let placed = self.placed.clone();
                move |position| {
                    if let Some(side) = position.placement {
                        placed.set(Some(Placed { side, trigger }));
                    }
                }
            })
            .child(surface)
            .into_any_element()
    }
}

/// Says something about an element while the pointer rests on it.
///
/// shadcn: `TooltipTrigger`.
pub trait TooltipTrigger: StatefulInteractiveElement + ParentElement + Sized {
    /// `tooltip` at the element's side.
    fn tip(self, tooltip: impl Fn(&mut Window, &mut App) -> Tooltip + 'static) -> Self {
        let bounds = Rc::new(Cell::new(None));
        let place = {
            let bounds = bounds.clone();
            div()
                .absolute()
                .inset_0()
                .on_prepaint(move |place, _, _| bounds.set(Some(place)))
        };
        self.child(place).tooltip(move |window, cx| {
            let tooltip = tooltip(window, cx);
            let tooltip = match bounds.get() {
                Some(trigger) => tooltip.trigger(trigger, window),
                None => tooltip.at_pointer(window),
            };
            tooltip.build(window, cx)
        })
    }
}

impl<E: StatefulInteractiveElement + ParentElement> TooltipTrigger for E {}

/// The surface of a tooltip, with its arrow.
///
/// shadcn: `TooltipContent`.
#[derive(IntoElement)]
pub struct TooltipContent {
    base: Stateful<Div>,
    side: Placement,
    max_width: Pixels,
    placed: Rc<Cell<Option<Placed>>>,
    /// Whether it has an arrow.
    pointed: bool,
    children: SmallVec<[AnyElement; 1]>,
    kbd: Option<Kbd>,
}

part!(TooltipContent, children);

impl TooltipContent {
    /// An empty one, over its trigger.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("tooltip").role(Role::Tooltip),
            side: Placement::Top,
            max_width: MAX_WIDTH,
            placed: Rc::default(),
            pointed: true,
            children: SmallVec::new(),
            kbd: None,
        }
    }

    /// The side of the trigger it is on: its arrow is across.
    pub fn side(mut self, side: Placement) -> Self {
        self.side = side;
        self
    }

    /// The key of what it is about, after its words (`has-data-[slot=kbd]:pr-1.5`).
    pub fn kbd(mut self, kbd: Kbd) -> Self {
        self.kbd = Some(kbd.in_tooltip(true));
        self
    }

    /// The widest it gets.
    pub fn max_w(mut self, width: Pixels) -> Self {
        self.max_width = width;
        self
    }
}

/// The box of the arrow of a tooltip at `tooltip`, on `side` of a trigger whose middle is
/// `towards`: the arrow stays inside the tooltip's corners.
pub fn arrow(side: Placement, tooltip: Bounds<Pixels>, towards: Point<Pixels>) -> Bounds<Pixels> {
    let (over, under, beside) = ARROW_INSET;
    let along = |at: Pixels, from: Pixels, to: Pixels| {
        let middle = (from + to) / 2.;
        at.max((from + ARROW_MARGIN).min(middle))
            .min((to - ARROW_MARGIN).max(middle))
    };
    let x = along(towards.x, tooltip.left(), tooltip.right());
    let y = along(towards.y, tooltip.top(), tooltip.bottom());
    let middle = match side {
        Placement::Top => point(x, tooltip.bottom() - over),
        Placement::Bottom => point(x, tooltip.top() + under),
        Placement::Left => point(tooltip.right() - beside, y),
        Placement::Right => point(tooltip.left() + beside, y),
    };
    let side = ARROW * std::f32::consts::SQRT_2;
    Bounds::centered_at(middle, size(side, side))
}

/// Paints the arrow: a square on its corner, its corners rounded by 2 px.
fn paint_arrow(place: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let middle = place.center();
    let half = place.size.width / 2.;
    // Along a side of the square a corner of 2 px starts 2 px before it.
    let cut = px(2.) * std::f32::consts::FRAC_1_SQRT_2;
    let corners = [
        point(px(0.), -half),
        point(half, px(0.)),
        point(px(0.), half),
        point(-half, px(0.)),
    ];
    let toward = |from: Point<Pixels>, to: Point<Pixels>| {
        let way = |from: Pixels, to: Pixels| if to > from { cut } else { -cut };
        middle + from + point(way(from.x, to.x), way(from.y, to.y))
    };
    let mut path = PathBuilder::fill();
    for (ix, corner) in corners.iter().enumerate() {
        let before = corners[(ix + 3) % 4];
        let after = corners[(ix + 1) % 4];
        let start = toward(*corner, before);
        if ix == 0 {
            path.move_to(start);
        } else {
            path.line_to(start);
        }
        path.curve_to(toward(*corner, after), middle + *corner);
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl RenderOnce for TooltipContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fill = colors(cx).foreground;
        let side = self.side;
        let placed = self.placed.clone();
        let mark = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let (side, towards) = match placed.get() {
                    Some(placed) => (placed.side, placed.trigger.center()),
                    None => (side, bounds.center()),
                };
                paint_arrow(arrow(side, bounds, towards), fill, window);
            },
        )
        .absolute()
        .inset_0();
        let (text, line) = TEXT_XS;
        // `inline-flex w-fit max-w-xs items-center gap-1.5 rounded-md bg-foreground px-3 py-1.5
        // text-xs text-background`
        let content = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(rem(0.375))
                .max_w(self.max_width)
                .pl(rem(0.75))
                .pr(rem(if self.kbd.is_some() { 0.375 } else { 0.75 }))
                .py(rem(0.375))
                .rounded(tokens::rounded_md(cx))
                .bg(fill)
                .font_family(tokens::font(cx))
                .text_size(text)
                .line_height(line)
                .text_color(colors(cx).background)
        })
        .children(self.pointed.then_some(mark))
        .child(div().min_w_0().children(self.children))
        .children(self.kbd);
        let placed = self.placed;
        let from = move || match placed.get().map_or(side, |placed| placed.side) {
            Placement::Top => From::Below,
            Placement::Bottom => From::Above,
            Placement::Left => From::Right,
            Placement::Right => From::Left,
        };
        comes_in(
            content,
            "tooltip-enter",
            from,
            Vec::new(),
            tokens::ENTER_TOOLTIP,
            cx,
        )
    }
}
