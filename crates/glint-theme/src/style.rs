//! shadcn/ui styles: the shape of the interface, beside its colors.
//!
//! shadcn's Create offers eight styles. A style sets the corners, the sizes
//! and spacing of the components and how far they lift off the page; the
//! colors stay the theme's. Glint takes the geometry of each style
//! (`apps/v4/registry/styles/style-*.css` in shadcn-ui/ui):
//!
//! - **Corners**: the radius scale, from the theme's `--radius` (10px for the
//!   Nova themes; a shadcn file may set its own). Lyra and Sera square every
//!   corner whatever the radius, as Create locks them.
//! - **Density**: the height of rows, tab pills and island headers. Mira is
//!   compact, Nova, Lyra and Rhea are Glint's usual 24px rows, Vega, Maia and
//!   Luma are roomier, Sera the roomiest.
//! - **Elevation**: the islands' shadow on light themes (a dark page hides it).
//!
//! Fonts stay JetBrains Mono everywhere: Lyra is the style shadcn pairs with
//! mono fonts, and Sera's serif headings and uppercase labels are not taken.

use gpui_kit::{BoxShadow, Pixels, px};

use crate::{Appearance, Theme, hexa, shadow};

/// A shadcn/ui style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Style {
    /// The classic shadcn/ui look.
    Vega,
    /// Reduced padding and margins: Glint's own.
    #[default]
    Nova,
    /// Soft and rounded, with generous spacing.
    Maia,
    /// Boxy and sharp, for mono fonts.
    Lyra,
    /// Compact, for dense interfaces.
    Mira,
    /// Rounded geometry, soft elevation, breathable layouts.
    Luma,
    /// Editorial: square corners, the most room.
    Sera,
    /// A more compact Luma.
    Rhea,
}

/// How much room a style gives rows, tabs and island headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    /// 22px rows (Mira).
    Compact,
    /// 24px rows (Nova, Lyra, Rhea).
    Default,
    /// 26px rows (Vega, Maia, Luma).
    Comfortable,
    /// 28px rows (Sera).
    Spacious,
}

/// How far the islands lift off the page on a light theme (Tailwind's
/// `shadow-*` scale).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Elevation {
    None,
    Xs,
    Sm,
    Md,
}

impl Style {
    /// Every style, in shadcn's order.
    pub const ALL: [Style; 8] = [
        Style::Vega,
        Style::Nova,
        Style::Maia,
        Style::Lyra,
        Style::Mira,
        Style::Luma,
        Style::Sera,
        Style::Rhea,
    ];

    /// Its name: `Vega`, `Nova` …
    pub fn name(self) -> &'static str {
        match self {
            Style::Vega => "Vega",
            Style::Nova => "Nova",
            Style::Maia => "Maia",
            Style::Lyra => "Lyra",
            Style::Mira => "Mira",
            Style::Luma => "Luma",
            Style::Sera => "Sera",
            Style::Rhea => "Rhea",
        }
    }

    /// What it looks like, in a few words (shadcn's picker, for what Glint
    /// takes of it).
    pub fn description(self) -> &'static str {
        match self {
            Style::Vega => "clean, neutral, and familiar",
            Style::Nova => "reduced padding and margins",
            Style::Maia => "rounded, with generous spacing",
            Style::Lyra => "boxy and sharp, for mono fonts",
            Style::Mira => "made for compact interfaces",
            Style::Luma => "fluid, luminous, and soft",
            Style::Sera => "square corners, the most room",
            Style::Rhea => "like Luma, but compact",
        }
    }

    /// How much room it gives rows, tabs and island headers.
    pub fn density(self) -> Density {
        match self {
            Style::Mira => Density::Compact,
            Style::Nova | Style::Lyra | Style::Rhea => Density::Default,
            Style::Vega | Style::Maia | Style::Luma => Density::Comfortable,
            Style::Sera => Density::Spacious,
        }
    }

    /// Whether it squares every corner whatever the radius (Create locks
    /// Lyra's and Sera's radius at none).
    pub fn square(self) -> bool {
        matches!(self, Style::Lyra | Style::Sera)
    }

    /// `xs`, `sm`, `md`, `lg`, `xl` and the islands' radius as multiples of
    /// the base radius: what the style's buttons, menu items, popovers,
    /// dialogs and cards use, on shadcn's scale (sm 0.6, md 0.8, lg 1,
    /// xl 1.4, 2xl 1.8, 3xl 2.2, 4xl 2.6). Nova keeps Glint's own scale.
    fn scale(self) -> [f32; 6] {
        match self {
            // Buttons rounded-md, popovers rounded-md, cards rounded-xl.
            Style::Vega => [0.4, 0.6, 0.8, 0.8, 1.4, 1.4],
            Style::Nova => [0.4, 0.6, 0.8, 1.0, 1.4, 1.4],
            // Pills, menus rounded-2xl, dialogs rounded-4xl, cards rounded-2xl.
            Style::Maia => [0.6, 1.0, 1.4, 1.8, 2.6, 1.8],
            // Items and buttons rounded-md, popovers rounded-lg, cards rounded-lg.
            Style::Mira => [0.4, 0.6, 0.8, 0.8, 1.4, 1.0],
            // Pills, menus rounded-3xl, dialogs and cards rounded-4xl.
            Style::Luma => [0.8, 1.2, 1.8, 2.2, 2.6, 2.6],
            // Buttons rounded-2xl, popovers rounded-3xl, cards up to 24px.
            Style::Rhea => [0.6, 1.0, 1.4, 1.8, 2.2, 2.2],
            Style::Lyra | Style::Sera => [0.; 6],
        }
    }

    fn elevation(self) -> Elevation {
        match self {
            Style::Vega | Style::Nova => Elevation::Xs,
            Style::Maia | Style::Lyra | Style::Mira => Elevation::None,
            Style::Sera | Style::Rhea => Elevation::Sm,
            Style::Luma => Elevation::Md,
        }
    }
}

impl Density {
    /// Row, tab pill and island header heights.
    fn heights(self) -> (f32, f32, f32) {
        match self {
            Density::Compact => (22., 24., 32.),
            Density::Default => (24., 26., 36.),
            Density::Comfortable => (26., 28., 40.),
            Density::Spacious => (28., 30., 42.),
        }
    }
}

fn round(value: f32) -> Pixels {
    px(value.max(0.).round())
}

impl Theme {
    /// The theme in `style`'s shape: its corners on the theme's base radius,
    /// its density and its elevation. The colors stay as they are.
    pub fn with_style(mut self, style: Style) -> Self {
        self.apply_style(style);
        self
    }

    /// Puts the theme in `style`'s shape (see [`Theme::with_style`]).
    /// Applying another style later replaces this one.
    pub fn apply_style(&mut self, style: Style) {
        self.style = style;
        let r = f32::from(self.radius.base);
        let radius = &mut self.radius;
        if style == Style::Nova {
            // Glint's scale (and a shadcn file's): sm = r − 4, md = r − 2,
            // lg = r, xl = r + 4.
            radius.xs = round(r - 6.);
            radius.sm = round(r - 4.);
            radius.md = round(r - 2.);
            radius.lg = round(r);
            radius.xl = round(r + 4.);
            radius.panel = round(r + 4.);
        } else {
            let [xs, sm, md, lg, xl, panel] = style.scale().map(|k| round(r * k));
            radius.xs = xs;
            radius.sm = sm;
            radius.md = md;
            radius.lg = lg;
            radius.xl = xl;
            radius.panel = panel;
        }
        let (row, tab, header) = style.density().heights();
        self.metrics.row_height = px(row);
        self.metrics.tab_height = px(tab);
        self.metrics.island_header_height = px(header);
        // Icon buttons follow the density: one size in every tool.
        self.metrics.icon_button = px(tab - 2.);
        self.metrics.icon_button_sm = px(row - 4.);
        self.shadow.panel = match self.appearance {
            Appearance::Dark => Vec::new(),
            Appearance::Light => elevation(style.elevation()),
        };
    }
}

fn elevation(elevation: Elevation) -> Vec<BoxShadow> {
    match elevation {
        Elevation::None => Vec::new(),
        Elevation::Xs => vec![shadow(0., 1., 2., 0., hexa(0x0000000D))],
        Elevation::Sm => vec![
            shadow(0., 1., 3., 0., hexa(0x0000001A)),
            shadow(0., 1., 2., -1., hexa(0x0000001A)),
        ],
        Elevation::Md => vec![
            shadow(0., 4., 6., -1., hexa(0x0000001A)),
            shadow(0., 2., 4., -2., hexa(0x0000001A)),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_shapes_corners_room_and_lift() {
        // One theme after another style: the last one counts, on the theme's own radius.
        let (mut dark, mut light) = (Theme::dark(), Theme::light());
        #[rustfmt::skip]
        let rows = [
            // Glint's own shape is what its themes have.
            (Style::Nova, 10., [4., 6., 8., 10., 14., 14.], [24., 26., 36., 24., 20.], 1),
            (Style::Maia, 5., [3., 5., 7., 9., 13., 9.], [26., 28., 40., 26., 22.], 0),
            (Style::Lyra, 5., [0.; 6], [24., 26., 36., 24., 20.], 0),
            (Style::Mira, 10., [4., 6., 8., 8., 14., 10.], [22., 24., 32., 22., 18.], 0),
            (Style::Sera, 10., [0.; 6], [28., 30., 42., 28., 24.], 2),
            (Style::Luma, 10., [8., 12., 18., 22., 26., 26.], [26., 28., 40., 26., 22.], 2),
            (Style::Nova, 5., [0., 1., 3., 5., 9., 9.], [24., 26., 36., 24., 20.], 1),
        ];
        let corners = |theme: &Theme| {
            let r = &theme.radius;
            [r.xs, r.sm, r.md, r.lg, r.xl, r.panel].map(f32::from)
        };
        let room = |theme: &Theme| {
            let m = &theme.metrics;
            let rows = [m.row_height, m.tab_height, m.island_header_height];
            let [row, tab, header] = rows.map(f32::from);
            let [button, small] = [m.icon_button, m.icon_button_sm].map(f32::from);
            [row, tab, header, button, small]
        };
        let (_, _, own_corners, own_room, own_lift) = rows[0];
        for theme in [&dark, &light] {
            assert_eq!(corners(theme), own_corners, "{}", theme.name);
            assert_eq!(room(theme), own_room, "{}", theme.name);
        }
        assert_eq!(light.shadow.panel.len(), own_lift);
        for (style, base, radii, heights, lift) in rows {
            for theme in [&mut dark, &mut light] {
                theme.radius.base = px(base);
                theme.apply_style(style);
                assert_eq!(theme.style, style);
                assert_eq!(corners(theme), radii, "{style:?} on {base}");
                assert_eq!(room(theme), heights, "{style:?}");
            }
            // A shadow does not show on a dark page.
            assert_eq!(dark.shadow.panel.len(), 0, "{style:?}");
            assert_eq!(light.shadow.panel.len(), lift, "{style:?}");
        }
    }
}
