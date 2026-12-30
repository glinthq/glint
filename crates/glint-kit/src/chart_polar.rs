//! Radars, and bars that go round.

use std::rc::Rc;

use gpui_kit::{IntoElement, SharedString};

use crate::chart_cartesian::{StackOffset, bar_places, stacked};
use crate::chart_data::{ChartColor, ChartRow, ChartValue, ChartWords, Ink, Writes};
use crate::chart_frame::{ChartItem, ChartLegendItem, ChartReading};
use crate::chart_marks::{Mark, Paint, Side, Stroke, Words, depth};
use crate::chart_math::{
    Linear, Outline, Rows, Sector, Spot, around, count, nice_ticks, plain_ticks,
};
use crate::chart_pie::{PART, in_middle, on_sector};
use crate::chart_plot::{
    Active, ChartDot, DotBase, Dots, Draws, Frame, Geometry, LabelList, LabelPosition, Look, Ring,
    Room, framed, nearest,
};

/// `#808080`: the words of the axes of a round chart, which shadcn leaves as Recharts has them.
const WORDS: u32 = 0x80_80_80;
/// `#ccc`: the arc behind a ring.
const CURSOR: u32 = 0xcc_cc_cc;
/// `tickSize` of the axis around: between the edge and its words.
const TICK: f64 = 8.;

fn plain(color: u32) -> ChartColor {
    ChartColor::Plain(gpui_kit::rgb(color).into())
}

/// Makes the words of a tick, a line under another.
type Lines = Rc<dyn Fn(&ChartRow, usize) -> Vec<ChartWords>>;

/// The names around a radar.
///
/// shadcn: Recharts' `PolarAngleAxis`.
#[derive(Clone)]
pub struct PolarAngleAxis {
    key: SharedString,
    formatter: Option<Writes>,
    words: Option<Lines>,
}

impl PolarAngleAxis {
    /// The rows, called by what they say under `key`.
    pub fn of(key: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            formatter: None,
            words: None,
        }
    }

    /// Writes the words of a tick, of which it is told the place too.
    pub fn tick_formatter<S: Into<SharedString>>(
        mut self,
        writes: impl Fn(&ChartValue, usize) -> S + 'static,
    ) -> Self {
        self.formatter = Some(Rc::new(move |value, ix| writes(value, ix).into()));
        self
    }

    /// Words of the application's own at a tick, a line under another: how far each is under the
    /// first, [`ChartWords::down`] says.
    pub fn tick(mut self, words: impl Fn(&ChartRow, usize) -> Vec<ChartWords> + 'static) -> Self {
        self.words = Some(Rc::new(words));
        self
    }
}

/// The numbers from the middle of a radar outwards, and the names of the rings of a
/// [`RadialBarChart`].
///
/// shadcn: Recharts' `PolarRadiusAxis`.
#[derive(Clone)]
pub struct PolarRadiusAxis {
    angle: f64,
    side: Side,
    tick: bool,
    line: bool,
    color: ChartColor,
    count: usize,
    formatter: Option<Writes>,
}

impl Default for PolarRadiusAxis {
    fn default() -> Self {
        Self::new()
    }
}

impl PolarRadiusAxis {
    /// One to the right.
    pub fn new() -> Self {
        Self {
            angle: 0.,
            side: Side::Start,
            tick: true,
            line: true,
            color: plain(CURSOR),
            count: 5,
            formatter: None,
        }
    }

    /// At which angle it is, in degrees from the right against the clock.
    pub fn angle(mut self, angle: f32) -> Self {
        self.angle = angle.into();
        self
    }

    /// Its words are over its line, and not beside it (`orientation="middle"`).
    pub fn centered(mut self) -> Self {
        self.side = Side::Middle;
        self
    }

    /// Whether it has words.
    pub fn tick(mut self, tick: bool) -> Self {
        self.tick = tick;
        self
    }

    /// Whether a line is along it.
    pub fn axis_line(mut self, line: bool) -> Self {
        self.line = line;
        self
    }

    /// The color of its words.
    pub fn stroke(mut self, color: impl Into<ChartColor>) -> Self {
        self.color = color.into();
        self
    }

    /// About how many numbers it has.
    pub fn tick_count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// Writes the words of a tick, of which it is told the place too.
    pub fn tick_formatter<S: Into<SharedString>>(
        mut self,
        writes: impl Fn(&ChartValue, usize) -> S + 'static,
    ) -> Self {
        self.formatter = Some(Rc::new(move |value, ix| writes(value, ix).into()));
        self
    }

    fn marks(
        &self,
        center: Spot,
        ends: [f64; 2],
        ticks: &[(f64, ChartValue)],
        ink: &Ink,
    ) -> Vec<Mark> {
        let mut marks = Vec::new();
        if self.line {
            let [from, to] = ends.map(|radius| around(center, radius, self.angle));
            let stroke = Stroke::new(ink.color(&plain(CURSOR)), 1.);
            marks.extend(Mark::path(
                depth::AXIS,
                Outline::line(from, to),
                None,
                stroke,
            ));
        }
        if !self.tick {
            return marks;
        }
        for (ix, (radius, value)) in ticks.iter().enumerate() {
            let text = match &self.formatter {
                Some(writes) => writes(value, ix),
                None => value.plain(),
            };
            let words = ChartWords::new(text);
            marks.extend(Mark::words(
                depth::AXIS,
                Words {
                    said: words.said(&self.color, gpui_kit::FontWeight::NORMAL, ink),
                    at: around(center, *radius, self.angle),
                    anchor: self.side,
                    size: Ink::SIZE,
                    turn: 90. - self.angle,
                },
            ));
        }
        marks
    }
}

/// The lines behind a round chart.
///
/// shadcn: Recharts' `PolarGrid`.
#[derive(Clone)]
pub struct PolarGrid {
    circle: bool,
    lines: bool,
    radii: Option<Vec<f64>>,
    stroke: Option<ChartColor>,
    width: f32,
    fills: Vec<ChartColor>,
    opacity: f32,
}

impl Default for PolarGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl PolarGrid {
    /// Lines from the middle, and from one of them to the next.
    pub fn new() -> Self {
        Self {
            circle: false,
            lines: true,
            radii: None,
            stroke: Some(ChartColor::Border),
            width: 1.,
            fills: Vec::new(),
            opacity: 1.,
        }
    }

    /// Circles in place of polygons (`gridType="circle"`).
    pub fn circle(mut self) -> Self {
        self.circle = true;
        self
    }

    /// Whether there are lines from the middle.
    pub fn radial_lines(mut self, lines: bool) -> Self {
        self.lines = lines;
        self
    }

    /// How far from the middle the rings are, in px, in place of where the axis has its ticks.
    pub fn polar_radius(mut self, radii: impl IntoIterator<Item = f32>) -> Self {
        self.radii = Some(radii.into_iter().map(f64::from).collect());
        self
    }

    /// The color of its lines, or none of them.
    pub fn stroke(mut self, color: impl Into<Option<ChartColor>>) -> Self {
        self.stroke = color.into();
        self
    }

    /// How wide its lines are, in px.
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// What its rings are filled with, each from the middle on. One color is for all of them, and
    /// where there are several, the first is for the first ring that is drawn, and the last for the
    /// others.
    pub fn fills<C: Into<ChartColor>>(mut self, colors: impl IntoIterator<Item = C>) -> Self {
        self.fills = colors.into_iter().map(Into::into).collect();
        self
    }

    /// How opaque it is.
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    fn marks(
        &self,
        center: Spot,
        ends: [f64; 2],
        radii: impl IntoIterator<Item = f64>,
        angles: &[f64],
        ink: &Ink,
    ) -> Vec<Mark> {
        let stroke = self
            .stroke
            .as_ref()
            .and_then(|color| Stroke::new(ink.color(color).opacity(self.opacity), self.width));
        let own;
        let radii: Vec<f64> = if let Some(radii) = &self.radii {
            own = radii.clone();
            own
        } else {
            radii.into_iter().collect()
        };
        let mut marks = Vec::new();
        for (ix, radius) in radii.into_iter().enumerate() {
            let outline = if self.circle {
                Outline::circle(center, radius)
            } else {
                let corners: Vec<_> = angles
                    .iter()
                    .map(|angle| around(center, radius, *angle))
                    .collect();
                Outline::closed(&corners)
            };
            let fill = self.fills.get(ix).or(self.fills.last());
            let fill = fill.map(|color| Paint::Flat(ink.color(color).opacity(self.opacity)));
            if radius > 0. {
                marks.extend(Mark::path(depth::GRID, outline, fill, stroke.clone()));
            }
        }
        if self.lines {
            for angle in angles {
                let [from, to] = ends.map(|radius| around(center, radius, *angle));
                let line = Outline::line(from, to);
                marks.extend(Mark::path(depth::GRID, line, None, stroke.clone()));
            }
        }
        marks
    }
}

/// A series that is a polygon around the middle.
///
/// shadcn: Recharts' `Radar`.
#[derive(Clone)]
pub struct Radar {
    key: SharedString,
    fill: ChartColor,
    opacity: f32,
    stroke: Option<ChartColor>,
    width: f32,
    dots: Dots,
    active_dot: Option<ChartDot>,
}

impl Radar {
    /// One of the numbers under `key`.
    pub fn new(key: impl Into<SharedString>) -> Self {
        let key = key.into();
        Self {
            fill: ChartColor::Of(key.clone()),
            key,
            opacity: 1.,
            stroke: None,
            width: 1.,
            dots: Dots::None,
            active_dot: Some(ChartDot::new().radius(4.)),
        }
    }

    /// Its color. As it comes, the one its key has in the chart's config.
    pub fn fill(mut self, color: impl Into<ChartColor>) -> Self {
        self.fill = color.into();
        self
    }

    /// How opaque it is.
    pub fn fill_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// The color of the line around it.
    pub fn stroke(mut self, color: impl Into<ChartColor>) -> Self {
        self.stroke = Some(color.into());
        self
    }

    /// How wide the line around it is, in px.
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// A dot at every number.
    pub fn dot(mut self, dot: ChartDot) -> Self {
        self.dots = Dots::All(dot);
        self
    }

    /// The dot at the row that is pointed at, or none.
    pub fn active_dot(mut self, dot: impl Into<Option<ChartDot>>) -> Self {
        self.active_dot = dot.into();
        self
    }
}

/// Several numbers of each row, on lines from one middle.
///
/// shadcn: Recharts' `RadarChart`.
#[derive(Clone, IntoElement)]
pub struct RadarChart {
    rows: Vec<ChartRow>,
    radars: Vec<Radar>,
    grid: Option<PolarGrid>,
    angle_axis: Option<PolarAngleAxis>,
    radius_axis: Option<PolarRadiusAxis>,
    pub(crate) frame: Frame,
}
framed!(RadarChart);

/// Where a radar is.
struct Web {
    center: Spot,
    /// How far from the middle a number is.
    scale: Linear,
    ticks: Vec<f64>,
}

impl RadarChart {
    /// One of these rows, the first at the top and the next with the clock.
    #[track_caller]
    pub fn new(rows: impl IntoIterator<Item = ChartRow>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
            radars: Vec::new(),
            grid: None,
            angle_axis: None,
            radius_axis: None,
            frame: Frame::here(),
        }
    }

    /// Adds a series.
    pub fn radar(mut self, radar: Radar) -> Self {
        self.radars.push(radar);
        self
    }

    /// The lines behind it.
    pub fn grid(mut self, grid: PolarGrid) -> Self {
        self.grid = Some(grid);
        self
    }

    /// The names around it.
    pub fn angle_axis(mut self, axis: PolarAngleAxis) -> Self {
        self.angle_axis = Some(axis);
        self
    }

    /// Its numbers.
    pub fn radius_axis(mut self, axis: PolarRadiusAxis) -> Self {
        self.radius_axis = Some(axis);
        self
    }

    fn web(&self, room: &Room) -> Web {
        let (center, most) = room.round();
        let number = |row: &ChartRow, radar: &Radar| row.get(&radar.key)?.number();
        let numbers = self.rows.iter().flat_map(|row| {
            self.radars
                .iter()
                .filter_map(move |radar| number(row, radar))
        });
        let (least, high) =
            numbers.fold((0f64, 0f64), |(least, high), n| (least.min(n), high.max(n)));
        let wanted = self.radius_axis.as_ref().map_or(5, |axis| axis.count);
        let ticks = nice_ticks(least, high, wanted, false);
        let ends = [ticks.first(), ticks.last()].map(|end| end.copied().unwrap_or(0.));
        Web {
            center,
            scale: Linear {
                domain: ends,
                range: [0., most * PART],
            },
            ticks,
        }
    }

    /// From the top, with the clock.
    fn angle(&self, ix: usize) -> f64 {
        90. - 360. * count(ix) / count(self.rows.len().max(1))
    }

    fn names(&self, axis: &PolarAngleAxis, web: &Web, ink: &Ink) -> Vec<Mark> {
        let mut marks = Vec::new();
        for (ix, row) in self.rows.iter().enumerate() {
            let angle = self.angle(ix);
            let at = around(web.center, web.scale.range[1] + TICK, angle);
            let (sin, cos) = angle.to_radians().sin_cos();
            let anchor = if cos > 1e-5 {
                Side::Start
            } else if cos < -1e-5 {
                Side::End
            } else {
                Side::Middle
            };
            // Over the chart the words stand on their place, and under it they hang from it.
            let down = if cos.abs() > std::f64::consts::FRAC_1_SQRT_2 {
                Side::Middle
            } else if sin > 0. {
                Side::End
            } else {
                Side::Start
            };
            let color = ink.color(&plain(WORDS));
            let held = |down| crate::chart_plot::Held {
                at,
                across: anchor,
                down,
            };
            if let Some(words) = &axis.words {
                for line in words(row, ix) {
                    let held = held(Side::End);
                    marks.extend(held.words(depth::AXIS, &line, color, Ink::SIZE, ink));
                }
                continue;
            }
            let Some(name) = row.get(&axis.key) else {
                continue;
            };
            let text = match &axis.formatter {
                Some(writes) => writes(name, ix),
                None => name.plain(),
            };
            marks.extend(held(down).words(depth::AXIS, &text.into(), color, Ink::SIZE, ink));
        }
        marks
    }
}

impl Draws for RadarChart {
    fn geometry(&self, room: &Room) -> Geometry {
        let web = self.web(room);
        let at = |ix: usize, number: f64| {
            let [x, y] = around(web.center, web.scale.at(number), self.angle(ix));
            [x, y, 0., 0.]
        };
        self.radars
            .iter()
            .map(|radar| {
                let number = |row: &ChartRow| row.get(&radar.key)?.number();
                let rows = self.rows.iter().enumerate();
                rows.map(|(ix, row)| Some(at(ix, number(row)?))).collect()
            })
            .collect()
    }

    fn starts(&self, room: &Room, goal: &Geometry) -> Geometry {
        let ([x, y], _) = room.round();
        let from_middle =
            |series: &Vec<Option<_>>| series.iter().map(|at| at.map(|_| [x, y, 0., 0.])).collect();
        goal.iter().map(from_middle).collect()
    }

    fn marks(&self, room: &Room, look: &Look, ink: &Ink) -> Vec<Mark> {
        let web = self.web(room);
        let ends = web.scale.range;
        let angles: Vec<_> = (0..self.rows.len()).map(|ix| self.angle(ix)).collect();
        let radius = |tick: &f64| web.scale.at(*tick);
        let mut marks = Vec::new();
        if let Some(grid) = &self.grid {
            let radii = web.ticks.iter().map(radius);
            marks.extend(grid.marks(web.center, ends, radii, &angles, ink));
        }
        if let Some(axis) = &self.angle_axis {
            marks.extend(self.names(axis, &web, ink));
        }
        if let Some(axis) = &self.radius_axis {
            let ticks: Vec<_> = web
                .ticks
                .iter()
                .map(|tick| (radius(tick), ChartValue::Number(*tick)))
                .collect();
            marks.extend(axis.marks(web.center, ends, &ticks, ink));
        }
        if let Some(active) = look.active.filter(|_| look.cursor) {
            let [from, to] =
                ends.map(|radius| around(web.center, radius, self.angle(active.index)));
            let stroke = Stroke::new(ink.color(&ChartColor::Border), 1.);
            marks.extend(Mark::path(
                depth::CURSOR_LINE,
                Outline::line(from, to),
                None,
                stroke,
            ));
        }
        for (radar, now) in self.radars.iter().zip(look.now) {
            let spots: Vec<_> = now
                .iter()
                .enumerate()
                .filter_map(|(ix, at)| at.map(|[x, y, ..]| (ix, [x, y])))
                .collect();
            let corners: Vec<_> = spots.iter().map(|(_, at)| *at).collect();
            let color = ink.color(&radar.fill);
            let stroke = radar.stroke.as_ref();
            let stroke = stroke.and_then(|color| Stroke::new(ink.color(color), radar.width));
            let fill = Paint::Flat(color.opacity(radar.opacity));
            marks.extend(Mark::path(
                depth::AREA,
                Outline::closed(&corners),
                Some(fill),
                stroke,
            ));
            let base = DotBase {
                fill: radar.fill.clone(),
                opacity: radar.opacity,
                stroke: radar.stroke.clone(),
                width: radar.width,
            };
            marks.extend(radar.dots.marks(&spots, &self.rows, &base, ink));
            if let Some((active, dot)) = look.active.zip(radar.active_dot.as_ref())
                && let Some((_, at)) = spots.iter().find(|(ix, _)| *ix == active.index)
            {
                let base = DotBase {
                    fill: radar.stroke.clone().unwrap_or_else(|| radar.fill.clone()),
                    opacity: 1.,
                    stroke: None,
                    width: 2.,
                };
                marks.extend(dot.marks(depth::ACTIVE_DOT, *at, &base, ink));
            }
        }
        marks
    }

    fn find(&self, room: &Room, _: &Geometry, at: Spot) -> Option<Active> {
        let web = self.web(room);
        let whole = Sector {
            center: web.center,
            inner: 0.,
            outer: web.scale.range[1],
            from: 90.,
            to: -270.,
            corner: 0.,
        };
        let (radius, angle) = whole.holds(at)?;
        let angles = (0..self.rows.len()).map(|ix| self.angle(ix));
        let index = nearest(angle, angles, true)?;
        Some(Active {
            index,
            series: None,
            at: around(web.center, radius, self.angle(index)),
        })
    }

    /// Recharts takes the angle for a height here; this is halfway along the line of the row.
    fn at_index(&self, room: &Room, _: &Geometry, index: usize) -> Option<Active> {
        let web = self.web(room);
        (index < self.rows.len()).then(|| Active {
            index,
            series: None,
            at: around(web.center, web.scale.range[1] / 2., self.angle(index)),
        })
    }

    fn stops(&self) -> usize {
        self.rows.len()
    }

    fn reading(&self, active: Active, ink: &Ink) -> ChartReading {
        let key = self.angle_axis.as_ref().map(|axis| &axis.key);
        let series = self.radars.iter().map(|radar| {
            let color = radar.stroke.as_ref().unwrap_or(&radar.fill);
            (&radar.key, color)
        });
        reading_of(&self.rows, active.index, key, series, ink)
    }

    fn legend(&self, ink: &Ink) -> Vec<ChartLegendItem> {
        self.radars
            .iter()
            .map(|radar| ChartLegendItem {
                key: Some(radar.key.clone()),
                name: Some(radar.key.clone()),
                color: ink.color(radar.stroke.as_ref().unwrap_or(&radar.fill)),
                row: None,
            })
            .collect()
    }
}

/// What a tooltip says of one row: what it is called, and the number of each series.
fn reading_of<'a>(
    rows: &[ChartRow],
    index: usize,
    key: Option<&SharedString>,
    series: impl Iterator<Item = (&'a SharedString, &'a ChartColor)>,
    ink: &Ink,
) -> ChartReading {
    let Some(row) = rows.get(index) else {
        return ChartReading::default();
    };
    ChartReading {
        index,
        label: key.and_then(|key| row.get(key)).cloned(),
        items: series
            .filter_map(|(key, color)| {
                Some(ChartItem {
                    key: key.clone(),
                    name: Some(key.clone()),
                    value: Some(row.get(key)?.clone()),
                    color: ink.color(row.fill.as_ref().unwrap_or(color)),
                    row: row.clone(),
                })
            })
            .collect(),
    }
}

/// A series that is a bar around the middle at every row.
///
/// shadcn: Recharts' `RadialBar`.
#[derive(Clone)]
pub struct RadialBar {
    key: SharedString,
    fill: ChartColor,
    background: bool,
    corner: f64,
    stack: Option<SharedString>,
    labels: Vec<LabelList>,
}

impl RadialBar {
    /// One of the numbers under `key`.
    pub fn new(key: impl Into<SharedString>) -> Self {
        let key = key.into();
        Self {
            fill: ChartColor::Of(key.clone()),
            key,
            background: false,
            corner: 0.,
            stack: None,
            labels: Vec::new(),
        }
    }

    /// The color of the bars, but for a row that has one of its own. As it comes, the one its key
    /// has in the chart's config.
    pub fn fill(mut self, color: impl Into<ChartColor>) -> Self {
        self.fill = color.into();
        self
    }

    /// Shows how far each bar could go.
    pub fn background(mut self) -> Self {
        self.background = true;
        self
    }

    /// How round the ends of the bars are, in px.
    pub fn corner_radius(mut self, radius: f32) -> Self {
        self.corner = radius.into();
        self
    }

    /// It goes on where the series before it of the same stack ends.
    pub fn stack(mut self, stack: impl Into<SharedString>) -> Self {
        self.stack = Some(stack.into());
        self
    }

    /// Words at every bar.
    pub fn label(mut self, label: LabelList) -> Self {
        self.labels.push(label);
        self
    }
}

/// Bars around one middle, a ring for each row.
///
/// shadcn: Recharts' `RadialBarChart`.
#[derive(Clone, IntoElement)]
pub struct RadialBarChart {
    rows: Vec<ChartRow>,
    bars: Vec<RadialBar>,
    grid: Option<PolarGrid>,
    radius_axis: Option<PolarRadiusAxis>,
    name_key: Option<SharedString>,
    ends: [f64; 2],
    inner: f64,
    outer: Option<f64>,
    middle: Vec<ChartWords>,
    pub(crate) frame: Frame,
}
framed!(RadialBarChart);

/// Where the rings are.
struct Rings {
    center: Spot,
    rows: Rows,
    /// At which angle a number is.
    scale: Linear,
    /// From how far to how far from the middle.
    ends: [f64; 2],
}

impl RadialBarChart {
    /// One of these rows, the first nearest to the middle.
    #[track_caller]
    pub fn new(rows: impl IntoIterator<Item = ChartRow>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
            bars: Vec::new(),
            grid: None,
            radius_axis: None,
            name_key: None,
            ends: [0., 360.],
            inner: 0.,
            outer: None,
            middle: Vec::new(),
            frame: Frame::here(),
        }
    }

    /// Adds a series.
    pub fn bar(mut self, bar: RadialBar) -> Self {
        self.bars.push(bar);
        self
    }

    /// The lines behind it.
    pub fn grid(mut self, grid: PolarGrid) -> Self {
        self.grid = Some(grid);
        self
    }

    /// What the rings are called, with `name_key`.
    pub fn radius_axis(mut self, axis: PolarRadiusAxis) -> Self {
        self.radius_axis = Some(axis);
        self
    }

    /// Under which key a row says what its ring is called.
    pub fn name_key(mut self, key: impl Into<SharedString>) -> Self {
        self.name_key = Some(key.into());
        self
    }

    /// From which angle to which the numbers go, in degrees from the right against the clock.
    pub fn angles(mut self, from: f32, to: f32) -> Self {
        self.ends = [from.into(), to.into()];
        self
    }

    /// How far from the middle the rings start, in px.
    pub fn inner_radius(mut self, radius: f32) -> Self {
        self.inner = radius.into();
        self
    }

    /// How far from the middle they end, in px: 80 % of the room, where it is not said.
    pub fn outer_radius(mut self, radius: f32) -> Self {
        self.outer = Some(radius.into());
        self
    }

    /// Adds a line of words in the middle.
    pub fn middle(mut self, words: impl Into<ChartWords>) -> Self {
        self.middle.push(words.into());
        self
    }

    fn rings(&self, room: &Room) -> Rings {
        let (center, most) = room.round();
        let ends = [self.inner, self.outer.unwrap_or(most * PART)];
        let numbers = self.rows.iter().flat_map(|row| {
            let number = move |bar: &RadialBar| row.get(&bar.key)?.number();
            self.bars.iter().filter_map(number)
        });
        let (least, high) =
            numbers.fold((0f64, 0f64), |(least, high), n| (least.min(n), high.max(n)));
        Rings {
            center,
            rows: Rows::bands(self.rows.len(), ends),
            scale: Linear {
                domain: [least, if least == high { least + 1. } else { high }],
                range: self.ends,
            },
            ends,
        }
    }

    /// From which number to which the bar of each series goes in a row.
    fn values(&self, row: &ChartRow, scale: &Linear) -> Vec<Option<[f64; 2]>> {
        let number = |bar: &RadialBar| row.get(&bar.key).and_then(ChartValue::number);
        self.bars
            .iter()
            .enumerate()
            .map(|(ix, bar)| {
                let value = number(bar);
                if bar.stack.is_none() {
                    return value.map(|to| [scale.base(), to]);
                }
                let under = self.bars[..=ix].iter().filter(|it| it.stack == bar.stack);
                let numbers: Vec<_> = under.map(|it| number(it).unwrap_or(0.)).collect();
                stacked(&numbers, StackOffset::None)
                    .last()
                    .map(|pair| scale.inside(*pair))
            })
            .collect()
    }
}

impl Draws for RadialBarChart {
    fn geometry(&self, room: &Room) -> Geometry {
        let rings = self.rings(room);
        let stacks: Vec<_> = self
            .bars
            .iter()
            .map(|bar| Some(bar.stack.as_ref()))
            .collect();
        let places = bar_places(&stacks, rings.rows.width());
        let mut found: Geometry = vec![Vec::new(); self.bars.len()];
        for (ix, row) in self.rows.iter().enumerate() {
            let values = self.values(row, &rings.scale);
            for ((series, value), (start, wide)) in found.iter_mut().zip(values).zip(&places) {
                let inner = rings.rows.start(ix) + start;
                series.push(value.map(|[from, to]| {
                    let [from, to] = [from, to].map(|n| rings.scale.at(n));
                    [from, to, inner, inner + wide]
                }));
            }
        }
        found
    }

    fn starts(&self, _: &Room, goal: &Geometry) -> Geometry {
        let start = self.ends[0];
        let from_start = |series: &Vec<Option<[f64; 4]>>| {
            let bars = series.iter();
            bars.map(|bar| bar.map(|[_, _, inner, outer]| [start, start, inner, outer]))
                .collect()
        };
        goal.iter().map(from_start).collect()
    }

    fn marks(&self, room: &Room, look: &Look, ink: &Ink) -> Vec<Mark> {
        let rings = self.rings(room);
        let center = rings.center;
        let middles: Vec<_> = (0..self.rows.len())
            .map(|ix| rings.rows.middle(ix))
            .collect();
        let mut marks = Vec::new();
        if let Some(grid) = &self.grid {
            let [least, most] = rings.scale.domain;
            let angles: Vec<_> = plain_ticks(least, most, 10)
                .into_iter()
                .map(|tick| rings.scale.at(tick))
                .collect();
            marks.extend(grid.marks(center, rings.ends, middles.iter().copied(), &angles, ink));
        }
        if let Some(axis) = &self.radius_axis {
            let name = |ix: usize| {
                let key = self.name_key.as_ref();
                let name = key.and_then(|key| self.rows[ix].get(key)).cloned();
                name.unwrap_or(ChartValue::Number(count(ix)))
            };
            let ticks = middles.iter().copied().enumerate();
            let ticks: Vec<_> = ticks.map(|(ix, at)| (at, name(ix))).collect();
            marks.extend(axis.marks(center, rings.ends, &ticks, ink));
        }
        if let Some(active) = look.active.filter(|_| look.cursor) {
            let radius = middles[active.index];
            let arc = Sector {
                center,
                inner: radius,
                outer: radius,
                from: self.ends[0],
                to: self.ends[1],
                corner: 0.,
            };
            let stroke = Stroke::new(ink.color(&plain(CURSOR)), 1.);
            if let Some(outline) = arc.outline() {
                marks.extend(Mark::path(depth::CURSOR_LINE, outline, None, stroke));
            }
        }
        for (bar, now) in self.bars.iter().zip(look.now) {
            for (ix, numbers) in now.iter().enumerate() {
                let Some([from, to, inner, outer]) = *numbers else {
                    continue;
                };
                let row = &self.rows[ix];
                let sector = Sector {
                    center,
                    inner,
                    outer,
                    from,
                    to,
                    corner: bar.corner,
                };
                if bar.background {
                    let whole = Sector {
                        from: self.ends[0],
                        to: self.ends[1],
                        ..sector
                    };
                    let fill = Paint::Flat(ink.color(&ChartColor::Muted));
                    if let Some(outline) = whole.outline() {
                        marks.extend(Mark::path(depth::BAR_BACKGROUND, outline, Some(fill), None));
                    }
                }
                let color = ink.color(row.fill.as_ref().unwrap_or(&bar.fill));
                if let Some(outline) = sector.outline() {
                    marks.extend(Mark::path(
                        depth::BAR,
                        outline,
                        Some(Paint::Flat(color)),
                        None,
                    ));
                }
                if !look.settled {
                    continue;
                }
                for label in &bar.labels {
                    let label_row = (row, ix);
                    if let Some(ring) = ring_of(label, &sector) {
                        marks.extend(label.along(label_row, &bar.key, ring, color, ink));
                    } else {
                        let held = on_sector(center, [from, to, inner, outer], label);
                        marks.extend(label.mark(label_row, &bar.key, held, color, ink));
                    }
                }
            }
        }
        marks.extend(in_middle(center, &self.middle, ink));
        marks
    }

    fn find(&self, room: &Room, _: &Geometry, at: Spot) -> Option<Active> {
        let rings = self.rings(room);
        let [from, to] = self.ends;
        let whole = Sector {
            center: rings.center,
            inner: rings.ends[0],
            outer: rings.ends[1],
            from,
            to,
            corner: 0.,
        };
        let (radius, angle) = whole.holds(at)?;
        let middles = (0..self.rows.len()).map(|ix| rings.rows.middle(ix));
        let index = nearest(radius, middles, false)?;
        Some(Active {
            index,
            series: None,
            at: around(rings.center, rings.rows.middle(index), angle),
        })
    }

    /// Recharts takes the distance from the middle for a height here; this is on the ring, halfway
    /// round.
    fn at_index(&self, room: &Room, _: &Geometry, index: usize) -> Option<Active> {
        let rings = self.rings(room);
        let [from, to] = self.ends;
        (index < self.rows.len()).then(|| Active {
            index,
            series: None,
            at: around(
                rings.center,
                rings.rows.middle(index),
                f64::midpoint(from, to),
            ),
        })
    }

    fn stops(&self) -> usize {
        self.rows.len()
    }

    fn reading(&self, active: Active, ink: &Ink) -> ChartReading {
        let series = self.bars.iter().map(|bar| (&bar.key, &bar.fill));
        reading_of(
            &self.rows,
            active.index,
            self.name_key.as_ref(),
            series,
            ink,
        )
    }

    fn legend(&self, ink: &Ink) -> Vec<ChartLegendItem> {
        let of = |bar: &RadialBar, row: &ChartRow| ChartLegendItem {
            key: None,
            name: row
                .text(self.name_key.as_deref().unwrap_or("name"))
                .cloned(),
            color: ink.color(row.fill.as_ref().unwrap_or(&bar.fill)),
            row: Some(row.clone()),
        };
        self.bars
            .iter()
            .flat_map(|bar| self.rows.iter().map(move |row| of(bar, row)))
            .collect()
    }
}

/// `renderRadialLabel`: how words go along a bar, if they do.
fn ring_of(label: &LabelList, bar: &Sector) -> Option<Ring> {
    let ahead = bar.to >= bar.from;
    let by = if ahead { label.offset } else { -label.offset };
    let (from, back) = match label.position {
        LabelPosition::InsideStart => (bar.from + by, false),
        LabelPosition::InsideEnd => (bar.to - by, true),
        LabelPosition::End => (bar.to + by, false),
        _ => return None,
    };
    Some(Ring {
        center: bar.center,
        radius: f64::midpoint(bar.inner, bar.outer),
        from,
        clockwise: back == ahead,
    })
}
