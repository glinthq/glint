//! What is around a chart: its container, its tooltip and its legend, which are `chart` itself.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, Corners, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, Stateful, StyleRefinement,
    Styled, Window, canvas, div, fill, point, px, relative, size,
};

use crate::chart_data::{ChartColor, ChartConfig, ChartLabel, ChartRow, ChartValue};
use crate::context::{current, provide};
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_XS, colors, rem};

/// What the chart in a container knows of it.
pub(crate) struct Scope {
    pub(crate) config: Rc<ChartConfig>,
    pub(crate) label: Option<SharedString>,
}

impl Scope {
    /// The one around what is drawn now. A chart without a container is drawn too, and what it
    /// says is called by its keys.
    pub(crate) fn here() -> Rc<Self> {
        current().unwrap_or_else(|| {
            Rc::new(Self {
                config: Rc::default(),
                label: None,
            })
        })
    }
}

/// What a chart is in: as wide as it may be, and 16 to 9.
///
/// shadcn: `ChartContainer`. What `ChartStyle` writes into the page, the colors by their keys, is
/// [`ChartColor::Of`].
#[derive(IntoElement)]
pub struct ChartContainer {
    base: Stateful<Div>,
    children: Vec<AnyElement>,
    scope: Scope,
}
part!(ChartContainer, children);

impl ChartContainer {
    /// One for one chart, whose keys `config` names and colors.
    pub fn new(id: impl Into<ElementId>, config: ChartConfig) -> Self {
        Self {
            base: div().id(id),
            children: Vec::new(),
            scope: Scope {
                config: Rc::new(config),
                label: None,
            },
        }
    }

    /// What the chart shows, for a screen reader.
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.scope.label = Some(label.into());
        self
    }
}

impl RenderOnce for ChartContainer {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_XS;
        let scope = Rc::new(self.scope);
        // `flex aspect-video justify-center text-xs`; the colors of what is in the chart are
        // where it is drawn.
        dressed(self.base, |base| {
            base.flex()
                .aspect_ratio(16. / 9.)
                .justify_center()
                .text_size(size)
                .line_height(line)
        })
        .children(
            self.children
                .into_iter()
                .map(|child| provide(scope.clone(), child)),
        )
    }
}

/// One number of a [`ChartReading`]: a series at a row, or a sector.
#[derive(Clone, Debug)]
pub struct ChartItem {
    /// The key its number is under (`dataKey`).
    pub key: SharedString,
    /// What it is called: its key, or what the row says under the pie's `nameKey`.
    pub name: Option<SharedString>,
    /// Its number.
    pub value: Option<ChartValue>,
    /// Its color, the row's own before the one of its series.
    pub color: Hsla,
    /// All that its row says.
    pub row: ChartRow,
}

/// What a tooltip says: the numbers at one place of a chart.
#[derive(Clone, Debug, Default)]
pub struct ChartReading {
    /// Which row it is, counted from 0.
    pub index: usize,
    /// What the row is called on its axis: a month. A pie has none.
    pub label: Option<ChartValue>,
    /// The numbers, a series after another.
    pub items: Vec<ChartItem>,
}

impl ChartReading {
    /// As a screen reader hears it: `January, Desktop 186, Mobile 80`.
    pub(crate) fn spoken(&self, config: &ChartConfig) -> SharedString {
        let label = self.label.as_ref().map(|label| {
            let label = label.plain();
            config.words(&label).unwrap_or(label)
        });
        let items = self.items.iter().map(|item| {
            let name = item.name.as_ref().unwrap_or(&item.key);
            let named = config.of_row(Some(&item.row), name);
            let name = match named.and_then(|named| named.label.as_ref()) {
                Some(ChartLabel::Text(text)) => text.clone(),
                _ => name.clone(),
            };
            match &item.value {
                Some(value) => format!("{name} {}", value.grouped()).into(),
                None => name,
            }
        });
        let all: Vec<SharedString> = label.into_iter().chain(items).collect();
        all.join(", ").into()
    }
}

/// How a tooltip shows the color of a number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartIndicator {
    /// A small square.
    #[default]
    Dot,
    /// A bar beside the words.
    Line,
    /// A dashed line beside the words.
    Dashed,
}

/// Makes a surface that says a reading.
type Content = Rc<dyn Fn(&ChartReading, &mut Window, &mut App) -> AnyElement>;

/// What shows the numbers beside the pointer.
///
/// shadcn: `ChartTooltip`.
#[derive(Clone)]
pub struct ChartTooltip {
    pub(crate) cursor: bool,
    pub(crate) default_index: Option<usize>,
    content: Content,
}

impl Default for ChartTooltip {
    fn default() -> Self {
        Self::new()
    }
}

impl ChartTooltip {
    /// One with a [`ChartTooltipContent`] as it comes.
    pub fn new() -> Self {
        Self {
            cursor: true,
            default_index: None,
            content: Rc::new(|_, _, _| gpui_kit::Empty.into_any_element()),
        }
        .content(ChartTooltipContent::new())
    }

    /// Whether a line or a box behind the numbers shows which row it is.
    pub fn cursor(mut self, cursor: bool) -> Self {
        self.cursor = cursor;
        self
    }

    /// Which row it says until the pointer comes.
    pub fn default_index(mut self, index: usize) -> Self {
        self.default_index = Some(index);
        self
    }

    /// How it says the numbers.
    pub fn content(self, content: ChartTooltipContent) -> Self {
        self.content_with(move |reading, _, _| ChartTooltipContent {
            reading: reading.clone(),
            ..content.clone()
        })
    }

    /// A surface of the application's own.
    pub fn content_with<E: IntoElement>(
        mut self,
        content: impl Fn(&ChartReading, &mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.content =
            Rc::new(move |reading, window, cx| content(reading, window, cx).into_any_element());
        self
    }

    pub(crate) fn show(
        &self,
        reading: &ChartReading,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        (self.content)(reading, window, cx)
    }
}

/// Makes the words over the numbers.
type LabelWrites = Rc<dyn Fn(&ChartReading) -> ChartLabel>;
/// Makes the inside of a row.
type RowWrites = Rc<dyn Fn(&ChartItem, usize, &mut Window, &mut App) -> AnyElement>;

/// The surface of a tooltip: what the row is called, and under it the numbers.
///
/// shadcn: `ChartTooltipContent`.
#[derive(Clone, IntoElement)]
pub struct ChartTooltipContent {
    style: StyleRefinement,
    reading: ChartReading,
    indicator: ChartIndicator,
    hide_label: bool,
    hide_indicator: bool,
    label_formatter: Option<LabelWrites>,
    label_style: StyleRefinement,
    formatter: Option<RowWrites>,
    numbers: Rc<dyn Fn(&ChartValue) -> SharedString>,
    color: Option<ChartColor>,
    name_key: Option<SharedString>,
    label_key: Option<SharedString>,
}

impl Styled for ChartTooltipContent {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Default for ChartTooltipContent {
    fn default() -> Self {
        Self::new()
    }
}

impl ChartTooltipContent {
    /// One that says what its [`ChartTooltip`] stands at.
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            reading: ChartReading::default(),
            indicator: ChartIndicator::default(),
            hide_label: false,
            hide_indicator: false,
            label_formatter: None,
            label_style: StyleRefinement::default(),
            formatter: None,
            numbers: Rc::new(ChartValue::grouped),
            color: None,
            name_key: None,
            label_key: None,
        }
    }

    /// What it says, for one that stands by itself.
    pub fn reading(mut self, reading: ChartReading) -> Self {
        self.reading = reading;
        self
    }

    /// How it shows the color of a number.
    pub fn indicator(mut self, indicator: ChartIndicator) -> Self {
        self.indicator = indicator;
        self
    }

    /// Without what the row is called.
    pub fn hide_label(mut self) -> Self {
        self.hide_label = true;
        self
    }

    /// Without the colors.
    pub fn hide_indicator(mut self) -> Self {
        self.hide_indicator = true;
        self
    }

    /// Writes what the row is called.
    pub fn label_formatter<L: Into<ChartLabel>>(
        mut self,
        writes: impl Fn(&ChartReading) -> L + 'static,
    ) -> Self {
        self.label_formatter = Some(Rc::new(move |reading| writes(reading).into()));
        self
    }

    /// The style of what the row is called (`labelClassName`).
    pub fn label_style(mut self, style: impl FnOnce(Div) -> Div) -> Self {
        self.label_style = style(div()).style().clone();
        self
    }

    /// Makes all that is in the row of a number, which is told its place too.
    pub fn formatter<E: IntoElement>(
        mut self,
        makes: impl Fn(&ChartItem, usize, &mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.formatter = Some(Rc::new(move |item, ix, window, cx| {
            makes(item, ix, window, cx).into_any_element()
        }));
        self
    }

    /// Writes the numbers. As it comes, they are `1,250.5`: the kit knows no language.
    pub fn numbers<S: Into<SharedString>>(
        mut self,
        writes: impl Fn(&ChartValue) -> S + 'static,
    ) -> Self {
        self.numbers = Rc::new(move |value| writes(value).into());
        self
    }

    /// One color for all the numbers.
    pub fn color(mut self, color: impl Into<ChartColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Under which key a row says what its number is called.
    pub fn name_key(mut self, key: impl Into<SharedString>) -> Self {
        self.name_key = Some(key.into());
        self
    }

    /// Under which key of the config, or of a row, what the row is called is.
    pub fn label_key(mut self, key: impl Into<SharedString>) -> Self {
        self.label_key = Some(key.into());
        self
    }

    fn label(&self, config: &ChartConfig) -> Option<ChartLabel> {
        let first = self.reading.items.first()?;
        if self.hide_label {
            return None;
        }
        if let Some(writes) = &self.label_formatter {
            return Some(writes(&self.reading));
        }
        match (&self.label_key, &self.reading.label) {
            (None, Some(ChartValue::Text(text))) => Some(
                config
                    .get(text)
                    .and_then(|entry| entry.label.clone())
                    .unwrap_or_else(|| text.clone().into()),
            ),
            (key, _) => config
                .of_row(Some(&first.row), key.as_ref().unwrap_or(&first.key))?
                .label
                .clone(),
        }
    }
}

impl RenderOnce for ChartTooltipContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scope = Scope::here();
        let config = &scope.config;
        let shadcn = colors(cx).clone();
        let label = self.label(config).map(|label| {
            // `font-medium`
            let mut base = div();
            *base.style() = self.label_style.clone();
            dressed(base, |base| base.font_weight(FontWeight::MEDIUM))
                .debug_selector(|| "chart-tooltip-label".into())
                .child(label.show(window, cx))
        });
        // A single number with a bar beside it has the name of the row beside the bar too.
        let nested = self.reading.items.len() == 1 && self.indicator != ChartIndicator::Dot;
        let (over, mut beside) = if nested { (None, label) } else { (label, None) };

        let color = self.color.as_ref().map(|color| {
            let (config, window, cx) = (config.as_ref(), &*window, &*cx);
            crate::chart_data::Ink { config, window, cx }.color(color)
        });
        let mut rows = Vec::new();
        for (ix, item) in self.reading.items.iter().enumerate() {
            let name = item.name.as_ref().unwrap_or(&item.key);
            let key = self.name_key.as_ref().unwrap_or(name);
            let entry = config.of_row(Some(&item.row), key);
            // `flex w-full flex-wrap items-stretch gap-2`, with squares `items-center`
            let row = div()
                .debug_selector(|| format!("chart-tooltip-row {ix}"))
                .flex()
                .w_full()
                .flex_wrap()
                .gap(rem(0.5))
                .when(self.indicator == ChartIndicator::Dot, Styled::items_center);
            if let Some(makes) = &self.formatter {
                rows.push(row.child(makes(item, ix, window, cx)));
                continue;
            }
            let icon = entry.and_then(|entry| entry.icon.clone());
            let color = color.unwrap_or(item.color);
            let mark = match icon {
                // `[&>svg]:h-2.5 [&>svg]:w-2.5 [&>svg]:text-muted-foreground`
                Some(icon) => {
                    let icon = icon.size_unless_set(rem(0.625));
                    let muted = div().text_color(shadcn.muted_foreground);
                    Some(muted.child(icon).into_any_element())
                }
                None if self.hide_indicator => None,
                None => Some(
                    indicator(self.indicator, nested, color)
                        .debug_selector(|| format!("chart-tooltip-indicator {ix}"))
                        .into_any_element(),
                ),
            };
            let name = match entry.and_then(|entry| entry.label.as_ref()) {
                Some(label) => label.show(window, cx),
                None => name.clone().into_any_element(),
            };
            // `grid gap-1.5`, and in it `text-muted-foreground`
            let names = div()
                .flex()
                .flex_col()
                .gap(rem(0.375))
                .children(beside.take())
                .child(div().text_color(shadcn.muted_foreground).child(name));
            // `font-mono font-medium text-foreground tabular-nums`
            let value = item.value.as_ref().map(|value| {
                div()
                    .font_family(tokens::mono_font(cx))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(shadcn.foreground)
                    .child((self.numbers)(value))
            });
            rows.push(
                row.children(mark).child(
                    // `flex flex-1 justify-between leading-none`, `items-end` or `items-center`
                    div()
                        .flex()
                        .flex_1()
                        .justify_between()
                        .line_height(relative(1.))
                        .map(|it| {
                            if nested {
                                it.items_end()
                            } else {
                                it.items_center()
                            }
                        })
                        .child(names)
                        .children(value),
                ),
            );
        }

        let mut base = div();
        *base.style() = self.style;
        let (size, line) = TEXT_XS;
        // `grid min-w-32 items-start gap-1.5 rounded-lg border border-border/50 bg-background px-2.5
        // py-1.5 text-xs shadow-xl`
        dressed(base, |base| {
            base.flex()
                .flex_col()
                .min_w(rem(8.))
                .gap(rem(0.375))
                .rounded(tokens::rounded_lg(cx))
                .border_1()
                .border_color(shadcn.border.opacity(0.5))
                .bg(shadcn.background)
                .px(rem(0.625))
                .py(rem(0.375))
                .text_size(size)
                .line_height(line)
                .text_color(shadcn.foreground)
                .shadow(tokens::shadow_xl())
        })
        .debug_selector(|| "chart-tooltip".into())
        .children(over)
        // `grid gap-1.5`
        .child(div().flex().flex_col().gap(rem(0.375)).children(rows))
    }
}

/// `shrink-0 rounded-[2px] border-(--color-border) bg-(--color-bg)`
fn indicator(indicator: ChartIndicator, nested: bool, color: Hsla) -> Div {
    let base = div().flex_none().rounded(px(2.));
    match indicator {
        // `h-2.5 w-2.5`
        ChartIndicator::Dot => base.size(rem(0.625)).bg(color),
        // `w-1`
        ChartIndicator::Line => base.w(rem(0.25)).bg(color),
        // `w-0 border-[1.5px] border-dashed bg-transparent`, `my-0.5` in the only row
        ChartIndicator::Dashed => base
            .w(px(DASH))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| dashes(bounds, color, window),
                )
                .size_full(),
            )
            .when(nested, |it| it.my(rem(0.125))),
    }
}

/// As wide as two borders of 1.5 px with nothing between them, and as long is a dash of them.
const DASH: f32 = 3.;

/// The dashes of a line that is all border, one under another. GPUI's own dashes go around a box,
/// so that those of its two sides would not be side by side.
fn dashes(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let high = bounds.size.height.as_f32();
    // As a browser does it: a dash at each end, and between them as many as leave gaps that are
    // the nearest to half a dash.
    let wanted = DASH / 2.;
    let gap = |dashes: f32| (high - dashes * DASH) / (dashes - 1.);
    let few = ((high + wanted) / (DASH + wanted)).floor().max(2.);
    let (wide, narrow) = (gap(few), gap(few + 1.));
    let (count, gap) = if narrow <= 0. || (wide - wanted).abs() < (narrow - wanted).abs() {
        (few, wide.max(0.))
    } else {
        (few + 1., narrow)
    };
    let mut top = 0.;
    let mut left = count;
    while left > 0. {
        let round = |end: bool| if end { px(wanted) } else { px(0.) };
        let (above, below) = (round(left >= count), round(left <= 1.));
        let place = Bounds::new(
            bounds.origin + point(px(0.), px(top)),
            size(bounds.size.width, px(DASH)),
        );
        window.paint_quad(fill(place, color).corner_radii(Corners {
            top_left: above,
            top_right: above,
            bottom_left: below,
            bottom_right: below,
        }));
        top += DASH + gap;
        left -= 1.;
    }
}

/// Where a legend is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartLegendAlign {
    /// Over the chart.
    Top,
    /// Under it.
    #[default]
    Bottom,
}

/// One name of a legend.
#[derive(Clone, Debug)]
pub struct ChartLegendItem {
    /// The key of the series. A sector has none.
    pub key: Option<SharedString>,
    /// What it is called: the key of the series, or what the row says under the pie's `nameKey`.
    pub name: Option<SharedString>,
    /// Its color.
    pub color: Hsla,
    /// The row of a sector.
    pub row: Option<ChartRow>,
}

/// Which color is which.
///
/// shadcn: `ChartLegend`.
#[derive(Clone, Default)]
pub struct ChartLegend {
    pub(crate) align: ChartLegendAlign,
    content: ChartLegendContent,
}

impl ChartLegend {
    /// One under the chart, with a [`ChartLegendContent`] as it comes.
    pub fn new() -> Self {
        Self::default()
    }

    /// Over the chart, or under it (`verticalAlign`).
    pub fn vertical_align(mut self, align: ChartLegendAlign) -> Self {
        self.align = align;
        self
    }

    /// How it shows the names.
    pub fn content(mut self, content: ChartLegendContent) -> Self {
        self.content = content;
        self
    }

    pub(crate) fn show(&self, items: Vec<ChartLegendItem>) -> ChartLegendContent {
        ChartLegendContent {
            align: self.align,
            items,
            ..self.content.clone()
        }
    }
}

/// The names of a legend in a row.
///
/// shadcn: `ChartLegendContent`.
#[derive(Clone, Default, IntoElement)]
pub struct ChartLegendContent {
    style: StyleRefinement,
    item_style: StyleRefinement,
    align: ChartLegendAlign,
    items: Vec<ChartLegendItem>,
    hide_icon: bool,
    name_key: Option<SharedString>,
}

impl Styled for ChartLegendContent {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ChartLegendContent {
    /// One for the series of the chart it is in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Squares of the colors, also for what has an icon.
    pub fn hide_icon(mut self) -> Self {
        self.hide_icon = true;
        self
    }

    /// Under which key a row says what its sector is called.
    pub fn name_key(mut self, key: impl Into<SharedString>) -> Self {
        self.name_key = Some(key.into());
        self
    }

    /// The style of each name: `*:basis-1/4 *:justify-center`.
    pub fn item_style(mut self, style: impl FnOnce(Div) -> Div) -> Self {
        self.item_style = style(div()).style().clone();
        self
    }
}

impl RenderOnce for ChartLegendContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scope = Scope::here();
        let muted = colors(cx).muted_foreground;
        let items: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                let key = (self.name_key.as_ref())
                    .or(item.key.as_ref())
                    .or(item.name.as_ref());
                let entry = key.and_then(|key| scope.config.of_row(item.row.as_ref(), key));
                let icon = entry
                    .and_then(|entry| entry.icon.clone())
                    .filter(|_| !self.hide_icon);
                let mark = match icon {
                    // `[&>svg]:h-3 [&>svg]:w-3 [&>svg]:text-muted-foreground`
                    Some(icon) => {
                        let icon = icon.size_unless_set(rem(0.75));
                        div().text_color(muted).child(icon)
                    }
                    // `h-2 w-2 shrink-0 rounded-[2px]`
                    None => div()
                        .debug_selector(|| format!("chart-legend-color {ix}"))
                        .flex_none()
                        .size(rem(0.5))
                        .rounded(px(2.))
                        .bg(item.color),
                };
                // The original writes nothing beside a color that its config does not name.
                let name = match entry.and_then(|entry| entry.label.as_ref()) {
                    Some(label) => Some(label.show(window, cx)),
                    None => item.name.clone().map(IntoElement::into_any_element),
                };
                let mut base = div();
                *base.style() = self.item_style.clone();
                // `flex items-center gap-1.5`
                dressed(base, |base| base.flex().items_center().gap(rem(0.375)))
                    .debug_selector(|| format!("chart-legend-item {ix}"))
                    .child(mark)
                    .children(name)
            })
            .collect();
        let mut base = div();
        *base.style() = self.style;
        // `flex items-center justify-center gap-4`, `pb-3` over the chart and `pt-3` under it
        dressed(base, |base| {
            let base = base.flex().items_center().justify_center().gap(rem(1.));
            match self.align {
                ChartLegendAlign::Top => base.pb(rem(0.75)),
                ChartLegendAlign::Bottom => base.pt(rem(0.75)),
            }
        })
        .debug_selector(|| "chart-legend".into())
        .children(items)
    }
}
