//! Box-drawing and block characters drawn as quads.
//!
//! Font glyphs for `─│┌` or `█▀▄` rarely fill the whole cell once the line height is taller
//! than the font's ascent + descent, so TUIs (htop, lazygit, tmux borders) would show gaps.
//! Drawing them geometrically makes them tile seamlessly at any line height.

/// Which arms of a line glyph are present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Arms {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
}

/// How to draw a cell geometrically.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BoxShape {
    /// Straight light/heavy lines from the cell center to the named edges.
    Lines { arms: Arms, heavy: bool },
    /// A light corner with a rounded bend (`╭╮╯╰`).
    RoundCorner { arms: Arms },
    /// Up to four filled rectangles in cell fractions `(x0, y0, x1, y1)` with an opacity.
    Rects {
        rects: [(f32, f32, f32, f32); 4],
        count: u8,
        alpha: f32,
    },
}

const fn arms(left: bool, right: bool, up: bool, down: bool) -> Arms {
    Arms {
        left,
        right,
        up,
        down,
    }
}

const fn lines(l: bool, r: bool, u: bool, d: bool, heavy: bool) -> BoxShape {
    BoxShape::Lines {
        arms: arms(l, r, u, d),
        heavy,
    }
}

const fn rect1(x0: f32, y0: f32, x1: f32, y1: f32) -> BoxShape {
    BoxShape::Rects {
        rects: [
            (x0, y0, x1, y1),
            (0., 0., 0., 0.),
            (0., 0., 0., 0.),
            (0., 0., 0., 0.),
        ],
        count: 1,
        alpha: 1.,
    }
}

const fn shade(alpha: f32) -> BoxShape {
    BoxShape::Rects {
        rects: [
            (0., 0., 1., 1.),
            (0., 0., 0., 0.),
            (0., 0., 0., 0.),
            (0., 0., 0., 0.),
        ],
        count: 1,
        alpha,
    }
}

/// Quadrants: upper-left, upper-right, lower-left, lower-right.
fn quadrants(ul: bool, ur: bool, ll: bool, lr: bool) -> BoxShape {
    let all = [
        (ul, (0., 0., 0.5, 0.5)),
        (ur, (0.5, 0., 1., 0.5)),
        (ll, (0., 0.5, 0.5, 1.)),
        (lr, (0.5, 0.5, 1., 1.)),
    ];
    let mut rects = [(0., 0., 0., 0.); 4];
    let mut count = 0u8;
    for (on, r) in all {
        if on {
            rects[count as usize] = r;
            count += 1;
        }
    }
    BoxShape::Rects {
        rects,
        count,
        alpha: 1.,
    }
}

/// The geometric shape for `ch`, or `None` to draw it with the font.
pub(crate) fn shape(ch: char) -> Option<BoxShape> {
    let (t, f) = (true, false);
    Some(match ch {
        // Light lines.
        '─' => lines(t, t, f, f, false),
        '│' => lines(f, f, t, t, false),
        '┌' => lines(f, t, f, t, false),
        '┐' => lines(t, f, f, t, false),
        '└' => lines(f, t, t, f, false),
        '┘' => lines(t, f, t, f, false),
        '├' => lines(f, t, t, t, false),
        '┤' => lines(t, f, t, t, false),
        '┬' => lines(t, t, f, t, false),
        '┴' => lines(t, t, t, f, false),
        '┼' => lines(t, t, t, t, false),
        '╴' => lines(t, f, f, f, false),
        '╵' => lines(f, f, t, f, false),
        '╶' => lines(f, t, f, f, false),
        '╷' => lines(f, f, f, t, false),
        // Heavy lines.
        '━' => lines(t, t, f, f, true),
        '┃' => lines(f, f, t, t, true),
        '┏' => lines(f, t, f, t, true),
        '┓' => lines(t, f, f, t, true),
        '┗' => lines(f, t, t, f, true),
        '┛' => lines(t, f, t, f, true),
        '┣' => lines(f, t, t, t, true),
        '┫' => lines(t, f, t, t, true),
        '┳' => lines(t, t, f, t, true),
        '┻' => lines(t, t, t, f, true),
        '╋' => lines(t, t, t, t, true),
        '╸' => lines(t, f, f, f, true),
        '╹' => lines(f, f, t, f, true),
        '╺' => lines(f, t, f, f, true),
        '╻' => lines(f, f, f, t, true),
        // Rounded corners.
        '╭' => BoxShape::RoundCorner {
            arms: arms(f, t, f, t),
        },
        '╮' => BoxShape::RoundCorner {
            arms: arms(t, f, f, t),
        },
        '╯' => BoxShape::RoundCorner {
            arms: arms(t, f, t, f),
        },
        '╰' => BoxShape::RoundCorner {
            arms: arms(f, t, t, f),
        },
        // Block elements.
        '▀' => rect1(0., 0., 1., 0.5),
        '▁' => rect1(0., 7. / 8., 1., 1.),
        '▂' => rect1(0., 6. / 8., 1., 1.),
        '▃' => rect1(0., 5. / 8., 1., 1.),
        '▄' => rect1(0., 0.5, 1., 1.),
        '▅' => rect1(0., 3. / 8., 1., 1.),
        '▆' => rect1(0., 2. / 8., 1., 1.),
        '▇' => rect1(0., 1. / 8., 1., 1.),
        '█' => rect1(0., 0., 1., 1.),
        '▉' => rect1(0., 0., 7. / 8., 1.),
        '▊' => rect1(0., 0., 6. / 8., 1.),
        '▋' => rect1(0., 0., 5. / 8., 1.),
        '▌' => rect1(0., 0., 0.5, 1.),
        '▍' => rect1(0., 0., 3. / 8., 1.),
        '▎' => rect1(0., 0., 2. / 8., 1.),
        '▏' => rect1(0., 0., 1. / 8., 1.),
        '▐' => rect1(0.5, 0., 1., 1.),
        '░' => shade(0.25),
        '▒' => shade(0.5),
        '▓' => shade(0.75),
        '▔' => rect1(0., 0., 1., 1. / 8.),
        '▕' => rect1(7. / 8., 0., 1., 1.),
        '▖' => quadrants(f, f, t, f),
        '▗' => quadrants(f, f, f, t),
        '▘' => quadrants(t, f, f, f),
        '▙' => quadrants(t, f, t, t),
        '▚' => quadrants(t, f, f, t),
        '▛' => quadrants(t, t, t, f),
        '▜' => quadrants(t, t, f, t),
        '▝' => quadrants(f, t, f, f),
        '▞' => quadrants(f, t, t, f),
        '▟' => quadrants(f, t, t, t),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arms of a cell of a drawing; one without a line has none.
    fn arms_of(ch: char, is_heavy: bool) -> Arms {
        match shape(ch) {
            Some(BoxShape::Lines { arms, heavy }) => {
                assert_eq!(heavy, is_heavy, "{ch}");
                arms
            }
            Some(BoxShape::RoundCorner { arms }) => arms,
            None if ch == ' ' => arms(false, false, false, false),
            other => panic!("{ch} is no line: {other:?}"),
        }
    }

    /// The one rectangle a block fills, and how strongly.
    fn filled(ch: char) -> ((f32, f32, f32, f32), f32) {
        match shape(ch) {
            Some(BoxShape::Rects {
                rects,
                count: 1,
                alpha,
            }) => (rects[0], alpha),
            other => panic!("{ch} is no block: {other:?}"),
        }
    }

    #[test]
    fn the_lines_of_a_drawn_table_meet_and_blocks_fill_their_share() {
        // Every line goes on in the next cell, or ends where the drawing does.
        let light = ["┌─┬┐╷", "│ │││", "├─┼┤│", "└─┴┘╵", "╶──╴ "];
        let heavy = ["┏━┳┓╻", "┃ ┃┃┃", "┣━╋┫┃", "┗━┻┛╹", "╺━━╸ "];
        let round = ["╭─╮", "│ │", "╰─╯"];
        for (drawing, is_heavy) in [(&light[..], false), (&heavy, true), (&round, false)] {
            let at = |row: Option<usize>, col: Option<usize>| {
                let line = drawing.get(row.unwrap_or(usize::MAX));
                let ch = line.and_then(|line| line.chars().nth(col.unwrap_or(usize::MAX)));
                arms_of(ch.unwrap_or(' '), is_heavy)
            };
            for (row, line) in drawing.iter().enumerate() {
                for (col, ch) in line.chars().enumerate() {
                    let [here_row, here] = [Some(row), Some(col)];
                    let cell = at(here_row, here);
                    let met = arms(
                        at(here_row, col.checked_sub(1)).right,
                        at(here_row, Some(col + 1)).left,
                        at(row.checked_sub(1), here).down,
                        at(Some(row + 1), here).up,
                    );
                    assert_eq!(cell, met, "{ch} in {line}");
                }
            }
        }

        for (ch, eighths) in "▁▂▃▄▅▆▇█".chars().zip(1_u8..) {
            let share = f32::from(eighths) / 8.;
            assert_eq!(filled(ch), ((0., 1. - share, 1., 1.), 1.), "{ch}");
        }
        for (ch, eighths) in "▏▎▍▌▋▊▉█".chars().zip(1_u8..) {
            let share = f32::from(eighths) / 8.;
            assert_eq!(filled(ch), ((0., 0., share, 1.), 1.), "{ch}");
        }
        for (ch, block) in [
            ('▀', ((0., 0., 1., 0.5), 1.)),
            ('▔', ((0., 0., 1., 0.125), 1.)),
            ('▐', ((0.5, 0., 1., 1.), 1.)),
            ('▕', ((0.875, 0., 1., 1.), 1.)),
            ('░', ((0., 0., 1., 1.), 0.25)),
            ('▒', ((0., 0., 1., 1.), 0.5)),
            ('▓', ((0., 0., 1., 1.), 0.75)),
        ] {
            assert_eq!(filled(ch), block, "{ch}");
        }
        for (ch, upper, lower) in [
            ('▘', "█ ", "  "),
            ('▝', " █", "  "),
            ('▖', "  ", "█ "),
            ('▗', "  ", " █"),
            ('▚', "█ ", " █"),
            ('▞', " █", "█ "),
            ('▛', "██", "█ "),
            ('▜', "██", " █"),
            ('▙', "█ ", "██"),
            ('▟', " █", "██"),
        ] {
            let Some(BoxShape::Rects { rects, count, .. }) = shape(ch) else {
                panic!("{ch} is no block");
            };
            let quarter = |x: f32, y: f32| {
                let rect = (x, y, x + 0.5, y + 0.5);
                let full = rects[..usize::from(count)].contains(&rect);
                if full { '█' } else { ' ' }
            };
            let [top, bottom] =
                [0., 0.5].map(|y| String::from_iter([0., 0.5].map(|x| quarter(x, y))));
            assert_eq!([&*top, &*bottom], [upper, lower], "{ch}");
        }

        // The rest is the font's, double lines too.
        assert_eq!([shape('a'), shape('═')], [None, None]);
    }
}
