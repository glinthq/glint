//! What gpui-base draws by itself, in the theme's look: fields, text one can select, Markdown,
//! scrollbars and the lines one drags. With [`crate::tokens`] the module that reads the theme.

use glint_theme::{Appearance, Theme, theme};
use gpui_kit::base::input::CursorBlink;
use gpui_kit::base::{
    SemanticThemeTokens, TextViewDefaults, TextViewStyle, Theme as BaseTheme, ThemeAppearance,
};
use gpui_kit::{App, Global, HighlightStyle, StyleRefinement, Styled as _, px};

use crate::scroll_area::bar_theme;
use crate::tokens;

/// The theme is followed already: [`init`] was here.
struct Follows;
impl Global for Follows {}

/// Gives gpui-base the theme, now and whenever it changes.
pub(crate) fn init(cx: &mut App) {
    apply(cx);
    if !cx.has_global::<Follows>() {
        cx.set_global(Follows);
        cx.observe_global::<Theme>(apply).detach();
    }
}

fn apply(cx: &mut App) {
    let mut base = BaseTheme::default();
    base.appearance = if tokens::is_dark(cx) {
        ThemeAppearance::Dark
    } else {
        ThemeAppearance::Light
    };
    base.tokens = semantic(theme(cx));
    base.scrollbar = bar_theme(cx);
    base.resizable.handle = Some(theme(cx).border.subtle);
    base.resizable.active_handle = Some(theme(cx).accent.primary);
    let motion = &theme(cx).motion;
    base.cursor_blink = if motion.animations {
        CursorBlink::blinking(motion.caret_blink_period / 2)
            .with_idle_timeout(motion.caret_blink_delay)
    } else {
        CursorBlink::steady()
    };
    cx.set_global(base);
    // Text follows the color of what it stands in: the window's root has one.
    TextViewDefaults::new()
        .with_style(text(theme(cx)))
        .with_inherit_text_color(true)
        .install(cx);
}

/// gpui-base's names of the colors, corners and fonts.
fn semantic(t: &Theme) -> SemanticThemeTokens {
    let mut tokens = SemanticThemeTokens::default();

    let c = &mut tokens.colors;
    c.background = t.surface.panel;
    c.foreground = t.text.primary;
    c.surface = t.surface.elevated;
    c.surface_foreground = t.text.primary;
    c.primary = t.accent.fill;
    c.primary_foreground = t.accent.on_fill;
    c.secondary = t.surface.selected;
    c.secondary_foreground = t.text.primary;
    c.muted = t.surface.selected;
    c.muted_foreground = t.text.muted;
    c.accent = t.surface.selected;
    c.accent_foreground = t.text.primary;
    c.destructive = t.status.error;
    c.destructive_foreground = match t.appearance {
        Appearance::Dark => t.surface.canvas,
        Appearance::Light => t.surface.panel,
    };
    c.border = t.border.subtle;
    c.input = t.border.strong;
    c.ring = t.border.focus;
    c.selection = t.editor.selection;

    let r = &mut tokens.radius;
    r.none = px(0.);
    r.sm = t.radius.lg / 2.;
    r.md = t.radius.lg;
    r.lg = t.radius.xl;
    r.xl = t.radius.lg * 2.;
    r.full = px(9999.);

    let fonts = &mut tokens.typography;
    fonts.sans = t.font.ui_family.clone();
    fonts.mono = t.font.code_family.clone();
    fonts.md.size = t.font.ui_size_lg;
    fonts.mono_md.size = t.font.code_size;
    tokens
}

/// Markdown.
fn text(t: &Theme) -> TextViewStyle {
    let framed = StyleRefinement::default().rounded(t.radius.lg);
    TextViewStyle::default()
        .with_foreground(t.text.primary)
        .with_muted_foreground(t.text.muted)
        .with_link(t.accent.primary)
        .with_link_hover(t.accent.secondary)
        .with_selection(t.editor.selection)
        .with_code_background(t.surface.selected)
        .with_border(t.border.subtle)
        .with_code_block(framed.clone())
        .with_table(framed)
        .with_table_head(
            StyleRefinement::default()
                .bg(t.surface.panel)
                .text_color(t.text.muted),
        )
        .with_table_row_hover(t.surface.hover)
        .with_inline_code(HighlightStyle {
            background_color: Some(t.surface.selected),
            ..Default::default()
        })
        .with_dark(t.appearance == Appearance::Dark)
}
