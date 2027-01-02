//! `shimmer`: a light that passes over words while something goes on. shadcn has it as a class.
//!
//! ```ignore
//! ShimmerText::new("Reading the file")
//! ```
//!
//! Ported from gpui-component 0.13.0 (`shimmer.rs`), Apache-2.0, Copyright Longbridge: how the
//! letters that `StyledText` laid out are painted again. The light itself is shadcn's, but for its
//! slant (`--shimmer-angle: 20deg`): GPUI cuts letters along the pixels only.

use std::time::Duration;

use gpui_kit::{
    Animation, AnimationExt as _, App, Bounds, ContentMask, Div, Element, ElementId,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, LineLayout,
    ParentElement as _, Pixels, Point, RenderOnce, SharedString, Styled as _, StyledText,
    TextAlign, Window, WrapBoundary, div, point, px, size,
};

use crate::part::{dressed, part};
use crate::tokens;

/// `tw-shimmer 2s linear infinite`: how long one pass takes.
pub const PASS: Duration = Duration::from_secs(2);
/// How many steps the light moves in over one pass, 30 a second. Each step draws the view around the
/// words again, a whole chat while an agent works, and a soft light this wide looks as even at 30
/// steps a second as at the 120 of a fast screen.
const MOVES: usize = 60;
/// How many strips each half of the light is painted in.
const STEPS: u8 = 16;

/// Words with a light passing over them. They look as the words around them, and stand still when
/// the application or the system wants no motion.
///
/// shadcn: the class `shimmer`.
#[derive(IntoElement)]
pub struct ShimmerText {
    base: Div,
    text: SharedString,
    id: Option<ElementId>,
}
part!(ShimmerText, styled);

impl ShimmerText {
    /// The words.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            base: div(),
            text: text.into(),
            id: None,
        }
    }

    /// Tells the same words beside each other apart.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
}

impl RenderOnce for ShimmerText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.unwrap_or_else(|| self.text.clone().into());
        let words = dressed(self.base, |words| words.min_w_0());
        if !tokens::animates(cx) {
            return words.child(self.text);
        }
        let lit = Lit {
            text: StyledText::new(self.text),
            dark: tokens::is_dark(cx),
            passed: 0.,
        };
        // On the clock all lights share: those of one window move with the same drawing of it.
        let pass = Animation::new(PASS).repeat_synced().with_steps(MOVES);
        words.child(lit.with_animation(id, pass, |mut lit, passed| {
            lit.passed = passed;
            lit
        }))
    }
}

/// `oklch(from currentColor max(0.8, calc(l + 0.4)) c h / calc(alpha + 0.4))` in dark, and in light
/// `oklch(from currentColor l c h / calc(alpha * 0.2))`: the color in the middle of the light.
fn highlight(text: Hsla, dark: bool) -> Hsla {
    if dark {
        tokens::from_oklch(text, |[light, chroma, alpha]| {
            [(light + 0.4).clamp(0.8, 1.), chroma, alpha + 0.4]
        })
    } else {
        text.opacity(0.2)
    }
}

/// Where the middle of the light is, from the start of `width` px of words: it comes from before
/// them and goes past them.
fn middle(width: f32, half: f32, passed: f32) -> f32 {
    passed.mul_add(width + 2. * half, -half)
}

/// Words that `StyledText` lays out and this paints, each strip of them in its own color: the light
/// makes them fainter too, and nothing can be painted over them that would do that.
struct Lit {
    text: StyledText,
    dark: bool,
    /// How much of the pass is over, from 0 to 1.
    passed: f32,
}

/// A part of the words, and the color it has now.
struct Strip {
    mask: ContentMask<Pixels>,
    color: Hsla,
}

impl Lit {
    fn strips(&self, bounds: Bounds<Pixels>, window: &Window, cx: &App) -> Vec<Strip> {
        let style = window.text_style();
        let text = style.color;
        // `--shimmer-spread: calc(3ch + 40px)`
        let font = cx.text_system().resolve_font(&style.font());
        let em = style.font_size.to_pixels(window.rem_size());
        let letter = cx.text_system().ch_advance(font, em).unwrap_or(em / 2.);
        let half = f32::from(letter * 3.) + 40.;
        let middle = middle(bounds.size.width.as_f32(), half, self.passed);

        let peak = highlight(text, self.dark);
        let step = half / f32::from(STEPS);
        // Edges on the screen's pixels: two strips neither overlap nor leave a line between them.
        let scale = window.scale_factor();
        let edge = |x: f32| {
            let x = bounds.left() + px(x);
            px((x.as_f32() * scale).round() / scale).clamp(bounds.left(), bounds.right())
        };
        let mut strips = Vec::with_capacity(usize::from(STEPS) * 2 + 2);
        let mut from = bounds.left();
        let mut add = |to: Pixels, color: Hsla| {
            if to > from {
                let mask = Bounds::new(
                    point(from, bounds.top()),
                    size(to - from, bounds.size.height),
                );
                strips.push(Strip {
                    mask: ContentMask { bounds: mask },
                    color,
                });
                from = to;
            }
        };
        add(edge(middle - half), text);
        for ix in 0..STEPS * 2 {
            let end = middle - half + step * f32::from(ix + 1);
            let away = (f32::from(ix) + 0.5 - f32::from(STEPS)).abs() / f32::from(STEPS);
            add(edge(end), tokens::mixed(peak, text, away));
        }
        add(bounds.right(), text);
        strips
    }

    fn paint_words(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let strips = self.strips(bounds, window, cx);
        let layout = self.text.layout();
        let line_height = layout.line_height();
        let align = window.text_style().text_align;
        let mut line_origin = bounds.origin;
        for wrapped in layout.line_layouts() {
            let line = &wrapped.unwrapped_layout;
            let baseline = point(
                px(0.),
                (line_height - line.ascent - line.descent) / 2. + line.ascent,
            );
            let mut wraps = wrapped.wrap_boundaries.iter().peekable();
            let start = |origin, before, next: Option<&WrapBoundary>| {
                aligned(origin, bounds.size.width, before, align, line, next)
            };
            let mut at = point(
                start(line_origin, px(0.), wraps.peek().copied()),
                line_origin.y,
            );
            let mut previous = Point::default();
            for (run_ix, run) in line.runs.iter().enumerate() {
                let largest = cx
                    .text_system()
                    .bounding_box(run.font_id, line.font_size)
                    .size;
                for (glyph_ix, glyph) in run.glyphs.iter().enumerate() {
                    at.x += glyph.position.x - previous.x;
                    if wraps
                        .peek()
                        .is_some_and(|wrap| wrap.run_ix == run_ix && wrap.glyph_ix == glyph_ix)
                    {
                        wraps.next();
                        at.x = start(line_origin, glyph.position.x, wraps.peek().copied());
                        at.y += line_height;
                    }
                    previous = glyph.position;
                    let origin = at + baseline + point(px(0.), glyph.position.y);
                    if glyph.is_emoji {
                        // A picture: the light does not change it. What cannot be painted now is
                        // not there, as in a plain text.
                        window
                            .paint_emoji(origin, run.font_id, glyph.id, line.font_size)
                            .ok();
                        continue;
                    }
                    let place = Bounds::new(at, largest);
                    for strip in &strips {
                        if place.intersects(&strip.mask.bounds) {
                            window.with_content_mask(Some(strip.mask), |window| {
                                window
                                    .paint_glyph(
                                        origin,
                                        run.font_id,
                                        glyph.id,
                                        line.font_size,
                                        strip.color,
                                    )
                                    .ok();
                            });
                        }
                    }
                }
            }
            line_origin.y += wrapped.size(line_height).height;
        }
    }
}

impl Element for Lit {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.text.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text
            .prepaint(id, inspector, bounds, layout, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.paint_words(bounds, window, cx);
    }
}

/// Where a line starts that has `before` px of its text on the lines above it.
fn aligned(
    origin: Point<Pixels>,
    width: Pixels,
    before: Pixels,
    align: TextAlign,
    line: &LineLayout,
    next: Option<&WrapBoundary>,
) -> Pixels {
    let end = next
        .and_then(|wrap| line.runs.get(wrap.run_ix)?.glyphs.get(wrap.glyph_ix))
        .map_or(line.width, |glyph| glyph.position.x);
    let own = end - before;
    match align {
        TextAlign::Left => origin.x,
        TextAlign::Center => origin.x + (width - own) / 2.,
        TextAlign::Right => origin.x + width - own,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::hsla;

    /// A gray of 63% as `text-muted-foreground` is: near white in dark, a fifth of it in light.
    #[test]
    fn the_light_is_shadcns() {
        let gray = hsla(0., 0., 0.63, 1.);
        let dark = highlight(gray, true);
        assert!(dark.l > 0.98 && dark.s < 0.02, "{dark:?}");
        assert!((dark.a - 1.).abs() < 1e-4, "{dark:?}");
        let light = highlight(gray, false);
        assert!((light.a - 0.2).abs() < 1e-4, "{light:?}");
        assert!((light.l - gray.l).abs() < 1e-4, "{light:?}");
    }

    #[test]
    fn it_comes_from_before_the_words_and_goes_past_them() {
        assert!((middle(100., 60., 0.) + 60.).abs() < 1e-3);
        assert!((middle(100., 60., 0.5) - 50.).abs() < 1e-3);
        assert!((middle(100., 60., 1.) - 160.).abs() < 1e-3);
    }
}
