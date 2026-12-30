//! Shared style helpers: component metrics taken from the mockups, and the few
//! colors that components derive from `glint_theme` tokens.
//!
//! Every color here is computed from a [`glint_theme::Theme`] token (usually by
//! changing its alpha), so light and dark themes both work. Derived values that
//! more than one component needs live here, in one place, so they can move into
//! `glint-theme` as first-class tokens later without touching the components.

use glint_theme::{Appearance, Theme};
use gpui_kit::{Hsla, Pixels, Rgba, px};

/// Fixed component sizes measured from `docs/design/mockups/Fleet*.dc.html`.
///
/// Sizes that already exist as theme tokens (`metrics.tab_height`,
/// `metrics.row_height`, `font.ui_size`, …) are read from the theme instead.
pub mod sizes {
    use super::*;

    /// Icon buttons in the title bar (`.ib`: 28×28; radius `radius.md`).
    pub const ICON_BUTTON: Pixels = px(28.);
    /// Default Lucide icon size inside icon buttons.
    pub const ICON: Pixels = px(16.);
    /// Small icon size (tab icons, branch icon, tree chevrons).
    pub const ICON_SM: Pixels = px(13.);
    /// "+" button at the end of an island header (`.plus`: 26×26).
    pub const PLUS_BUTTON: Pixels = px(26.);
    /// Horizontal padding of an island header (`.tabs`: `padding: 0 6px`).
    pub const ISLAND_HEADER_PADDING: Pixels = px(6.);
    /// Gap between tab pills (`.tabs`: `gap: 2px`).
    pub const TAB_GAP: Pixels = px(2.);
    /// Gap between icon buttons side by side (a header's actions, a row's):
    /// the tabs' own.
    pub const ACTION_GAP: Pixels = TAB_GAP;
    /// Gap between the parts of a tool's header (an icon and its title, the
    /// title and a badge, words and the icon actions).
    pub const HEADER_GAP: Pixels = px(6.);
    /// A tool header's padding on the left, where its title starts.
    pub const HEADER_PADDING_LEFT: Pixels = px(12.);
    /// The padding on the left of a tool's first row: its loupe or its icon stands over the marks
    /// of the rows under it.
    pub const TOOL_TOP_PADDING_LEFT: Pixels = px(14.);
    /// How much higher a tool's first row is than an island's header: 38 px in Nova.
    pub const TOOL_TOP_EXTRA: Pixels = px(2.);
    /// A tool header's padding on the right, beside its last icon: the island
    /// header's, so the icons line up with the tabs' "+" above them.
    pub const HEADER_PADDING_RIGHT: Pixels = ISLAND_HEADER_PADDING;
    /// A filter row's padding on the sides: its field lines up with the list's
    /// rows under it.
    pub const FILTER_ROW_PADDING_X: Pixels = px(10.);
    /// Inner gap of a tab pill (`.tab`: `gap: 7px`).
    pub const TAB_INNER_GAP: Pixels = px(7.);
    /// Horizontal padding of a tab pill (`.tab`: `padding: 0 10px`).
    pub const TAB_PADDING: Pixels = px(10.);
    /// The narrowest an inactive tab pill shrinks to before the strip scrolls: its
    /// border and padding (22), file icon (16), gaps (14) and close slot (14) leave
    /// about seven letters and the "…" (UX audit 9-H2).
    pub const TAB_MIN_WIDTH: Pixels = px(120.);
    /// Size of the dirty dot / notification dot.
    pub const DOT: Pixels = px(6.);
    /// Glyph label font size for file icons and tab counters (10.5px).
    pub const GLYPH_TEXT: Pixels = px(10.5);
    /// Width reserved for a file glyph so labels line up.
    pub const GLYPH_WIDTH: Pixels = px(14.);
    /// The slot of a file-type icon (labels line up after it).
    pub const FILE_ICON: Pixels = px(16.);
    /// A Seti glyph's box: they fill the middle of it, so VS Code draws them at
    /// 150%; this one overhangs its slot by 2px on each side.
    pub const FILE_GLYPH: Pixels = px(20.);
    /// Tree indentation step per depth level.
    pub const TREE_INDENT: Pixels = px(16.);
    /// Left padding of a depth-0 tree row (`padding-left: 8px`).
    pub const TREE_BASE_PADDING: Pixels = px(8.);
    /// Width of the chevron slot in tree rows.
    pub const TREE_CHEVRON: Pixels = px(12.);
    /// Symbol-kind badge (`.kind`: 16×16, radius `radius.xs`, 10px semibold).
    pub const KIND_BADGE: Pixels = px(16.);
    /// Font size of a symbol-kind badge letter.
    pub const KIND_BADGE_TEXT: Pixels = px(10.);
    /// Picker result row height (DESIGN.md: 28px popup items).
    pub const PICKER_ROW: Pixels = px(28.);
    /// Picker query input row height (Fleet spec: popup input 36).
    pub const PICKER_INPUT: Pixels = px(36.);
    /// Height of a picker that keeps it whatever it lists
    /// ([`crate::picker::PickerDelegate::keeps_height`]): tabs, field, ten rows, the preview and
    /// the footer.
    pub const PICKER_HEIGHT: Pixels = px(612.);
    /// Height of the preview in such a picker: nine lines of code.
    pub const PICKER_PREVIEW_KEPT: Pixels = px(200.);
    /// Picker footer (breadcrumbs + key hints) height.
    pub const PICKER_FOOTER: Pixels = px(36.);
    /// Maximum height of the picker preview (DESIGN.md: preview 240px).
    pub const PICKER_PREVIEW: Pixels = px(240.);
    /// Width of the three macOS traffic lights, from the left edge of the
    /// first to the right edge of the last, in window points, when the app has
    /// not measured the real ones ([`crate::title_bar::TrafficLights`]): macOS
    /// 26 and later, three 14pt buttons 9pt apart.
    pub const TRAFFIC_LIGHT_SPAN: Pixels = px(60.);
    /// Space between the traffic lights and the first title-bar control.
    pub const TRAFFIC_LIGHT_TRAILING: Pixels = px(18.);
    /// Left inset of the title bar where there are no traffic lights (Windows,
    /// Linux): the first control sits this far from the window's edge.
    pub const TITLE_BAR_INSET: Pixels = px(8.);
    /// Width of one of Windows' caption buttons (minimize, maximize, close): the
    /// system's own size, so the snap-layout flyout lines up with the button.
    pub const WINDOW_BUTTON_WIDTH: Pixels = px(46.);
}

/// Fill of an active shadcn tab trigger (`input/30`): the active tab of every
/// island (focused or not) and the active ⌘K mode tab (DESIGN.md "Who decides what").
pub fn active_tab_fill(t: &Theme) -> Hsla {
    t.border.strong.opacity(0.3)
}

/// `top` painted over `bottom` (source-over compositing; either may be
/// translucent). GPUI's `Hsla::blend` keeps `bottom`'s alpha, so two translucent
/// layers of the same color would not add up.
pub fn layer(bottom: Hsla, top: Hsla) -> Hsla {
    let (b, o) = (Rgba::from(bottom), Rgba::from(top));
    let a = o.a + b.a * (1. - o.a);
    if a <= 0. {
        return bottom;
    }
    let mix = |bc: f32, oc: f32| (oc * o.a + bc * b.a * (1. - o.a)) / a;
    Hsla::from(Rgba {
        r: mix(b.r, o.r),
        g: mix(b.g, o.g),
        b: mix(b.b, o.b),
        a,
    })
}

/// A selected item under the pointer: the hover layer over its selected fill, so the
/// item it already points at still answers (as list items do in macOS apps).
pub fn selected_hover(t: &Theme, selected_fill: Hsla) -> Hsla {
    layer(selected_fill, t.surface.hover)
}

/// Border of an active shadcn tab trigger (1px `input`). Neutral: emerald is
/// reserved for `primary` uses (DESIGN.md), never for focus.
pub fn active_tab_border(t: &Theme) -> Hsla {
    t.border.strong
}

/// Distance from the window top to the ⌘K popup: title bar + panel gap +
/// island header, i.e. the top of island content (DESIGN.md: y = 82).
pub fn picker_top(t: &Theme) -> Pixels {
    t.metrics.titlebar_height + t.space.panel_gap + t.metrics.island_header_height
}

/// Color of path separators (`/`) and collapsed tree chevrons: one step
/// fainter than `text.faint` (`#525252` dark, `#A3A3A3` light).
pub fn separator(t: &Theme) -> Hsla {
    t.editor.line_number
}

/// A translucent tint of `color` for chips and badges (14% alpha).
pub fn tint(color: Hsla) -> Hsla {
    color.alpha(0.14)
}

/// The raised surface of an active segment on a `surface.selected` track:
/// the canvas in dark themes (FleetSettings), the white panel in light ones.
pub fn raised(t: &Theme) -> Hsla {
    match t.appearance {
        Appearance::Dark => t.surface.canvas,
        Appearance::Light => t.surface.panel,
    }
}

/// Text color that reads well on a saturated status fill (danger, warning…).
pub fn on_status(t: &Theme) -> Hsla {
    match t.appearance {
        Appearance::Dark => t.surface.canvas,
        Appearance::Light => t.surface.panel,
    }
}

/// Whether enter/exit animations should run: the theme switch (false in
/// headless screenshots) and the OS reduce-motion preference.
pub fn animations_enabled(t: &Theme, cx: &gpui_kit::App) -> bool {
    t.motion.animations && !cx.reduce_motion()
}

/// Semantic tone for chips and counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Gray text on a faint overlay.
    #[default]
    Neutral,
    /// Emerald accent.
    Accent,
    /// Success (emerald).
    Success,
    /// Warning (amber).
    Warning,
    /// Error (red).
    Error,
    /// Info (sky).
    Info,
}

impl Tone {
    /// Foreground color of this tone.
    pub fn foreground(self, t: &Theme) -> Hsla {
        match self {
            Tone::Neutral => t.text.muted,
            Tone::Accent => t.accent.primary,
            Tone::Success => t.status.success,
            Tone::Warning => t.status.warning,
            Tone::Error => t.status.error,
            Tone::Info => t.status.info,
        }
    }
}

/// Holds `control` so that pressing it leaves the keyboard focus where it was. Kit's
/// `Toggle` takes the focus on a press, which is wrong inside a text field's row (find and
/// replace, a search's Aa), where typing must go on in the field after a click. Kit's
/// `Button` and `IconButton` already keep it; around them the wrapper only makes that
/// explicit in a row that must never lose the field's focus.
pub fn keeps_focus(control: impl gpui_kit::IntoElement) -> gpui_kit::Div {
    use gpui_kit::{InteractiveElement as _, ParentElement as _, Styled as _};
    gpui_kit::div()
        .flex_none()
        .capture_any_mouse_down(|_, window, _| window.prevent_default())
        .child(control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_add_up() {
        for t in [Theme::dark(), Theme::light()] {
            let fill = active_tab_fill(&t);
            let hovered = selected_hover(&t, fill);
            // Two translucent layers are more opaque than either one.
            assert!(
                hovered.a > fill.a && hovered.a > t.surface.hover.a,
                "{hovered:?}"
            );
            // Over an opaque fill the result stays opaque and moves toward the
            // hover color (lighter in dark, darker in light).
            let row = selected_hover(&t, t.surface.selected);
            assert!((row.a - 1.).abs() < 1e-4);
            assert_ne!(row, t.surface.selected);
        }
        let dark = Theme::dark();
        assert!(selected_hover(&dark, dark.surface.selected).l > dark.surface.selected.l);
        let light = Theme::light();
        assert!(selected_hover(&light, light.surface.selected).l < light.surface.selected.l);
        // Nothing over nothing stays nothing.
        let clear = dark.surface.hover.alpha(0.);
        assert_eq!(layer(clear, clear).a, 0.);
    }
}
