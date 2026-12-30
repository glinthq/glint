//! The cases of `chart`: what `shadcn/app/src/charts.tsx` draws, with the kit's.

use glint_kit::Icon;
use glint_kit::chart::{
    Area, Bar, BarLook, CartesianChart, CartesianGrid, CartesianLayout, ChartAxis, ChartColor,
    ChartConfig, ChartContainer, ChartCurve, ChartDot, ChartEntry, ChartFill, ChartIndicator,
    ChartLabel, ChartLegend, ChartLegendAlign, ChartLegendContent, ChartMargin, ChartRow,
    ChartTooltip, ChartTooltipContent, ChartValue, ChartWords, LabelList, LabelPosition, Line, Pie,
    PieChart, PieLabel, PolarAngleAxis, PolarGrid, PolarRadiusAxis, Radar, RadarChart, RadialBar,
    RadialBarChart, ReferenceLine, SectorLook, StackOffset,
};
use gpui_kit::assets::IconName;
use gpui_kit::{
    AnyElement, FontWeight, IntoElement as _, ParentElement as _, Styled as _, div, px, white,
};

use super::{Ink, Say, own_id, part};

fn months() -> Vec<ChartRow> {
    [
        ("January", 186, 80, 45),
        ("February", 305, 200, 100),
        ("March", 237, 120, 150),
        ("April", 73, 190, 50),
        ("May", 209, 130, 100),
        ("June", 214, 140, 160),
    ]
    .map(|(month, desktop, mobile, other)| {
        ChartRow::new()
            .with("month", month)
            .with("desktop", desktop)
            .with("mobile", mobile)
            .with("other", other)
    })
    .to_vec()
}

fn mixed() -> Vec<ChartRow> {
    [
        ("January", 186),
        ("February", 205),
        ("March", -207),
        ("April", 173),
        ("May", -209),
        ("June", 214),
    ]
    .map(|(month, visitors)| {
        ChartRow::new()
            .with("month", month)
            .with("visitors", visitors)
    })
    .to_vec()
}

fn browser(name: &'static str, visitors: i32) -> ChartRow {
    ChartRow::new()
        .with("browser", name)
        .with("visitors", visitors)
        .fill(ChartColor::of(name))
}

fn browsers() -> Vec<ChartRow> {
    [
        ("chrome", 275),
        ("safari", 200),
        ("firefox", 187),
        ("edge", 173),
        ("other", 90),
    ]
    .map(|(name, visitors)| browser(name, visitors))
    .to_vec()
}

fn both() -> [ChartRow; 1] {
    [ChartRow::new()
        .with("month", "January")
        .with("desktop", 1260)
        .with("mobile", 570)]
}

/// The names of the series: as words, or as boxes whose places are measured.
fn config(state: &str, ink: Ink) -> ChartConfig {
    let boxes = ["tooltip", "legend", "hover", "keyboard"]
        .iter()
        .any(|name| state.contains(name));
    let icons = ["tooltip-icon", "legend-icon"].contains(&state);
    let series = |words: &'static str, name: &'static str, color| {
        let label = if boxes { say(name, ink) } else { words.into() };
        let entry = ChartEntry::new(label).color(ChartColor::Chart(color));
        if icons {
            entry.icon(IconName::TrendingUp)
        } else {
            entry
        }
    };
    let named = |words: &'static str, color| ChartEntry::new(words).color(ChartColor::Chart(color));
    ChartConfig::new()
        .with("visitors", ChartEntry::new("Visitors"))
        .with("desktop", series("Desktop", "desktop-text", 1))
        .with("mobile", series("Mobile", "mobile-text", 2))
        .with("chrome", named("Chrome", 1))
        .with("safari", named("Safari", 2))
        .with("firefox", named("Firefox", 3))
        .with("edge", named("Edge", 4))
        .with("other", named("Other", 5))
}

fn say(name: &'static str, ink: Ink) -> ChartLabel {
    ChartLabel::element(move |_, _| Say { name, ink })
}

fn short(value: &ChartValue) -> String {
    value.plain().chars().take(3).collect()
}

fn month() -> ChartAxis {
    ChartAxis::of("month")
        .tick_line(false)
        .axis_line(false)
        .tick_margin(8.)
        .tick_formatter(|value, _| short(value))
}

/// The months of bars that lie.
fn month_beside() -> ChartAxis {
    month().tick_margin(10.)
}

/// A `margin` that names some of its sides leaves the others without room.
const NO_ROOM: ChartMargin = ChartMargin {
    top: 0.,
    right: 0.,
    bottom: 0.,
    left: 0.,
};

fn sides() -> ChartMargin {
    ChartMargin {
        left: 12.,
        right: 12.,
        ..NO_ROOM
    }
}

/// Areas and lines have room at the sides.
fn along() -> CartesianChart {
    CartesianChart::new(months()).margin(sides())
}

fn lined() -> CartesianChart {
    along()
        .grid(CartesianGrid::new().vertical(false))
        .x_axis(month())
}

fn bars() -> CartesianChart {
    CartesianChart::new(months()).x_axis(month())
}

fn lined_bars() -> CartesianChart {
    bars().grid(CartesianGrid::new().vertical(false))
}

fn lying() -> CartesianChart {
    CartesianChart::new(months())
        .layout(CartesianLayout::Vertical)
        .x_axis(ChartAxis::new().hide())
        .y_axis(month_beside())
}

fn area(key: &'static str, curve: ChartCurve) -> Area {
    Area::new(key).curve(curve).fill_opacity(0.4)
}

fn natural(key: &'static str) -> Area {
    area(key, ChartCurve::Natural)
}

fn line(key: &'static str, curve: ChartCurve) -> Line {
    Line::new(key).curve(curve).stroke_width(2.).no_dots()
}

fn bar(key: &'static str) -> Bar {
    Bar::new(key).radius(4.)
}

fn pie() -> Pie {
    Pie::new(browsers(), "visitors").name_key("browser")
}

fn radars() -> RadarChart {
    RadarChart::new(months()).angle_axis(PolarAngleAxis::of("month"))
}

fn radar(key: &'static str) -> Radar {
    Radar::new(key).fill_opacity(0.6)
}

fn rings() -> RadialBarChart {
    RadialBarChart::new(browsers())
        .inner_radius(30.)
        .outer_radius(90.)
}

fn number() -> ChartWords {
    ChartWords::new("1,125")
        .color(ChartColor::Foreground)
        .weight(FontWeight::BOLD)
        .size(px(26.25))
}

fn under_it() -> ChartWords {
    ChartWords::new("Visitors")
        .color(ChartColor::MutedForeground)
        .down(24.)
}

/// The one of the two of a tooltip that the pointer is not needed for.
fn tip(content: ChartTooltipContent) -> ChartTooltip {
    ChartTooltip::new()
        .cursor(false)
        .default_index(1)
        .content(content)
}

fn under_the_pointer() -> ChartTooltip {
    ChartTooltip::new().content(ChartTooltipContent::new().hide_label())
}

fn track(radii: [f32; 2]) -> PolarGrid {
    PolarGrid::new()
        .circle()
        .radial_lines(false)
        .stroke(None)
        .fills([ChartColor::Muted, ChartColor::Background])
        .polar_radius(radii)
}

fn legend() -> ChartLegend {
    ChartLegend::new()
}

/// Where the pointer is in a case, from its chart's corner.
pub fn pointer(case: &str) -> Option<[f32; 2]> {
    Some(match case {
        "chart/area-hover" | "chart/bar-hover" | "chart/bar-horizontal-hover" => [120., 60.],
        "chart/line-hover" => [300., 150.],
        "chart/radar-hover" | "chart/pie-hover" => [190., 80.],
        "chart/radial-hover" => [190., 60.],
        _ => return None,
    })
}

/// The chart of a case, in its container.
pub fn chart(state: &str, ink: Ink) -> Option<AnyElement> {
    let one = || [browser("safari", 200)];
    let content = ChartTooltipContent::new;
    let named = move |content: ChartTooltipContent| {
        content.label_formatter(move |_| say("label-text", ink))
    };
    let two = || bars().bar(bar("desktop")).bar(bar("mobile"));
    let chart = match state {
        "area" | "aspect" => lined().area(natural("desktop")).into_any_element(),
        "area-linear" => lined()
            .area(area("desktop", ChartCurve::Linear))
            .into_any_element(),
        "area-step" => lined()
            .area(area("desktop", ChartCurve::Step))
            .into_any_element(),
        "area-stacked" => lined()
            .area(natural("mobile").stack("a"))
            .area(natural("desktop").stack("a"))
            .into_any_element(),
        "area-expand" => lined()
            .margin(ChartMargin {
                top: 12.,
                ..sides()
            })
            .stack_offset(StackOffset::Expand)
            .area(natural("other").fill_opacity(0.1).stack("a"))
            .area(natural("mobile").stack("a"))
            .area(natural("desktop").stack("a"))
            .into_any_element(),
        "area-axes" => lined()
            .margin(ChartMargin {
                left: -20.,
                ..sides()
            })
            .y_axis(
                ChartAxis::new()
                    .tick_line(false)
                    .axis_line(false)
                    .tick_margin(8.)
                    .tick_count(3),
            )
            .area(natural("mobile").stack("a"))
            .area(natural("desktop").stack("a"))
            .into_any_element(),
        "area-gradient" => lined()
            .area(natural("desktop").fill(ChartFill::Fading {
                color: ChartColor::of("desktop"),
                from: (0.8, 0.05),
                to: (0.1, 0.95),
            }))
            .into_any_element(),
        "area-missing" => {
            let mut rows = months();
            rows[2] = ChartRow::new().with("month", "March");
            CartesianChart::new(rows)
                .margin(sides())
                .grid(CartesianGrid::new().vertical(false))
                .x_axis(month())
                .area(natural("desktop"))
                .line(line("mobile", ChartCurve::Linear))
                .into_any_element()
        }
        "line" => lined()
            .line(line("desktop", ChartCurve::Natural))
            .into_any_element(),
        "line-multiple" => lined()
            .line(line("desktop", ChartCurve::Monotone))
            .line(line("mobile", ChartCurve::Monotone))
            .into_any_element(),
        "line-step" => lined()
            .line(line("desktop", ChartCurve::Step))
            .into_any_element(),
        "line-step-after" => along()
            .line(line("desktop", ChartCurve::StepAfter))
            .line(line("mobile", ChartCurve::StepBefore))
            .into_any_element(),
        "line-basis" => along()
            .line(line("desktop", ChartCurve::Basis))
            .line(line("mobile", ChartCurve::Bump))
            .into_any_element(),
        "line-dots" => lined()
            .line(
                line("desktop", ChartCurve::Natural)
                    .dot(ChartDot::new().fill(ChartColor::of("desktop"))),
            )
            .into_any_element(),
        "line-default" => CartesianChart::new(months())
            .grid(CartesianGrid::new())
            .x_axis(ChartAxis::of("month"))
            .y_axis(ChartAxis::new())
            .line(Line::new("desktop"))
            .into_any_element(),
        "line-dots-custom" => lined()
            .line(line("desktop", ChartCurve::Natural).dots(|_, _| {
                ChartDot::new()
                    .fill(ChartColor::Background)
                    .icon(Icon::new(IconName::GitCommitVertical), 24.)
            }))
            .into_any_element(),
        "line-label" => lined()
            .margin(ChartMargin {
                top: 20.,
                ..sides()
            })
            .line(
                line("desktop", ChartCurve::Natural)
                    .dot(ChartDot::new().fill(ChartColor::of("desktop")))
                    .label(above()),
            )
            .into_any_element(),
        "line-reference" => lined()
            .line(line("desktop", ChartCurve::Natural))
            .reference_line(ReferenceLine::at(150))
            .reference_line(ReferenceLine::at("March"))
            .into_any_element(),
        "bar" => lined_bars()
            .bar(bar("desktop").radius(8.))
            .into_any_element(),
        "bar-multiple" => lined_bars()
            .bar(bar("desktop"))
            .bar(bar("mobile"))
            .into_any_element(),
        "bar-stacked" => lined_bars()
            .bar(bar("desktop").stack("a").corners([0., 0., 4., 4.]))
            .bar(bar("mobile").stack("a").corners([4., 4., 0., 0.]))
            .into_any_element(),
        "bar-both" => CartesianChart::new(months())
            .grid(CartesianGrid::new())
            .x_axis(ChartAxis::of("month"))
            .y_axis(ChartAxis::new())
            .bar(bar("desktop").stack("a"))
            .bar(bar("mobile"))
            .bar(bar("other").stack("a"))
            .into_any_element(),
        "bar-horizontal" => lying()
            .margin(ChartMargin {
                left: -20.,
                ..NO_ROOM
            })
            .bar(bar("desktop").radius(5.))
            .into_any_element(),
        "bar-label" => lined_bars()
            .margin(ChartMargin {
                top: 20.,
                ..NO_ROOM
            })
            .bar(bar("desktop").radius(8.).label(above()))
            .into_any_element(),
        "bar-label-custom" => lying()
            .margin(ChartMargin {
                right: 16.,
                ..NO_ROOM
            })
            .grid(CartesianGrid::new().horizontal(false))
            .y_axis(month_beside().hide())
            .bar(
                bar("desktop")
                    .label(
                        LabelList::of("month")
                            .position(LabelPosition::InsideLeft)
                            .offset(8.)
                            .color(ChartColor::Background)
                            .size(px(12.)),
                    )
                    .label(
                        LabelList::of("desktop")
                            .position(LabelPosition::Right)
                            .offset(8.)
                            .color(ChartColor::Foreground)
                            .size(px(12.)),
                    ),
            )
            .into_any_element(),
        "bar-negative" => CartesianChart::new(mixed())
            .grid(CartesianGrid::new().vertical(false))
            .bar(
                Bar::new("visitors")
                    .label(LabelList::of("month").position(LabelPosition::Top))
                    .look(|row, _| BarLook {
                        fill: Some(
                            ChartColor::Chart(match row.get("visitors") {
                                Some(ChartValue::Number(visitors)) if *visitors > 0. => 1,
                                _ => 2,
                            })
                            .into(),
                        ),
                        ..BarLook::default()
                    }),
            )
            .into_any_element(),
        "bar-active" => CartesianChart::new(browsers())
            .grid(CartesianGrid::new().vertical(false))
            .x_axis(
                ChartAxis::of("browser")
                    .tick_line(false)
                    .axis_line(false)
                    .tick_margin(10.),
            )
            .bar(
                Bar::new("visitors")
                    .stroke_width(2.)
                    .radius(8.)
                    .look(|_, ix| {
                        if ix == 2 {
                            BarLook {
                                fill_opacity: Some(0.8),
                                stroke: Some(ChartColor::of("firefox")),
                                dash: Some(4.),
                                ..BarLook::default()
                            }
                        } else {
                            BarLook::default()
                        }
                    }),
            )
            .into_any_element(),
        "pie" => PieChart::new().pie(pie()).into_any_element(),
        "pie-donut" => PieChart::new()
            .pie(pie().inner_radius(40.).stroke_width(5.))
            .into_any_element(),
        "pie-text" => PieChart::new()
            .pie(
                pie()
                    .inner_radius(60.)
                    .stroke_width(5.)
                    .middle(number())
                    .middle(under_it()),
            )
            .into_any_element(),
        "pie-label" => PieChart::new()
            .pie(pie().label(PieLabel::new()))
            .into_any_element(),
        "pie-label-list" => PieChart::new()
            .pie(
                pie().label_list(
                    LabelList::of("browser")
                        .color(ChartColor::Background)
                        .size(px(12.)),
                ),
            )
            .into_any_element(),
        "pie-active" => PieChart::new()
            .pie(pie().inner_radius(40.).look(|_, ix| {
                if ix == 0 {
                    SectorLook {
                        grow: 4.,
                        ring: Some((6., 15.)),
                    }
                } else {
                    SectorLook::default()
                }
            }))
            .into_any_element(),
        "pie-stacked" => PieChart::new()
            .pie(pie().outer_radius(50.))
            .pie(pie().inner_radius(60.).outer_radius(80.).angles(90., -270.))
            .into_any_element(),
        "pie-rounded" => PieChart::new()
            .pie(pie().inner_radius(40.).corner_radius(6.).padding_angle(4.))
            .into_any_element(),
        "radar" => radars()
            .grid(PolarGrid::new())
            .radar(radar("desktop"))
            .into_any_element(),
        "radar-dots" => radars()
            .grid(PolarGrid::new().circle())
            .radar(radar("desktop").dot(ChartDot::new().radius(4.).fill_opacity(1.)))
            .into_any_element(),
        "radar-fill" => radars()
            .grid(
                PolarGrid::new()
                    .fills([ChartColor::of("desktop")])
                    .opacity(0.2),
            )
            .radar(radar("desktop").fill_opacity(0.5))
            .into_any_element(),
        "radar-custom" => radars()
            .grid(PolarGrid::new().radial_lines(false).polar_radius([50.]))
            .radar(radar("desktop"))
            .into_any_element(),
        "radar-lines" => {
            let outline = |key: &'static str| {
                radar(key)
                    .fill_opacity(0.)
                    .stroke(ChartColor::of(key))
                    .stroke_width(2.)
            };
            radars()
                .grid(PolarGrid::new().radial_lines(false))
                .radar(outline("desktop"))
                .radar(outline("mobile"))
                .into_any_element()
        }
        "radar-radius" => radars()
            .grid(PolarGrid::new())
            .radar(radar("desktop"))
            .radar(radar("mobile"))
            .radius_axis(
                PolarRadiusAxis::new()
                    .angle(60.)
                    .stroke(ChartColor::Foreground)
                    .centered()
                    .axis_line(false),
            )
            .into_any_element(),
        "radar-radius-default" => radars()
            .grid(PolarGrid::new())
            .radar(radar("desktop"))
            .radius_axis(PolarRadiusAxis::new())
            .into_any_element(),
        "radar-label-custom" => RadarChart::new(months())
            .margin(ChartMargin {
                top: 10.,
                right: 10.,
                bottom: 10.,
                left: 10.,
            })
            .angle_axis(PolarAngleAxis::of("month").tick(own_lines))
            .grid(PolarGrid::new())
            .radar(radar("desktop"))
            .into_any_element(),
        "radial" => rings()
            .bar(RadialBar::new("visitors").background())
            .into_any_element(),
        "radial-grid" => rings()
            .grid(PolarGrid::new().circle())
            .bar(RadialBar::new("visitors"))
            .into_any_element(),
        "radial-label" => rings()
            .angles(-90., 380.)
            .bar(
                RadialBar::new("visitors")
                    .background()
                    .label(along_the_ring(LabelPosition::InsideStart)),
            )
            .into_any_element(),
        "radial-label-end" => rings()
            .angles(90., -270.)
            .bar(RadialBar::new("visitors").label(along_the_ring(LabelPosition::InsideEnd)))
            .into_any_element(),
        "radial-shape" => RadialBarChart::new(one())
            .angles(0., 100.)
            .inner_radius(80.)
            .outer_radius(140.)
            .grid(track([86., 74.]))
            .bar(RadialBar::new("visitors").background())
            .middle(number())
            .middle(under_it())
            .into_any_element(),
        "radial-text" => RadialBarChart::new(one())
            .angles(0., 250.)
            .inner_radius(70.)
            .outer_radius(95.)
            .grid(track([76., 64.]))
            .bar(RadialBar::new("visitors").background().corner_radius(10.))
            .middle(number())
            .middle(under_it())
            .into_any_element(),
        "radial-stacked" => RadialBarChart::new(both())
            .angles(0., 180.)
            .inner_radius(60.)
            .outer_radius(95.)
            .bar(RadialBar::new("desktop").stack("a").corner_radius(5.))
            .bar(RadialBar::new("mobile").stack("a").corner_radius(5.))
            .into_any_element(),
        "tooltip" => two().tooltip(tip(named(content()))).into_any_element(),
        "tooltip-line" => two()
            .tooltip(tip(named(content().indicator(ChartIndicator::Line))))
            .into_any_element(),
        "tooltip-dashed" => two()
            .tooltip(tip(content()
                .indicator(ChartIndicator::Dashed)
                .hide_label()))
            .into_any_element(),
        "tooltip-none" => two()
            .tooltip(tip(content().hide_indicator().hide_label()))
            .into_any_element(),
        "tooltip-nested" => bars()
            .bar(bar("desktop"))
            .tooltip(tip(named(content().indicator(ChartIndicator::Line))))
            .into_any_element(),
        "tooltip-nested-dashed" => bars()
            .bar(bar("desktop"))
            .tooltip(tip(named(content().indicator(ChartIndicator::Dashed))))
            .into_any_element(),
        "tooltip-icon" => bars()
            .bar(bar("desktop"))
            .tooltip(tip(content().hide_label()))
            .into_any_element(),
        "legend" => two().legend(legend()).into_any_element(),
        "legend-top" => two()
            .legend(legend().vertical_align(ChartLegendAlign::Top))
            .into_any_element(),
        "legend-icon" => lined()
            .area(natural("desktop"))
            .area(natural("mobile"))
            .legend(legend())
            .into_any_element(),
        "legend-radar" => radars()
            .margin(ChartMargin {
                top: -10.,
                bottom: -10.,
                left: 0.,
                right: 0.,
            })
            .grid(PolarGrid::new())
            .radar(radar("desktop"))
            .radar(radar("mobile"))
            // `mt-8`
            .legend(legend().content(ChartLegendContent::new().mt(px(28.))))
            .into_any_element(),
        "area-hover" | "area-keyboard" => lined()
            .area(natural("desktop"))
            .tooltip(under_the_pointer())
            .into_any_element(),
        "line-hover" => lined()
            .line(line("desktop", ChartCurve::Natural).active_dot(ChartDot::new().radius(6.)))
            .tooltip(under_the_pointer().cursor(false))
            .into_any_element(),
        "bar-hover" => lined_bars()
            .bar(bar("desktop"))
            .tooltip(under_the_pointer())
            .into_any_element(),
        "bar-horizontal-hover" => lying()
            .bar(bar("desktop"))
            .tooltip(under_the_pointer())
            .into_any_element(),
        "radar-hover" => radars()
            .grid(PolarGrid::new())
            .radar(radar("desktop"))
            .tooltip(under_the_pointer())
            .into_any_element(),
        "radial-hover" => RadialBarChart::new(months().into_iter().take(3))
            .inner_radius(30.)
            .outer_radius(90.)
            .bar(RadialBar::new("desktop"))
            .tooltip(under_the_pointer())
            .into_any_element(),
        "pie-hover" => PieChart::new()
            .pie(Pie::new(both(), "desktop").fill(ChartColor::of("desktop")))
            .tooltip(under_the_pointer())
            .into_any_element(),
        _ => return None,
    };
    let container = part(
        ChartContainer::new(own_id("chart", state), config(state, ink)),
        "root",
    );
    let container = if state == "aspect" {
        container.w(px(280.))
    } else {
        container.w(px(320.)).h(px(200.))
    };
    Some(
        div()
            .flex()
            .child(container.child(chart))
            .into_any_element(),
    )
}

fn above() -> LabelList {
    LabelList::new()
        .position(LabelPosition::Top)
        .offset(12.)
        .color(ChartColor::Foreground)
        .size(px(12.))
}

fn along_the_ring(position: LabelPosition) -> LabelList {
    LabelList::of("browser")
        .position(position)
        .color(white())
        .size(px(11.))
}

/// Both numbers of a month, and its name under them.
fn own_lines(row: &ChartRow, ix: usize) -> Vec<ChartWords> {
    let words = |key: &str| {
        row.get(key)
            .map(|value| value.plain().to_string())
            .unwrap_or_default()
    };
    let up = if ix == 0 { -10. } else { 0. };
    vec![
        ChartWords::new(words("desktop"))
            .color(ChartColor::Foreground)
            .weight(FontWeight::MEDIUM)
            .then("/")
            .color(ChartColor::MutedForeground)
            .weight(FontWeight::MEDIUM)
            .then(words("mobile"))
            .color(ChartColor::Foreground)
            .weight(FontWeight::MEDIUM)
            .size(px(13.))
            .down(up),
        ChartWords::new(words("month"))
            .color(ChartColor::MutedForeground)
            .weight(FontWeight::MEDIUM)
            .size(px(12.))
            // `dy="1rem"`
            .down(up + 14.),
    ]
}
