//! What all the charts share: their place in a container, how their shapes come and change, the
//! pointer and the keyboard over them, the tooltip and the legend.

use std::panic::Location;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, ElementId, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseMoveEvent, ParentElement as _, Pixels,
    Point, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, deferred, div, point, px, size,
};

use crate::Icon;
use crate::chart_data::{ChartColor, ChartRow, ChartValue, ChartWords, Ink, Writes};
use crate::chart_frame::{
    ChartLegend, ChartLegendAlign, ChartLegendItem, ChartReading, ChartTooltip, Scope,
};
use crate::chart_marks::{Mark, Shape, Side, Stroke, Words, depth};
use crate::chart_math::{Outline, Spot, short};
use crate::context::provide;
use crate::moving::{EASE, Moving, takes};

/// `animationDuration` of every series.
const COMES: Duration = Duration::from_millis(1500);
/// `animationDuration` of a tooltip.
const TOOLTIP: Duration = Duration::from_millis(400);
/// `offset` of a tooltip.
const AWAY: f64 = 10.;

/// The room around the drawing, in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartMargin {
    /// Over it.
    pub top: f32,
    /// To the right.
    pub right: f32,
    /// Under it.
    pub bottom: f32,
    /// To the left.
    pub left: f32,
}

impl Default for ChartMargin {
    fn default() -> Self {
        Self {
            top: 5.,
            right: 5.,
            bottom: 5.,
            left: 5.,
        }
    }
}

/// What a chart has beside its drawing.
#[derive(Clone)]
pub(crate) struct Frame {
    /// What it is told from the charts beside it by.
    id: ElementId,
    pub(crate) margin: ChartMargin,
    pub(crate) tooltip: Option<ChartTooltip>,
    pub(crate) legend: Option<ChartLegend>,
    pub(crate) deaf: bool,
}

impl Frame {
    /// One of a chart that is made where this is called.
    #[track_caller]
    pub(crate) fn here() -> Self {
        Self {
            id: ElementId::CodeLocation(*Location::caller()),
            margin: ChartMargin::default(),
            tooltip: None,
            legend: None,
            deaf: false,
        }
    }

    pub(crate) fn named(&mut self, id: ElementId) {
        self.id = id;
    }
}

/// The methods that every chart has.
macro_rules! framed {
    ($name:ty) => {
        impl $name {
            /// What it is told from another chart by, where one line of code makes several in one
            /// container. By itself a chart is known by the place it is made at.
            pub fn id(mut self, id: impl Into<gpui_kit::ElementId>) -> Self {
                self.frame.named(id.into());
                self
            }

            /// The room around the drawing. 5 px as it comes.
            pub fn margin(mut self, margin: $crate::chart_plot::ChartMargin) -> Self {
                self.frame.margin = margin;
                self
            }

            /// Shows the numbers beside the pointer.
            pub fn tooltip(mut self, tooltip: $crate::chart_frame::ChartTooltip) -> Self {
                self.frame.tooltip = Some(tooltip);
                self
            }

            /// Shows which color is which.
            pub fn legend(mut self, legend: $crate::chart_frame::ChartLegend) -> Self {
                self.frame.legend = Some(legend);
                self
            }

            /// Whether the keyboard comes to it (`accessibilityLayer`), as it does by itself.
            pub fn keyboard(mut self, keyboard: bool) -> Self {
                self.frame.deaf = !keyboard;
                self
            }
        }

        impl gpui_kit::RenderOnce for $name {
            fn render(
                self,
                _: &mut gpui_kit::Window,
                _: &mut gpui_kit::App,
            ) -> impl gpui_kit::IntoElement {
                let frame = self.frame.clone();
                $crate::chart_plot::Plot {
                    draws: std::rc::Rc::new(self),
                    frame,
                }
            }
        }
    };
}
pub(crate) use framed;

/// How much room a chart has.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Room {
    pub(crate) size: Spot,
    /// What is left of it within the margins and beside the legend: left, top, width, height.
    pub(crate) inside: [f64; 4],
}

impl Room {
    fn new(size: Spot, margin: ChartMargin, legend: Option<(ChartLegendAlign, f64)>) -> Self {
        let [left, right] = [margin.left, margin.right].map(f64::from);
        let [mut top, mut bottom] = [margin.top, margin.bottom].map(f64::from);
        match legend {
            Some((ChartLegendAlign::Top, high)) => top += high,
            Some((ChartLegendAlign::Bottom, high)) => bottom += high,
            None => {}
        }
        Self {
            size,
            inside: [
                left,
                top,
                (size[0] - left - right).max(0.),
                (size[1] - top - bottom).max(0.),
            ],
        }
    }

    /// Where a round chart is: `cx="50%" cy="50%"` of the whole, and how large it may be.
    pub(crate) fn round(&self) -> (Spot, f64) {
        let [_, _, width, height] = self.inside;
        (self.size.map(|n| n / 2.), width.min(height) / 2.)
    }
}

/// The numbers a shape is drawn from: where a point is, how a bar lies.
pub(crate) type Numbers = [f64; 4];
/// A series after another, and in each the numbers of a row after another.
pub(crate) type Geometry = Vec<Vec<Option<Numbers>>>;

/// Where a chart is pointed at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Active {
    /// Which row.
    pub(crate) index: usize,
    /// Which series, where only one of them is pointed at.
    pub(crate) series: Option<usize>,
    /// What the tooltip is beside.
    pub(crate) at: Spot,
}

/// How a chart is seen now.
pub(crate) struct Look<'a> {
    /// The numbers of the shapes as they are now, on their way or there.
    pub(crate) now: &'a Geometry,
    /// How much of the chart has come, as it is first shown.
    pub(crate) shown: f64,
    /// Whether the shapes stand: labels wait for that.
    pub(crate) settled: bool,
    pub(crate) active: Option<Active>,
    pub(crate) cursor: bool,
}

/// What each kind of chart is.
pub(crate) trait Draws {
    /// What the tooltip stays in: left, top, width, height.
    fn surrounds(&self, room: &Room) -> [f64; 4] {
        room.inside
    }

    /// The numbers of the shapes.
    fn geometry(&self, room: &Room) -> Geometry;

    /// The numbers they start from, as they are first shown.
    fn starts(&self, room: &Room, goal: &Geometry) -> Geometry;

    fn marks(&self, room: &Room, look: &Look, ink: &Ink) -> Vec<Mark>;

    /// What is at a place.
    fn find(&self, room: &Room, now: &Geometry, at: Spot) -> Option<Active>;

    /// Where the tooltip of a row is when no pointer says.
    fn at_index(&self, room: &Room, now: &Geometry, index: usize) -> Option<Active>;

    /// How many rows the keyboard goes through.
    fn stops(&self) -> usize;

    fn reading(&self, active: Active, ink: &Ink) -> ChartReading;

    fn legend(&self, ink: &Ink) -> Vec<ChartLegendItem>;

    /// How long after the chart is shown its shapes start to come (`animationBegin`).
    fn waits(&self) -> Duration {
        Duration::ZERO
    }
}

/// Shapes on their way from one set of numbers to another.
struct Stage {
    room: Room,
    from: Geometry,
    goal: Geometry,
    way: Moving,
    /// These are the first ones.
    first: bool,
}

/// What a chart keeps between two frames.
struct State {
    focus: FocusHandle,
    bounds: Bounds<Pixels>,
    pointer: Option<Point<Pixels>>,
    /// The pointer has been here: the default row is not shown any more.
    been: bool,
    /// The row the keyboard is at.
    key: Option<usize>,
    /// Esc has put the numbers away.
    shut: bool,
    stage: Option<Stage>,
    tooltip: Option<[Moving; 2]>,
}

impl State {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            bounds: Bounds::default(),
            pointer: None,
            been: false,
            key: None,
            shut: false,
            stage: None,
            tooltip: None,
        }
    }

    fn point(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if self.pointer != at {
            self.pointer = at;
            self.been |= at.is_some();
            self.shut = false;
            cx.notify();
        }
    }

    /// Whether it took the key.
    fn press(&mut self, key: &str, stops: usize, says: bool, cx: &mut Context<Self>) -> bool {
        let last = stops.saturating_sub(1);
        let at = self.key.unwrap_or(0).min(last);
        match key {
            "left" => self.key = Some(at.saturating_sub(1)),
            "right" => self.key = Some((at + 1).min(last)),
            "enter" => {
                self.shut = !self.shut;
                cx.notify();
                return true;
            }
            "escape" if says && !self.shut => {
                self.shut = true;
                cx.notify();
                return true;
            }
            _ => return false,
        }
        self.shut = false;
        cx.notify();
        true
    }

    /// The shapes as they are `now`, how much of the chart has come, and whether they stand.
    fn stage(
        &mut self,
        draws: &dyn Draws,
        room: Room,
        now: Instant,
        cx: &App,
    ) -> (Geometry, f64, bool) {
        let goal = draws.geometry(&room);
        let stage = match self.stage.take() {
            None => {
                let mut way = Moving::at(0., now);
                way.go_along(EASE, 1., takes(COMES, cx), now + draws.waits());
                Stage {
                    room,
                    from: draws.starts(&room, &goal),
                    goal,
                    way,
                    first: true,
                }
            }
            Some(stage) if stage.goal == goal => Stage { room, ..stage },
            // A window that is resized does not wait for its charts.
            Some(stage) if stage.room != room => Stage {
                room,
                from: goal.clone(),
                goal,
                ..stage
            },
            Some(stage) => {
                let shown = stage.way.value(now);
                let mut way = Moving::at(0., now);
                way.go_along(EASE, 1., takes(COMES, cx), now);
                Stage {
                    room,
                    from: blend(&stage.from, &stage.goal, shown),
                    goal,
                    way,
                    first: false,
                }
            }
        };
        let shown = stage.way.value(now);
        let settled = !stage.way.is_moving(now);
        let shapes = blend(&stage.from, &stage.goal, shown);
        let shown = if stage.first { f64::from(shown) } else { 1. };
        self.stage = Some(stage);
        (shapes, shown, settled)
    }
}

/// Between two sets of numbers. What was not there before is where it goes at once.
fn blend(from: &Geometry, to: &Geometry, part: f32) -> Geometry {
    let part = f64::from(part);
    if part >= 1. {
        return to.clone();
    }
    to.iter()
        .enumerate()
        .map(|(series, to)| {
            let from = from.get(series);
            to.iter()
                .enumerate()
                .map(|(ix, to)| {
                    let to = (*to)?;
                    let Some(Some(from)) = from.and_then(|from| from.get(ix)) else {
                        return Some(to);
                    };
                    let mut now = to;
                    for (now, from) in now.iter_mut().zip(from) {
                        *now = from + (*now - from) * part;
                    }
                    Some(now)
                })
                .collect()
        })
        .collect()
}

/// A chart in its container.
///
/// shadcn: none: what the four kinds of Recharts' charts have in common.
#[derive(IntoElement)]
pub(crate) struct Plot {
    pub(crate) draws: Rc<dyn Draws>,
    pub(crate) frame: Frame,
}

/// What a frame of a chart is made of, once it knows how large it is.
struct Laid {
    marks: Vec<Mark>,
    legend: Option<AnyElement>,
    tooltip: Option<AnyElement>,
}

impl RenderOnce for Plot {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { draws, frame } = self;
        let scope = Scope::here();
        let id = ElementId::from((frame.id.clone(), "plot"));
        let state = window.use_keyed_state(id.clone(), cx, |_, cx| State::new(cx));
        let stops = if frame.deaf || frame.tooltip.is_none() {
            0
        } else {
            draws.stops()
        };
        let focused = state.read(cx).focus.is_focused(window);
        if focused != state.read(cx).key.is_some() {
            // Where the keyboard is in this very frame: nobody is told.
            #[cfg_attr(dylint_lib = "lints", allow(entity_update_in_render))]
            state.update(cx, |state, _| {
                state.key = focused.then_some(0);
                state.shut = false;
            });
        }
        let kept = state.read(cx);
        let says = frame.tooltip.is_some() && !kept.shut;
        // What the keyboard is at is said too.
        let spoken = kept.key.filter(|_| says && stops > 0).map(|index| {
            let active = Active {
                index: index.min(stops - 1),
                series: None,
                at: [0.; 2],
            };
            let ink = Ink {
                config: &scope.config,
                window,
                cx,
            };
            draws.reading(active, &ink).spoken(&scope.config)
        });
        let (points, leaves, presses) = (state.clone(), state.clone(), state.clone());
        let laid = {
            let state = state.clone();
            move |bounds, window: &mut Window, cx: &mut App| {
                lay(draws.as_ref(), &frame, &scope, &state, bounds, window, cx)
            }
        };
        div()
            .id(id)
            .role(Role::GraphicsObject)
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .when_some(Scope::here().label.clone(), |it, label| {
                it.aria_label(label)
            })
            .when_some(spoken, |it, spoken: SharedString| it.aria_value(spoken))
            .when(stops > 0, |it| {
                it.track_focus(&state.read(cx).focus)
                    .tab_index(0)
                    // A press leaves the keyboard where it is.
                    .on_any_mouse_down(|_, window, _| window.prevent_default())
                    .on_key_down(move |event: &KeyDownEvent, _, cx| {
                        if event.keystroke.modifiers.modified() {
                            return;
                        }
                        let key = event.keystroke.key.as_str();
                        if presses.update(cx, |state, cx| state.press(key, stops, says, cx)) {
                            cx.stop_propagation();
                        }
                    })
            })
            .on_mouse_move(move |event: &MouseMoveEvent, _, cx| {
                points.update(cx, |state, cx| state.point(Some(event.position), cx));
            })
            .on_hover(move |inside, _, cx| {
                if !inside {
                    leaves.update(cx, |state, cx| state.point(None, cx));
                }
            })
            .child(
                canvas(laid, |bounds, mut laid: Laid, window, cx| {
                    // As an `svg` in a page, it draws nothing past its edges.
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        for mark in &laid.marks {
                            mark.paint(bounds.origin, window, cx);
                        }
                    });
                    #[cfg(feature = "test-support")]
                    crate::chart_marks::test::painted(&laid.marks);
                    for part in [&mut laid.legend, &mut laid.tooltip].into_iter().flatten() {
                        part.paint(window, cx);
                    }
                })
                .absolute()
                .inset_0()
                .size_full(),
            )
    }
}

fn lay(
    draws: &dyn Draws,
    frame: &Frame,
    scope: &Rc<Scope>,
    state: &gpui_kit::Entity<State>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Laid {
    let now = cx.background_executor().now();
    let whole = [bounds.size.width, bounds.size.height].map(|n| f64::from(f32::from(n)));
    let margin = frame.margin;

    let mut legend = None;
    let mut beside = None;
    if let Some(shown) = &frame.legend {
        let ink = Ink {
            config: &scope.config,
            window,
            cx,
        };
        let mut items = draws.legend(&ink);
        // `itemSorter`
        items.sort_by(|a, b| a.name.cmp(&b.name));
        if !items.is_empty() {
            let wide = (bounds.size.width - px(margin.left + margin.right)).max(px(0.));
            let content = provide(scope.clone(), shown.show(items));
            let mut element = div()
                .flex()
                .flex_col()
                .w(wide)
                .child(content)
                .into_any_element();
            let room = size(AvailableSpace::Definite(wide), AvailableSpace::MaxContent);
            let high = element.layout_as_root(room, window, cx).height;
            let y = match shown.align {
                ChartLegendAlign::Top => px(margin.top),
                ChartLegendAlign::Bottom => bounds.size.height - px(margin.bottom) - high,
            };
            element.prepaint_at(bounds.origin + point(px(margin.left), y), window, cx);
            legend = Some(element);
            beside = Some((shown.align, f64::from(f32::from(high))));
        }
    }

    let room = Room::new(whole, margin, beside);
    let (shapes, shown, settled) = state.update(cx, |state, cx| {
        state.bounds = bounds;
        state.stage(draws, room, now, cx)
    });
    let kept = state.read(cx);
    let active = frame
        .tooltip
        .as_ref()
        .filter(|_| !kept.shut)
        .and_then(|tooltip| {
            let pointer = kept.pointer.map(|at| {
                let at = at - bounds.origin;
                [at.x, at.y].map(|n| f64::from(f32::from(n)))
            });
            let default = tooltip.default_index.filter(|_| !kept.been);
            pointer
                .and_then(|at| draws.find(&room, &shapes, at))
                .or_else(|| draws.at_index(&room, &shapes, kept.key.or(default)?))
        });
    let ink = Ink {
        config: &scope.config,
        window,
        cx,
    };
    let look = Look {
        now: &shapes,
        shown,
        settled,
        active,
        cursor: frame.tooltip.as_ref().is_some_and(|it| it.cursor),
    };
    let mut marks = draws.marks(&room, &look, &ink);
    marks.sort_by_key(|mark| mark.depth);
    let reading = active.map(|active| (active, draws.reading(active, &ink)));

    let mut tooltip = None;
    match (&frame.tooltip, reading) {
        (Some(shown), Some((active, reading))) if !reading.items.is_empty() => {
            let content = shown.show(&reading, window, cx);
            let content = provide(scope.clone(), content);
            // Over all that is drawn after the chart: it may be higher than the chart is.
            let mut element = deferred(content).into_any_element();
            let room_for = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
            let its = element.layout_as_root(room_for, window, cx);
            let its = [its.width, its.height].map(|n| f64::from(f32::from(n)));
            let [left, top, width, height] = draws.surrounds(&room);
            let goes = [
                beside_it(active.at[0], its[0], left, width),
                beside_it(active.at[1], its[1], top, height),
            ];
            let takes = takes(TOOLTIP, cx);
            let (at, moves) = state.update(cx, |state, _| {
                let ways = state
                    .tooltip
                    .get_or_insert_with(|| goes.map(|to| Moving::at(short(to), now)));
                for (way, to) in ways.iter_mut().zip(goes) {
                    way.go_along(EASE, short(to), takes, now);
                }
                let moves = ways.iter().any(|way| way.is_moving(now));
                (ways.map(|way| px(way.value(now))), moves)
            });
            if moves {
                window.request_animation_frame();
            }
            element.prepaint_at(bounds.origin + point(at[0], at[1]), window, cx);
            tooltip = Some(element);
        }
        _ => state.update(cx, |state, _| state.tooltip = None),
    }
    if !settled {
        window.request_animation_frame();
    }
    Laid {
        marks,
        legend,
        tooltip,
    }
}

/// `getTooltipTranslateXY`: after the place, or before it where there is no room after it.
fn beside_it(at: f64, long: f64, start: f64, room: f64) -> f64 {
    let after = at + AWAY;
    if after + long > start + room {
        (at - long - AWAY).max(start)
    } else {
        after.max(start)
    }
}

/// `calculateActiveTickIndex`: which of the places along an axis `at` is nearest to. The angles of
/// a whole `circle` go round.
pub(crate) fn nearest(at: f64, places: impl Iterator<Item = f64>, circle: bool) -> Option<usize> {
    let mut found: Option<(usize, f64, f64)> = None;
    for (ix, place) in places.enumerate() {
        let mut away = (at - place).abs();
        if circle {
            away = away.rem_euclid(360.);
            away = away.min(360. - away);
        }
        let nearer = found.is_none_or(|(_, least, other)| {
            away < least - 1e-9 || (away <= least + 1e-9 && place < other)
        });
        if nearer {
            found = Some((ix, away, place));
        }
    }
    found.map(|(ix, ..)| ix)
}

/// A dot at a number of a line.
#[derive(Clone)]
pub struct ChartDot {
    pub(crate) radius: f32,
    pub(crate) fill: Option<ChartColor>,
    pub(crate) opacity: Option<f32>,
    pub(crate) stroke: Option<ChartColor>,
    pub(crate) width: Option<f32>,
    icon: Option<(Icon, f32)>,
}

impl Default for ChartDot {
    fn default() -> Self {
        Self::new()
    }
}

impl ChartDot {
    /// One of 3 px around its middle, in the colors of its line.
    pub fn new() -> Self {
        Self {
            radius: 3.,
            fill: None,
            opacity: None,
            stroke: None,
            width: None,
            icon: None,
        }
    }

    /// How large it is around its middle, in px (`r`).
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    /// Its color.
    pub fn fill(mut self, color: impl Into<ChartColor>) -> Self {
        self.fill = Some(color.into());
        self
    }

    /// How opaque its color is.
    pub fn fill_opacity(mut self, opacity: f32) -> Self {
        self.opacity = Some(opacity);
        self
    }

    /// The color of the line around it.
    pub fn stroke(mut self, color: impl Into<ChartColor>) -> Self {
        self.stroke = Some(color.into());
        self
    }

    /// How wide the line around it is, in px.
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// An icon `side` px wide over it, in the color of the line around it, which is not drawn then.
    pub fn icon(mut self, icon: impl Into<Icon>, side: f32) -> Self {
        self.icon = Some((icon.into(), side));
        self
    }

    /// `base` says what this one does not.
    pub(crate) fn marks(&self, depth: i32, at: Spot, base: &DotBase, ink: &Ink) -> Vec<Mark> {
        let fill = ink
            .color(self.fill.as_ref().unwrap_or(&base.fill))
            .opacity(self.opacity.unwrap_or(base.opacity));
        let stroke = self.stroke.as_ref().or(base.stroke.as_ref());
        let stroke = stroke.map(|color| ink.color(color));
        let width = self.width.unwrap_or(base.width);
        let line = stroke
            .filter(|_| self.icon.is_none())
            .and_then(|color| Stroke::new(color, width));
        let circle = Outline::circle(at, self.radius.into());
        let circle = Mark::path(
            depth,
            circle,
            Some(crate::chart_marks::Paint::Flat(fill)),
            line,
        )
        // Under an icon only one that is asked for: an SVG has no inside of its own color.
        .filter(|_| self.icon.is_none() || self.fill.is_some());
        let icon = self.icon.as_ref().zip(stroke).map(|((icon, side), color)| {
            let side = f64::from(*side);
            Mark {
                depth,
                clip: None,
                shape: Shape::Icon {
                    path: icon.asset(),
                    at: at.map(|n| n - side / 2.),
                    side,
                    color,
                },
            }
        });
        circle.into_iter().chain(icon).collect()
    }
}

/// What the dots of a series are where they do not say.
pub(crate) struct DotBase {
    pub(crate) fill: ChartColor,
    pub(crate) opacity: f32,
    pub(crate) stroke: Option<ChartColor>,
    pub(crate) width: f32,
}

/// Makes the dot of one row.
type OwnDots = Rc<dyn Fn(&ChartRow, usize) -> ChartDot>;

/// Which dots a series has.
#[derive(Clone, Default)]
pub(crate) enum Dots {
    #[default]
    None,
    All(ChartDot),
    Each(OwnDots),
}

impl Dots {
    pub(crate) fn marks(
        &self,
        spots: &[(usize, Spot)],
        rows: &[ChartRow],
        base: &DotBase,
        ink: &Ink,
    ) -> Vec<Mark> {
        let single = ChartDot::new();
        spots
            .iter()
            .flat_map(|(ix, at)| {
                let own;
                let dot = match self {
                    // A line through one number would not be seen.
                    Self::None if spots.len() == 1 => &single,
                    Self::None => return Vec::new(),
                    Self::All(dot) => dot,
                    Self::Each(make) => {
                        own = make(&rows[*ix], *ix);
                        &own
                    }
                };
                dot.marks(depth::DOTS, *at, base, ink)
            })
            .collect()
    }
}

/// Where a label is at its bar, its dot or its sector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelPosition {
    /// In the middle.
    #[default]
    Center,
    /// Over it.
    Top,
    /// Under it.
    Bottom,
    /// To its left.
    Left,
    /// To its right.
    Right,
    /// Within it, at its upper edge.
    InsideTop,
    /// Within it, at its lower edge.
    InsideBottom,
    /// Within it, at its left edge.
    InsideLeft,
    /// Within it, at its right edge.
    InsideRight,
    /// Along a ring, after its start.
    InsideStart,
    /// Along a ring, before its end.
    InsideEnd,
    /// Along a ring, past its end.
    End,
    /// Beyond a sector.
    Outside,
}

/// Words at every bar, dot or sector of a series.
#[derive(Clone)]
pub struct LabelList {
    key: Option<SharedString>,
    pub(crate) position: LabelPosition,
    pub(crate) offset: f64,
    size: Pixels,
    color: Option<ChartColor>,
    formatter: Option<Writes>,
}

impl Default for LabelList {
    fn default() -> Self {
        Self::new()
    }
}

impl LabelList {
    /// The number of each.
    pub fn new() -> Self {
        Self {
            key: None,
            position: LabelPosition::Center,
            offset: 5.,
            size: Ink::SIZE,
            color: None,
            formatter: None,
        }
    }

    /// What a row says under `key`, in place of the number.
    pub fn of(key: impl Into<SharedString>) -> Self {
        Self {
            key: Some(key.into()),
            ..Self::new()
        }
    }

    /// Where it is.
    pub fn position(mut self, position: LabelPosition) -> Self {
        self.position = position;
        self
    }

    /// How far from the edge it is, in px; along a ring, in degrees.
    pub fn offset(mut self, offset: f32) -> Self {
        self.offset = offset.into();
        self
    }

    /// How large it is.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// Its color: the one of its series, where it is not said.
    pub fn color(mut self, color: impl Into<ChartColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Writes it.
    pub fn formatter<S: Into<SharedString>>(
        mut self,
        writes: impl Fn(&ChartValue) -> S + 'static,
    ) -> Self {
        self.formatter = Some(Rc::new(move |value, _| writes(value).into()));
        self
    }

    fn text(&self, row: &ChartRow, own: &str, ix: usize) -> Option<SharedString> {
        let value = row.get(self.key.as_deref().unwrap_or(own))?;
        Some(match &self.formatter {
            Some(writes) => writes(value, ix),
            None => value.plain(),
        })
    }

    /// The label of the row `ix` of the series `own`, held at `at`.
    pub(crate) fn mark(
        &self,
        (row, ix): (&ChartRow, usize),
        own: &str,
        held: Held,
        color: gpui_kit::Hsla,
        ink: &Ink,
    ) -> Option<Mark> {
        let text = self.text(row, own, ix)?;
        let color = self.color.as_ref().map_or(color, |own| ink.color(own));
        held.words(depth::LABELS, &text.into(), color, self.size, ink)
    }

    /// The same along a ring, a letter after another.
    pub(crate) fn along(
        &self,
        (row, ix): (&ChartRow, usize),
        own: &str,
        ring: Ring,
        color: gpui_kit::Hsla,
        ink: &Ink,
    ) -> Vec<Mark> {
        let Some(text) = self.text(row, own, ix) else {
            return Vec::new();
        };
        let color = self.color.as_ref().map_or(color, |own| ink.color(own));
        ring.words(&text, color, self.size, ink)
    }
}

/// Where words are held, and by which end and edge.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Held {
    pub(crate) at: Spot,
    pub(crate) across: Side,
    pub(crate) down: Side,
}

impl Held {
    /// `getCartesianPosition`: at the box `[x, y, width, height]`, which may lie back.
    pub(crate) fn at_box(
        [x, y, width, height]: [f64; 4],
        position: LabelPosition,
        offset: f64,
    ) -> Self {
        let (left, up) = (width < 0., height < 0.);
        let across = if left { -offset } else { offset };
        let down = if up { -offset } else { offset };
        let (middle, center) = (x + width / 2., y + height / 2.);
        let (at, across, down) = match position {
            LabelPosition::Top => ([middle, y - down], Side::Middle, Side::End.turned(up)),
            LabelPosition::Bottom => (
                [middle, y + height + down],
                Side::Middle,
                Side::Start.turned(up),
            ),
            LabelPosition::Left => ([x - across, center], Side::End.turned(left), Side::Middle),
            LabelPosition::Right => (
                [x + width + across, center],
                Side::Start.turned(left),
                Side::Middle,
            ),
            LabelPosition::InsideLeft => {
                ([x + across, center], Side::Start.turned(left), Side::Middle)
            }
            LabelPosition::InsideRight => (
                [x + width - across, center],
                Side::End.turned(left),
                Side::Middle,
            ),
            LabelPosition::InsideTop => ([middle, y + down], Side::Middle, Side::Start.turned(up)),
            LabelPosition::InsideBottom => (
                [middle, y + height - down],
                Side::Middle,
                Side::End.turned(up),
            ),
            LabelPosition::Center
            | LabelPosition::InsideStart
            | LabelPosition::InsideEnd
            | LabelPosition::End
            | LabelPosition::Outside => ([middle, center], Side::Middle, Side::Middle),
        };
        Self { at, across, down }
    }

    pub(crate) fn words(
        &self,
        depth: i32,
        words: &ChartWords,
        color: gpui_kit::Hsla,
        size: Pixels,
        ink: &Ink,
    ) -> Option<Mark> {
        let size = words.size.unwrap_or(size);
        let drop = self.down.drop() * f64::from(f32::from(size)) + f64::from(words.down);
        Mark::words(
            depth,
            Words {
                said: words.said(&ChartColor::Plain(color), gpui_kit::FontWeight::NORMAL, ink),
                at: [self.at[0], self.at[1] + drop],
                anchor: self.across,
                size,
                turn: 0.,
            },
        )
    }
}

/// The circle that words go along (`textPath`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ring {
    pub(crate) center: Spot,
    pub(crate) radius: f64,
    /// Where the words start, in degrees.
    pub(crate) from: f64,
    /// They go with the clock.
    pub(crate) clockwise: bool,
}

impl Ring {
    fn words(
        &self,
        text: &SharedString,
        color: gpui_kit::Hsla,
        size: Pixels,
        ink: &Ink,
    ) -> Vec<Mark> {
        let way = if self.clockwise { -1. } else { 1. };
        // `dominantBaseline="central"`: the middle of the letters is on the circle.
        let drop = ink.middle(size);
        let mut before = 0.;
        let mut marks = Vec::new();
        for (ix, letter) in text.char_indices() {
            let until: SharedString = text[..ix + letter.len_utf8()].to_owned().into();
            let [long, _] = ink.measure(&until, size);
            let middle = f64::midpoint(before, long);
            before = long;
            let angle = self.from + way * (middle / self.radius).to_degrees();
            let turn = if self.clockwise {
                90. - angle
            } else {
                -90. - angle
            };
            // Down from the line of the letters, which is turned as they are.
            let [x, y] = crate::chart_math::around(self.center, self.radius, angle);
            let turned = turn.to_radians();
            let at = [x - turned.sin() * drop, y + turned.cos() * drop];
            marks.extend(Mark::words(
                depth::LABELS,
                Words {
                    said: vec![crate::chart_marks::Said {
                        text: letter.to_string().into(),
                        weight: gpui_kit::FontWeight::NORMAL,
                        color,
                    }],
                    at,
                    anchor: Side::Middle,
                    size,
                    turn: turn.rem_euclid(360.),
                },
            ));
        }
        marks
    }
}
