//! What a chart is painted with: outlines, words and icons, each at a depth of its own.

use gpui_kit::{
    App, Background, Bounds, ContentMask, FillOptions, FillRule, FontWeight, Hsla, Path,
    PathBuilder, PathStyle, Pixels, Point, SharedString, TextAlign, TextRun, TransformationMatrix,
    Window, linear_color_stop, linear_gradient, point, px, size,
};

use crate::chart_math::{Outline, Piece, Spot, short};
use crate::tokens;

/// How deep the parts of a chart are (`DefaultZIndexes`), the lowest painted first.
pub(crate) mod depth {
    pub(crate) const GRID: i32 = -100;
    pub(crate) const BAR_BACKGROUND: i32 = -50;
    pub(crate) const AREA: i32 = 100;
    pub(crate) const CURSOR_BOX: i32 = 200;
    pub(crate) const BAR: i32 = 300;
    pub(crate) const LINE: i32 = 400;
    pub(crate) const AXIS: i32 = 500;
    pub(crate) const DOTS: i32 = 600;
    pub(crate) const CURSOR_LINE: i32 = 1100;
    pub(crate) const ACTIVE_DOT: i32 = 1200;
    pub(crate) const LABELS: i32 = 2000;
}

/// What an outline is filled with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Paint {
    Flat(Hsla),
    /// From the first color at its part of the height to the second at its own (`linearGradient`).
    Down([(Hsla, f32); 2]),
}

impl Paint {
    fn shows(&self) -> bool {
        match self {
            Self::Flat(color) => color.a > 0.,
            Self::Down(stops) => stops.iter().any(|(color, _)| color.a > 0.),
        }
    }
}

impl From<Paint> for Background {
    fn from(paint: Paint) -> Self {
        match paint {
            Paint::Flat(color) => color.into(),
            Paint::Down([(top, from), (bottom, to)]) => linear_gradient(
                180.,
                linear_color_stop(top, from),
                linear_color_stop(bottom, to),
            ),
        }
    }
}

/// The line along an outline.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stroke {
    pub(crate) color: Hsla,
    pub(crate) width: f32,
    /// How long a dash is, and the gap after it.
    pub(crate) dash: Option<f32>,
}

impl Stroke {
    pub(crate) fn new(color: Hsla, width: f32) -> Option<Self> {
        (color.a > 0. && width > 0.).then_some(Self {
            color,
            width,
            dash: None,
        })
    }
}

/// Which end of the words is at their place (`textAnchor`), and which edge (`verticalAnchor`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Side {
    Start,
    #[default]
    Middle,
    End,
}

impl Side {
    /// The other way round where `turned`.
    pub(crate) fn turned(self, turned: bool) -> Self {
        match (self, turned) {
            (Self::Start, true) => Self::End,
            (Self::End, true) => Self::Start,
            _ => self,
        }
    }

    /// How far under its place the line of the words is, in their size: Recharts' `Text`.
    pub(crate) fn drop(self) -> f64 {
        match self {
            Self::Start => 0.71,
            Self::Middle => 0.355,
            Self::End => 0.,
        }
    }
}

/// Words of one color and weight.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Said {
    pub(crate) text: SharedString,
    pub(crate) weight: FontWeight,
    pub(crate) color: Hsla,
}

/// One line of words.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Words {
    pub(crate) said: Vec<Said>,
    /// Where the words are held: on the line they stand on.
    pub(crate) at: Spot,
    pub(crate) anchor: Side,
    pub(crate) size: Pixels,
    /// How far they are turned around `at`, in degrees with the clock.
    pub(crate) turn: f64,
}

/// What is painted.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    Path {
        outline: Outline,
        fill: Option<Paint>,
        stroke: Option<Stroke>,
    },
    Words(Words),
    /// An icon in a box from its top left corner.
    Icon {
        path: SharedString,
        at: Spot,
        side: f64,
        color: Hsla,
    },
}

/// One thing that is painted.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    pub(crate) depth: i32,
    /// The box it is seen in, where that is not all: left, top, right, bottom.
    pub(crate) clip: Option<[f64; 4]>,
    pub(crate) shape: Shape,
}

impl Mark {
    /// None where nothing would be seen of it.
    pub(crate) fn path(
        depth: i32,
        outline: Outline,
        fill: Option<Paint>,
        stroke: Option<Stroke>,
    ) -> Option<Self> {
        let fill = fill.filter(Paint::shows);
        (fill.is_some() || stroke.is_some()).then_some(Self {
            depth,
            clip: None,
            shape: Shape::Path {
                outline,
                fill,
                stroke,
            },
        })
    }

    pub(crate) fn words(depth: i32, words: Words) -> Option<Self> {
        let shows = |said: &Said| !said.text.is_empty() && said.color.a > 0.;
        words.said.iter().any(shows).then_some(Self {
            depth,
            clip: None,
            shape: Shape::Words(words),
        })
    }

    /// `origin` is the top left corner of the chart.
    pub(crate) fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let mask = self.clip.map(|[left, top, right, bottom]| ContentMask {
            bounds: Bounds::from_corners(
                placed([left, top], origin),
                placed([right, bottom], origin),
            ),
        });
        window.with_content_mask(mask, |window| self.paint_shape(origin, window, cx));
    }

    fn paint_shape(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        match &self.shape {
            Shape::Path {
                outline,
                fill,
                stroke,
            } => {
                if let Some(fill) = fill {
                    let rule = FillOptions {
                        fill_rule: FillRule::NonZero,
                    };
                    let builder = PathBuilder::fill().with_style(PathStyle::Fill(rule));
                    if let Some(path) = traced(builder, outline, origin) {
                        window.paint_path(path, *fill);
                    }
                }
                if let Some(stroke) = stroke {
                    let mut builder = PathBuilder::stroke(px(stroke.width));
                    if let Some(dash) = stroke.dash {
                        builder = builder.dash_array(&[px(dash), px(dash)]);
                    }
                    if let Some(path) = traced(builder, outline, origin) {
                        window.paint_path(path, stroke.color);
                    }
                }
            }
            Shape::Words(words) => words.paint(origin, window, cx),
            Shape::Icon {
                path,
                at,
                side,
                color,
            } => {
                let side = px(short(*side));
                let bounds = Bounds::new(placed(*at, origin), size(side, side));
                // An icon that is not there is not painted, as everywhere.
                window
                    .paint_svg(
                        bounds,
                        path.clone(),
                        None,
                        TransformationMatrix::unit(),
                        *color,
                        cx,
                    )
                    .ok();
            }
        }
    }
}

fn placed(at: Spot, origin: Point<Pixels>) -> Point<Pixels> {
    origin + point(px(short(at[0])), px(short(at[1])))
}

/// None for an outline with a place that is none, and for one that shows nothing.
fn traced(mut builder: PathBuilder, outline: &Outline, origin: Point<Pixels>) -> Option<Path> {
    let at = |spot: Spot| {
        spot.iter()
            .all(|n| n.is_finite())
            .then(|| placed(spot, origin))
    };
    for piece in &outline.0 {
        match *piece {
            Piece::Move(to) => builder.move_to(at(to)?),
            Piece::Line(to) => builder.line_to(at(to)?),
            Piece::Curve(a, b, to) => builder.cubic_bezier_to(at(to)?, at(a)?, at(b)?),
            Piece::Close => builder.close(),
        }
    }
    builder.build().ok()
}

/// How wide a line of words is, and how high the letters are.
pub(crate) fn size_of(text: &SharedString, size: Pixels, window: &Window, cx: &App) -> [f64; 2] {
    let said = Said {
        text: text.clone(),
        weight: FontWeight::NORMAL,
        color: Hsla::default(),
    };
    let line = shaped(&[said], size, window, cx);
    [line.width(), line.ascent + line.descent].map(|n| f64::from(f32::from(n)))
}

fn shaped(said: &[Said], size: Pixels, window: &Window, cx: &App) -> gpui_kit::ShapedLine {
    let mut text = String::new();
    let mut runs = Vec::new();
    for said in said {
        let mut font = gpui_kit::font(tokens::font(cx));
        font.weight = said.weight;
        // A line has no breaks, and shaping refuses them.
        text.push_str(&said.text.replace(['\n', '\r'], " "));
        runs.push(TextRun {
            len: said.text.len(),
            font,
            color: said.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    window
        .text_system()
        .shape_line(text.into(), size, &runs, None)
}

impl Words {
    fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        if !self.at.iter().all(|n| n.is_finite()) {
            return;
        }
        if self.turn.rem_euclid(360.) > 0.01 {
            self.paint_turned(origin, window, cx);
            return;
        }
        let line = shaped(&self.said, self.size, window, cx);
        let by = match self.anchor {
            Side::Start => px(0.),
            Side::Middle => line.width() / 2.,
            Side::End => line.width(),
        };
        // As high as the letters, so the line they stand on is at its place.
        let height = line.ascent + line.descent;
        let at = placed(self.at, origin) - point(by, line.ascent);
        // A glyph that no font has is not painted, as everywhere.
        line.paint(at, height, TextAlign::Left, None, window, cx)
            .ok();
    }

    /// GPUI turns no words, but it draws an SVG that does.
    fn paint_turned(&self, origin: Point<Pixels>, window: &mut Window, cx: &App) {
        // One color and one weight: only the ticks of an axis and the labels of a bar are turned.
        let Some(said) = self.said.first() else {
            return;
        };
        let [long, high] = size_of(&said.text, self.size, window, cx);
        let half = (long + high).ceil();
        let anchor = match self.anchor {
            Side::Start => "start",
            Side::Middle => "middle",
            Side::End => "end",
        };
        let escaped = |text: &str| {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('"', "&quot;")
        };
        let svg = format!(
            concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{w}" "#,
                r#"viewBox="{h} {h} {w} {w}"><text transform="rotate({turn:.2})" "#,
                r#"font-family="{family}" font-size="{size}" font-weight="{weight}" "#,
                r#"text-anchor="{anchor}" fill="black">{text}</text></svg>"#
            ),
            w = half * 2.,
            h = -half,
            turn = self.turn,
            family = escaped(&tokens::font(cx)),
            size = f32::from(self.size),
            weight = said.weight.0,
            anchor = anchor,
            text = escaped(&said.text),
        );
        let side = px(short(half * 2.));
        let corner = placed([self.at[0] - half, self.at[1] - half], origin);
        // GPUI keeps the picture by its name, so the name is all that is in it.
        window
            .paint_svg(
                Bounds::new(corner, size(side, side)),
                format!("chart-words {svg}").into(),
                Some(svg.as_bytes()),
                TransformationMatrix::unit(),
                said.color,
                cx,
            )
            .ok();
    }
}

/// What charts have painted last, for the tests that set it beside the original.
#[cfg(feature = "test-support")]
pub mod test {
    use std::cell::RefCell;

    use gpui_kit::Hsla;

    use super::{Mark, Paint, Shape, Side};

    thread_local! {
        static PAINTED: RefCell<Vec<PaintedMark>> = const { RefCell::new(Vec::new()) };
    }

    /// One thing a chart painted, in the order it did, from the chart's top left corner.
    #[derive(Clone, Debug, PartialEq)]
    pub enum PaintedMark {
        /// An outline.
        Path {
            /// It, as straight lines.
            lines: Vec<Vec<[f64; 2]>>,
            /// Its color, or the two of it from above to below.
            fill: Vec<Hsla>,
            /// The color of the line along it, its width and its dash.
            stroke: Option<(Hsla, f32, Option<f32>)>,
        },
        /// Words.
        Words {
            /// What they say, how heavy and in what color.
            said: Vec<(String, f32, Hsla)>,
            /// Where they are held, on the line they stand on.
            at: [f64; 2],
            /// `start`, `middle` or `end`: what of them is there.
            anchor: &'static str,
            /// How large they are.
            size: f32,
            /// How far they are turned, in degrees.
            turn: f64,
        },
        /// An icon.
        Icon {
            /// Its top left corner.
            at: [f64; 2],
            /// How wide and high it is.
            side: f64,
            /// Its color.
            color: Hsla,
        },
    }

    pub(crate) fn painted(marks: &[Mark]) {
        PAINTED.with_borrow_mut(|painted| {
            painted.clear();
            painted.extend(marks.iter().map(|mark| {
                match &mark.shape {
                    Shape::Path {
                        outline,
                        fill,
                        stroke,
                    } => PaintedMark::Path {
                        lines: outline.flat(),
                        fill: match fill {
                            None => Vec::new(),
                            Some(Paint::Flat(color)) => vec![*color],
                            Some(Paint::Down(stops)) => stops.map(|(color, _)| color).to_vec(),
                        },
                        stroke: stroke
                            .as_ref()
                            .map(|stroke| (stroke.color, stroke.width, stroke.dash)),
                    },
                    Shape::Words(words) => PaintedMark::Words {
                        said: words
                            .said
                            .iter()
                            .map(|said| (said.text.to_string(), said.weight.0, said.color))
                            .collect(),
                        at: words.at,
                        anchor: match words.anchor {
                            Side::Start => "start",
                            Side::Middle => "middle",
                            Side::End => "end",
                        },
                        size: words.size.into(),
                        turn: words.turn,
                    },
                    Shape::Icon {
                        at, side, color, ..
                    } => PaintedMark::Icon {
                        at: *at,
                        side: *side,
                        color: *color,
                    },
                }
            }));
        });
    }

    /// What the last chart that was painted is made of.
    pub fn painted_marks() -> Vec<PaintedMark> {
        PAINTED.with_borrow(Clone::clone)
    }
}
