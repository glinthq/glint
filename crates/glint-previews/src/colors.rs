//! The colors of a theme that the site draws a Glint window with.
//!
//! They are the fields of the [`Theme`] that Glint itself makes of a VS Code theme, so a color the
//! theme does not give is filled in here as it is in Glint. A theme may give a color with
//! transparency, which is meant to be seen over what lies under it: each is laid over its surface,
//! and every color here is opaque.

use glint_extensions::color_theme::ColorTheme;
use glint_platform::num::saturate;
use glint_theme::Theme;
use glint_theme::vscode::{Hsla, VsCodeTheme, over};
use glint_ui::TreeRow;
use gpui_kit::Rgba;

/// How many colors a theme has in the file.
pub const COUNT: usize = 29;

/// The theme's colors with their names, in the file's order.
fn table(theme: &Theme) -> [(&'static str, Hsla); COUNT] {
    // An island is painted with the panel's color, on the canvas, and an editor lies in an island.
    let panel = over(theme.surface.canvas, theme.surface.panel);
    let editor = over(panel, theme.surface.editor);
    let fill = over(panel, theme.accent.fill);
    let terminal = over(editor, theme.terminal.background);
    let on_panel = |color| over(panel, color);
    let on_editor = |color| over(editor, color);
    let on_terminal = |color| over(terminal, color);
    let ansi = |index: usize| on_terminal(theme.terminal.normal[index]);
    let syntax = &theme.syntax;
    [
        ("canvas", theme.surface.canvas),
        ("panel", panel),
        ("editor", editor),
        ("text", on_editor(theme.text.primary)),
        ("muted", on_panel(theme.text.muted)),
        ("faint", on_panel(theme.text.faint)),
        ("border", on_panel(theme.border.subtle)),
        ("selection", on_panel(TreeRow::selected_fill(theme))),
        ("accent", on_panel(theme.accent.primary)),
        ("fill", fill),
        ("onFill", over(fill, theme.accent.on_fill)),
        ("lineNumber", on_editor(theme.editor.line_number)),
        ("currentLine", on_editor(theme.editor.current_line)),
        ("terminal", terminal),
        ("terminalText", on_terminal(theme.terminal.foreground)),
        ("green", ansi(2)),
        ("blue", ansi(4)),
        ("yellow", ansi(3)),
        ("red", ansi(1)),
        ("cyan", ansi(6)),
        ("modified", on_panel(theme.git.modified)),
        ("added", on_panel(theme.git.added)),
        ("keyword", on_editor(syntax.keyword)),
        ("string", on_editor(syntax.string)),
        ("function", on_editor(syntax.function)),
        ("type", on_editor(syntax.r#type)),
        ("number", on_editor(syntax.number)),
        ("comment", on_editor(syntax.comment)),
        ("property", on_editor(syntax.property)),
    ]
}

/// The names of the colors, in the file's order.
pub fn names() -> [&'static str; COUNT] {
    table(&Theme::dark()).map(|(name, _)| name)
}

/// The colors of `theme` in the order of [`names`], six hex digits each and nothing between them.
pub fn hex(theme: &Theme) -> String {
    let channel = |value: f32| saturate::<u8>((value * 255.).round());
    table(theme)
        .into_iter()
        .map(|(_, color)| {
            let color = Rgba::from(color);
            format!(
                "{:02x}{:02x}{:02x}",
                channel(color.r),
                channel(color.g),
                channel(color.b)
            )
        })
        .collect()
}

/// The theme Glint makes of `read`, as the app does for an extension's theme.
pub fn theme(read: &ColorTheme) -> Theme {
    glint_theme::vscode::theme(&VsCodeTheme::from_text(
        &read.name,
        read.light,
        read.colors
            .iter()
            .map(|(key, color)| (key.as_str(), color.as_str())),
        read.token_colors
            .iter()
            .map(|rule| (rule.scopes.clone(), rule.foreground.as_deref())),
        read.semantic_token_colors
            .iter()
            .map(|(key, color)| (key.as_str(), color.as_str())),
    ))
}
