//! `chart`: numbers as areas, bars, lines, pies, radars and rings, with a tooltip that says them.
//!
//! ```ignore
//! let config = ChartConfig::new()
//!     .with("desktop", ChartEntry::new("Desktop").color(ChartColor::Chart(1)))
//!     .with("mobile", ChartEntry::new("Mobile").color(ChartColor::Chart(2)));
//! let rows = visits.map(|it| {
//!     ChartRow::new().with("month", it.month).with("desktop", it.desktop).with("mobile", it.mobile)
//! });
//! ChartContainer::new("visits", config).child(
//!     CartesianChart::new(rows)
//!         .grid(CartesianGrid::new().vertical(false))
//!         .x_axis(ChartAxis::of("month").tick_line(false).axis_line(false).tick_margin(8.))
//!         .bar(Bar::new("desktop").fill(ChartColor::of("desktop")).radius(4.))
//!         .bar(Bar::new("mobile").fill(ChartColor::of("mobile")).radius(4.))
//!         .tooltip(ChartTooltip::new())
//!         .legend(ChartLegend::new()),
//! )
//! ```
//!
//! shadcn wraps Recharts, so this is both: `chart` itself, and of Recharts 3.8 what a chart of
//! shadcn's is made of ([`CartesianChart`] for areas, bars and lines, together too, [`PieChart`],
//! [`RadarChart`], [`RadialBarChart`]), under Recharts' names and with its defaults. Recharts has
//! more that no chart of shadcn's uses, and it is not here: scatter plots, funnels, treemaps and
//! Sankey diagrams, brushes, zooming, several axes of a kind and scales that are not linear.
//!
//! One hovers it and sees the numbers of the nearest row; ← and → go from row to row for who has
//! no mouse, and Esc puts the numbers away. A screen reader hears the same.

pub use crate::chart_cartesian::{
    Area, Bar, BarLook, CartesianChart, CartesianGrid, CartesianLayout, ChartAxis, ChartInterval,
    Line, ReferenceLine, StackOffset,
};
pub use crate::chart_data::{
    ChartColor, ChartConfig, ChartEntry, ChartFill, ChartLabel, ChartRow, ChartValue, ChartWords,
};
pub use crate::chart_frame::{
    ChartContainer, ChartIndicator, ChartItem, ChartLegend, ChartLegendAlign, ChartLegendContent,
    ChartLegendItem, ChartReading, ChartTooltip, ChartTooltipContent,
};
#[cfg(feature = "test-support")]
pub use crate::chart_marks::test::{PaintedMark, painted_marks};
pub use crate::chart_math::ChartCurve;
pub use crate::chart_pie::{Pie, PieChart, PieLabel, SectorLook};
pub use crate::chart_plot::{ChartDot, ChartMargin, LabelList, LabelPosition};
pub use crate::chart_polar::{
    PolarAngleAxis, PolarGrid, PolarRadiusAxis, Radar, RadarChart, RadialBar, RadialBarChart,
};
