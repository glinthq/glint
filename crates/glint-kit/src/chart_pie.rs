//! Pies and rings of sectors.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{IntoElement, SharedString};

use crate::chart_data::{ChartColor, ChartRow, ChartValue, ChartWords, Ink, Writes};
use crate::chart_frame::{ChartItem, ChartLegendItem, ChartReading};
use crate::chart_marks::{Mark, Paint, Side, Stroke, depth};
use crate::chart_math::{Outline, Sector, Spot, around, count};
use crate::chart_plot::{
    Active, Draws, Frame, Geometry, Held, LabelList, LabelPosition, Look, Room, framed,
};

/// How far from its sector a label with a line is.
const LABEL: f64 = 20.;

/// `outerRadius="80%"`: how much of the room a round chart takes.
pub(crate) const PART: f64 = 0.8;

/// How one sector is, where it is not as the others are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SectorLook {
    /// How much larger it is than the others, in px.
    pub grow: f32,
    /// A second sector beyond it: from how far to how far from the edge of the others, in px.
    pub ring: Option<(f32, f32)>,
}

/// Makes the look of one sector.
type Looks = Rc<dyn Fn(&ChartRow, usize) -> SectorLook>;

/// Words beyond each sector, with a line to it.
///
/// shadcn: `label` and `labelLine` of Recharts' `Pie`.
#[derive(Clone)]
pub struct PieLabel {
    line: bool,
    color: Option<ChartColor>,
    formatter: Option<Writes>,
}

impl Default for PieLabel {
    fn default() -> Self {
        Self::new()
    }
}

impl PieLabel {
    /// The number of each.
    pub fn new() -> Self {
        Self {
            line: true,
            color: None,
            formatter: None,
        }
    }

    /// Whether a line goes from the sector to it.
    pub fn line(mut self, line: bool) -> Self {
        self.line = line;
        self
    }

    /// Its color: the one of its sector, where it is not said.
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
}

/// Sectors, as large as the numbers of their rows.
///
/// shadcn: Recharts' `Pie`.
#[derive(Clone)]
pub struct Pie {
    rows: Vec<ChartRow>,
    key: SharedString,
    name_key: SharedString,
    inner: f64,
    outer: Option<f64>,
    ends: [f64; 2],
    padding: f64,
    corner: f64,
    fill: ChartColor,
    stroke: Option<ChartColor>,
    width: f32,
    label: Option<PieLabel>,
    labels: Vec<LabelList>,
    middle: Vec<ChartWords>,
    look: Option<Looks>,
}

impl Pie {
    /// One of the numbers under `key`. Each row says its own color.
    pub fn new(rows: impl IntoIterator<Item = ChartRow>, key: impl Into<SharedString>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
            key: key.into(),
            name_key: "name".into(),
            inner: 0.,
            outer: None,
            ends: [0., 360.],
            padding: 0.,
            corner: 0.,
            // `fill="#808080"`
            fill: ChartColor::Plain(gpui_kit::rgb(0x80_80_80).into()),
            stroke: None,
            width: 1.,
            label: None,
            labels: Vec::new(),
            middle: Vec::new(),
            look: None,
        }
    }

    /// Under which key a row says what its sector is called.
    pub fn name_key(mut self, key: impl Into<SharedString>) -> Self {
        self.name_key = key.into();
        self
    }

    /// How large the hole in the middle is, in px from the center.
    pub fn inner_radius(mut self, radius: f32) -> Self {
        self.inner = radius.into();
        self
    }

    /// How large it is, in px from the center: 80 % of the room, where it is not said.
    pub fn outer_radius(mut self, radius: f32) -> Self {
        self.outer = Some(radius.into());
        self
    }

    /// From which angle to which it goes, in degrees from the right against the clock.
    pub fn angles(mut self, from: f32, to: f32) -> Self {
        self.ends = [from.into(), to.into()];
        self
    }

    /// Between two sectors, in degrees.
    pub fn padding_angle(mut self, angle: f32) -> Self {
        self.padding = angle.into();
        self
    }

    /// How round the corners of the sectors are, in px.
    pub fn corner_radius(mut self, radius: f32) -> Self {
        self.corner = radius.into();
        self
    }

    /// The color of a sector whose row has none.
    pub fn fill(mut self, color: impl Into<ChartColor>) -> Self {
        self.fill = color.into();
        self
    }

    /// The color of the line around the sectors.
    pub fn stroke(mut self, color: impl Into<ChartColor>) -> Self {
        self.stroke = Some(color.into());
        self
    }

    /// How wide the line around the sectors is, in px.
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Words beyond each sector.
    pub fn label(mut self, label: PieLabel) -> Self {
        self.label = Some(label);
        self
    }

    /// Words on each sector.
    pub fn label_list(mut self, label: LabelList) -> Self {
        self.labels.push(label);
        self
    }

    /// Adds a line of words in the middle of the ring.
    pub fn middle(mut self, words: impl Into<ChartWords>) -> Self {
        self.middle.push(words.into());
        self
    }

    /// A look of its own for some of the sectors (`shape`).
    pub fn look(mut self, look: impl Fn(&ChartRow, usize) -> SectorLook + 'static) -> Self {
        self.look = Some(Rc::new(look));
        self
    }

    fn number(&self, row: &ChartRow) -> f64 {
        row.get(&self.key)
            .and_then(ChartValue::number)
            .map_or(0., |n| n.max(0.))
    }

    /// `computePieSectors`: from which angle to which each goes, and its radii.
    fn sectors(&self, most: f64) -> Vec<Option<[f64; 4]>> {
        let sum: f64 = self.rows.iter().map(|row| self.number(row)).sum();
        if sum <= 0. || !sum.is_finite() {
            return vec![None; self.rows.len()];
        }
        let [start, end] = self.ends;
        let whole = (end - start).clamp(-360., 360.);
        let way = if whole < 0. { -1. } else { 1. };
        let shown = self.rows.iter().filter(|row| self.number(row) != 0.);
        let shown = count(shown.count());
        let padding = if self.rows.len() > 1 {
            self.padding
        } else {
            0.
        };
        let gaps = if whole.abs() >= 360. {
            shown
        } else {
            shown - 1.
        };
        let room = (whole.abs() - gaps * padding).max(0.);
        let outer = self.outer.unwrap_or(most * PART);
        let mut at = start;
        self.rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let number = self.number(row);
                if ix > 0 && number != 0. {
                    at += way * padding;
                }
                let from = at;
                at += way * number / sum * room;
                Some([from, at, self.inner, outer])
            })
            .collect()
    }

    fn color<'a>(&'a self, row: &'a ChartRow) -> &'a ChartColor {
        row.fill.as_ref().unwrap_or(&self.fill)
    }

    fn look_of(&self, ix: usize) -> SectorLook {
        let look = self.look.as_ref().map(|look| look(&self.rows[ix], ix));
        look.unwrap_or_default()
    }

    /// The sector of these numbers around `center`, as it is drawn.
    fn sector(
        &self,
        [from, to, inner, outer]: [f64; 4],
        center: Spot,
        look: &SectorLook,
    ) -> Sector {
        Sector {
            center,
            inner,
            outer: outer + f64::from(look.grow),
            from,
            to,
            corner: self.corner,
        }
    }

    fn marks(&self, center: Spot, look: &Look, now: &[Option<[f64; 4]>], ink: &Ink) -> Vec<Mark> {
        let mut marks = Vec::new();
        let stroke = self.stroke.as_ref().map(|color| ink.color(color));
        for (ix, numbers) in now.iter().enumerate() {
            let Some(numbers) = *numbers else { continue };
            let row = &self.rows[ix];
            let color = ink.color(self.color(row));
            let own = self.look_of(ix);
            let sector = self.sector(numbers, center, &own);
            let ring = own.ring.map(|(from, to)| Sector {
                inner: numbers[3] + f64::from(from),
                outer: numbers[3] + f64::from(to),
                ..sector
            });
            for sector in [Some(sector), ring].into_iter().flatten() {
                let Some(outline) = sector.outline() else {
                    continue;
                };
                let stroke = stroke.and_then(|color| Stroke::new(color, self.width));
                marks.extend(Mark::path(
                    depth::AREA,
                    outline,
                    Some(Paint::Flat(color)),
                    stroke,
                ));
            }
            if !look.settled {
                continue;
            }
            let [from, to, inner, outer] = numbers;
            let angle = f64::midpoint(from, to);
            if let (Some(label), Some(value)) = (&self.label, row.get(&self.key))
                && from != to
            {
                let at = around(center, outer + LABEL, angle);
                if label.line {
                    let line = Outline::line(around(center, outer, angle), at);
                    marks.extend(Mark::path(
                        depth::LABELS,
                        line,
                        None,
                        Stroke::new(color, 1.),
                    ));
                }
                let across = if (at[0] - center[0]).abs() < 1e-6 {
                    Side::Middle
                } else if at[0] > center[0] {
                    Side::Start
                } else {
                    Side::End
                };
                let text = match &label.formatter {
                    Some(writes) => writes(value, ix),
                    None => value.plain(),
                };
                let color = label.color.as_ref().map_or(color, |own| ink.color(own));
                let held = Held {
                    at,
                    across,
                    down: Side::End,
                };
                marks.extend(held.words(depth::LABELS, &text.into(), color, Ink::SIZE, ink));
            }
            for list in &self.labels {
                let held = on_sector(center, [from, to, inner, outer], list);
                marks.extend(list.mark((row, ix), &self.key, held, color, ink));
            }
        }
        marks.extend(in_middle(center, &self.middle, ink));
        marks
    }
}

/// `getAttrsOfPolarLabel`.
pub(crate) fn on_sector(
    center: Spot,
    [from, to, inner, outer]: [f64; 4],
    list: &LabelList,
) -> Held {
    let angle = f64::midpoint(from, to);
    let (at, across) = match list.position {
        LabelPosition::Outside => {
            let at = around(center, outer + list.offset, angle);
            let side = if at[0] >= center[0] {
                Side::Start
            } else {
                Side::End
            };
            (at, side)
        }
        _ => (
            around(center, f64::midpoint(inner, outer), angle),
            Side::Middle,
        ),
    };
    Held {
        at,
        across,
        down: Side::Middle,
    }
}

/// The words in the middle of a ring: `<Label content={…} />` as shadcn writes it.
pub(crate) fn in_middle(center: Spot, words: &[ChartWords], ink: &Ink) -> Vec<Mark> {
    let held = |words: &ChartWords| {
        // `dominantBaseline="middle"`: the middle of the small letters is at the place.
        let size = words.size.unwrap_or(Ink::SIZE);
        Held {
            at: [center[0], center[1] + ink.small_letters(size) / 2.],
            across: Side::Middle,
            down: Side::End,
        }
    };
    let color = ink.color(&ChartColor::Foreground);
    words
        .iter()
        .filter_map(|words| held(words).words(depth::LABELS, words, color, Ink::SIZE, ink))
        .collect()
}

/// Pies and rings, one around another too.
///
/// shadcn: Recharts' `PieChart`.
#[derive(Clone, IntoElement)]
pub struct PieChart {
    pies: Vec<Pie>,
    pub(crate) frame: Frame,
}
framed!(PieChart);

impl Default for PieChart {
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

/// `cx="50%" cy="50%"` of the room within the margins, and how large a pie in it may be.
fn center(room: &Room) -> (Spot, f64) {
    let [x, y, width, height] = room.inside;
    ([x + width / 2., y + height / 2.], width.min(height) / 2.)
}

impl PieChart {
    /// One without a pie yet.
    #[track_caller]
    pub fn new() -> Self {
        Self {
            pies: Vec::new(),
            frame: Frame::here(),
        }
    }

    /// Adds a pie.
    pub fn pie(mut self, pie: Pie) -> Self {
        self.pies.push(pie);
        self
    }

    fn at(&self, room: &Room, now: &Geometry, series: usize, index: usize) -> Option<Active> {
        let [from, to, inner, outer] = (*now.get(series)?.get(index)?)?;
        let (center, _) = center(room);
        let radius = f64::midpoint(inner, outer);
        Some(Active {
            index,
            series: Some(series),
            at: around(center, radius, f64::midpoint(from, to)),
        })
    }
}

impl Draws for PieChart {
    fn geometry(&self, room: &Room) -> Geometry {
        let (_, most) = center(room);
        self.pies.iter().map(|pie| pie.sectors(most)).collect()
    }

    fn starts(&self, _: &Room, goal: &Geometry) -> Geometry {
        let mut starts = goal.clone();
        for (pie, starts) in self.pies.iter().zip(&mut starts) {
            for sector in starts.iter_mut().flatten() {
                (sector[0], sector[1]) = (pie.ends[0], pie.ends[0]);
            }
        }
        starts
    }

    fn marks(&self, room: &Room, look: &Look, ink: &Ink) -> Vec<Mark> {
        let (center, _) = center(room);
        self.pies
            .iter()
            .zip(look.now)
            .flat_map(|(pie, now)| pie.marks(center, look, now, ink))
            .collect()
    }

    fn find(&self, room: &Room, all: &Geometry, at: Spot) -> Option<Active> {
        let (center, _) = center(room);
        // The last that is drawn is over the others.
        for (series, (pie, now)) in self.pies.iter().zip(all).enumerate().rev() {
            for (index, numbers) in now.iter().enumerate().rev() {
                let Some(numbers) = *numbers else { continue };
                let look = pie.look_of(index);
                let sector = pie.sector(numbers, center, &look);
                let ring = look.ring.map(|(from, to)| Sector {
                    inner: numbers[3] + f64::from(from),
                    outer: numbers[3] + f64::from(to),
                    ..sector
                });
                let inside = |sector: Sector| sector.holds(at).is_some();
                if numbers[0] != numbers[1] && (inside(sector) || ring.is_some_and(inside)) {
                    return self.at(room, all, series, index);
                }
            }
        }
        None
    }

    fn at_index(&self, room: &Room, now: &Geometry, index: usize) -> Option<Active> {
        self.at(room, now, 0, index)
    }

    /// The sectors are not along an axis, so the keyboard has no way through them in Recharts.
    fn stops(&self) -> usize {
        0
    }

    fn reading(&self, active: Active, ink: &Ink) -> ChartReading {
        let pie = active.series.and_then(|series| self.pies.get(series));
        let Some((pie, row)) = pie.and_then(|pie| Some((pie, pie.rows.get(active.index)?))) else {
            return ChartReading::default();
        };
        ChartReading {
            index: active.index,
            label: None,
            items: vec![ChartItem {
                key: pie.key.clone(),
                name: row.text(&pie.name_key).cloned(),
                value: row.get(&pie.key).cloned(),
                color: ink.color(pie.color(row)),
                row: row.clone(),
            }],
        }
    }

    fn legend(&self, ink: &Ink) -> Vec<ChartLegendItem> {
        let of = |pie: &Pie, row: &ChartRow| ChartLegendItem {
            key: None,
            name: row.text(&pie.name_key).cloned(),
            color: ink.color(pie.color(row)),
            row: Some(row.clone()),
        };
        self.pies
            .iter()
            .flat_map(|pie| pie.rows.iter().map(|row| of(pie, row)))
            .collect()
    }

    fn waits(&self) -> Duration {
        Duration::from_millis(400)
    }
}
