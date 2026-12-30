//! What a chart is given: its rows, its colors, and what its numbers are called.

use std::rc::Rc;

use gpui_kit::{AnyElement, App, FontWeight, Hsla, IntoElement, Pixels, SharedString, Window};

use crate::Icon;
use crate::chart_marks::{Paint, Said, size_of};
use crate::tokens::{TEXT_XS, colors, is_dark};

/// What a row of a chart says under one key.
#[derive(Clone, Debug, PartialEq)]
pub enum ChartValue {
    /// A number.
    Number(f64),
    /// A piece of an axis, from one number to another: a bar or an area that stands on neither end
    /// of it.
    Range(f64, f64),
    /// Words: a month, a browser.
    Text(SharedString),
}

impl From<f64> for ChartValue {
    fn from(number: f64) -> Self {
        Self::Number(number)
    }
}

impl From<i32> for ChartValue {
    fn from(number: i32) -> Self {
        Self::Number(number.into())
    }
}

impl From<(f64, f64)> for ChartValue {
    fn from((from, to): (f64, f64)) -> Self {
        Self::Range(from, to)
    }
}

impl From<&'static str> for ChartValue {
    fn from(text: &'static str) -> Self {
        Self::Text(text.into())
    }
}

impl From<String> for ChartValue {
    fn from(text: String) -> Self {
        Self::Text(text.into())
    }
}

impl From<SharedString> for ChartValue {
    fn from(text: SharedString) -> Self {
        Self::Text(text)
    }
}

impl ChartValue {
    /// The number, or the far end of a range: `getValueByDataKey` for a label.
    pub(crate) fn number(&self) -> Option<f64> {
        match self {
            Self::Number(number) | Self::Range(_, number) => {
                Some(*number).filter(|n| n.is_finite())
            }
            Self::Text(_) => None,
        }
    }

    /// As JavaScript writes it: `1250.5`.
    pub fn plain(&self) -> SharedString {
        match self {
            Self::Number(number) => number.to_string().into(),
            Self::Range(from, to) => format!("{from} ~ {to}").into(),
            Self::Text(text) => text.clone(),
        }
    }

    /// `toLocaleString()` of a browser in American English: `1,250.5`. An application that writes
    /// numbers another way says so where the chart writes them.
    pub fn grouped(&self) -> SharedString {
        match self {
            Self::Number(number) => grouped(*number).into(),
            Self::Range(from, to) => format!("{} – {}", grouped(*from), grouped(*to)).into(),
            Self::Text(text) => text.clone(),
        }
    }
}

fn grouped(number: f64) -> String {
    let text = format!("{:.3}", number.abs());
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let mut found = String::new();
    if number < 0. && text != "0" {
        found.push('-');
    }
    for (ix, digit) in whole.chars().enumerate() {
        if ix > 0 && (whole.len() - ix).is_multiple_of(3) {
            found.push(',');
        }
        found.push(digit);
    }
    if !part.is_empty() {
        found.push('.');
        found.push_str(part);
    }
    found
}

/// A row of a chart: an object of its `data`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartRow {
    cells: Vec<(SharedString, ChartValue)>,
    pub(crate) fill: Option<ChartColor>,
}

impl ChartRow {
    /// An empty one.
    pub fn new() -> Self {
        Self::default()
    }

    /// Says `value` under `key`. A key that is not said has no number: a line is broken there.
    pub fn with(mut self, key: impl Into<SharedString>, value: impl Into<ChartValue>) -> Self {
        self.cells.push((key.into(), value.into()));
        self
    }

    /// The color of this row's bar or sector, over the one of its series.
    pub fn fill(mut self, color: impl Into<ChartColor>) -> Self {
        self.fill = Some(color.into());
        self
    }

    /// What it says under `key`.
    pub fn get(&self, key: &str) -> Option<&ChartValue> {
        self.cells
            .iter()
            .find(|(its, _)| its.as_ref() == key)
            .map(|(_, value)| value)
    }

    /// The words under `key`.
    pub(crate) fn text(&self, key: &str) -> Option<&SharedString> {
        match self.get(key) {
            Some(ChartValue::Text(text)) => Some(text),
            _ => None,
        }
    }
}

/// A color of a chart.
#[derive(Clone, Debug, PartialEq)]
pub enum ChartColor {
    /// It, in every theme.
    Plain(Hsla),
    /// One for a light theme and one for a dark one (`theme` of a `ChartConfig`).
    Themed {
        /// The one for a light theme.
        light: Hsla,
        /// The one for a dark theme.
        dark: Hsla,
    },
    /// What the chart's config gives this key: `var(--color-desktop)`.
    Of(SharedString),
    /// `var(--chart-1)` to `var(--chart-5)`, and from the first again.
    Chart(usize),
    /// `var(--foreground)`.
    Foreground,
    /// `var(--background)`.
    Background,
    /// `var(--muted)`.
    Muted,
    /// `var(--muted-foreground)`.
    MutedForeground,
    /// `var(--border)`.
    Border,
}

impl From<Hsla> for ChartColor {
    fn from(color: Hsla) -> Self {
        Self::Plain(color)
    }
}

impl ChartColor {
    /// What the chart's config gives `key`: `var(--color-desktop)`.
    pub fn of(key: impl Into<SharedString>) -> Self {
        Self::Of(key.into())
    }
}

/// What an area, a bar or a sector is filled with.
#[derive(Clone, Debug, PartialEq)]
pub enum ChartFill {
    /// One color.
    Flat(ChartColor),
    /// A color that fades from above to below: `<linearGradient>` from `y1="0"` to `y2="1"`. Each
    /// end is how opaque the color is, and at which part of the height.
    Fading {
        /// The color.
        color: ChartColor,
        /// The upper end: `(0.8, 0.05)` is `stopOpacity={0.8}` at `offset="5%"`.
        from: (f32, f32),
        /// The lower end.
        to: (f32, f32),
    },
}

impl<C: Into<ChartColor>> From<C> for ChartFill {
    fn from(color: C) -> Self {
        Self::Flat(color.into())
    }
}

/// What a series, or a row of it, is called and shown with.
#[derive(Clone, Default)]
pub struct ChartEntry {
    pub(crate) label: Option<ChartLabel>,
    pub(crate) icon: Option<Icon>,
    pub(crate) color: Option<ChartColor>,
}

/// Makes an element.
type Makes = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// A name in a tooltip or a legend: words, or an element that is made each time.
#[derive(Clone)]
pub enum ChartLabel {
    /// Words.
    Text(SharedString),
    /// An element (`label: ReactNode`).
    Element(Makes),
}

impl ChartLabel {
    /// An element, made each time it is shown.
    pub fn element<E: IntoElement>(make: impl Fn(&mut Window, &mut App) -> E + 'static) -> Self {
        Self::Element(Rc::new(move |window, cx| {
            make(window, cx).into_any_element()
        }))
    }

    pub(crate) fn show(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        match self {
            Self::Text(text) => text.clone().into_any_element(),
            Self::Element(make) => make(window, cx),
        }
    }
}

impl<T: Into<SharedString>> From<T> for ChartLabel {
    fn from(text: T) -> Self {
        Self::Text(text.into())
    }
}

impl ChartEntry {
    /// One with a name.
    pub fn new(label: impl Into<ChartLabel>) -> Self {
        Self {
            label: Some(label.into()),
            ..Self::default()
        }
    }

    /// Its color: what [`ChartColor::Of`] its key is.
    pub fn color(mut self, color: impl Into<ChartColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Its icon, shown in place of the square of its color.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// What the keys of a chart's rows, and the words in them, are called and colored.
///
/// shadcn: `ChartConfig`.
#[derive(Clone, Default)]
pub struct ChartConfig(Vec<(SharedString, ChartEntry)>);

impl ChartConfig {
    /// An empty one.
    pub fn new() -> Self {
        Self::default()
    }

    /// Says what `key` is called and colored.
    pub fn with(mut self, key: impl Into<SharedString>, entry: ChartEntry) -> Self {
        self.0.push((key.into(), entry));
        self
    }

    /// What it says of `key`.
    pub(crate) fn get(&self, key: &str) -> Option<&ChartEntry> {
        self.0
            .iter()
            .find(|(its, _)| its.as_ref() == key)
            .map(|(_, entry)| entry)
    }

    /// `getPayloadConfigFromPayload`: `key` may name what a row says, which names the entry.
    pub(crate) fn of_row(&self, row: Option<&ChartRow>, key: &str) -> Option<&ChartEntry> {
        let named = row.and_then(|row| row.text(key));
        named
            .and_then(|named| self.get(named))
            .or_else(|| self.get(key))
    }

    /// The words `key` is called by, where it has some.
    pub(crate) fn words(&self, key: &str) -> Option<SharedString> {
        match &self.get(key)?.label {
            Some(ChartLabel::Text(text)) => Some(text.clone()),
            _ => None,
        }
    }
}

/// Words that a chart writes itself, of one line: a run after another.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartWords {
    said: Vec<(SharedString, Option<ChartColor>, Option<FontWeight>)>,
    pub(crate) size: Option<Pixels>,
    pub(crate) down: f32,
}

impl<T: Into<SharedString>> From<T> for ChartWords {
    fn from(text: T) -> Self {
        Self::new(text)
    }
}

impl ChartWords {
    /// Words in the size, weight and color of their place.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            said: vec![(text.into(), None, None)],
            size: None,
            down: 0.,
        }
    }

    /// More words after them, in a color and weight of their own.
    pub fn then(mut self, text: impl Into<SharedString>) -> Self {
        self.said.push((text.into(), None, None));
        self
    }

    /// The color of the last words said.
    pub fn color(mut self, color: impl Into<ChartColor>) -> Self {
        if let Some(last) = self.said.last_mut() {
            last.1 = Some(color.into());
        }
        self
    }

    /// The weight of the last words said.
    pub fn weight(mut self, weight: FontWeight) -> Self {
        if let Some(last) = self.said.last_mut() {
            last.2 = Some(weight);
        }
        self
    }

    /// How large all of them are.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
    }

    /// How far under their place they stand, in px.
    pub fn down(mut self, down: f32) -> Self {
        self.down = down;
        self
    }

    pub(crate) fn said(&self, color: &ChartColor, weight: FontWeight, ink: &Ink) -> Vec<Said> {
        self.said
            .iter()
            .map(|(text, own, own_weight)| Said {
                text: text.clone(),
                weight: own_weight.unwrap_or(weight),
                color: ink.color(own.as_ref().unwrap_or(color)),
            })
            .collect()
    }
}

/// Writes a value of a row: `tickFormatter`, `formatter` of a `LabelList`. It is told which of the
/// rows, or of the ticks, it is.
pub(crate) type Writes = Rc<dyn Fn(&ChartValue, usize) -> SharedString>;

/// What a chart is drawn with.
pub(crate) struct Ink<'a> {
    pub(crate) config: &'a ChartConfig,
    pub(crate) window: &'a Window,
    pub(crate) cx: &'a App,
}

impl Ink<'_> {
    /// `text-xs`: the size of all the words in a chart that name none.
    pub(crate) const SIZE: Pixels = TEXT_XS.0;

    pub(crate) fn color(&self, color: &ChartColor) -> Hsla {
        let shadcn = colors(self.cx);
        match color {
            ChartColor::Plain(color) => *color,
            ChartColor::Themed { light, dark } => {
                if is_dark(self.cx) {
                    *dark
                } else {
                    *light
                }
            }
            ChartColor::Of(key) => match self.config.get(key).and_then(|it| it.color.as_ref()) {
                // One that names another key would go round.
                Some(ChartColor::Of(_)) | None => shadcn.muted_foreground,
                Some(color) => self.color(color),
            },
            ChartColor::Chart(n) => match (n.max(&1) - 1) % 5 {
                0 => shadcn.chart_1,
                1 => shadcn.chart_2,
                2 => shadcn.chart_3,
                3 => shadcn.chart_4,
                _ => shadcn.chart_5,
            },
            ChartColor::Foreground => shadcn.foreground,
            ChartColor::Background => shadcn.background,
            ChartColor::Muted => shadcn.muted,
            ChartColor::MutedForeground => shadcn.muted_foreground,
            ChartColor::Border => shadcn.border,
        }
    }

    pub(crate) fn paint(&self, fill: &ChartFill, opacity: f32) -> Paint {
        match fill {
            ChartFill::Flat(color) => Paint::Flat(self.color(color).opacity(opacity)),
            ChartFill::Fading { color, from, to } => {
                let color = self.color(color);
                Paint::Down([from, to].map(|(ink, at)| (color.opacity(ink * opacity), *at)))
            }
        }
    }

    /// The color a legend and a tooltip show for `fill`.
    pub(crate) fn flat(&self, fill: &ChartFill) -> Hsla {
        match fill {
            ChartFill::Flat(color) | ChartFill::Fading { color, .. } => self.color(color),
        }
    }

    fn font(&self) -> gpui_kit::FontId {
        let font = gpui_kit::font(crate::tokens::font(self.cx));
        self.window.text_system().resolve_font(&font)
    }

    /// How high an `x` is.
    pub(crate) fn small_letters(&self, size: Pixels) -> f64 {
        let text = self.window.text_system();
        f64::from(f32::from(text.x_height(self.font(), size)))
    }

    /// How far over the line they stand on the middle of the letters is, from the highest to the
    /// lowest: `dominantBaseline="central"`.
    pub(crate) fn middle(&self, size: Pixels) -> f64 {
        let text = self.window.text_system();
        // GPUI's descent is under the line, less than zero.
        let (up, down) = (
            text.ascent(self.font(), size),
            text.descent(self.font(), size),
        );
        f64::from(f32::from(up - down.abs()) / 2.)
    }

    pub(crate) fn measure(&self, text: &SharedString, size: Pixels) -> [f64; 2] {
        size_of(text, size, self.window, self.cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_a_browser_writes_them() {
        for (number, text) in [
            (0., "0"),
            (999., "999"),
            (1250.5, "1,250.5"),
            (-1_234_567.891_9, "-1,234,567.892"),
            (0.000_1, "0"),
            (-0.000_1, "0"),
        ] {
            assert_eq!(ChartValue::Number(number).grouped(), text);
        }
        assert_eq!(ChartValue::Number(1250.).plain(), "1250");
    }
}
