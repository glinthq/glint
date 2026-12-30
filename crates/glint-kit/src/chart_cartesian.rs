//! Areas, bars and lines between two axes.

use std::rc::Rc;

use gpui_kit::{IntoElement, Pixels, SharedString};

use crate::chart_data::{ChartColor, ChartFill, ChartRow, ChartValue, ChartWords, Ink, Writes};
use crate::chart_frame::{ChartItem, ChartLegendItem, ChartReading};
use crate::chart_marks::{Mark, Paint, Side, Stroke, depth};
use crate::chart_math::{
    ChartCurve, Linear, Outline, Rows, Spot, bar, count, fixed_ticks, nice_ticks,
};
use crate::chart_plot::{
    Active, ChartDot, DotBase, Dots, Draws, Frame, Geometry, Held, LabelList, Look, Numbers, Room,
    framed, nearest,
};
use crate::tokens::rem;

/// `#666`: the lines of an axis, which shadcn leaves as Recharts has them.
const AXIS: u32 = 0x66_66_66;
/// `tickSize`: between an axis and its words, also where there is no line.
const TICK: f64 = 6.;
/// How high a line of words is, in parts of their size: what a page has by itself, and Recharts
/// measures.
const LINE: f64 = 1.5;

/// `barGap` and `barCategoryGap`: between two bars of a row, and what a row keeps free on each side.
const BAR_GAP: f64 = 4.;
const ROW_GAP: f64 = 0.1;

fn plain(color: u32) -> ChartColor {
    ChartColor::Plain(gpui_kit::rgb(color).into())
}

/// Which way the numbers go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CartesianLayout {
    /// The rows side by side, and the numbers upwards.
    #[default]
    Horizontal,
    /// The rows one under another, and the numbers to the right.
    Vertical,
}

/// What the series of a stack come to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StackOffset {
    /// Their sum.
    #[default]
    None,
    /// The whole axis, whatever their sum is.
    Expand,
    /// The numbers over zero upwards from it, the others downwards.
    Sign,
}

/// Which words of an axis are left out where there is no room for all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartInterval {
    /// The last is there, and before it those that fit.
    #[default]
    PreserveEnd,
    /// The first is there, and after it those that fit.
    PreserveStart,
    /// The first and the last are there, and between them those that fit.
    PreserveStartEnd,
    /// The first is there, and after it every second, third or so that fits.
    EquidistantPreserveStart,
    /// This many are left out after each, whether they fit or not.
    Skip(usize),
}

/// An axis of a [`CartesianChart`].
///
/// shadcn: Recharts' `XAxis` and `YAxis`.
#[derive(Clone)]
pub struct ChartAxis {
    key: Option<SharedString>,
    hide: bool,
    tick_line: bool,
    axis_line: bool,
    ticks: bool,
    margin: f64,
    count: usize,
    least_gap: f64,
    interval: ChartInterval,
    formatter: Option<Writes>,
    size: Option<f64>,
    opposite: bool,
    domain: Option<[f64; 2]>,
    decimals: bool,
}

impl Default for ChartAxis {
    fn default() -> Self {
        Self::new()
    }
}

impl ChartAxis {
    /// One of numbers.
    pub fn new() -> Self {
        Self {
            key: None,
            hide: false,
            tick_line: true,
            axis_line: true,
            ticks: true,
            margin: 2.,
            count: 5,
            least_gap: 5.,
            interval: ChartInterval::default(),
            formatter: None,
            size: None,
            opposite: false,
            domain: None,
            decimals: true,
        }
    }

    /// One of the rows, called by what they say under `key`.
    pub fn of(key: impl Into<SharedString>) -> Self {
        Self {
            key: Some(key.into()),
            ..Self::new()
        }
    }

    /// It takes no room and is not seen, but the chart goes by it.
    pub fn hide(mut self) -> Self {
        self.hide = true;
        self
    }

    /// Whether a short line is at every tick.
    pub fn tick_line(mut self, line: bool) -> Self {
        self.tick_line = line;
        self
    }

    /// Whether a line is along it.
    pub fn axis_line(mut self, line: bool) -> Self {
        self.axis_line = line;
        self
    }

    /// Whether it has words at all.
    pub fn tick(mut self, ticks: bool) -> Self {
        self.ticks = ticks;
        self
    }

    /// Between a tick's line and its words, in px.
    pub fn tick_margin(mut self, margin: f32) -> Self {
        self.margin = margin.into();
        self
    }

    /// About how many numbers it has.
    pub fn tick_count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// At least so much is between the words of two ticks, in px.
    pub fn min_tick_gap(mut self, gap: f32) -> Self {
        self.least_gap = gap.into();
        self
    }

    /// Which words are left out where there is no room for all.
    pub fn interval(mut self, interval: ChartInterval) -> Self {
        self.interval = interval;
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

    /// How high the axis under a chart is, or how wide the one beside it, in px.
    pub fn size(mut self, size: f32) -> Self {
        self.size = Some(size.into());
        self
    }

    /// Over the chart, or to its right.
    pub fn opposite(mut self) -> Self {
        self.opposite = true;
        self
    }

    /// From which number to which it goes, if none of the chart's is past them.
    pub fn domain(mut self, from: f64, to: f64) -> Self {
        self.domain = Some([from, to]);
        self
    }

    /// Whether its numbers may have a fraction.
    pub fn allow_decimals(mut self, decimals: bool) -> Self {
        self.decimals = decimals;
        self
    }

    fn write(&self, value: &ChartValue, ix: usize) -> SharedString {
        match &self.formatter {
            Some(writes) => writes(value, ix),
            None => value.plain(),
        }
    }
}

/// The lines behind a [`CartesianChart`].
///
/// shadcn: Recharts' `CartesianGrid`.
#[derive(Clone)]
pub struct CartesianGrid {
    horizontal: bool,
    vertical: bool,
    color: Option<ChartColor>,
    dash: Option<f32>,
}

impl Default for CartesianGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl CartesianGrid {
    /// Lines both ways.
    pub fn new() -> Self {
        Self {
            horizontal: true,
            vertical: true,
            color: None,
            dash: None,
        }
    }

    /// Whether there are lines from left to right.
    pub fn horizontal(mut self, lines: bool) -> Self {
        self.horizontal = lines;
        self
    }

    /// Whether there are lines from above to below.
    pub fn vertical(mut self, lines: bool) -> Self {
        self.vertical = lines;
        self
    }

    /// The color of the lines.
    pub fn stroke(mut self, color: impl Into<ChartColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Dashed lines, of dashes and gaps this long in px.
    pub fn dash(mut self, dash: f32) -> Self {
        self.dash = Some(dash);
        self
    }
}

/// A line across a chart at one row or at one number.
///
/// shadcn: Recharts' `ReferenceLine`.
#[derive(Clone)]
pub struct ReferenceLine {
    at: ChartValue,
    color: Option<ChartColor>,
    width: f32,
    dash: Option<f32>,
}

impl ReferenceLine {
    /// At a number of the axis of numbers, or at the row that the axis of the rows calls so.
    pub fn at(value: impl Into<ChartValue>) -> Self {
        Self {
            at: value.into(),
            color: None,
            width: 1.,
            dash: None,
        }
    }

    /// Its color.
    pub fn stroke(mut self, color: impl Into<ChartColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// How wide it is, in px.
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// A dashed line, of dashes and gaps this long in px.
    pub fn dash(mut self, dash: f32) -> Self {
        self.dash = Some(dash);
        self
    }
}

/// The line that an area and a line both are, and what is at its numbers.
#[derive(Clone)]
struct Along {
    key: SharedString,
    curve: ChartCurve,
    stroke: ChartColor,
    width: f32,
    dash: Option<f32>,
    dots: Dots,
    active_dot: Option<ChartDot>,
    labels: Vec<LabelList>,
    connects: bool,
}

/// A series that is an area under a line.
///
/// shadcn: Recharts' `Area`.
#[derive(Clone)]
pub struct Area {
    line: Along,
    fill: ChartFill,
    opacity: f32,
    stack: Option<SharedString>,
}

/// A series that is a line.
///
/// shadcn: Recharts' `Line`.
#[derive(Clone)]
pub struct Line {
    line: Along,
}

/// The methods that an area and a line share.
macro_rules! along {
    ($name:ty) => {
        impl $name {
            /// How the line goes from one number to the next (`type`).
            pub fn curve(mut self, curve: ChartCurve) -> Self {
                self.line.curve = curve;
                self
            }

            /// The color of the line. As it comes, the one its key has in the chart's config.
            pub fn stroke(mut self, color: impl Into<ChartColor>) -> Self {
                self.line.stroke = color.into();
                self
            }

            /// How wide the line is, in px.
            pub fn stroke_width(mut self, width: f32) -> Self {
                self.line.width = width;
                self
            }

            /// A dashed line, of dashes and gaps this long in px.
            pub fn stroke_dash(mut self, dash: f32) -> Self {
                self.line.dash = Some(dash);
                self
            }

            /// A dot at every number.
            pub fn dot(mut self, dot: ChartDot) -> Self {
                self.line.dots = Dots::All(dot);
                self
            }

            /// A dot of its own at every number.
            pub fn dots(mut self, dots: impl Fn(&ChartRow, usize) -> ChartDot + 'static) -> Self {
                self.line.dots = Dots::Each(Rc::new(dots));
                self
            }

            /// No dots, but for the one of a line through a single number.
            pub fn no_dots(mut self) -> Self {
                self.line.dots = Dots::None;
                self
            }

            /// The dot at the row that is pointed at, or none.
            pub fn active_dot(mut self, dot: impl Into<Option<ChartDot>>) -> Self {
                self.line.active_dot = dot.into();
                self
            }

            /// Words at every number.
            pub fn label(mut self, label: LabelList) -> Self {
                self.line.labels.push(label);
                self
            }

            /// Whether the line goes on over a row that has no number.
            pub fn connect_nulls(mut self, connects: bool) -> Self {
                self.line.connects = connects;
                self
            }
        }
    };
}
along!(Area);
along!(Line);

impl Along {
    fn new(key: SharedString, dots: Dots) -> Self {
        Self {
            stroke: ChartColor::Of(key.clone()),
            key,
            curve: ChartCurve::Linear,
            width: 1.,
            dash: None,
            dots,
            active_dot: Some(ChartDot::new().radius(4.)),
            labels: Vec::new(),
            connects: false,
        }
    }

    fn stroke(&self, ink: &Ink) -> Option<Stroke> {
        let line = Stroke::new(ink.color(&self.stroke), self.width)?;
        Some(Stroke {
            dash: self.dash,
            ..line
        })
    }

    /// The dots and the words at the numbers.
    fn marks(
        &self,
        series: &Series,
        chart: &CartesianChart,
        look: &Look,
        now: &[Option<Numbers>],
        ink: &Ink,
    ) -> Vec<Mark> {
        let spots: Vec<_> = now
            .iter()
            .enumerate()
            .filter_map(|(ix, it)| it.map(|[x, y, ..]| (ix, [x, y])))
            .collect();
        let base = DotBase {
            fill: match series {
                Series::Area(_) => self.stroke.clone(),
                // `fill="#fff"`
                _ => plain(0xff_ff_ff),
            },
            opacity: 1.,
            stroke: Some(self.stroke.clone()),
            width: self.width,
        };
        let mut marks = self.dots.marks(&spots, &chart.rows, &base, ink);
        let active = look.active.zip(self.active_dot.as_ref());
        if let Some((active, dot)) = active
            && let Some((_, at)) = spots.iter().find(|(ix, _)| *ix == active.index)
        {
            // `stroke="#fff"`, which shadcn shows as nothing.
            let base = DotBase {
                fill: self.stroke.clone(),
                opacity: 1.,
                stroke: None,
                width: 2.,
            };
            marks.extend(dot.marks(depth::ACTIVE_DOT, *at, &base, ink));
        }
        if look.settled {
            for label in &self.labels {
                for &(ix, [x, y]) in &spots {
                    let held = Held::at_box([x, y, 0., 0.], label.position, label.offset);
                    let color = ink.color(&self.stroke);
                    marks.extend(label.mark((&chart.rows[ix], ix), &self.key, held, color, ink));
                }
            }
        }
        marks
    }
}

impl Area {
    /// One of the numbers under `key`.
    pub fn new(key: impl Into<SharedString>) -> Self {
        let key = key.into();
        Self {
            fill: ChartColor::Of(key.clone()).into(),
            line: Along::new(key, Dots::None),
            opacity: 0.6,
            stack: None,
        }
    }

    /// What it is filled with. As it comes, the color its key has in the chart's config.
    pub fn fill(mut self, fill: impl Into<ChartFill>) -> Self {
        self.fill = fill.into();
        self
    }

    /// How opaque it is.
    pub fn fill_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// It stands on the series before it of the same stack.
    pub fn stack(mut self, stack: impl Into<SharedString>) -> Self {
        self.stack = Some(stack.into());
        self
    }
}

impl Line {
    /// One of the numbers under `key`.
    pub fn new(key: impl Into<SharedString>) -> Self {
        Self {
            line: Along::new(key.into(), Dots::All(ChartDot::new())),
        }
    }
}

/// How one bar is, where it is not as the others are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarLook {
    /// What it is filled with.
    pub fill: Option<ChartFill>,
    /// How opaque it is.
    pub fill_opacity: Option<f32>,
    /// The color of the line around it.
    pub stroke: Option<ChartColor>,
    /// How long the dashes of that line are, in px.
    pub dash: Option<f32>,
}

/// Makes the look of one bar.
type Looks = Rc<dyn Fn(&ChartRow, usize) -> BarLook>;

/// A series that is a bar at every row.
///
/// shadcn: Recharts' `Bar`.
#[derive(Clone)]
pub struct Bar {
    key: SharedString,
    fill: ChartFill,
    opacity: f32,
    stroke: Option<ChartColor>,
    width: f32,
    radius: [f64; 4],
    stack: Option<SharedString>,
    labels: Vec<LabelList>,
    look: Option<Looks>,
}

impl Bar {
    /// One of the numbers under `key`.
    pub fn new(key: impl Into<SharedString>) -> Self {
        let key = key.into();
        Self {
            fill: ChartColor::Of(key.clone()).into(),
            key,
            opacity: 1.,
            stroke: None,
            width: 1.,
            radius: [0.; 4],
            stack: None,
            labels: Vec::new(),
            look: None,
        }
    }

    /// What the bars are filled with, but for a row that has a color of its own. As it comes, the
    /// color its key has in the chart's config.
    pub fn fill(mut self, fill: impl Into<ChartFill>) -> Self {
        self.fill = fill.into();
        self
    }

    /// How opaque they are.
    pub fn fill_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// The color of the line around them.
    pub fn stroke(mut self, color: impl Into<ChartColor>) -> Self {
        self.stroke = Some(color.into());
        self
    }

    /// How wide the line around them is, in px.
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// How round their corners are, in px.
    pub fn radius(self, radius: f32) -> Self {
        self.corners([radius; 4])
    }

    /// The same for each corner: at the far left, the far right, the near right and the near left
    /// of a bar that stands (`radius={[4, 4, 0, 0]}`).
    pub fn corners(mut self, corners: [f32; 4]) -> Self {
        self.radius = corners.map(f64::from);
        self
    }

    /// It stands on the series before it of the same stack.
    pub fn stack(mut self, stack: impl Into<SharedString>) -> Self {
        self.stack = Some(stack.into());
        self
    }

    /// Words at every bar.
    pub fn label(mut self, label: LabelList) -> Self {
        self.labels.push(label);
        self
    }

    /// A look of its own for some of the bars (`shape`).
    pub fn look(mut self, look: impl Fn(&ChartRow, usize) -> BarLook + 'static) -> Self {
        self.look = Some(Rc::new(look));
        self
    }

    fn marks(
        &self,
        chart: &CartesianChart,
        look: &Look,
        now: &[Option<Numbers>],
        ink: &Ink,
    ) -> Vec<Mark> {
        let mut marks = Vec::new();
        // One list of words lies over the one before.
        let mut said = vec![Vec::new(); self.labels.len()];
        for (ix, numbers) in now.iter().enumerate() {
            let Some(at) = numbers.filter(|[_, _, w, h]| *w != 0. && *h != 0.) else {
                continue;
            };
            let row = &chart.rows[ix];
            let own = self.look.as_ref().map(|look| look(row, ix));
            let own = own.unwrap_or_default();
            let of_row = row.fill.clone().map(ChartFill::Flat);
            let fill = own.fill.or(of_row).unwrap_or_else(|| self.fill.clone());
            let paint = ink.paint(&fill, own.fill_opacity.unwrap_or(self.opacity));
            let stroke = own.stroke.as_ref().or(self.stroke.as_ref());
            let stroke = stroke
                .and_then(|color| Stroke::new(ink.color(color), self.width))
                .map(|line| Stroke {
                    dash: own.dash,
                    ..line
                });
            let outline = bar(at, self.radius);
            marks.extend(Mark::path(depth::BAR, outline, Some(paint), stroke));
            for (label, said) in self.labels.iter().zip(&mut said) {
                let held = Held::at_box(at, label.position, label.offset);
                said.extend(label.mark((row, ix), &self.key, held, ink.flat(&fill), ink));
            }
        }
        if look.settled {
            marks.extend(said.into_iter().flatten());
        }
        marks
    }
}

#[derive(Clone)]
enum Series {
    Area(Area),
    Bar(Bar),
    Line(Line),
}

impl Series {
    fn key(&self) -> &SharedString {
        match self {
            Self::Area(area) => &area.line.key,
            Self::Bar(bar) => &bar.key,
            Self::Line(line) => &line.line.key,
        }
    }

    /// Which stack it is in: areas and bars of one name stand apart.
    fn stack(&self) -> Option<(bool, &SharedString)> {
        match self {
            Self::Area(area) => area.stack.as_ref().map(|stack| (false, stack)),
            Self::Bar(bar) => bar.stack.as_ref().map(|stack| (true, stack)),
            Self::Line(_) => None,
        }
    }

    fn color(&self, ink: &Ink) -> gpui_kit::Hsla {
        match self {
            Self::Area(Area { line, .. }) | Self::Line(Line { line }) => ink.color(&line.stroke),
            Self::Bar(bar) => ink.flat(&bar.fill),
        }
    }
}

/// Areas, bars and lines between two axes, a chart of one kind or of several.
///
/// shadcn: Recharts' `AreaChart`, `BarChart`, `LineChart` and `ComposedChart`: which it is, its
/// series say.
#[derive(Clone, IntoElement)]
pub struct CartesianChart {
    rows: Vec<ChartRow>,
    layout: CartesianLayout,
    stacks: StackOffset,
    series: Vec<Series>,
    grid: Option<CartesianGrid>,
    x_axis: Option<ChartAxis>,
    y_axis: Option<ChartAxis>,
    references: Vec<ReferenceLine>,
    pub(crate) frame: Frame,
}
framed!(CartesianChart);

impl CartesianChart {
    /// One of these rows, without a series yet.
    #[track_caller]
    pub fn new(rows: impl IntoIterator<Item = ChartRow>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
            layout: CartesianLayout::default(),
            stacks: StackOffset::default(),
            series: Vec::new(),
            grid: None,
            x_axis: None,
            y_axis: None,
            references: Vec::new(),
            frame: Frame::here(),
        }
    }

    /// Which way the numbers go.
    pub fn layout(mut self, layout: CartesianLayout) -> Self {
        self.layout = layout;
        self
    }

    /// What the series of a stack come to.
    pub fn stack_offset(mut self, offset: StackOffset) -> Self {
        self.stacks = offset;
        self
    }

    /// The lines behind it.
    pub fn grid(mut self, grid: CartesianGrid) -> Self {
        self.grid = Some(grid);
        self
    }

    /// The axis under it.
    pub fn x_axis(mut self, axis: ChartAxis) -> Self {
        self.x_axis = Some(axis);
        self
    }

    /// The axis beside it.
    pub fn y_axis(mut self, axis: ChartAxis) -> Self {
        self.y_axis = Some(axis);
        self
    }

    /// Adds an area.
    pub fn area(mut self, area: Area) -> Self {
        self.series.push(Series::Area(area));
        self
    }

    /// Adds bars.
    pub fn bar(mut self, bar: Bar) -> Self {
        self.series.push(Series::Bar(bar));
        self
    }

    /// Adds a line.
    pub fn line(mut self, line: Line) -> Self {
        self.series.push(Series::Line(line));
        self
    }

    /// Adds a line across it.
    pub fn reference_line(mut self, line: ReferenceLine) -> Self {
        self.references.push(line);
        self
    }

    fn vertical(&self) -> bool {
        self.layout == CartesianLayout::Vertical
    }

    /// The axis of the rows, and the one of the numbers.
    fn axes(&self) -> (Option<&ChartAxis>, Option<&ChartAxis>) {
        let (x, y) = (self.x_axis.as_ref(), self.y_axis.as_ref());
        if self.vertical() { (y, x) } else { (x, y) }
    }

    /// The numbers of every series: from what a shape goes and to what.
    fn values(&self) -> Vec<Vec<Option<Value>>> {
        let own = |series: &Series, row: &ChartRow| match row.get(series.key()) {
            Some(ChartValue::Range(from, to)) if from.is_finite() && to.is_finite() => {
                Some((Some(*from), *to))
            }
            value => value.and_then(ChartValue::number).map(|to| (None, to)),
        };
        let mut found: Vec<Vec<_>> = self
            .series
            .iter()
            .map(|series| self.rows.iter().map(|row| own(series, row)).collect())
            .collect();
        let mut done: Vec<(bool, &SharedString)> = Vec::new();
        for series in &self.series {
            let Some(stack) = series.stack().filter(|stack| !done.contains(stack)) else {
                continue;
            };
            done.push(stack);
            let its =
                |(ix, series): (usize, &Series)| (series.stack() == Some(stack)).then_some(ix);
            let its: Vec<_> = self.series.iter().enumerate().filter_map(its).collect();
            for row in 0..self.rows.len() {
                let numbers: Vec<_> = its
                    .iter()
                    .map(|ix| found[*ix][row].map_or(0., |(_, to)| to))
                    .collect();
                for (ix, [from, to]) in its.iter().zip(stacked(&numbers, self.stacks)) {
                    found[*ix][row] = Some((Some(from), to));
                }
            }
        }
        found
    }

    fn places(&self, room: &Room) -> Places {
        let [mut left, mut top, mut width, mut height] = room.inside;
        let size = |axis: &Option<ChartAxis>, size: f64| {
            let axis = axis.as_ref().filter(|axis| !axis.hide);
            axis.map_or((0., false), |axis| {
                (axis.size.unwrap_or(size), axis.opposite)
            })
        };
        let (high, over) = size(&self.x_axis, 30.);
        let (wide, right) = size(&self.y_axis, 60.);
        if over {
            top += high;
        }
        if !right {
            left += wide;
        }
        width = (width - wide).max(0.);
        height = (height - high).max(0.);

        let values = self.values();
        let (across, along) = ([left, left + width], [top, top + height]);
        let (of_rows, of_numbers) = if self.vertical() {
            (along, across)
        } else {
            (across, [along[1], along[0]])
        };
        let bars = |series: &Series| matches!(series, Series::Bar(_));
        let rows = if self.series.iter().any(bars) {
            Rows::bands(self.rows.len(), of_rows)
        } else {
            Rows::points(self.rows.len(), of_rows)
        };
        let axis = self.axes().1.cloned().unwrap_or_default();
        let (domain, ticks) = numbers(&axis, &values);
        Places {
            plot: [left, top, width, height],
            rows,
            scale: Linear {
                domain,
                range: of_numbers,
            },
            ticks,
            values,
        }
    }

    /// Where the bar of each series is in the band of its row, and how wide.
    fn bars(&self, band: f64) -> Vec<(f64, f64)> {
        let stacks: Vec<_> = self
            .series
            .iter()
            .map(|series| match series {
                Series::Bar(bar) => Some(bar.stack.as_ref()),
                _ => None,
            })
            .collect();
        bar_places(&stacks, band)
    }

    /// The words and lines of the rows and of the numbers that have room, by where they are.
    fn ticks(
        &self,
        places: &Places,
        room: &Room,
        of_rows: bool,
        size: Pixels,
        ink: &Ink,
    ) -> Vec<Tick> {
        let (rows, numbers) = self.axes();
        let default = ChartAxis::new();
        let (axis, all) = if of_rows {
            let axis = rows.unwrap_or(&default);
            let call = |(ix, row): (usize, &ChartRow)| {
                let name = axis.key.as_ref().and_then(|key| row.get(key)).cloned();
                let name = name.unwrap_or(ChartValue::Number(count(ix)));
                (places.rows.middle(ix), axis.write(&name, ix))
            };
            (axis, self.rows.iter().enumerate().map(call).collect())
        } else {
            let axis = numbers.unwrap_or(&default);
            let call = |(ix, tick): (usize, &f64)| {
                let text = axis.write(&ChartValue::Number(*tick), ix);
                (places.scale.at(*tick), text)
            };
            let all: Vec<_> = places.ticks.iter().enumerate().map(call).collect();
            (axis, all)
        };
        // The words of the axis under a chart are side by side, beside it one over another.
        let flat = of_rows != self.vertical();
        let end = room.size[usize::from(!flat)];
        let long = |text: &SharedString| {
            if flat {
                ink.measure(text, size)[0]
            } else {
                f64::from(f32::from(size)) * LINE
            }
        };
        fitting(axis, all, end, long)
    }

    fn axis_marks(&self, places: &Places, room: &Room, flat: bool, ink: &Ink) -> Vec<Mark> {
        let axis = if flat { &self.x_axis } else { &self.y_axis };
        let Some(axis) = axis.as_ref().filter(|axis| !axis.hide) else {
            return Vec::new();
        };
        let [x, y, width, height] = places.plot;
        let line = |from, to| {
            let stroke = Stroke::new(ink.color(&plain(AXIS)), 1.);
            Mark::path(depth::AXIS, Outline::line(from, to), None, stroke)
        };
        // Where the axis is, and which way from it the ticks go.
        let (at, way) = match (flat, axis.opposite) {
            (true, false) => (y + height, 1.),
            (true, true) => (y, -1.),
            (false, false) => (x, -1.),
            (false, true) => (x + width, 1.),
        };
        let mut marks = Vec::new();
        if axis.axis_line {
            marks.extend(if flat {
                line([x, at], [x + width, at])
            } else {
                line([at, y], [at, y + height])
            });
        }
        if !axis.ticks {
            return marks;
        }
        let color = ink.color(&ChartColor::MutedForeground);
        for tick in self.ticks(places, room, flat != self.vertical(), Ink::SIZE, ink) {
            let away = at + way * TICK;
            if axis.tick_line {
                marks.extend(if flat {
                    line([tick.at, away], [tick.at, at])
                } else {
                    line([away, tick.at], [at, tick.at])
                });
            }
            let words = away + way * axis.margin;
            let held = if flat {
                Held {
                    at: [tick.held, words],
                    across: Side::Middle,
                    down: if axis.opposite {
                        Side::End
                    } else {
                        Side::Start
                    },
                }
            } else {
                Held {
                    at: [words, tick.held],
                    across: if axis.opposite {
                        Side::Start
                    } else {
                        Side::End
                    },
                    down: Side::Middle,
                }
            };
            let words = ChartWords::new(tick.text);
            marks.extend(held.words(depth::LABELS, &words, color, Ink::SIZE, ink));
        }
        marks
    }

    fn grid_marks(&self, places: &Places, room: &Room, ink: &Ink) -> Vec<Mark> {
        let Some(grid) = &self.grid else {
            return Vec::new();
        };
        let [x, y, width, height] = places.plot;
        // `stroke-border/50`
        let color = match &grid.color {
            Some(color) => ink.color(color),
            None => ink.color(&ChartColor::Border).opacity(0.5),
        };
        let mut marks = Vec::new();
        for (flat, wanted) in [(false, grid.horizontal), (true, grid.vertical)] {
            if !wanted {
                continue;
            }
            let ends = if flat {
                [x, x + width]
            } else {
                [y, y + height]
            };
            // The lines are where words in the page's own size would have room, not the axis's.
            let ticks = self.ticks(places, room, flat != self.vertical(), rem(1.), ink);
            let mut at: Vec<_> = ticks.iter().map(|tick| tick.at).collect();
            for end in ends {
                if !at.iter().any(|at| (at - end).abs() < 1e-6) {
                    at.push(end);
                }
            }
            for at in at {
                let outline = if flat {
                    Outline::line([at, y], [at, y + height])
                } else {
                    Outline::line([x, at], [x + width, at])
                };
                let stroke = Stroke::new(color, 1.).map(|line| Stroke {
                    dash: grid.dash,
                    ..line
                });
                marks.extend(Mark::path(depth::GRID, outline, None, stroke));
            }
        }
        marks
    }

    fn cursor(&self, places: &Places, at: Spot, ink: &Ink) -> Option<Mark> {
        let [x, y, width, height] = places.plot;
        let band = places.rows.width();
        if band > 0. {
            let at = if self.vertical() {
                [x + 0.5, at[1] - band / 2., width - 1., band]
            } else {
                [at[0] - band / 2., y + 0.5, band, height - 1.]
            };
            let fill = Paint::Flat(ink.color(&ChartColor::Muted));
            return Mark::path(depth::CURSOR_BOX, bar(at, [0.; 4]), Some(fill), None);
        }
        let outline = if self.vertical() {
            Outline::line([x, at[1]], [x + width, at[1]])
        } else {
            Outline::line([at[0], y], [at[0], y + height])
        };
        let stroke = Stroke::new(ink.color(&ChartColor::Border), 1.);
        Mark::path(depth::CURSOR_LINE, outline, None, stroke)
    }

    fn reference(&self, line: &ReferenceLine, places: &Places, ink: &Ink) -> Option<Mark> {
        let [x, y, width, height] = places.plot;
        let (at, flat) = match &line.at {
            ChartValue::Text(name) => {
                let key = self.axes().0?.key.as_ref()?;
                let ix = self
                    .rows
                    .iter()
                    .position(|row| row.text(key) == Some(name))?;
                (places.rows.middle(ix), !self.vertical())
            }
            value => (places.scale.at(value.number()?), self.vertical()),
        };
        // One past the ends of its axis is not drawn (`ifOverflow="discard"`).
        let ends = if flat {
            [x, x + width]
        } else {
            [y, y + height]
        };
        if at < ends[0] - 1e-6 || at > ends[1] + 1e-6 {
            return None;
        }
        let outline = if flat {
            Outline::line([at, y + height], [at, y])
        } else {
            Outline::line([x, at], [x + width, at])
        };
        let color = line.color.as_ref().unwrap_or(&ChartColor::Border);
        let stroke = Stroke::new(ink.color(color), line.width).map(|its| Stroke {
            dash: line.dash,
            ..its
        });
        Mark::path(depth::LINE, outline, None, stroke)
    }
}

/// `getBarPosition`: where the bar of each series starts in a band, and how wide it is. Each says
/// which stack it is in, if it is a bar at all.
pub(crate) fn bar_places(series: &[Option<Option<&SharedString>>], band: f64) -> Vec<(f64, f64)> {
    // A stack is one bar, and the stacks come first.
    let mut stacks: Vec<&SharedString> = Vec::new();
    for stack in series.iter().flatten().flatten() {
        if !stacks.contains(stack) {
            stacks.push(stack);
        }
    }
    let alone = series.iter().filter(|it| **it == Some(None)).count();
    let n = count(stacks.len() + alone);
    let free = band * ROW_GAP;
    let mut gap = BAR_GAP;
    let mut room = band - 2. * free - (n - 1.) * gap;
    if room <= 0. {
        gap = 0.;
        room = band - 2. * free;
    }
    let mut wide = room / n.max(1.);
    if wide > 1. {
        wide = wide.floor();
    }
    let mut next = stacks.len();
    series
        .iter()
        .map(|series| {
            let place = match series {
                Some(Some(stack)) => stacks.iter().position(|it| it == stack).unwrap_or(0),
                Some(None) => {
                    next += 1;
                    next - 1
                }
                None => 0,
            };
            (free + (wide + gap) * count(place), wide)
        })
        .collect()
}

/// `getStackedData`: what the numbers of a row in one stack come to, from and to.
pub(crate) fn stacked(numbers: &[f64], offset: StackOffset) -> Vec<[f64; 2]> {
    let whole: f64 = numbers.iter().sum();
    let part = match offset {
        StackOffset::Expand if whole != 0. => 1. / whole,
        _ => 1.,
    };
    let (mut over, mut under) = (0., 0.);
    numbers
        .iter()
        .map(|number| {
            let value = number * part;
            let from = if offset == StackOffset::Sign && value < 0. {
                &mut under
            } else {
                &mut over
            };
            let start = *from;
            *from += value;
            [start, *from]
        })
        .collect()
}

/// From which number a shape goes, if it says, and to which.
type Value = (Option<f64>, f64);

/// Where everything is.
struct Places {
    /// Left, top, width, height.
    plot: [f64; 4],
    rows: Rows,
    scale: Linear,
    ticks: Vec<f64>,
    values: Vec<Vec<Option<Value>>>,
}

/// From which number to which an axis goes, and where its ticks are.
fn numbers(axis: &ChartAxis, values: &[Vec<Option<Value>>]) -> ([f64; 2], Vec<f64>) {
    let all = values.iter().flatten().flatten();
    let all = all.flat_map(|(from, to)| from.iter().chain([to]));
    let (least, most) = all.fold((f64::INFINITY, f64::NEG_INFINITY), |(least, most), n| {
        (least.min(*n), most.max(*n))
    });
    if let Some([from, to]) = axis.domain {
        let domain = [from.min(least), to.max(most)];
        let ticks = fixed_ticks(domain[0], domain[1], axis.count, axis.decimals);
        return (domain, ticks);
    }
    if least > most {
        return ([0., 1.], Vec::new());
    }
    let ticks = nice_ticks(least.min(0.), most.max(0.), axis.count, axis.decimals);
    match (ticks.first(), ticks.last()) {
        (Some(first), Some(last)) => ([*first, *last], ticks),
        _ => ([least, most], ticks),
    }
}

/// A tick of an axis that has room.
struct Tick {
    /// Where its line is.
    at: f64,
    /// Where its words are: the first and the last are moved within the chart.
    held: f64,
    text: SharedString,
}

/// `getTicks`: those that have room, between 0 and `end`.
fn fitting(
    axis: &ChartAxis,
    all: Vec<(f64, SharedString)>,
    end: f64,
    long: impl Fn(&SharedString) -> f64,
) -> Vec<Tick> {
    // An axis that goes back is looked at from its other end.
    let back = all.len() > 1 && all[1].0 < all[0].0;
    let way = if back { -1. } else { 1. };
    let ends = if back { [-end, 0.] } else { [0., end] };
    let mut ticks: Vec<_> = all
        .into_iter()
        .map(|(at, text)| Tick { at, held: at, text })
        .collect();
    let last = ticks.len().saturating_sub(1);
    let gap = axis.least_gap;
    let half = |tick: &Tick| long(&tick.text) / 2.;
    let fits = |at: f64, half: f64, [from, to]: [f64; 2]| {
        at >= from && at <= to && at - half - from >= 0. && at + half - to <= 0.
    };
    let mut room = ends;
    let mut shown = vec![false; ticks.len()];
    match axis.interval {
        ChartInterval::Skip(n) => {
            shown
                .iter_mut()
                .step_by(n + 1)
                .for_each(|shown| *shown = true);
        }
        ChartInterval::EquidistantPreserveStart => {
            let every = (1..=ticks.len()).find(|every| {
                let mut from = ends[0];
                ticks.iter().step_by(*every).enumerate().all(|(ix, tick)| {
                    let (at, half) = (way * tick.at, half(tick));
                    let shows = ix == 0 || fits(at, half, [from, ends[1]]);
                    from = at + half + gap;
                    shows
                })
            });
            if let Some(every) = every {
                shown
                    .iter_mut()
                    .step_by(every)
                    .for_each(|shown| *shown = true);
            }
        }
        interval => {
            let from_end = interval == ChartInterval::PreserveEnd;
            let mut order: Vec<_> = (0..ticks.len()).collect();
            if from_end {
                order.reverse();
            } else if interval == ChartInterval::PreserveStartEnd {
                order.rotate_right(1);
            }
            for ix in order {
                let half = half(&ticks[ix]);
                let mut at = way * ticks[ix].at;
                // From the end, only the last is moved to where it fits, and from the start, the
                // first.
                let at_end = ix == last && interval != ChartInterval::PreserveStart;
                if at_end {
                    at -= (at + half - room[1]).max(0.);
                } else if ix == 0 && !from_end {
                    at += (room[0] - (at - half)).max(0.);
                }
                ticks[ix].held = way * at;
                if fits(at, half, room) {
                    shown[ix] = true;
                    if from_end || at_end {
                        room[1] = at - half - gap;
                    } else {
                        room[0] = at + half + gap;
                    }
                }
            }
        }
    }
    let mut shown = shown.into_iter();
    ticks.retain(|_| shown.next().unwrap_or(false));
    ticks
}

impl Draws for CartesianChart {
    fn surrounds(&self, room: &Room) -> [f64; 4] {
        self.places(room).plot
    }

    fn geometry(&self, room: &Room) -> Geometry {
        let places = self.places(room);
        let base = places.scale.base();
        let bars = self.bars(places.rows.width());
        let vertical = self.vertical();
        let shape = |series: &Series, ix: usize, row: usize| {
            let (from, to) = places.values[ix][row]?;
            let (from, to) = (places.scale.at(from.unwrap_or(base)), places.scale.at(to));
            let numbers = if let Series::Bar(_) = series {
                let (start, wide) = bars[ix];
                let at = places.rows.start(row) + start;
                if vertical {
                    [from, at, to - from, wide]
                } else {
                    [at, to, wide, from - to]
                }
            } else {
                let at = places.rows.middle(row);
                if vertical {
                    [to, at, from, at]
                } else {
                    [at, to, at, from]
                }
            };
            numbers.iter().all(|n| n.is_finite()).then_some(numbers)
        };
        self.series
            .iter()
            .enumerate()
            .map(|(ix, series)| {
                (0..self.rows.len())
                    .map(|row| shape(series, ix, row))
                    .collect()
            })
            .collect()
    }

    fn starts(&self, room: &Room, goal: &Geometry) -> Geometry {
        let places = self.places(room);
        let base = places.scale.at(places.scale.base());
        let mut starts = goal.clone();
        for (series, starts) in self.series.iter().zip(&mut starts) {
            if let Series::Bar(_) = series {
                for bar in starts.iter_mut().flatten() {
                    *bar = if self.vertical() {
                        [base, bar[1], 0., bar[3]]
                    } else {
                        [bar[0], base, bar[2], 0.]
                    };
                }
            }
        }
        starts
    }

    fn marks(&self, room: &Room, look: &Look, ink: &Ink) -> Vec<Mark> {
        let places = self.places(room);
        let vertical = self.vertical();
        let mut marks = self.grid_marks(&places, room, ink);
        if let Some(active) = look.active.filter(|_| look.cursor) {
            marks.extend(self.cursor(&places, active.at, ink));
        }
        for flat in [true, false] {
            marks.extend(self.axis_marks(&places, room, flat, ink));
        }
        for (series, now) in self.series.iter().zip(look.now) {
            let line = match series {
                Series::Bar(bar) => {
                    marks.extend(bar.marks(self, look, now, ink));
                    continue;
                }
                Series::Area(Area { line, .. }) | Series::Line(Line { line }) => line,
            };
            let mut runs: Vec<_> = now
                .iter()
                .map(|it| it.map(|[x, y, bx, by]| ([x, y], [bx, by])))
                .collect();
            if line.connects {
                runs.retain(Option::is_some);
            }
            let top: Vec<_> = runs.iter().map(|it| it.map(|(top, _)| top)).collect();
            let through = line.curve.through(&top, vertical);
            let stroke = line.stroke(ink);
            if let Series::Area(area) = series {
                let under = line.curve.over(&runs, vertical);
                let paint = ink.paint(&area.fill, area.opacity);
                // It comes from its start.
                let [x, y, width, height] = places.plot;
                let clip = (look.shown < 1.).then_some(if vertical {
                    [0., 0., room.size[0], y + height * look.shown]
                } else {
                    [0., 0., x + width * look.shown, room.size[1]]
                });
                let shapes = [
                    Mark::path(depth::AREA, under, Some(paint), None),
                    Mark::path(depth::AREA, through, None, stroke),
                ];
                marks.extend(
                    shapes
                        .into_iter()
                        .flatten()
                        .map(|mark| Mark { clip, ..mark }),
                );
            } else {
                let through = if look.shown < 1. {
                    through.first_part(look.shown)
                } else {
                    through
                };
                marks.extend(Mark::path(depth::LINE, through, None, stroke));
            }
            marks.extend(line.marks(series, self, look, now, ink));
        }
        for line in &self.references {
            marks.extend(self.reference(line, &places, ink));
        }
        marks
    }

    fn find(&self, room: &Room, _: &Geometry, at: Spot) -> Option<Active> {
        let places = self.places(room);
        let [x, y, width, height] = places.plot;
        let inside = at[0] >= x && at[0] <= x + width && at[1] >= y && at[1] <= y + height;
        if !inside {
            return None;
        }
        let along = at[usize::from(self.vertical())];
        let ticks = (0..self.rows.len()).map(|ix| places.rows.middle(ix));
        let index = nearest(along, ticks, false)?;
        let mut at = at;
        at[usize::from(self.vertical())] = places.rows.middle(index);
        Some(Active {
            index,
            series: None,
            at,
        })
    }

    fn at_index(&self, room: &Room, _: &Geometry, index: usize) -> Option<Active> {
        let places = self.places(room);
        let [x, y, ..] = places.plot;
        (index < self.rows.len()).then(|| {
            let tick = places.rows.middle(index);
            // `(offset.top + height) / 2`: halfway to the edge of the chart, not of the drawing.
            let at = if self.vertical() {
                [f64::midpoint(x, room.size[0]), tick]
            } else {
                [tick, f64::midpoint(y, room.size[1])]
            };
            Active {
                index,
                series: None,
                at,
            }
        })
    }

    fn stops(&self) -> usize {
        self.rows.len()
    }

    fn reading(&self, active: Active, ink: &Ink) -> ChartReading {
        let Some(row) = self.rows.get(active.index) else {
            return ChartReading::default();
        };
        let key = self.axes().0.and_then(|axis| axis.key.as_ref());
        ChartReading {
            index: active.index,
            label: key.and_then(|key| row.get(key)).cloned(),
            items: self
                .series
                .iter()
                .filter_map(|series| {
                    let color = match (series, &row.fill) {
                        (_, Some(own)) => ink.color(own),
                        (series, None) => series.color(ink),
                    };
                    Some(ChartItem {
                        key: series.key().clone(),
                        name: Some(series.key().clone()),
                        value: Some(row.get(series.key())?.clone()),
                        color,
                        row: row.clone(),
                    })
                })
                .collect(),
        }
    }

    fn legend(&self, ink: &Ink) -> Vec<ChartLegendItem> {
        self.series
            .iter()
            .map(|series| ChartLegendItem {
                key: Some(series.key().clone()),
                name: Some(series.key().clone()),
                color: series.color(ink),
                row: None,
            })
            .collect()
    }
}
