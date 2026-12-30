//! Glint design tokens.
//!
//! Single source of truth for how Glint looks. Every UI crate reads colors, fonts,
//! sizes and motion from [`Theme`] (a GPUI global) instead of hard-coding values.
//!
//! The values implement the shadcn/ui preset `b2BVC6P0i` chosen by the product owner:
//! style *nova*, base color *neutral* (achromatic grays), accent *emerald*, radius 10px,
//! font *JetBrains Mono* for the whole interface, Lucide icons. **All visuals come from
//! shadcn**; JetBrains Fleet only informs layout and user flows (islands placement, panels,
//! the unified popup). See `docs/DESIGN.md`.
//!
//! ```ignore
//! glint_theme::init(cx);                    // once, at startup (dark theme)
//! let t = glint_theme::theme(cx);           // anywhere you have &App / &Context
//! div().bg(t.surface.panel).text_color(t.text.primary)
//! ```

#![forbid(unsafe_code)]

use gpui_kit::{
    App, BoxShadow, FontFallbacks, Global, Hsla, Pixels, Rgba, SharedString, point, px, rgb, rgba,
};
use std::time::Duration;

pub mod palette;
pub mod platform;
pub mod shadcn;
pub mod style;
pub mod tokens;
pub mod vscode;

pub use platform::{Platform, is_platform_pinned, platform, set_platform};
pub use style::{Density, Style};
pub use tokens::ShadcnColors;

/// `0xRRGGBB` -> [`Hsla`].
pub fn hex(rgb_hex: u32) -> Hsla {
    rgb(rgb_hex).into()
}

/// `0xRRGGBBAA` -> [`Hsla`].
pub fn hexa(rgba_hex: u32) -> Hsla {
    rgba(rgba_hex).into()
}

/// Light or dark appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Dark,
    Light,
}

impl Appearance {
    /// The word a theme's name ends with: `Dark`, `Light`.
    pub fn word(self) -> &'static str {
        match self {
            Appearance::Dark => "Dark",
            Appearance::Light => "Light",
        }
    }
}

/// A shadcn/ui base color: the grays of every surface, border and text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BaseColor {
    /// Achromatic: the preset's own.
    #[default]
    Neutral,
    /// Warm.
    Stone,
    /// Cool, faintly blue.
    Zinc,
    /// Cool.
    Gray,
    /// Blue.
    Slate,
}

impl BaseColor {
    /// Every base color, in shadcn's order.
    pub const ALL: [BaseColor; 5] = [
        BaseColor::Neutral,
        BaseColor::Stone,
        BaseColor::Zinc,
        BaseColor::Gray,
        BaseColor::Slate,
    ];

    /// Its name: `Neutral`, `Stone` …
    pub fn name(self) -> &'static str {
        match self {
            BaseColor::Neutral => "Neutral",
            BaseColor::Stone => "Stone",
            BaseColor::Zinc => "Zinc",
            BaseColor::Gray => "Gray",
            BaseColor::Slate => "Slate",
        }
    }

    /// The base color named `name` (any case).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|base| base.name().eq_ignore_ascii_case(name.trim()))
    }

    /// Its shades, 50 … 950 ([`palette::SHADES`]).
    pub fn shades(self) -> &'static [u32; 11] {
        &palette::BASES[self as usize]
    }

    /// Its 500 shade: a swatch.
    pub fn swatch(self) -> Hsla {
        hex(self.shades()[5])
    }
}

/// A shadcn/ui theme color: the accent of buttons, the caret, the selection,
/// matches and focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AccentColor {
    Amber,
    Blue,
    Cyan,
    /// The preset's own.
    #[default]
    Emerald,
    Fuchsia,
    Green,
    Indigo,
    Lime,
    Orange,
    Pink,
    Purple,
    Red,
    Rose,
    Sky,
    Teal,
    Violet,
    Yellow,
}

impl AccentColor {
    /// Every accent, in alphabetical order (shadcn's).
    pub const ALL: [AccentColor; 17] = [
        AccentColor::Amber,
        AccentColor::Blue,
        AccentColor::Cyan,
        AccentColor::Emerald,
        AccentColor::Fuchsia,
        AccentColor::Green,
        AccentColor::Indigo,
        AccentColor::Lime,
        AccentColor::Orange,
        AccentColor::Pink,
        AccentColor::Purple,
        AccentColor::Red,
        AccentColor::Rose,
        AccentColor::Sky,
        AccentColor::Teal,
        AccentColor::Violet,
        AccentColor::Yellow,
    ];

    /// Its name: `Emerald`, `Blue` …
    pub fn name(self) -> &'static str {
        match self {
            AccentColor::Amber => "Amber",
            AccentColor::Blue => "Blue",
            AccentColor::Cyan => "Cyan",
            AccentColor::Emerald => "Emerald",
            AccentColor::Fuchsia => "Fuchsia",
            AccentColor::Green => "Green",
            AccentColor::Indigo => "Indigo",
            AccentColor::Lime => "Lime",
            AccentColor::Orange => "Orange",
            AccentColor::Pink => "Pink",
            AccentColor::Purple => "Purple",
            AccentColor::Red => "Red",
            AccentColor::Rose => "Rose",
            AccentColor::Sky => "Sky",
            AccentColor::Teal => "Teal",
            AccentColor::Violet => "Violet",
            AccentColor::Yellow => "Yellow",
        }
    }

    /// The accent named `name` (any case).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|accent| accent.name().eq_ignore_ascii_case(name.trim()))
    }

    /// Its shades, 50 … 950 ([`palette::SHADES`]).
    pub fn shades(self) -> &'static [u32; 11] {
        &palette::ACCENTS[self as usize]
    }

    /// The color it shows as in `appearance` (the theme's `accent.primary`).
    pub fn swatch(self, appearance: Appearance) -> Hsla {
        match appearance {
            Appearance::Dark => hex(self.shades()[5]),
            Appearance::Light => hex(self.shades()[6]),
        }
    }
}

/// The 0–255 channels of `color`.
fn channels(color: Hsla) -> [f32; 4] {
    let rgba = Rgba::from(color);
    [rgba.r * 255., rgba.g * 255., rgba.b * 255., rgba.a]
}

fn from_channels([r, g, b, a]: [f32; 4]) -> Hsla {
    Rgba {
        r: (r / 255.).clamp(0., 1.),
        g: (g / 255.).clamp(0., 1.),
        b: (b / 255.).clamp(0., 1.),
        a,
    }
    .into()
}

fn rgb_of(hex: u32) -> [f32; 3] {
    [
        ((hex >> 16) & 0xFF) as f32,
        ((hex >> 8) & 0xFF) as f32,
        (hex & 0xFF) as f32,
    ]
}

/// `color`, when it is one of the neutral grays the presets are drawn in, as
/// the same step of `base` (a gray between two shades lands between the same
/// two of `base`). Pure white and black, and the white and black overlays,
/// stay as they are, as in shadcn's base colors.
fn regray(color: Hsla, base: BaseColor) -> Hsla {
    let [r, g, b, a] = channels(color);
    if (r - g).abs() > 1.5 || (g - b).abs() > 1.5 {
        return color;
    }
    let value = (r + g + b) / 3.;
    let neutral = BaseColor::Neutral.shades().map(|hex| rgb_of(hex)[0]);
    let shades = base.shades().map(rgb_of);
    // Lightest first: 50 is 250, 950 is 10.
    for step in 0..neutral.len() - 1 {
        let (light, dark) = (neutral[step], neutral[step + 1]);
        if value <= light + 0.5 && value >= dark - 0.5 {
            let t = ((light - value) / (light - dark)).clamp(0., 1.);
            let [from, to] = [shades[step], shades[step + 1]];
            return from_channels([
                from[0] + (to[0] - from[0]) * t,
                from[1] + (to[1] - from[1]) * t,
                from[2] + (to[2] - from[2]) * t,
                a,
            ]);
        }
    }
    color
}

/// `color`, when it is a shade of the preset's emerald, as the same shade of
/// `accent` (its alpha kept).
fn reaccent(color: Hsla, accent: AccentColor) -> Hsla {
    let [r, g, b, a] = channels(color);
    let emerald = AccentColor::Emerald.shades();
    for (step, hex) in emerald.iter().enumerate() {
        let [er, eg, eb] = rgb_of(*hex);
        if (r - er).abs() <= 1.5 && (g - eg).abs() <= 1.5 && (b - eb).abs() <= 1.5 {
            let [nr, ng, nb] = rgb_of(accent.shades()[step]);
            return from_channels([nr, ng, nb, a]);
        }
    }
    color
}

/// Window canvas and surfaces, from the deepest layer to the highest.
#[derive(Clone, Debug)]
pub struct SurfaceColors {
    /// Window background behind the islands (title bar and info bar sit on it).
    pub canvas: Hsla,
    /// Islands: the rounded panels (explorer, terminal, outline...), styled as shadcn Cards.
    pub panel: Hsla,
    /// The editor surface inside an island.
    pub editor: Hsla,
    /// Popovers, the ⌘K popup, menus, completion, tooltips.
    pub elevated: Hsla,
    /// Hovered or selected rows inside an elevated surface.
    pub elevated_hover: Hsla,
    /// Generic hover overlay (blend over any surface).
    pub hover: Hsla,
    /// Generic pressed/active overlay.
    pub active: Hsla,
    /// Selected row / active tab background (shadcn `accent`).
    pub selected: Hsla,
    /// Selected row background when the list is not focused.
    pub selected_inactive: Hsla,
    /// Scrim behind modals.
    pub scrim: Hsla,
}

#[derive(Clone, Debug)]
pub struct BorderColors {
    /// Hairline border of islands and cards (shadcn `border`).
    pub subtle: Hsla,
    /// Inputs and separators that must be visible (shadcn `input`).
    pub strong: Hsla,
    /// 1px lit edge for elevated surfaces.
    pub highlight: Hsla,
    /// Focus ring (shadcn `ring` at 50%). Neutral, never emerald.
    pub focus: Hsla,
    /// Divider lines inside islands.
    pub divider: Hsla,
}

#[derive(Clone, Debug)]
pub struct TextColors {
    pub primary: Hsla,
    pub secondary: Hsla,
    /// shadcn `muted-foreground`.
    pub muted: Hsla,
    pub faint: Hsla,
    /// Text drawn on top of `accent.primary` (e.g. the logo square).
    pub on_accent: Hsla,
    /// Fuzzy-match highlight inside pickers and completion.
    pub matched: Hsla,
}

/// The emerald accent.
#[derive(Clone, Debug)]
pub struct AccentColors {
    /// Bright accent for indicators: caret, active tab underline, toggles, dots.
    pub primary: Hsla,
    /// A lighter companion of `primary` (hover states, keywords).
    pub secondary: Hsla,
    /// Translucent accent fill (chips, focused tab background, selected checkboxes).
    pub soft: Hsla,
    /// Soft glow color around focused inputs.
    pub glow: Hsla,
    /// Filled primary buttons (shadcn `primary`).
    pub fill: Hsla,
    /// Text on `fill` (shadcn `primary-foreground`).
    pub on_fill: Hsla,
}

#[derive(Clone, Debug)]
pub struct StatusColors {
    pub success: Hsla,
    pub warning: Hsla,
    pub error: Hsla,
    pub info: Hsla,
    pub hint: Hsla,
}

#[derive(Clone, Debug)]
pub struct GitColors {
    pub added: Hsla,
    pub modified: Hsla,
    pub deleted: Hsla,
    pub untracked: Hsla,
    pub ignored: Hsla,
    pub conflict: Hsla,
}

/// Editor-surface colors.
#[derive(Clone, Debug)]
pub struct EditorColors {
    pub background: Hsla,
    pub gutter: Hsla,
    pub line_number: Hsla,
    pub line_number_active: Hsla,
    pub current_line: Hsla,
    /// Caret color (top and bottom are equal in Nova: a flat emerald caret).
    pub caret_top: Hsla,
    pub caret_bottom: Hsla,
    pub selection: Hsla,
    pub selection_inactive: Hsla,
    /// Other occurrences of the word under the caret.
    pub word_highlight: Hsla,
    pub find_match: Hsla,
    pub find_match_active: Hsla,
    pub bracket_match: Hsla,
    /// Fill of tag names edited together (linked editing; VS Code's
    /// `editor.linkedEditingBackground`): the bracket box's hue, fainter than a selection.
    pub linked_editing: Hsla,
    pub indent_guide: Hsla,
    pub indent_guide_active: Hsla,
    pub whitespace: Hsla,
    /// Code-vision hints ("3 usages") and inlay hints.
    pub hint: Hsla,
    pub scrollbar_thumb: Hsla,
    pub scrollbar_thumb_hover: Hsla,
    /// Diff backgrounds (whole line / changed words).
    pub diff_added: Hsla,
    pub diff_added_word: Hsla,
    pub diff_deleted: Hsla,
    pub diff_deleted_word: Hsla,
}

/// Syntax palette. Each field corresponds to a highlight category produced by
/// `glint-syntax` (the editor maps categories to these fields).
#[derive(Clone, Debug)]
pub struct SyntaxColors {
    pub text: Hsla,
    pub comment: Hsla,
    pub doc_comment: Hsla,
    pub keyword: Hsla,
    pub control: Hsla,
    pub function: Hsla,
    pub method: Hsla,
    pub macro_: Hsla,
    pub r#type: Hsla,
    pub builtin_type: Hsla,
    pub constructor: Hsla,
    pub variable: Hsla,
    pub variable_builtin: Hsla,
    pub parameter: Hsla,
    pub property: Hsla,
    pub constant: Hsla,
    pub number: Hsla,
    pub boolean: Hsla,
    pub string: Hsla,
    pub string_escape: Hsla,
    pub string_special: Hsla,
    pub character: Hsla,
    pub operator: Hsla,
    pub punctuation: Hsla,
    pub punctuation_bracket: Hsla,
    pub attribute: Hsla,
    pub namespace: Hsla,
    pub label: Hsla,
    pub tag: Hsla,
    pub link: Hsla,
    pub emphasis: Hsla,
    pub title: Hsla,
}

/// Terminal palette (ANSI 16 + defaults).
#[derive(Clone, Debug)]
pub struct TerminalColors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub cursor: Hsla,
    pub selection: Hsla,
    /// Selection when the terminal (or the window) is not focused.
    pub selection_inactive: Hsla,
    /// ANSI colors 0-7.
    pub normal: [Hsla; 8],
    /// ANSI colors 8-15.
    pub bright: [Hsla; 8],
    pub dim_foreground: Hsla,
}

/// Font families and sizes.
///
/// The preset uses `font: jetbrains-mono` and `fontHeading: inherit`: by default the whole
/// interface — UI text, headings, code, terminal — is set in one monospace family, and `ui_family`
/// is `code_family`. A person may name another family for the interface (`glint.ui.fontFamily`), a
/// proportional one too: whatever needs its columns lined up (code, diffs, commands, paths in a
/// grid) names `code_family` itself.
#[derive(Clone, Debug)]
pub struct Typography {
    /// The families asked for the interface, best first; empty when it follows the code
    /// font. Resolve with [`Theme::resolve_fonts`].
    pub ui_family_candidates: Vec<SharedString>,
    /// Resolved UI font family: the first of `ui_family_candidates` installed on this
    /// machine, else `code_family`.
    pub ui_family: SharedString,
    /// Preferred code font families, best first. Resolve with [`Theme::resolve_fonts`].
    pub code_family_candidates: Vec<SharedString>,
    /// Resolved code font family (first candidate installed on this machine).
    pub code_family: SharedString,
    /// What draws the letters `ui_family` lacks (Cyrillic, for one), best first: the
    /// installed candidates after it, then the system's own interface font, as in CSS.
    /// As `code_fallbacks` when the interface follows the code font.
    pub ui_fallbacks: Vec<SharedString>,
    /// What draws the letters `code_family` lacks: the installed candidates after it.
    pub code_fallbacks: Vec<SharedString>,
    pub ui_size_xs: Pixels,
    pub ui_size_sm: Pixels,
    pub ui_size: Pixels,
    pub ui_size_lg: Pixels,
    pub ui_size_xl: Pixels,
    pub code_size: Pixels,
    /// Absolute line height of code lines.
    pub code_line_height: Pixels,
}

/// Spacing scale.
#[derive(Clone, Debug)]
pub struct Spacing {
    pub xxs: Pixels,
    pub xs: Pixels,
    pub sm: Pixels,
    pub md: Pixels,
    pub lg: Pixels,
    pub xl: Pixels,
    pub xxl: Pixels,
    /// Gap between islands and around the window edge.
    pub panel_gap: Pixels,
}

/// Corner radii. The [`Style`] derives them from `base` (shadcn's `--radius`);
/// Nova's scale is sm = base − 4, md = base − 2, lg = base, xl = base + 4.
#[derive(Clone, Debug)]
pub struct Radii {
    /// shadcn's `--radius`: what the others follow (10px; a shadcn file may
    /// set its own).
    pub base: Pixels,
    /// Tiny controls inside others: a tab's ×, a thumbnail, a symbol badge.
    pub xs: Pixels,
    /// Tree rows, key chips, small chips.
    pub sm: Pixels,
    /// Buttons, tab pills, list rows.
    pub md: Pixels,
    /// Popovers, menus, dialogs; GPUI Kit's buttons and inputs.
    pub lg: Pixels,
    /// The command palette; GPUI Kit's large containers.
    pub xl: Pixels,
    /// Islands.
    pub panel: Pixels,
    pub full: Pixels,
}

/// Fixed chrome dimensions (Fleet-style islands layout).
#[derive(Clone, Debug)]
pub struct Metrics {
    pub titlebar_height: Pixels,
    /// Where the macOS traffic lights sit inside our custom title bar.
    pub traffic_light_x: Pixels,
    pub traffic_light_y: Pixels,
    /// The bottom info bar (path, cursor position, encoding, language).
    pub statusbar_height: Pixels,
    /// Header row of every island (holds its tabs and the "+" button).
    pub island_header_height: Pixels,
    /// Height of a tab pill inside an island header.
    pub tab_height: Pixels,
    pub row_height: Pixels,
    /// An icon button in a tool's header, a toolbar or a row (`IconButton`'s
    /// usual size): a tab pill's height less 2px, so it sits in a row too.
    pub icon_button: Pixels,
    /// A small icon button inside a field or a card: a row's height less 4px.
    pub icon_button_sm: Pixels,
    pub sidebar_width: Pixels,
    pub sidebar_min_width: Pixels,
    pub right_panel_width: Pixels,
    pub terminal_height: Pixels,
    /// Width of the ⌘K popup.
    pub palette_width: Pixels,
    pub scrollbar_width: Pixels,
}

/// Motion tokens. Keep motion quick: Glint should feel instant, never sluggish.
#[derive(Clone, Debug)]
pub struct Motion {
    /// Global switch. Headless screenshot tools set this to `false` so captured frames
    /// show final states instead of the first frame of an enter animation. Every
    /// animation must check it (and the OS reduce-motion setting where available).
    pub animations: bool,
    /// Hover fades, small state changes.
    pub fast: Duration,
    /// Panels, popup enter, tab indicator slide.
    pub base: Duration,
    /// Larger transitions (welcome screen).
    pub slow: Duration,
    /// Caret glide between positions.
    pub caret_glide: Duration,
    /// Smooth scroll for discrete wheel/keyboard jumps.
    pub smooth_scroll: Duration,
    /// Full caret blink period (fade out + fade in).
    pub caret_blink_period: Duration,
    /// Caret stays solid for this long after any input before blinking resumes.
    pub caret_blink_delay: Duration,
}

#[derive(Clone, Debug)]
pub struct Shadows {
    /// Popups, menus and the ⌘P window: shadcn's `shadow-md`.
    pub popover: Vec<BoxShadow>,
    pub panel: Vec<BoxShadow>,
    pub glow: Vec<BoxShadow>,
}

/// The complete theme. Install it with [`init`]; read it with [`theme`].
#[derive(Clone, Debug)]
pub struct Theme {
    pub name: SharedString,
    pub appearance: Appearance,
    pub surface: SurfaceColors,
    pub border: BorderColors,
    pub text: TextColors,
    pub accent: AccentColors,
    pub status: StatusColors,
    pub git: GitColors,
    pub editor: EditorColors,
    pub syntax: SyntaxColors,
    pub terminal: TerminalColors,
    pub font: Typography,
    pub space: Spacing,
    pub radius: Radii,
    pub metrics: Metrics,
    pub motion: Motion,
    pub shadow: Shadows,
    /// The shadcn style its corners, density and elevation follow.
    pub style: Style,
    /// shadcn's own colors by their own names. For `glint-kit` alone: the rest of Glint
    /// reads the fields above.
    pub shadcn: ShadcnColors,
}

impl Global for Theme {}

/// Installs the default (dark) theme as a global and resolves fonts.
pub fn init(cx: &mut App) {
    let mut theme = Theme::dark();
    theme.resolve_fonts(cx);
    cx.set_global(theme);
}

/// The active theme.
pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

/// Replaces the active theme (resolving fonts) and refreshes all windows.
pub fn set_theme(mut theme: Theme, cx: &mut App) {
    theme.resolve_fonts(cx);
    cx.set_global(theme);
    cx.refresh_windows();
}

/// Switches between the built-in dark and light themes.
pub fn toggle_appearance(cx: &mut App) {
    let next = match theme(cx).appearance {
        Appearance::Dark => Theme::light(),
        Appearance::Light => Theme::dark(),
    };
    set_theme(next, cx);
}

/// A monospace family the system itself ships (Menlo, Consolas, DejaVu Sans Mono):
/// what text falls back to when JetBrains Mono cannot be loaded, and for the glyphs
/// it lacks. This is about the machine, not about conventions, so it is the build's
/// own platform even when another one is pinned.
pub fn system_mono_family() -> &'static str {
    match Platform::native() {
        Platform::Mac => "Menlo",
        Platform::Windows => "Consolas",
        Platform::Linux => "DejaVu Sans Mono",
    }
}

fn shared_typography() -> Typography {
    let fallback: SharedString = system_mono_family().into();
    Typography {
        ui_family_candidates: Vec::new(),
        ui_family: fallback.clone(),
        code_family_candidates: vec!["JetBrains Mono".into(), fallback.clone()],
        code_family: fallback,
        ui_fallbacks: Vec::new(),
        code_fallbacks: Vec::new(),
        ui_size_xs: px(10.5),
        ui_size_sm: px(11.),
        ui_size: px(12.),
        ui_size_lg: px(14.),
        ui_size_xl: px(24.),
        code_size: px(13.),
        code_line_height: px(22.),
    }
}

fn shared_spacing() -> Spacing {
    Spacing {
        xxs: px(2.),
        xs: px(4.),
        sm: px(6.),
        md: px(8.),
        lg: px(12.),
        xl: px(16.),
        xxl: px(24.),
        panel_gap: px(8.),
    }
}

fn shared_radii() -> Radii {
    Radii {
        base: px(10.),
        xs: px(4.),
        sm: px(6.),
        md: px(8.),
        lg: px(10.),
        xl: px(14.),
        panel: px(14.),
        full: px(9999.),
    }
}

fn shared_metrics() -> Metrics {
    Metrics {
        titlebar_height: px(38.),
        traffic_light_x: px(14.),
        traffic_light_y: px(13.),
        statusbar_height: px(28.),
        island_header_height: px(36.),
        tab_height: px(26.),
        row_height: px(24.),
        icon_button: px(24.),
        icon_button_sm: px(20.),
        sidebar_width: px(300.),
        sidebar_min_width: px(200.),
        right_panel_width: px(340.),
        terminal_height: px(260.),
        palette_width: px(720.),
        scrollbar_width: px(12.),
    }
}

fn shared_motion() -> Motion {
    Motion {
        animations: true,
        fast: Duration::from_millis(80),
        base: Duration::from_millis(100),
        slow: Duration::from_millis(160),
        caret_glide: Duration::from_millis(60),
        smooth_scroll: Duration::from_millis(130),
        caret_blink_period: Duration::from_millis(1100),
        caret_blink_delay: Duration::from_millis(550),
    }
}

fn shadow(x: f32, y: f32, blur: f32, spread: f32, color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(x), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// Tailwind's `shadow-md`. Its blurs are halved: CSS counts twice the deviation GPUI takes.
fn shadow_md() -> Vec<BoxShadow> {
    vec![
        shadow(0., 4., 3., -1., hexa(0x0000001A)),
        shadow(0., 2., 2., -2., hexa(0x0000001A)),
    ]
}

impl Theme {
    /// The shadcn/ui Nova preset in `appearance`, drawn in `base`'s grays with
    /// `accent`: "Nova Blue Dark" on Zinc, say. Neutral with Emerald is
    /// [`Theme::dark`] and [`Theme::light`] as they are. The accent colors the
    /// accent itself, the caret, the selection, matches and the focus glow;
    /// what the colors mean (added, changed, deleted, the syntax and terminal
    /// palettes) stays as it is.
    pub fn nova(appearance: Appearance, base: BaseColor, accent: AccentColor) -> Self {
        let mut theme = match appearance {
            Appearance::Dark => Self::dark(),
            Appearance::Light => Self::light(),
        };
        theme.name = Self::nova_name(appearance, accent).into();
        if base != BaseColor::Neutral {
            theme.map_colors(|color| regray(color, base));
        }
        if accent != AccentColor::Emerald {
            let swap = |color: &mut Hsla| *color = reaccent(*color, accent);
            swap(&mut theme.text.on_accent);
            swap(&mut theme.text.matched);
            let a = &mut theme.accent;
            for color in [
                &mut a.primary,
                &mut a.secondary,
                &mut a.soft,
                &mut a.glow,
                &mut a.fill,
                &mut a.on_fill,
            ] {
                swap(color);
            }
            let e = &mut theme.editor;
            for color in [
                &mut e.caret_top,
                &mut e.caret_bottom,
                &mut e.selection,
                &mut e.selection_inactive,
                &mut e.bracket_match,
                &mut e.linked_editing,
            ] {
                swap(color);
            }
            swap(&mut theme.terminal.cursor);
            swap(&mut theme.terminal.selection);
            for glow in &mut theme.shadow.glow {
                swap(&mut glow.color);
            }
            for color in theme.shadcn.accents_mut() {
                swap(color);
            }
        }
        theme
    }

    /// A Nova theme's name: `Nova Emerald Dark`.
    pub fn nova_name(appearance: Appearance, accent: AccentColor) -> String {
        format!("Nova {} {}", accent.name(), appearance.word())
    }

    /// The Nova theme `name` names (`Nova Blue Dark`, any case), on `base`.
    pub fn nova_named(name: &str, base: BaseColor) -> Option<Self> {
        let mut words = name.split_whitespace();
        let (Some(nova), Some(accent), Some(look), None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return None;
        };
        if !nova.eq_ignore_ascii_case("nova") {
            return None;
        }
        let accent = AccentColor::from_name(accent)?;
        let appearance = if look.eq_ignore_ascii_case("dark") {
            Appearance::Dark
        } else if look.eq_ignore_ascii_case("light") {
            Appearance::Light
        } else {
            return None;
        };
        Some(Self::nova(appearance, base, accent))
    }

    /// Applies `f` to every color of the theme.
    pub fn map_colors(&mut self, f: impl Fn(Hsla) -> Hsla) {
        let s = &mut self.surface;
        let b = &mut self.border;
        let t = &mut self.text;
        let a = &mut self.accent;
        let st = &mut self.status;
        let g = &mut self.git;
        let e = &mut self.editor;
        let y = &mut self.syntax;
        let term = &mut self.terminal;
        let colors: Vec<&mut Hsla> = vec![
            &mut s.canvas,
            &mut s.panel,
            &mut s.editor,
            &mut s.elevated,
            &mut s.elevated_hover,
            &mut s.hover,
            &mut s.active,
            &mut s.selected,
            &mut s.selected_inactive,
            &mut s.scrim,
            &mut b.subtle,
            &mut b.strong,
            &mut b.highlight,
            &mut b.focus,
            &mut b.divider,
            &mut t.primary,
            &mut t.secondary,
            &mut t.muted,
            &mut t.faint,
            &mut t.on_accent,
            &mut t.matched,
            &mut a.primary,
            &mut a.secondary,
            &mut a.soft,
            &mut a.glow,
            &mut a.fill,
            &mut a.on_fill,
            &mut st.success,
            &mut st.warning,
            &mut st.error,
            &mut st.info,
            &mut st.hint,
            &mut g.added,
            &mut g.modified,
            &mut g.deleted,
            &mut g.untracked,
            &mut g.ignored,
            &mut g.conflict,
            &mut e.background,
            &mut e.gutter,
            &mut e.line_number,
            &mut e.line_number_active,
            &mut e.current_line,
            &mut e.caret_top,
            &mut e.caret_bottom,
            &mut e.selection,
            &mut e.selection_inactive,
            &mut e.word_highlight,
            &mut e.find_match,
            &mut e.find_match_active,
            &mut e.bracket_match,
            &mut e.linked_editing,
            &mut e.indent_guide,
            &mut e.indent_guide_active,
            &mut e.whitespace,
            &mut e.hint,
            &mut e.scrollbar_thumb,
            &mut e.scrollbar_thumb_hover,
            &mut e.diff_added,
            &mut e.diff_added_word,
            &mut e.diff_deleted,
            &mut e.diff_deleted_word,
            &mut y.text,
            &mut y.comment,
            &mut y.doc_comment,
            &mut y.keyword,
            &mut y.control,
            &mut y.function,
            &mut y.method,
            &mut y.macro_,
            &mut y.r#type,
            &mut y.builtin_type,
            &mut y.constructor,
            &mut y.variable,
            &mut y.variable_builtin,
            &mut y.parameter,
            &mut y.property,
            &mut y.constant,
            &mut y.number,
            &mut y.boolean,
            &mut y.string,
            &mut y.string_escape,
            &mut y.string_special,
            &mut y.character,
            &mut y.operator,
            &mut y.punctuation,
            &mut y.punctuation_bracket,
            &mut y.attribute,
            &mut y.namespace,
            &mut y.label,
            &mut y.tag,
            &mut y.link,
            &mut y.emphasis,
            &mut y.title,
            &mut term.background,
            &mut term.foreground,
            &mut term.cursor,
            &mut term.selection,
            &mut term.selection_inactive,
            &mut term.dim_foreground,
        ];
        for color in colors {
            *color = f(*color);
        }
        for color in self
            .terminal
            .normal
            .iter_mut()
            .chain(self.terminal.bright.iter_mut())
        {
            *color = f(*color);
        }
        for shadow in self
            .shadow
            .popover
            .iter_mut()
            .chain(self.shadow.panel.iter_mut())
            .chain(self.shadow.glow.iter_mut())
        {
            shadow.color = f(shadow.color);
        }
        for color in self.shadcn.all_mut() {
            *color = f(*color);
        }
    }

    /// "Nova Emerald Dark": neutral #0A0A0A canvas, #171717 islands, emerald accent.
    pub fn dark() -> Self {
        Self {
            name: "Nova Emerald Dark".into(),
            appearance: Appearance::Dark,
            surface: SurfaceColors {
                canvas: hex(0x0A0A0A),
                panel: hex(0x171717),
                editor: hex(0x171717),
                elevated: hex(0x171717),
                elevated_hover: hex(0x262626),
                hover: hexa(0xFFFFFF0F),
                active: hexa(0xFFFFFF1A),
                selected: hex(0x262626),
                selected_inactive: hexa(0xFFFFFF0D),
                scrim: hexa(0x0000008C),
            },
            border: BorderColors {
                subtle: hexa(0xFFFFFF1A),
                strong: hexa(0xFFFFFF26),
                highlight: hexa(0xFFFFFF0F),
                focus: hexa(0x73737380),
                divider: hexa(0xFFFFFF0F),
            },
            text: TextColors {
                primary: hex(0xFAFAFA),
                secondary: hex(0xD4D4D4),
                muted: hex(0xA1A1A1),
                faint: hex(0x737373),
                on_accent: hex(0x002C22),
                matched: hex(0x00BC7D),
            },
            accent: AccentColors {
                primary: hex(0x00BC7D),
                secondary: hex(0x5EE9B5),
                soft: hexa(0x00BC7D24),
                glow: hexa(0x00BC7D33),
                fill: hex(0x006045),
                on_fill: hex(0xECFDF5),
            },
            status: StatusColors {
                success: hex(0x00BC7D),
                warning: hex(0xFBBF24),
                error: hex(0xFF6467),
                info: hex(0x7DD3FC),
                hint: hex(0xA1A1A1),
            },
            git: GitColors {
                added: hex(0x00BC7D),
                modified: hex(0xFBBF24),
                deleted: hex(0xFF6467),
                untracked: hex(0x5EE9B5),
                ignored: hex(0x525252),
                conflict: hex(0xFB923C),
            },
            editor: EditorColors {
                background: hex(0x171717),
                gutter: hex(0x171717),
                line_number: hex(0x525252),
                line_number_active: hex(0xFAFAFA),
                current_line: hexa(0xFFFFFF0A),
                caret_top: hex(0x00BC7D),
                caret_bottom: hex(0x00BC7D),
                selection: hexa(0x00BC7D38),
                selection_inactive: hexa(0xFFFFFF1A),
                word_highlight: hexa(0xFFFFFF14),
                find_match: hexa(0xFBBF244D),
                find_match_active: hexa(0xFBBF2499),
                bracket_match: hexa(0x00BC7D8C),
                linked_editing: hexa(0x00BC7D1F),
                indent_guide: hexa(0xFFFFFF0F),
                indent_guide_active: hexa(0xFFFFFF24),
                whitespace: hex(0x3F3F3F),
                hint: hex(0x737373),
                scrollbar_thumb: hexa(0xFFFFFF1A),
                scrollbar_thumb_hover: hexa(0xFFFFFF33),
                diff_added: hexa(0x00BC7D1A),
                diff_added_word: hexa(0x00BC7D4D),
                diff_deleted: hexa(0xFF64671A),
                diff_deleted_word: hexa(0xFF64674D),
            },
            syntax: SyntaxColors {
                text: hex(0xE5E5E5),
                comment: hex(0x737373),
                doc_comment: hex(0x8A8A8A),
                keyword: hex(0x5EE9B5),
                control: hex(0x5EE9B5),
                function: hex(0x7DD3FC),
                method: hex(0x7DD3FC),
                macro_: hex(0xF9A8D4),
                r#type: hex(0xC4B5FD),
                builtin_type: hex(0xC4B5FD),
                constructor: hex(0xC4B5FD),
                variable: hex(0xE5E5E5),
                variable_builtin: hex(0xFDA4AF),
                parameter: hex(0xFED7AA),
                // blue-200: fields and JSON keys read as data, apart from text.
                property: hex(0xBFDBFE),
                constant: hex(0xFDA4AF),
                number: hex(0xFDBA74),
                boolean: hex(0xFDA4AF),
                string: hex(0xFDE68A),
                string_escape: hex(0xFDBA74),
                string_special: hex(0xFDBA74),
                character: hex(0xFDE68A),
                operator: hex(0xA3A3A3),
                punctuation: hex(0xA3A3A3),
                punctuation_bracket: hex(0xA3A3A3),
                attribute: hex(0xF9A8D4),
                namespace: hex(0xD4D4D4),
                label: hex(0xFDBA74),
                tag: hex(0xFDA4AF),
                link: hex(0x7DD3FC),
                emphasis: hex(0xFAFAFA),
                title: hex(0x5EE9B5),
            },
            terminal: TerminalColors {
                background: hex(0x171717),
                foreground: hex(0xE5E5E5),
                cursor: hex(0x00BC7D),
                selection: hexa(0x00BC7D3D),
                selection_inactive: hexa(0xFFFFFF1A),
                normal: [
                    hex(0x404040),
                    hex(0xFF6467),
                    hex(0x00BC7D),
                    hex(0xFBBF24),
                    hex(0x7DD3FC),
                    hex(0xC4B5FD),
                    hex(0x5EE9B5),
                    hex(0xD4D4D4),
                ],
                bright: [
                    hex(0x525252),
                    hex(0xFF8A8C),
                    hex(0x5EE9B5),
                    hex(0xFDE68A),
                    hex(0xBAE6FD),
                    hex(0xDDD6FE),
                    hex(0x99F6E4),
                    hex(0xFAFAFA),
                ],
                dim_foreground: hex(0xA1A1A1),
            },
            font: shared_typography(),
            space: shared_spacing(),
            radius: shared_radii(),
            metrics: shared_metrics(),
            motion: shared_motion(),
            shadow: Shadows {
                popover: shadow_md(),
                panel: vec![],
                glow: vec![shadow(0., 0., 0., 3., hexa(0x00BC7D1F))],
            },
            style: Style::Nova,
            shadcn: ShadcnColors::dark(),
        }
    }

    /// "Nova Emerald Light": #F5F5F5 canvas, white islands, deeper emerald accent.
    pub fn light() -> Self {
        Self {
            name: "Nova Emerald Light".into(),
            appearance: Appearance::Light,
            surface: SurfaceColors {
                canvas: hex(0xF5F5F5),
                panel: hex(0xFFFFFF),
                editor: hex(0xFFFFFF),
                elevated: hex(0xFFFFFF),
                elevated_hover: hex(0xF5F5F5),
                hover: hexa(0x0000000A),
                active: hexa(0x00000012),
                selected: hex(0xF0F0F0),
                selected_inactive: hexa(0x0000000A),
                scrim: hexa(0x00000033),
            },
            border: BorderColors {
                subtle: hex(0xE5E5E5),
                strong: hex(0xD4D4D4),
                highlight: hex(0xFFFFFF),
                focus: hexa(0xA1A1A180),
                divider: hexa(0x0000000F),
            },
            text: TextColors {
                primary: hex(0x0A0A0A),
                secondary: hex(0x404040),
                muted: hex(0x737373),
                faint: hex(0xA3A3A3),
                on_accent: hex(0xECFDF5),
                matched: hex(0x007A55),
            },
            accent: AccentColors {
                primary: hex(0x009966),
                secondary: hex(0x007A55),
                soft: hexa(0x0099661A),
                glow: hexa(0x00996626),
                fill: hex(0x007A55),
                on_fill: hex(0xECFDF5),
            },
            status: StatusColors {
                success: hex(0x009966),
                warning: hex(0xD97706),
                error: hex(0xE7000B),
                info: hex(0x0369A1),
                hint: hex(0x737373),
            },
            git: GitColors {
                added: hex(0x009966),
                modified: hex(0xD97706),
                deleted: hex(0xE7000B),
                untracked: hex(0x007A55),
                ignored: hex(0xA3A3A3),
                conflict: hex(0xEA580C),
            },
            editor: EditorColors {
                background: hex(0xFFFFFF),
                gutter: hex(0xFFFFFF),
                line_number: hex(0xA3A3A3),
                line_number_active: hex(0x0A0A0A),
                current_line: hexa(0x00000009),
                caret_top: hex(0x007A55),
                caret_bottom: hex(0x007A55),
                selection: hexa(0x0099662E),
                selection_inactive: hexa(0x00996617),
                word_highlight: hexa(0x0000000F),
                find_match: hexa(0xD9770633),
                find_match_active: hexa(0xD9770673),
                bracket_match: hexa(0x0099668C),
                linked_editing: hexa(0x0099661A),
                indent_guide: hexa(0x0000000F),
                indent_guide_active: hexa(0x00000024),
                whitespace: hex(0xD4D4D4),
                hint: hex(0xA3A3A3),
                scrollbar_thumb: hexa(0x0000001F),
                scrollbar_thumb_hover: hexa(0x00000038),
                diff_added: hexa(0x00996614),
                diff_added_word: hexa(0x00996640),
                diff_deleted: hexa(0xE7000B12),
                diff_deleted_word: hexa(0xE7000B38),
            },
            syntax: SyntaxColors {
                text: hex(0x171717),
                comment: hex(0xA3A3A3),
                doc_comment: hex(0x8A8A8A),
                keyword: hex(0x007A55),
                control: hex(0x007A55),
                function: hex(0x0369A1),
                method: hex(0x0369A1),
                macro_: hex(0xBE185D),
                r#type: hex(0x6D28D9),
                builtin_type: hex(0x6D28D9),
                constructor: hex(0x6D28D9),
                variable: hex(0x171717),
                variable_builtin: hex(0xBE123C),
                parameter: hex(0x9A3412),
                property: hex(0x1E40AF),
                constant: hex(0xBE123C),
                number: hex(0xC2410C),
                boolean: hex(0xBE123C),
                string: hex(0xB45309),
                string_escape: hex(0xC2410C),
                string_special: hex(0xC2410C),
                character: hex(0xB45309),
                operator: hex(0x737373),
                punctuation: hex(0x737373),
                punctuation_bracket: hex(0x525252),
                attribute: hex(0xBE185D),
                namespace: hex(0x404040),
                label: hex(0xC2410C),
                tag: hex(0xBE123C),
                link: hex(0x0369A1),
                emphasis: hex(0x0A0A0A),
                title: hex(0x007A55),
            },
            terminal: TerminalColors {
                background: hex(0xFFFFFF),
                foreground: hex(0x171717),
                cursor: hex(0x007A55),
                selection: hexa(0x0099662E),
                selection_inactive: hexa(0x00000014),
                normal: [
                    hex(0x171717),
                    hex(0xE7000B),
                    hex(0x009966),
                    hex(0xB45309),
                    hex(0x0369A1),
                    hex(0x6D28D9),
                    hex(0x0E7490),
                    hex(0x525252),
                ],
                bright: [
                    hex(0x737373),
                    hex(0xF87171),
                    hex(0x00BC7D),
                    hex(0xD97706),
                    hex(0x0284C7),
                    hex(0x7C3AED),
                    hex(0x0891B2),
                    hex(0xA3A3A3),
                ],
                dim_foreground: hex(0x737373),
            },
            font: shared_typography(),
            space: shared_spacing(),
            radius: shared_radii(),
            metrics: shared_metrics(),
            motion: shared_motion(),
            shadow: Shadows {
                popover: shadow_md(),
                panel: vec![shadow(0., 1., 2., 0., hexa(0x0000000D))],
                glow: vec![shadow(0., 0., 0., 3., hexa(0x0099661A))],
            },
            style: Style::Nova,
            shadcn: ShadcnColors::light(),
        }
    }

    /// Picks the first installed family of `code_family_candidates` for code, and of
    /// `ui_family_candidates` for the interface, which follows the code font when none of
    /// them is installed or none is asked for (see [`Typography`]).
    ///
    /// Each candidate is loaded directly (`resolve_font`) and kept when the text system
    /// returns that very family (it falls back to a default font otherwise), which costs
    /// a font lookup per candidate instead of enumerating every installed font
    /// (`all_font_names`, ~60 ms at startup).
    pub fn resolve_fonts(&mut self, cx: &App) {
        let text = cx.text_system();
        self.font.pick_families(|candidate| {
            // GPUI maps this name to the system's own font, whatever it is called.
            if candidate == SYSTEM_UI_FAMILY {
                return true;
            }
            let id = text.resolve_font(&gpui_kit::font(candidate.clone()));
            text.get_font_for_id(id)
                .is_some_and(|font| same_family(&font.family, candidate))
        });
        let font = &self.font;
        text.set_family_fallbacks(
            [
                (&font.ui_family, &font.ui_fallbacks),
                (&font.code_family, &font.code_fallbacks),
            ]
            .map(|(family, rest)| {
                let names = rest.iter().map(|name| fallback_name(name).to_owned());
                (family.clone(), FontFallbacks::from_fonts(names.collect()))
            }),
        );
    }
}

/// GPUI's name for the font the system draws its own interface in: San Francisco on
/// macOS, Segoe UI on Windows. On Linux GPUI asks no desktop and takes a font of its own
/// choice, so ask for [`system_ui_families`] instead.
const SYSTEM_UI_FAMILY: &str = ".SystemUIFont";

/// The families that stand for `system-ui`, best first: the system's own interface font,
/// and on Linux the ones its desktops come with (GNOME, Ubuntu, KDE), then a common one.
pub fn system_ui_families() -> &'static [&'static str] {
    const OWN: &[&str] = &[SYSTEM_UI_FAMILY];
    const DESKTOPS: &[&str] = &[
        "Adwaita Sans",
        "Cantarell",
        "Ubuntu Sans",
        "Ubuntu",
        "Noto Sans",
        "DejaVu Sans",
    ];
    Platform::native().pick3(OWN, OWN, DESKTOPS)
}

/// The name `family` has in a list of fallbacks. GPUI hands that list to the system as it
/// is, without putting the real name in place of [`SYSTEM_UI_FAMILY`].
fn fallback_name(family: &str) -> &str {
    if family == SYSTEM_UI_FAMILY {
        Platform::native().pick3(".AppleSystemUIFont", "Segoe UI", family)
    } else {
        family
    }
}

/// Whether `loaded`, the name the text system has a font under, is the family `asked`.
/// macOS and Windows ignore the case of a family's name (Linux does not), and GPUI keeps
/// two families under names of its own as well, so one loaded font may come back under
/// another name than it was asked by.
fn same_family(loaded: &str, asked: &str) -> bool {
    gpui_kit::font_name_with_fallbacks(loaded, loaded)
        .eq_ignore_ascii_case(gpui_kit::font_name_with_fallbacks(asked, asked))
}

impl Typography {
    /// The fallbacks code in `family` names itself: none in the code font, which has its own
    /// ([`Theme::resolve_fonts`]), and the system's monospace font in any other.
    pub fn fallbacks_of_code(&self, family: &SharedString) -> Option<FontFallbacks> {
        (*family != self.code_family)
            .then(|| FontFallbacks::from_fonts(vec![system_mono_family().to_owned()]))
    }

    /// Sets both families and what stands in for them from their candidates, `installed`
    /// saying which this machine has.
    fn pick_families(&mut self, installed: impl Fn(&SharedString) -> bool) {
        let split = |candidates: &[SharedString]| {
            let mut found = Vec::new();
            for family in candidates {
                if !found.contains(family) && installed(family) {
                    found.push(family.clone());
                }
            }
            let mut found = found.into_iter();
            (found.next(), found.collect::<Vec<_>>())
        };
        let (code, code_fallbacks) = split(&self.code_family_candidates);
        if let Some(code) = code {
            self.code_family = code;
        }
        self.code_fallbacks = code_fallbacks;
        let mut asked = self.ui_family_candidates.clone();
        if !asked.is_empty() {
            asked.extend(system_ui_families().iter().map(|&family| family.into()));
        }
        // The system's own font is no answer to a name that is not installed: only what
        // was asked for counts there.
        let first = self.ui_family_candidates.iter().find(|c| installed(c));
        (self.ui_family, self.ui_fallbacks) = match first {
            Some(first) if *first != self.code_family => {
                let (_, rest) = split(&asked);
                (first.clone(), rest)
            }
            _ => (self.code_family.clone(), self.code_fallbacks.clone()),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::num::saturate;

    #[test]
    fn each_font_is_the_first_installed_and_the_interface_follows_code() {
        let system = *system_ui_families().last().expect("one");
        let machine = ["Mono A", "Mono B", "Sans A", "Sans B", system];
        type Names<'a> = &'a [&'static str];
        // What is asked for the interface and for code; what each gets, and what stands in
        // for the letters it lacks.
        type Row<'a> = (
            Names<'a>,
            Names<'a>,
            (&'a str, Names<'a>),
            (&'a str, Names<'a>),
        );
        let rows: [Row; 7] = [
            // Without a font of its own the interface has the code's.
            (&[], &["Mono A"], ("Mono A", &[]), ("Mono A", &[])),
            (
                &["Sans A"],
                &["Mono B"],
                ("Sans A", &[system]),
                ("Mono B", &[]),
            ),
            (
                &["Sans B", "Gone", "Sans A", system],
                &["Mono B", "Gone", "Mono A"],
                ("Sans B", &["Sans A", system]),
                ("Mono B", &["Mono A"]),
            ),
            // One that is missing gives way to the next, and to the code font at last.
            (
                &["Gone", "Sans B"],
                &["Gone", "Mono A"],
                ("Sans B", &[system]),
                ("Mono A", &[]),
            ),
            (
                &["Gone"],
                &["Gone", "Mono A", "Mono B"],
                ("Mono A", &["Mono B"]),
                ("Mono A", &["Mono B"]),
            ),
            // One font for both has one list of stand-ins, the code's.
            (
                &["Mono A", "Sans A"],
                &["Mono A", "Mono B"],
                ("Mono A", &["Mono B"]),
                ("Mono A", &["Mono B"]),
            ),
            (&[system], &["Mono A"], (system, &[]), ("Mono A", &[])),
        ];
        for (ui, code, ui_picked, code_picked) in rows {
            let mut font = shared_typography();
            let names = |list: Names| list.iter().map(|&name| name.into()).collect();
            font.ui_family_candidates = names(ui);
            font.code_family_candidates = names(code);
            font.pick_families(|family| machine.contains(&family.as_ref()));
            let what = format!("{ui:?} and {code:?}");
            assert_eq!(font.ui_family, ui_picked.0, "{what}");
            assert_eq!(font.ui_fallbacks, ui_picked.1, "{what}");
            assert_eq!(font.code_family, code_picked.0, "{what}");
            assert_eq!(font.code_fallbacks, code_picked.1, "{what}");
        }
    }

    /// macOS knows its own font by this name alone in a list of fallbacks: GPUI's name for it
    /// is passed over there, and Russian letters came out in Helvetica.
    #[test]
    fn the_system_font_has_its_real_name_among_fallbacks() {
        let own = Platform::native().pick3(".AppleSystemUIFont", "Segoe UI", SYSTEM_UI_FAMILY);
        assert_eq!(fallback_name(SYSTEM_UI_FAMILY), own);
        assert_eq!(fallback_name("Inter"), "Inter");
    }

    #[test]
    fn a_loaded_font_is_known_by_any_of_its_names() {
        assert!(same_family("Fira Code", "fira code"));
        assert!(same_family(".ZedSans", "IBM Plex Sans"));
        assert!(!same_family("Helvetica", "Fira Code"));
    }

    /// Every color of `theme`, in [`Theme::map_colors`] order.
    fn colors(theme: &Theme) -> Vec<[u8; 4]> {
        let seen = std::cell::RefCell::new(Vec::new());
        let mut copy = theme.clone();
        copy.map_colors(|color| {
            let [r, g, b, a] = channels(color);
            seen.borrow_mut().push([
                saturate::<u8>(r.round()),
                saturate::<u8>(g.round()),
                saturate::<u8>(b.round()),
                saturate::<u8>((a * 255.).round()),
            ]);
            color
        });
        seen.into_inner()
    }

    fn rgb(color: Hsla) -> u32 {
        let [r, g, b, _] = channels(color);
        (saturate::<u32>(r.round()) << 16)
            | (saturate::<u32>(g.round()) << 8)
            | saturate::<u32>(b.round())
    }

    #[test]
    fn a_base_color_tints_every_gray() {
        let zinc = BaseColor::Zinc.shades();
        let dark = Theme::nova(Appearance::Dark, BaseColor::Zinc, AccentColor::Emerald);
        assert_eq!(rgb(dark.surface.canvas), zinc[10], "950");
        assert_eq!(rgb(dark.surface.panel), zinc[9], "900");
        assert_eq!(rgb(dark.text.primary), zinc[0], "50");
        assert_eq!(rgb(dark.text.faint), zinc[5], "500");
        assert_eq!(
            rgb(dark.surface.elevated),
            zinc[9],
            "popups, as the islands"
        );
        assert_eq!(rgb(dark.shadcn.popover), zinc[9], "shadcn's popover");
        // Between 900 and 800, as #1C1C1C is between #171717 and #262626.
        let between = rgb(regray(hex(0x1C1C1C), BaseColor::Zinc));
        assert!(between != zinc[9] && between != zinc[8], "{between:06X}");
        // Overlays stay white and black; colors stay theirs.
        assert_eq!(colors(&dark)[5], colors(&Theme::dark())[5], "hover overlay");
        assert_eq!(dark.accent.primary, Theme::dark().accent.primary);
        assert_eq!(dark.syntax.string, Theme::dark().syntax.string);
        // No neutral gray is left anywhere (every color is mapped).
        for base in [BaseColor::Stone, BaseColor::Slate, BaseColor::Gray] {
            for appearance in [Appearance::Dark, Appearance::Light] {
                let theme = Theme::nova(appearance, base, AccentColor::Emerald);
                let neutral_left = colors(&theme)
                    .into_iter()
                    .find(|[r, g, b, _]| r == g && g == b && (12..=248).contains(r));
                assert_eq!(neutral_left, None, "{} on {}", theme.name, base.name());
            }
        }
    }

    #[test]
    fn an_accent_colors_the_accent_and_linked_names_follow_it() {
        let blue = AccentColor::Blue.shades();
        for (appearance, plain, primary, caret) in [
            (Appearance::Dark, Theme::dark(), blue[5], blue[5]),
            (Appearance::Light, Theme::light(), blue[6], blue[7]),
        ] {
            let theme = Theme::nova(appearance, BaseColor::Neutral, AccentColor::Blue);
            let name = &theme.name;
            assert_eq!(rgb(theme.accent.primary), primary, "{name}");
            assert_eq!(rgb(theme.editor.caret_top), caret, "{name}");
            let swatch = AccentColor::Blue.swatch(appearance);
            assert_eq!(swatch, theme.accent.primary, "{name}");
            // What colors mean stays: added is green, keywords keep theirs.
            assert_eq!(theme.git.added, plain.git.added, "{name}");
            assert_eq!(theme.status.success, plain.status.success, "{name}");
            assert_eq!(theme.syntax.keyword, plain.syntax.keyword, "{name}");
            assert_eq!(theme.terminal.normal, plain.terminal.normal, "{name}");
            for theme in [&theme, &plain] {
                // Linked tag names are filled in the bracket box's hue, fainter than a selection so
                // they do not read as selected text.
                let editor = &theme.editor;
                let (linked, name) = (editor.linked_editing, &theme.name);
                assert_eq!(rgb(linked), rgb(editor.bracket_match), "{name}");
                assert!(linked.a > 0. && linked.a < editor.selection.a, "{name}");
                assert_eq!(editor.selection.a, plain.editor.selection.a, "{name}");
            }
        }
        let dark = Theme::nova(Appearance::Dark, BaseColor::Neutral, AccentColor::Blue);
        assert_eq!(dark.name.as_ref(), "Nova Blue Dark");
        assert_eq!(rgb(dark.accent.fill), blue[8]);
        assert_eq!(rgb(dark.shadcn.primary), blue[8], "shadcn's primary");
        assert_eq!(rgb(dark.text.on_accent), blue[10]);
        assert_eq!(rgb(dark.editor.selection), blue[5]);
        assert_eq!(rgb(dark.editor.linked_editing), blue[5]);
    }

    #[test]
    fn nova_names_read_back() {
        for accent in AccentColor::ALL {
            for appearance in [Appearance::Dark, Appearance::Light] {
                let name = Theme::nova_name(appearance, accent);
                let theme = Theme::nova_named(&name, BaseColor::Stone).expect(&name);
                assert_eq!(theme.name.as_ref(), name);
                assert_eq!(theme.appearance, appearance);
            }
        }
        assert!(Theme::nova_named("nova rose light", BaseColor::Neutral).is_some());
        for not_nova in [
            "Nova",
            "Nova Rose",
            "Nova Beige Dark",
            "One Dark Pro",
            "Nova Rose Dim",
        ] {
            assert!(
                Theme::nova_named(not_nova, BaseColor::Neutral).is_none(),
                "{not_nova}"
            );
        }
        assert_eq!(BaseColor::from_name(" zinc "), Some(BaseColor::Zinc));
        assert_eq!(AccentColor::from_name("VIOLET"), Some(AccentColor::Violet));
    }
}
