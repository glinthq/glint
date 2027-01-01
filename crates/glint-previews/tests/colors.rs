//! The 29 colors of a theme.

use glint_previews::colors;
use glint_theme::vscode::Hsla;
use glint_theme::{Theme, hex, hexa};

/// Every color is a field of Glint's theme, laid over the surface it is drawn on, and has no
/// transparency left. Worked out by hand: `80` is half, so a color lies half way to what is under it.
#[test]
fn colors_are_glints_own() {
    let mut theme = Theme::dark();
    let half = |color: u32| -> Hsla { hexa(color << 8 | 0x80) };
    theme.surface.canvas = hex(0x101112);
    theme.surface.panel = hex(0x202020);
    // Half black over the panel: 101010.
    theme.surface.editor = hexa(0x00000080);
    // A row in the files takes a fifth of it at most: 262626. The color of a selection in a list, which
    // many themes make bright, is not what Glint paints there.
    theme.surface.active = half(0x404040);
    theme.surface.selected = half(0xff0000);
    theme.text.primary = half(0xf0f0f0);
    theme.text.muted = half(0xa0a0a0);
    theme.text.faint = half(0x606060);
    theme.border.subtle = half(0xffffff);
    theme.accent.primary = half(0x00ff00);
    theme.accent.fill = half(0x0000e0);
    theme.accent.on_fill = half(0xffffff);
    theme.editor.line_number = half(0x505050);
    theme.editor.current_line = half(0x303030);
    // Half black over the editor: 080808.
    theme.terminal.background = hexa(0x00000080);
    theme.terminal.foreground = half(0xe8e8e8);
    for (index, color) in theme.terminal.normal.iter_mut().enumerate() {
        *color = half(0x080808 + 0x200000 * u32::try_from(index).expect("a small number"));
    }
    theme.git.modified = half(0xc0a000);
    theme.git.added = half(0x00c000);
    theme.syntax.keyword = half(0xff0000);
    theme.syntax.string = half(0x00ff00);
    theme.syntax.function = half(0x0000ff);
    theme.syntax.r#type = half(0xffff00);
    theme.syntax.number = half(0x00ffff);
    theme.syntax.comment = half(0xff00ff);
    theme.syntax.property = half(0x123456);

    let expected = [
        ("canvas", "101112"),
        ("panel", "202020"),
        ("editor", "101010"),
        ("text", "808080"),
        ("muted", "606060"),
        ("faint", "404040"),
        ("border", "909090"),
        ("selection", "262626"),
        ("accent", "109010"),
        ("fill", "101080"),
        ("onFill", "8888c0"),
        ("lineNumber", "303030"),
        ("currentLine", "202020"),
        ("terminal", "080808"),
        ("terminalText", "787878"),
        ("green", "280808"),
        ("blue", "480808"),
        ("yellow", "380808"),
        ("red", "180808"),
        ("cyan", "680808"),
        ("modified", "706010"),
        ("added", "107010"),
        ("keyword", "880808"),
        ("string", "088808"),
        ("function", "080888"),
        ("type", "888808"),
        ("number", "088888"),
        ("comment", "880888"),
        ("property", "112233"),
    ];
    let hex = colors::hex(&theme);
    let digits: Vec<&str> = (0..hex.len() / 6)
        .map(|at| &hex[at * 6..at * 6 + 6])
        .collect();
    let found: Vec<(&str, &str)> = colors::names().into_iter().zip(digits).collect();
    assert_eq!(hex.len(), 29 * 6);
    assert_eq!(found, expected);
}
