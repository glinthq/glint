//! Conversions between `alacritty_terminal` types and the crate's own types.
//!
//! This module (together with `terminal.rs`) is the only place that names emulator types.

use alacritty_terminal::grid::Scroll as AlacScroll;
use alacritty_terminal::index::Side as AlacSide;
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell as AlacCell, Flags};
use alacritty_terminal::vte::ansi::{
    Color as AlacColor, CursorShape as AlacCursorShape, NamedColor, Rgb as AlacRgb,
};
use glint_platform::num::saturate;

use super::types::{
    Cell, CellExtra, CellFlags, CursorShape, Rgb, Scroll, SelectionKind, Side, TermColor, TermModes,
};

pub(crate) fn rgb(c: AlacRgb) -> Rgb {
    Rgb::new(c.r, c.g, c.b)
}

pub(crate) fn alac_rgb(c: Rgb) -> AlacRgb {
    AlacRgb {
        r: c.r,
        g: c.g,
        b: c.b,
    }
}

pub(crate) fn color(c: AlacColor) -> TermColor {
    match c {
        AlacColor::Spec(c) => TermColor::Rgb(rgb(c)),
        AlacColor::Indexed(i) if i < 16 => TermColor::Ansi(i),
        AlacColor::Indexed(i) => TermColor::Indexed(i),
        AlacColor::Named(named) => named_color(named),
    }
}

fn named_color(named: NamedColor) -> TermColor {
    match named {
        NamedColor::Foreground => TermColor::Foreground,
        NamedColor::Background => TermColor::Background,
        NamedColor::Cursor => TermColor::Cursor,
        NamedColor::BrightForeground => TermColor::BrightForeground,
        NamedColor::DimForeground => TermColor::DimForeground,
        NamedColor::DimBlack => TermColor::DimAnsi(0),
        NamedColor::DimRed => TermColor::DimAnsi(1),
        NamedColor::DimGreen => TermColor::DimAnsi(2),
        NamedColor::DimYellow => TermColor::DimAnsi(3),
        NamedColor::DimBlue => TermColor::DimAnsi(4),
        NamedColor::DimMagenta => TermColor::DimAnsi(5),
        NamedColor::DimCyan => TermColor::DimAnsi(6),
        NamedColor::DimWhite => TermColor::DimAnsi(7),
        // Black ..= BrightWhite are 0..=15.
        other => TermColor::Ansi(saturate::<u8>(other as usize).min(15)),
    }
}

pub(crate) fn flags(f: Flags) -> CellFlags {
    const MAP: [(Flags, CellFlags); 15] = [
        (Flags::BOLD, CellFlags::BOLD),
        (Flags::ITALIC, CellFlags::ITALIC),
        (Flags::DIM, CellFlags::DIM),
        (Flags::UNDERLINE, CellFlags::UNDERLINE),
        (Flags::DOUBLE_UNDERLINE, CellFlags::DOUBLE_UNDERLINE),
        (Flags::UNDERCURL, CellFlags::UNDERCURL),
        (Flags::DOTTED_UNDERLINE, CellFlags::DOTTED_UNDERLINE),
        (Flags::DASHED_UNDERLINE, CellFlags::DASHED_UNDERLINE),
        (Flags::INVERSE, CellFlags::INVERSE),
        (Flags::HIDDEN, CellFlags::HIDDEN),
        (Flags::STRIKEOUT, CellFlags::STRIKEOUT),
        (Flags::WIDE_CHAR, CellFlags::WIDE_CHAR),
        (Flags::WIDE_CHAR_SPACER, CellFlags::WIDE_CHAR_SPACER),
        (
            Flags::LEADING_WIDE_CHAR_SPACER,
            CellFlags::LEADING_WIDE_CHAR_SPACER,
        ),
        (Flags::WRAPLINE, CellFlags::WRAPLINE),
    ];
    if f.is_empty() {
        return CellFlags::EMPTY;
    }
    let mut out = CellFlags::EMPTY;
    for (from, to) in MAP {
        if f.contains(from) {
            out.insert(to);
        }
    }
    out
}

pub(crate) fn cursor_shape(shape: AlacCursorShape) -> CursorShape {
    match shape {
        AlacCursorShape::Block => CursorShape::Block,
        AlacCursorShape::Underline => CursorShape::Underline,
        AlacCursorShape::Beam => CursorShape::Beam,
        AlacCursorShape::HollowBlock => CursorShape::HollowBlock,
        AlacCursorShape::Hidden => CursorShape::Hidden,
    }
}

pub(crate) fn side(side: Side) -> AlacSide {
    match side {
        Side::Left => AlacSide::Left,
        Side::Right => AlacSide::Right,
    }
}

pub(crate) fn selection_type(kind: SelectionKind) -> SelectionType {
    match kind {
        SelectionKind::Simple => SelectionType::Simple,
        SelectionKind::Block => SelectionType::Block,
        SelectionKind::Word => SelectionType::Semantic,
        SelectionKind::Line => SelectionType::Lines,
    }
}

pub(crate) fn scroll(scroll: Scroll) -> AlacScroll {
    match scroll {
        Scroll::Lines(n) => AlacScroll::Delta(n),
        Scroll::PageUp => AlacScroll::PageUp,
        Scroll::PageDown => AlacScroll::PageDown,
        Scroll::Top => AlacScroll::Top,
        Scroll::Bottom => AlacScroll::Bottom,
    }
}

pub(crate) fn modes(m: TermMode) -> TermModes {
    TermModes {
        show_cursor: m.contains(TermMode::SHOW_CURSOR),
        app_cursor: m.contains(TermMode::APP_CURSOR),
        app_keypad: m.contains(TermMode::APP_KEYPAD),
        bracketed_paste: m.contains(TermMode::BRACKETED_PASTE),
        focus_in_out: m.contains(TermMode::FOCUS_IN_OUT),
        alt_screen: m.contains(TermMode::ALT_SCREEN),
        alternate_scroll: m.contains(TermMode::ALTERNATE_SCROLL),
        mouse_report_click: m.contains(TermMode::MOUSE_REPORT_CLICK),
        mouse_drag: m.contains(TermMode::MOUSE_DRAG),
        mouse_motion: m.contains(TermMode::MOUSE_MOTION),
        sgr_mouse: m.contains(TermMode::SGR_MOUSE),
        utf8_mouse: m.contains(TermMode::UTF8_MOUSE),
        line_wrap: m.contains(TermMode::LINE_WRAP),
    }
}

/// Copies `src` into `dst`. Allocates only for cells with combining characters, an underline
/// color or a hyperlink, and only when they changed.
pub(crate) fn store_cell(dst: &mut Cell, src: &AlacCell) {
    let zerowidth = src.zerowidth().unwrap_or_default();
    let underline = src.underline_color().map(color);
    let link = src.hyperlink();
    let has_extra = !zerowidth.is_empty() || underline.is_some() || link.is_some();

    let extra_same = match dst.extra.as_deref() {
        None => !has_extra,
        Some(e) => {
            has_extra
                && e.zerowidth.as_slice() == zerowidth
                && e.underline_color == underline
                && e.hyperlink.as_deref() == link.as_ref().map(|l| l.uri())
        }
    };

    dst.ch = src.c;
    dst.fg = color(src.fg);
    dst.bg = color(src.bg);
    dst.flags = flags(src.flags);
    if !extra_same {
        dst.extra = has_extra.then(|| {
            Box::new(CellExtra {
                zerowidth: zerowidth.to_vec(),
                underline_color: underline,
                hyperlink: link.map(|l| l.uri().to_owned()),
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_cell_keeps_nothing_of_the_one_before() {
        let accented = |ch, accent| {
            let mut cell = AlacCell {
                c: ch,
                ..AlacCell::default()
            };
            cell.push_zerowidth(accent);
            cell
        };
        let mut dst = Cell::default();
        store_cell(&mut dst, &accented('e', '\u{301}'));
        assert_eq!((dst.ch, dst.zerowidth()), ('e', &['\u{301}'][..]));
        store_cell(&mut dst, &accented('e', '\u{308}'));
        assert_eq!((dst.ch, dst.zerowidth()), ('e', &['\u{308}'][..]));
        store_cell(&mut dst, &AlacCell::default());
        assert_eq!((dst.ch, dst.zerowidth()), (' ', &[][..]));
    }
}
