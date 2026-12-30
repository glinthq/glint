//! Backend-neutral value types of the terminal model.
//!
//! Nothing in here names an `alacritty_terminal` type: the emulator can be swapped (for example
//! for `ghostty-vt`) without touching the view or the public API.

use std::fmt;
use std::ops::{BitOr, BitOrAssign};

use glint_platform::num::saturate;

/// Size of the terminal grid, plus the pixel size of one cell.
///
/// The cell size is reported to programs through `TIOCGWINSZ` and `CSI 14 t`; it does not
/// influence the emulation itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GridSize {
    /// Number of columns.
    pub cols: u16,
    /// Number of visible rows.
    pub rows: u16,
    /// Width of one cell in logical pixels.
    pub cell_width: u16,
    /// Height of one cell in logical pixels.
    pub cell_height: u16,
}

impl GridSize {
    /// Smallest supported width. A one-column terminal misbehaves with wide glyphs.
    pub const MIN_COLS: u16 = 2;
    /// Smallest supported height.
    pub const MIN_ROWS: u16 = 1;
    /// Largest supported width (guards against absurd allocations from broken metrics).
    pub const MAX_COLS: u16 = 2000;
    /// Largest supported height.
    pub const MAX_ROWS: u16 = 1000;

    /// A grid of `cols` x `rows` with a nominal 8x16 cell.
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            cell_width: 8,
            cell_height: 16,
        }
        .clamped()
    }

    /// The same grid with another cell size.
    pub fn with_cell_size(self, cell_width: u16, cell_height: u16) -> Self {
        Self {
            cell_width,
            cell_height,
            ..self
        }
        .clamped()
    }

    /// Clamps to the supported range and keeps `cols * cell_width` and
    /// `rows * cell_height` inside `u16` (the kernel's `winsize` pixel fields).
    pub fn clamped(self) -> Self {
        let cols = self.cols.clamp(Self::MIN_COLS, Self::MAX_COLS);
        let rows = self.rows.clamp(Self::MIN_ROWS, Self::MAX_ROWS);
        let max_w = u16::MAX / cols;
        let max_h = u16::MAX / rows;
        Self {
            cols,
            rows,
            cell_width: self.cell_width.clamp(1, max_w.max(1)),
            cell_height: self.cell_height.clamp(1, max_h.max(1)),
        }
    }

    /// Number of cells in the visible grid.
    pub fn cell_count(&self) -> usize {
        self.cols as usize * self.rows as usize
    }
}

impl Default for GridSize {
    fn default() -> Self {
        Self::new(80, 24)
    }
}

/// A point in grid coordinates.
///
/// Line `0` is the top row of the live screen; negative lines are scrollback history. Use
/// [`crate::Terminal::viewport_to_grid`] to convert a visible row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GridPoint {
    /// Line, `0` = top of the live screen, negative = history.
    pub line: i32,
    /// Zero-based column.
    pub column: usize,
}

impl GridPoint {
    /// Creates a point.
    pub const fn new(line: i32, column: usize) -> Self {
        Self { line, column }
    }
}

/// Which half of a cell a pointer is over. Selection is inclusive on the side it starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Side {
    /// Left half.
    #[default]
    Left,
    /// Right half.
    Right,
}

/// How a selection expands while it is dragged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SelectionKind {
    /// Exactly the cells between the two points (single click + drag).
    #[default]
    Simple,
    /// A rectangle (Option + drag).
    Block,
    /// Whole words (double click).
    Word,
    /// Whole lines (triple click).
    Line,
}

/// A scroll request for the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    /// Positive values scroll up into the history, negative values down.
    Lines(i32),
    /// One screen up.
    PageUp,
    /// One screen down.
    PageDown,
    /// The oldest line of the history.
    Top,
    /// The live screen.
    Bottom,
}

/// Shape of the text cursor, as requested by the program (DECSCUSR) or the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorShape {
    /// A filled cell.
    #[default]
    Block,
    /// A bar under the cell.
    Underline,
    /// A thin vertical bar at the left edge of the cell.
    Beam,
    /// An outlined cell.
    HollowBlock,
    /// No cursor (`DECTCEM` reset).
    Hidden,
}

/// A 24-bit color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl Rgb {
    /// Creates a color from its channels.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// `0xRRGGBB` -> [`Rgb`].
    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
        }
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// The color of a cell's foreground, background or underline.
///
/// Themes resolve the symbolic variants; see `Palette::resolve` in the view layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TermColor {
    /// Default text color.
    #[default]
    Foreground,
    /// Default background color.
    Background,
    /// Cursor color.
    Cursor,
    /// Bright variant of the default text color.
    BrightForeground,
    /// Dim variant of the default text color (SGR 2 on the default color).
    DimForeground,
    /// One of the 16 ANSI colors (`0..=7` normal, `8..=15` bright).
    Ansi(u8),
    /// Dim variant of an ANSI color `0..=7`.
    DimAnsi(u8),
    /// An entry `16..=255` of the xterm 256-color palette (6x6x6 cube + gray ramp).
    Indexed(u8),
    /// A truecolor value.
    Rgb(Rgb),
}

/// Visual attributes of a cell (SGR state and wide-character bookkeeping).
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CellFlags(u16);

impl CellFlags {
    /// No attribute.
    pub const EMPTY: Self = Self(0);
    /// SGR 1.
    pub const BOLD: Self = Self(1);
    /// SGR 3.
    pub const ITALIC: Self = Self(1 << 1);
    /// SGR 2.
    pub const DIM: Self = Self(1 << 2);
    /// SGR 4.
    pub const UNDERLINE: Self = Self(1 << 3);
    /// SGR 21 / 4:2.
    pub const DOUBLE_UNDERLINE: Self = Self(1 << 4);
    /// SGR 4:3.
    pub const UNDERCURL: Self = Self(1 << 5);
    /// SGR 4:4.
    pub const DOTTED_UNDERLINE: Self = Self(1 << 6);
    /// SGR 4:5.
    pub const DASHED_UNDERLINE: Self = Self(1 << 7);
    /// SGR 7.
    pub const INVERSE: Self = Self(1 << 8);
    /// SGR 8.
    pub const HIDDEN: Self = Self(1 << 9);
    /// SGR 9.
    pub const STRIKEOUT: Self = Self(1 << 10);
    /// The cell holds a double-width character.
    pub const WIDE_CHAR: Self = Self(1 << 11);
    /// The cell is the right half of a double-width character.
    pub const WIDE_CHAR_SPACER: Self = Self(1 << 12);
    /// Placeholder at the end of a line whose wide character wrapped to the next line.
    pub const LEADING_WIDE_CHAR_SPACER: Self = Self(1 << 13);
    /// The line soft-wraps after this cell.
    pub const WRAPLINE: Self = Self(1 << 14);
    /// Any underline style.
    pub const ALL_UNDERLINES: Self = Self(
        Self::UNDERLINE.0
            | Self::DOUBLE_UNDERLINE.0
            | Self::UNDERCURL.0
            | Self::DOTTED_UNDERLINE.0
            | Self::DASHED_UNDERLINE.0,
    );

    /// Raw bits.
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Flags set in either.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Flags set in both.
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Whether every flag of `other` is set.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether any flag of `other` is set.
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// Sets the flags of `other`.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Whether no flag is set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for CellFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for CellFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl fmt::Debug for CellFlags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const NAMES: [(CellFlags, &str); 15] = [
            (CellFlags::BOLD, "BOLD"),
            (CellFlags::ITALIC, "ITALIC"),
            (CellFlags::DIM, "DIM"),
            (CellFlags::UNDERLINE, "UNDERLINE"),
            (CellFlags::DOUBLE_UNDERLINE, "DOUBLE_UNDERLINE"),
            (CellFlags::UNDERCURL, "UNDERCURL"),
            (CellFlags::DOTTED_UNDERLINE, "DOTTED_UNDERLINE"),
            (CellFlags::DASHED_UNDERLINE, "DASHED_UNDERLINE"),
            (CellFlags::INVERSE, "INVERSE"),
            (CellFlags::HIDDEN, "HIDDEN"),
            (CellFlags::STRIKEOUT, "STRIKEOUT"),
            (CellFlags::WIDE_CHAR, "WIDE_CHAR"),
            (CellFlags::WIDE_CHAR_SPACER, "WIDE_CHAR_SPACER"),
            (
                CellFlags::LEADING_WIDE_CHAR_SPACER,
                "LEADING_WIDE_CHAR_SPACER",
            ),
            (CellFlags::WRAPLINE, "WRAPLINE"),
        ];
        let mut list = f.debug_set();
        for (flag, name) in NAMES {
            if self.contains(flag) {
                list.entry(&format_args!("{name}"));
            }
        }
        list.finish()
    }
}

/// Rarely used cell data, allocated only when present.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CellExtra {
    /// Combining characters drawn on top of the cell's character.
    pub zerowidth: Vec<char>,
    /// Color of the underline when it differs from the text color (SGR 58).
    pub underline_color: Option<TermColor>,
    /// Target of an OSC 8 hyperlink.
    pub hyperlink: Option<String>,
}

/// One cell of the visible grid.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    /// The character (a space for empty cells).
    pub ch: char,
    /// Text color.
    pub fg: TermColor,
    /// Background color.
    pub bg: TermColor,
    /// Attributes.
    pub flags: CellFlags,
    /// Combining characters, underline color, hyperlink.
    pub extra: Option<Box<CellExtra>>,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: TermColor::Foreground,
            bg: TermColor::Background,
            flags: CellFlags::EMPTY,
            extra: None,
        }
    }
}

impl Cell {
    /// Combining characters stored in the cell.
    pub fn zerowidth(&self) -> &[char] {
        self.extra
            .as_deref()
            .map_or(&[], |e| e.zerowidth.as_slice())
    }

    /// Explicit underline color, if any.
    pub fn underline_color(&self) -> Option<TermColor> {
        self.extra.as_deref().and_then(|e| e.underline_color)
    }

    /// OSC 8 hyperlink target, if any.
    pub fn hyperlink(&self) -> Option<&str> {
        self.extra.as_deref().and_then(|e| e.hyperlink.as_deref())
    }

    /// Whether the cell is the second half of a wide character (or a wrap placeholder) and
    /// therefore draws nothing itself.
    pub fn is_spacer(&self) -> bool {
        self.flags
            .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
    }

    /// Whether the cell shows no glyph.
    pub fn is_blank(&self) -> bool {
        (self.ch == ' ' || self.ch == '\t' || self.flags.contains(CellFlags::HIDDEN))
            && self.zerowidth().is_empty()
    }
}

/// Terminal modes the UI must honor when encoding input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TermModes {
    /// `DECTCEM`: the cursor is visible.
    pub show_cursor: bool,
    /// `DECCKM`: cursor keys send `ESC O` sequences.
    pub app_cursor: bool,
    /// `DECKPAM`: application keypad.
    pub app_keypad: bool,
    /// Mode 2004: wrap pastes in `ESC[200~` / `ESC[201~`.
    pub bracketed_paste: bool,
    /// Mode 1004: report focus changes with `ESC[I` / `ESC[O`.
    pub focus_in_out: bool,
    /// The alternate screen is active (full-screen programs).
    pub alt_screen: bool,
    /// Mode 1007: the wheel sends arrow keys in the alternate screen.
    pub alternate_scroll: bool,
    /// Mode 1000: report button presses and releases.
    pub mouse_report_click: bool,
    /// Mode 1002: report motion while a button is held.
    pub mouse_drag: bool,
    /// Mode 1003: report all motion.
    pub mouse_motion: bool,
    /// Mode 1006: SGR mouse encoding.
    pub sgr_mouse: bool,
    /// Mode 1005: UTF-8 mouse encoding.
    pub utf8_mouse: bool,
    /// `DECAWM`: auto wrap.
    pub line_wrap: bool,
}

impl TermModes {
    /// Whether the program asked for any kind of mouse reporting.
    pub fn mouse_mode(&self) -> bool {
        self.mouse_report_click || self.mouse_drag || self.mouse_motion
    }
}

/// Colors the emulator reports to programs that query them (OSC 4/10/11/12 with `?`).
///
/// The view keeps these in sync with the theme; they do not affect rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultColors {
    /// Default text color.
    pub foreground: Rgb,
    /// Default background color.
    pub background: Rgb,
    /// Cursor color.
    pub cursor: Rgb,
    /// The 16 ANSI colors.
    pub ansi: [Rgb; 16],
}

impl Default for DefaultColors {
    fn default() -> Self {
        // xterm defaults.
        const ANSI: [u32; 16] = [
            0x000000, 0xCD0000, 0x00CD00, 0xCDCD00, 0x0000EE, 0xCD00CD, 0x00CDCD, 0xE5E5E5,
            0x7F7F7F, 0xFF0000, 0x00FF00, 0xFFFF00, 0x5C5CFF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
        ];
        Self {
            foreground: Rgb::from_hex(0xE5E5E5),
            background: Rgb::from_hex(0x171717),
            cursor: Rgb::from_hex(0x00BC7D),
            ansi: ANSI.map(Rgb::from_hex),
        }
    }
}

impl DefaultColors {
    /// The color for a palette index as used by OSC 4 and friends: `0..=255` palette,
    /// `256` foreground, `257` background, `258` cursor.
    pub fn for_index(&self, index: usize) -> Rgb {
        match index {
            0..=15 => self.ansi[index],
            16..=255 => xterm_256(saturate::<u8>(index)),
            256 => self.foreground,
            257 => self.background,
            258 => self.cursor,
            259..=266 => dim(self.ansi[index - 259]),
            267 => self.foreground,
            _ => dim(self.foreground),
        }
    }
}

/// The xterm 256-color palette for indices `16..=255` (and a gray fallback below 16).
///
/// `16..=231` is a 6x6x6 cube with channel levels `0, 95, 135, 175, 215, 255`;
/// `232..=255` is a 24-step gray ramp `8, 18, ..., 238`.
pub fn xterm_256(index: u8) -> Rgb {
    match index {
        16..=231 => {
            let i = index - 16;
            let level = |v: u8| if v == 0 { 0 } else { v * 40 + 55 };
            Rgb::new(level(i / 36), level((i / 6) % 6), level(i % 6))
        }
        232..=255 => {
            let v = 8 + 10 * (index - 232);
            Rgb::new(v, v, v)
        }
        _ => DefaultColors::default().ansi[index as usize & 15],
    }
}

/// Two thirds brightness, the conventional "dim" (SGR 2) rendering.
pub fn dim(rgb: Rgb) -> Rgb {
    let f = |c: u8| saturate::<u8>((c as u16 * 2) / 3);
    Rgb::new(f(rgb.r), f(rgb.g), f(rgb.b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_size_clamps_and_fits_winsize() {
        let s = GridSize::new(0, 0);
        assert_eq!((s.cols, s.rows), (2, 1));
        let s = GridSize::new(u16::MAX, u16::MAX);
        assert_eq!((s.cols, s.rows), (GridSize::MAX_COLS, GridSize::MAX_ROWS));
        let s = GridSize::new(1000, 500).with_cell_size(200, 200);
        assert!(s.cols.checked_mul(s.cell_width).is_some());
        assert!(s.rows.checked_mul(s.cell_height).is_some());
        assert_eq!(GridSize::new(10, 3).cell_count(), 30);
    }

    #[test]
    fn xterm_cube_and_ramp() {
        assert_eq!(xterm_256(16), Rgb::new(0, 0, 0));
        assert_eq!(xterm_256(196), Rgb::new(255, 0, 0));
        assert_eq!(xterm_256(21), Rgb::new(0, 0, 255));
        assert_eq!(xterm_256(231), Rgb::new(255, 255, 255));
        assert_eq!(xterm_256(232), Rgb::new(8, 8, 8));
        assert_eq!(xterm_256(255), Rgb::new(238, 238, 238));
        assert_eq!(xterm_256(243), Rgb::new(118, 118, 118));
    }
}
