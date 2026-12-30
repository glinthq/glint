//! What shadcn's classes stand for: its scale, corners, colors and shadows. The one module of
//! the kit that reads the theme.

use glint_theme::{Appearance, ShadcnColors, theme};
use gpui_kit::{
    App, BorderStyle, Bounds, BoxShadow, Corners, Edges, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, SharedString, StyleRefinement, Styled as _, Window, canvas, hsla, px,
    quad, transparent_black,
};

/// `n` rem: 14 px each, where the web has 16. Tailwind's `p-1` is `rem(0.25)`.
pub const fn rem(n: f32) -> Pixels {
    px(n * 14.)
}

/// A theme's corner on the kit's scale: its radius is given at the web's 16 px to a rem.
fn corner(radius: Pixels) -> Pixels {
    radius * (14. / 16.)
}

/// `rounded-md`.
pub fn rounded_md(cx: &App) -> Pixels {
    corner(theme(cx).radius.md)
}

/// `rounded-sm`.
pub fn rounded_sm(cx: &App) -> Pixels {
    corner(theme(cx).radius.sm)
}

/// `rounded-lg`.
pub fn rounded_lg(cx: &App) -> Pixels {
    corner(theme(cx).radius.lg)
}

/// `rounded-xl`.
pub fn rounded_xl(cx: &App) -> Pixels {
    corner(theme(cx).radius.xl)
}

/// `rounded-2xl`: 1.8 of shadcn's `--radius`.
pub fn rounded_2xl(cx: &App) -> Pixels {
    corner(theme(cx).radius.base * 1.8)
}

/// shadcn's colors: `colors(cx).popover` is `bg-popover`.
pub fn colors(cx: &App) -> &ShadcnColors {
    &theme(cx).shadcn
}

/// What is behind everything in a window.
pub(crate) fn page(cx: &App) -> Hsla {
    theme(cx).surface.panel
}

/// What darkens the window behind a dialog: `bg-black/10` with a blur in the original, darker here
/// for want of one.
pub fn scrim(cx: &App) -> Hsla {
    theme(cx).surface.scrim
}

/// `font-sans`: for a layer that is drawn outside of the window's root.
pub fn font(cx: &App) -> SharedString {
    theme(cx).font.ui_family.clone()
}

/// `font-mono`: code.
pub fn mono_font(cx: &App) -> SharedString {
    theme(cx).font.code_family.clone()
}

/// The line of a field that shows where the typing goes. The browser draws it on the web.
pub(crate) fn caret(cx: &App) -> Hsla {
    theme(cx).editor.caret_top
}

/// What is behind the selected words of a field. The browser draws it on the web.
pub(crate) fn selection(cx: &App) -> Hsla {
    theme(cx).editor.selection
}

/// `bg-transparent disabled:bg-input/50 dark:bg-input/30 dark:disabled:bg-input/80`: what is
/// behind the words of a field.
pub(crate) fn field_fill(disabled: bool, cx: &App) -> Hsla {
    let color = colors(cx).input;
    match (is_dark(cx), disabled) {
        (false, false) => transparent_black(),
        (false, true) => color.opacity(0.5),
        (true, false) => color.opacity(0.3),
        (true, true) => color.opacity(0.8),
    }
}

/// Whether the `dark:` classes hold.
pub fn is_dark(cx: &App) -> bool {
    theme(cx).appearance == Appearance::Dark
}

/// `duration-100`: how long a layer takes to come in.
pub const ENTER: std::time::Duration = std::time::Duration::from_millis(100);
/// The same for a tooltip, which has no `duration-*` of its own.
pub const ENTER_TOOLTIP: std::time::Duration = std::time::Duration::from_millis(150);
/// `slide-in-from-*-2`: how far a layer slides as it comes in.
pub const SLIDE: Pixels = rem(0.5);

/// Whether things move: the theme's switch, and the system's "reduce motion".
pub(crate) fn animates(cx: &App) -> bool {
    theme(cx).motion.animations && !cx.reduce_motion()
}

/// `text-xs`: size and line height.
pub const TEXT_XS: (Pixels, Pixels) = (rem(0.75), rem(1.));
/// `text-base`: size and line height.
pub const TEXT_BASE: (Pixels, Pixels) = (rem(1.), rem(1.5));
/// `text-sm`: size and line height.
pub const TEXT_SM: (Pixels, Pixels) = (rem(0.875), rem(1.25));
/// `size-4`: an icon that names no size of its own.
pub(crate) const ICON: Pixels = rem(1.);

/// `ring-N`: a line of `width` around an element, outside of it.
pub fn ring(width: f32, color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.), px(0.), color).spread_radius(px(width))
}

/// One layer of a shadow as CSS writes it, black at 10%. GPUI takes the deviation where CSS
/// takes twice as much, so the blur is halved.
fn layer(y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow::new(px(0.), px(y), hsla(0., 0., 0., 0.1))
        .blur_radius(px(blur / 2.))
        .spread_radius(px(spread))
}

/// How high a layer floats over the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elevation {
    /// `ring-1` alone: a dialog.
    Ring,
    /// `shadow-md ring-1`: a menu.
    Md,
    /// `shadow-lg ring-1`: a submenu.
    Lg,
}

/// The shadow of a layer: `ring-1 ring-foreground/10`, and under it `shadow-md` or `shadow-lg`.
pub fn elevation(elevation: Elevation, cx: &App) -> Vec<BoxShadow> {
    let mut shadow = vec![ring(1., colors(cx).foreground.opacity(0.1))];
    match elevation {
        Elevation::Ring => {}
        Elevation::Md => shadow.extend([layer(4., 6., -1.), layer(2., 4., -2.)]),
        Elevation::Lg => shadow.extend(shadow_lg()),
    }
    shadow
}

/// `shadow-lg` with no ring: a toast, which has a border.
pub fn shadow_lg() -> Vec<BoxShadow> {
    vec![layer(10., 15., -3.), layer(4., 6., -4.)]
}

/// `shadow-xl` with no ring: the tooltip of a chart, which has a border.
pub fn shadow_xl() -> Vec<BoxShadow> {
    vec![layer(20., 25., -5.), layer(8., 10., -6.)]
}

/// `shadow-sm`: what stands out of the control it is in.
pub fn shadow_sm() -> Vec<BoxShadow> {
    vec![layer(1., 3., 0.), layer(1., 2., -1.)]
}

/// `box-shadow: 0px 4px 12px rgba(0, 0, 0, 0.1)`: a toast of sonner's.
pub fn shadow_of_sonner() -> Vec<BoxShadow> {
    vec![layer(4., 12., 0.)]
}

/// `part` of `with` in `color`. For two colors close to gray, where the mix in sRGB and in OKLCH
/// is one to the eye, and for what the browser shows at half its opacity.
pub(crate) fn mixed(color: Hsla, with: Hsla, part: f32) -> Hsla {
    let (a, b) = (gpui_kit::Rgba::from(color), gpui_kit::Rgba::from(with));
    let mix = |a: f32, b: f32| a + (b - a) * part;
    gpui_kit::Rgba {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: mix(a.a, b.a),
    }
    .into()
}

/// `oklch(from <color> …)`: `change` is given how light the color is, how full, and how opaque, and
/// says what they become. Its hue stays.
pub(crate) fn from_oklch(color: Hsla, change: impl FnOnce([f32; 3]) -> [f32; 3]) -> Hsla {
    // Björn Ottosson's OKLab, as CSS Color 4 writes it.
    let linear = |c: f32| {
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let gamma = |c: f32| {
        let c = c.clamp(0., 1.);
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1. / 2.4) - 0.055
        }
    };
    let color = gpui_kit::Rgba::from(color);
    let (r, g, b) = (linear(color.r), linear(color.g), linear(color.b));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let light = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let green_red = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let blue_yellow = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let (chroma, hue) = (green_red.hypot(blue_yellow), blue_yellow.atan2(green_red));

    let [light, chroma, alpha] = change([light, chroma, color.a]);
    let (green_red, blue_yellow) = (chroma * hue.cos(), chroma * hue.sin());
    let l = (light + 0.396_337_78 * green_red + 0.215_803_76 * blue_yellow).powi(3);
    let m = (light - 0.105_561_346 * green_red - 0.063_854_17 * blue_yellow).powi(3);
    let s = (light - 0.089_484_18 * green_red - 1.291_485_5 * blue_yellow).powi(3);
    gpui_kit::Rgba {
        r: gamma(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
        g: gamma(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
        b: gamma(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
        a: alpha.clamp(0., 1.),
    }
    .into()
}

/// The corners of an element and the widths of its border: what a line around it follows. A
/// `Pixels` is that corner everywhere, with a border of 1 px.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Outline {
    pub(crate) corners: Corners<Pixels>,
    pub(crate) borders: Edges<Pixels>,
}

impl Outline {
    /// The corner `corner` everywhere, and no border.
    pub(crate) fn bare(corner: Pixels) -> Self {
        Self {
            corners: corner.into(),
            borders: Edges::default(),
        }
    }

    /// Corners of its own, from the top left one, clockwise, and no border.
    pub(crate) fn of_corners(
        [top_left, top_right, bottom_right, bottom_left]: [Pixels; 4],
    ) -> Self {
        Self {
            corners: Corners {
                top_left,
                top_right,
                bottom_right,
                bottom_left,
            },
            borders: Edges::default(),
        }
    }

    /// An element over the one it is a child of, up to the outer edge of its border.
    fn cover<E: gpui_kit::Styled>(self, element: E) -> E {
        // An absolute child is placed from the padding box.
        element
            .absolute()
            .top(-self.borders.top)
            .right(-self.borders.right)
            .bottom(-self.borders.bottom)
            .left(-self.borders.left)
    }

    /// The same `width` farther out: a square corner stays square.
    fn grown(self, width: Pixels) -> Corners<Pixels> {
        self.corners.map(|corner| {
            if *corner > px(0.) {
                *corner + width
            } else {
                px(0.)
            }
        })
    }
}

impl From<Pixels> for Outline {
    fn from(corner: Pixels) -> Self {
        Self {
            corners: corner.into(),
            borders: px(1.).into(),
        }
    }
}

/// `focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-1`: two lines around
/// `element`, which has a border of 1 px, while the keyboard's focus is on it. `dressed` styles
/// the element itself then.
///
/// They are lines and not a shadow with a spread: GPUI paints a shadow under the whole element,
/// where CSS cuts it out, and it would show through a fill that is not opaque. And they are a
/// child: `focus_visible` styles an element and cannot draw around it, and a component of
/// gpui-base keeps its focus to itself. So that style gives the text inside a ground nobody
/// sees, and the child draws the lines when it finds itself on it.
pub(crate) fn focus_ring<E: InteractiveElement + ParentElement>(
    element: E,
    corner: Pixels,
    cx: &App,
    dressed: impl FnOnce(StyleRefinement) -> StyleRefinement,
) -> E {
    let color = colors(cx).ring;
    focus_ring_of(
        element,
        corner,
        vec![(px(3.), color.opacity(0.5)), (px(1.), color)],
        cx,
        dressed,
    )
}

/// [`focus_ring`] with lines of its own, each as wide as it says.
pub(crate) fn focus_ring_of<E: InteractiveElement + ParentElement>(
    element: E,
    outline: impl Into<Outline>,
    ring: Vec<(Pixels, Hsla)>,
    cx: &App,
    dressed: impl FnOnce(StyleRefinement) -> StyleRefinement,
) -> E {
    focus_mark(element, cx, dressed).child(focus_lines(outline, ring, None, cx))
}

/// The first half of [`focus_ring_of`], for a control whose words stand beside it: the focus is
/// on the row, and the lines are around the control ([`focus_lines`]).
pub(crate) fn focus_mark<E: InteractiveElement>(
    element: E,
    cx: &App,
    dressed: impl FnOnce(StyleRefinement) -> StyleRefinement,
) -> E {
    let mark = colors(cx).ring.opacity(0.);
    element.focus_visible(|style| dressed(style).text_bg(mark))
}

/// The lines around the element they are a child of, while what it is in has the focus and
/// [`focus_mark`]. `border` is the color of its own border at rest and then: GPUI paints an
/// element's border over its children, so the lines paint it, and the element only keeps the room.
pub(crate) fn focus_lines(
    outline: impl Into<Outline>,
    ring: Vec<(Pixels, Hsla)>,
    border: Option<(Hsla, Hsla)>,
    cx: &App,
) -> impl IntoElement {
    let mark = colors(cx).ring.opacity(0.);
    lines_while(outline, ring, border, move |window| {
        window.text_style().background_color == Some(mark)
    })
}

/// [`focus_lines`] for an element that knows by itself whether something in it has the focus.
pub(crate) fn lines_while(
    outline: impl Into<Outline>,
    ring: Vec<(Pixels, Hsla)>,
    border: Option<(Hsla, Hsla)>,
    is_focused: impl Fn(&Window) -> bool + 'static,
) -> impl IntoElement {
    let outline = outline.into();
    outline.cover(canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let focused = is_focused(window);
            if let Some((rest, focus)) = border {
                window.paint_quad(quad(
                    bounds,
                    outline.corners,
                    transparent_black(),
                    outline.borders,
                    if focused { focus } else { rest },
                    BorderStyle::Solid,
                ));
            }
            if focused {
                for (width, color) in ring {
                    paint_ring(bounds, width, color, outline, window);
                }
            }
        },
    ))
}

/// A line `width` wide around the element it is a child of: a ring that is there with or without
/// the focus.
pub(crate) fn ring_line(
    width: Pixels,
    color: Hsla,
    outline: impl Into<Outline>,
) -> impl IntoElement {
    let outline = outline.into();
    outline.cover(canvas(
        |_, _, _| (),
        move |bounds, (), window, _| paint_ring(bounds, width, color, outline, window),
    ))
}

/// A line `width` wide around `bounds`.
pub(crate) fn paint_ring(
    bounds: Bounds<Pixels>,
    width: Pixels,
    color: Hsla,
    outline: Outline,
    window: &mut Window,
) {
    window.paint_quad(quad(
        bounds.dilate(width),
        outline.grown(width),
        transparent_black(),
        width,
        color,
        BorderStyle::Solid,
    ));
}

/// `aria-invalid:border-destructive aria-invalid:ring-destructive/20
/// dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40`: the border and
/// the ring of what was refused.
pub(crate) fn refused(cx: &App) -> (Hsla, Hsla) {
    let color = colors(cx).destructive;
    if is_dark(cx) {
        (color.opacity(0.5), color.opacity(0.4))
    } else {
        (color, color.opacity(0.2))
    }
}

/// `transition-all`: how long a control takes from one state to the other.
pub(crate) const CHANGE: std::time::Duration = std::time::Duration::from_millis(150);

/// Whether a window is as wide as the classes of a breakpoint ask: `sm:` is 40 rem, `md:` 48.
pub(crate) fn is_wide(window: &Window, breakpoint: f32) -> bool {
    window.viewport_size().width >= rem(breakpoint)
}
