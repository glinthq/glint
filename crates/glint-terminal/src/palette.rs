//! Mapping terminal colors onto the Glint theme.

use glint_platform::num::saturate;
use glint_theme::TerminalColors;
use gpui_kit::{Hsla, Rgba};

use crate::model::{DefaultColors, Rgb, Snapshot, TermColor, xterm_256};

/// The 16 ANSI colors plus the special colors, resolved from `glint_theme::Theme::terminal`.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// Default text color.
    pub foreground: Hsla,
    /// Default background color.
    pub background: Hsla,
    /// Cursor color.
    pub cursor: Hsla,
    /// Selection overlay (translucent) while the terminal is focused.
    pub selection: Hsla,
    /// Selection overlay while the terminal is not focused (neutral, like the editor's).
    pub selection_inactive: Hsla,
    /// Default text color with SGR 2 (dim).
    pub dim_foreground: Hsla,
    /// ANSI colors `0..=7` followed by the bright colors `8..=15`.
    pub ansi: [Hsla; 16],
}

impl Palette {
    /// Builds the palette from a whole theme: the terminal colors plus the editor's inactive
    /// selection (the theme has no terminal-specific token for it).
    pub fn for_theme(theme: &glint_theme::Theme) -> Self {
        Self {
            selection_inactive: theme.editor.selection_inactive,
            ..Self::from_theme(&theme.terminal)
        }
    }

    /// Builds the palette from the terminal tokens alone; the inactive selection is the
    /// active one at half strength.
    pub fn from_theme(colors: &TerminalColors) -> Self {
        let mut ansi = [colors.foreground; 16];
        ansi[..8].copy_from_slice(&colors.normal);
        ansi[8..].copy_from_slice(&colors.bright);
        Self {
            foreground: colors.foreground,
            background: colors.background,
            cursor: colors.cursor,
            selection: colors.selection,
            selection_inactive: colors.selection.opacity(0.5),
            dim_foreground: colors.dim_foreground,
            ansi,
        }
    }

    /// Resolves a cell color, honoring palette changes the program made (OSC 4/10/11/12).
    pub fn resolve(&self, color: TermColor, snapshot: &Snapshot) -> Hsla {
        let custom = |index: usize| snapshot.color_override(index).map(rgb_to_hsla);
        match color {
            TermColor::Foreground => custom(256).unwrap_or(self.foreground),
            TermColor::Background => custom(257).unwrap_or(self.background),
            TermColor::Cursor => custom(258).unwrap_or(self.cursor),
            TermColor::BrightForeground => custom(267).unwrap_or(self.foreground),
            TermColor::DimForeground => custom(268).unwrap_or(self.dim_foreground),
            TermColor::Ansi(i) => {
                let i = (i & 15) as usize;
                custom(i).unwrap_or(self.ansi[i])
            }
            TermColor::DimAnsi(i) => {
                let i = (i & 7) as usize;
                custom(259 + i).unwrap_or_else(|| self.dimmed(custom(i).unwrap_or(self.ansi[i])))
            }
            TermColor::Indexed(i) => {
                custom(i as usize).unwrap_or_else(|| rgb_to_hsla(xterm_256(i)))
            }
            TermColor::Rgb(rgb) => rgb_to_hsla(rgb),
        }
    }

    /// `color` at two thirds strength over the default background (SGR 2).
    pub fn dimmed(&self, color: Hsla) -> Hsla {
        self.background.blend(color.opacity(0.66))
    }

    /// Colors to report to programs that query the palette.
    pub fn default_colors(&self) -> DefaultColors {
        DefaultColors {
            foreground: hsla_to_rgb(self.foreground),
            background: hsla_to_rgb(self.background),
            cursor: hsla_to_rgb(self.cursor),
            ansi: self.ansi.map(hsla_to_rgb),
        }
    }
}

/// [`Rgb`] -> opaque [`Hsla`].
pub fn rgb_to_hsla(rgb: Rgb) -> Hsla {
    Rgba {
        r: rgb.r as f32 / 255.,
        g: rgb.g as f32 / 255.,
        b: rgb.b as f32 / 255.,
        a: 1.,
    }
    .into()
}

/// [`Hsla`] -> [`Rgb`] (alpha dropped).
pub fn hsla_to_rgb(color: Hsla) -> Rgb {
    let rgba = Rgba::from(color);
    let channel = |v: f32| saturate::<u8>((v.clamp(0., 1.) * 255.).round());
    Rgb::new(channel(rgba.r), channel(rgba.g), channel(rgba.b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GridSize, Terminal};

    #[test]
    fn a_color_is_the_themes_unless_the_program_set_it() {
        let palette = Palette::for_theme(&glint_theme::Theme::dark());
        let mut terminal = Terminal::display_only(GridSize::new(4, 1), 0);
        let plain = terminal.snapshot().clone();
        terminal.feed(
            b"\x1b]10;#010101\x07\x1b]11;#020202\x07\x1b]12;#030303\x07\
              \x1b]4;1;#040404;196;#050505\x07",
        );
        let set = terminal.sync();
        let rgb = |r, g, b| TermColor::Rgb(Rgb::new(r, g, b));
        for (color, themes, programs) in [
            (TermColor::Foreground, 0xE5E5E5, 0x010101),
            (TermColor::Background, 0x171717, 0x020202),
            (TermColor::Cursor, 0x00BC7D, 0x030303),
            (TermColor::Ansi(1), 0xFF6467, 0x040404),
            (TermColor::Ansi(2), 0x00BC7D, 0x00BC7D),
            (TermColor::Ansi(10), 0x5EE9B5, 0x5EE9B5),
            (TermColor::Indexed(196), 0xFF0000, 0x050505),
            (TermColor::Indexed(244), 0x808080, 0x808080),
            // Two thirds of the color over the theme's background.
            (TermColor::DimAnsi(1), 0xB04A4C, 0x0A0A0A),
            (rgb(1, 128, 254), 0x0180FE, 0x0180FE),
        ] {
            let seen = |snapshot| hsla_to_rgb(palette.resolve(color, snapshot));
            let wanted = (Rgb::from_hex(themes), Rgb::from_hex(programs));
            assert_eq!((seen(&plain), seen(set)), wanted, "{color:?}");
        }
        // A program that asks is told the theme's colors.
        let told = palette.default_colors();
        let hex = [told.foreground, told.background, told.cursor, told.ansi[1]];
        assert_eq!(
            hex,
            [0xE5E5E5, 0x171717, 0x00BC7D, 0xFF6467].map(Rgb::from_hex)
        );
    }
}
