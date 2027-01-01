//! An SVG an extension gave, drawn with the fonts the extension brings.
//!
//! GPUI's own renderer draws with the system's fonts and Glint's, and has no way to add some for one
//! picture, so this is a renderer beside it, on the same library. It opens nothing the SVG names:
//! no file and no address, only a picture written into the SVG itself (`data:`).

use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use glint_platform::num::saturate;
use gpui_kit::{Hsla, RenderImage, Rgba};
use resvg::tiny_skia::{BlendMode, Color, Paint, Pixmap, Rect, Transform};
use resvg::usvg;
use resvg::usvg::fontdb::{Database, Family, ID, Query, Source};

/// The longest side of a raster: a drawing zoomed in farther is drawn at this size and stretched.
const LONGEST: f32 = 8192.;
/// The most pixels of a raster: four bytes each, so 128 MB.
const MOST_PIXELS: f32 = 32. * 1024. * 1024.;
/// The least scale of a raster.
const LEAST_SCALE: f32 = 0.05;

/// The system's fonts, read once: only their names and places, a font's own file when a letter
/// needs it.
static SYSTEM: LazyLock<Database> = LazyLock::new(|| {
    let mut fonts = Database::new();
    fonts.load_system_fonts();
    fonts
});

/// The fonts a system draws emoji in color with. Without them named, a black and white symbol font
/// that comes first would be taken.
const EMOJI: &[&str] = &[
    "Apple Color Emoji",
    "Segoe UI Emoji",
    "Noto Color Emoji",
    "Twitter Color Emoji",
];

/// The fonts of a view: its own first, the system's after them.
pub(super) struct Fonts(Arc<Database>, usize);

impl Fonts {
    /// The fonts in `files`, then the system's. A file that cannot be read is left out: the letters
    /// come from the next font. Reads the files, so never on the main thread.
    pub(super) fn load(files: &[PathBuf]) -> Self {
        let mut fonts = Database::new();
        for file in files {
            match std::fs::read(file) {
                Ok(bytes) => {
                    if fonts
                        .load_font_source(Source::Binary(Arc::new(bytes)))
                        .is_empty()
                    {
                        log::warn!("{}: not a font", file.display());
                    }
                }
                Err(error) => log::warn!("{}: {error}", file.display()),
            }
        }
        let own = fonts.faces().count();
        for face in SYSTEM.faces() {
            fonts.push_face_info(face.clone());
        }
        fonts.set_serif_family(SYSTEM.family_name(&Family::Serif));
        fonts.set_sans_serif_family(SYSTEM.family_name(&Family::SansSerif));
        fonts.set_monospace_family(SYSTEM.family_name(&Family::Monospace));
        fonts.set_cursive_family(SYSTEM.family_name(&Family::Cursive));
        fonts.set_fantasy_family(SYSTEM.family_name(&Family::Fantasy));
        Self(Arc::new(fonts), own)
    }

    /// Only the view's own font files. The text system already knows
    /// the system's, and registering them again would copy each file.
    pub(super) fn input_fonts(&self) -> Vec<std::borrow::Cow<'static, [u8]>> {
        self.0
            .faces()
            .take(self.1)
            .filter_map(|face| match &face.source {
                Source::Binary(data) if face.index == 0 => {
                    Some(std::borrow::Cow::Owned(data.as_ref().as_ref().to_vec()))
                }
                _ => None,
            })
            .collect()
    }
}

/// How an SVG is read with `fonts`.
fn options(fonts: &Fonts) -> usvg::Options<'static> {
    let named = usvg::FontResolver::default_font_selector();
    let other = usvg::FontResolver::default_fallback_selector();
    usvg::Options {
        fontdb: fonts.0.clone(),
        font_resolver: usvg::FontResolver {
            // A family nobody has: a plain font of the system's, and without one any there is.
            select_font: Box::new(move |font, fonts| {
                named(font, fonts).or_else(|| {
                    let plain = Query {
                        families: &[Family::SansSerif],
                        ..Query::default()
                    };
                    let any = || fonts.faces().next().map(|face| face.id);
                    fonts.query(&plain).or_else(any)
                })
            }),
            // A letter the font lacks: the view's own fonts are asked first, in their order.
            select_fallback: Box::new(move |letter, tried, fonts| {
                emoji_font(letter, tried, fonts).or_else(|| other(letter, tried, fonts))
            }),
        },
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            // usvg would read whatever path the SVG names.
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    }
}

/// The font for `letter` when it is a picture character and its font was not tried yet.
fn emoji_font(letter: char, tried: &[ID], fonts: &Database) -> Option<ID> {
    if u32::from(letter) < 0x1F000 {
        return None;
    }
    EMOJI.iter().find_map(|family| {
        let id = fonts.query(&Query {
            families: &[Family::Name(family)],
            ..Query::default()
        })?;
        (!tried.contains(&id)).then_some(id)
    })
}

/// An SVG that was read: its texts are outlines already, so it is rasterized again at another zoom
/// without its fonts.
pub(super) struct Drawing(usvg::Tree);

impl Drawing {
    /// Reads `svg`, its texts in `fonts`. Slow for a large one, so never on the main thread.
    pub(super) fn read(svg: &str, fonts: &Fonts) -> Result<Self, usvg::Error> {
        usvg::Tree::from_str(svg, &options(fonts)).map(Self)
    }

    /// Its own size.
    pub(super) fn size(&self) -> (f32, f32) {
        let size = self.0.size();
        (size.width(), size.height())
    }

    /// The scale it is rasterized at for `wanted` device pixels to one of its units: that, within
    /// what a raster may take.
    pub(super) fn raster_scale(&self, wanted: f32) -> f32 {
        self.layer_scale(wanted, MOST_PIXELS)
    }

    /// The same for a layer, which may have at most `most` pixels ([`layer_budget`]).
    pub(super) fn layer_scale(&self, wanted: f32, most: f32) -> f32 {
        scale_for(self.size(), wanted, most)
    }

    /// Its pixels at `scale` ([`Drawing::raster_scale`]), with the color `under`, taken as opaque, under
    /// them or with nothing; `None` when it is too thin to have any.
    pub(super) fn raster(&self, scale: f32, under: Option<Hsla>) -> Option<Arc<RenderImage>> {
        image(self.pixels(scale, 0)?, under)
    }

    /// Its pixels at `scale` ([`Drawing::layer_scale`]) with [`EDGE`] clear ones on every side. The
    /// window's atlas keeps rasters side by side, and a stretched one takes in the color of its
    /// neighbor at the edge.
    pub(super) fn layer(&self, scale: f32) -> Option<Arc<RenderImage>> {
        image(self.pixels(scale, EDGE)?, None)
    }

    fn pixels(&self, scale: f32, edge: u16) -> Option<Pixmap> {
        let (w, h) = self.size();
        let (columns, rows) = sides((w, h), scale);
        let around = 2 * u32::from(edge);
        let mut pixmap = Pixmap::new(columns + around, rows + around)?;
        let fill = Transform::from_translate(f32::from(edge), f32::from(edge))
            .pre_scale(columns as f32 / w, rows as f32 / h);
        resvg::render(&self.0, fill, &mut pixmap.as_mut());
        Some(pixmap)
    }
}

/// The clear pixels on each side of a layer's raster.
pub(super) const EDGE: u16 = 1;

/// The most pixels a layer may have for layers of these `sizes` to share the budget of one picture.
/// A layer that needs fewer leaves the rest to the large ones, so many small shapes do not blur a
/// large one beside them.
pub(super) fn layer_budget(sizes: impl IntoIterator<Item = (f32, f32)>, wanted: f32) -> f32 {
    let mut needs: Vec<f32> = sizes
        .into_iter()
        .map(|(w, h)| w * h * scale_for((w, h), wanted, MOST_PIXELS).powi(2))
        .collect();
    needs.sort_by(f32::total_cmp);
    let mut left = MOST_PIXELS;
    for (i, need) in needs.iter().enumerate() {
        let share = left / (needs.len() - i) as f32;
        if *need > share {
            return share;
        }
        left -= need;
    }
    MOST_PIXELS
}

/// A copy of a layered drawing uses the SVGs at the clipboard's
/// resolution. It includes off-screen layers and leaves the marks behind.
pub(super) fn composite(
    size: (f32, f32),
    wanted: f32,
    layers: Vec<(f32, f32, Arc<Drawing>)>,
    under: Hsla,
) -> Option<Arc<RenderImage>> {
    let scale = scale_for(size, wanted, MOST_PIXELS);
    let (columns, rows) = sides(size, scale);
    let mut pixmap = Pixmap::new(columns, rows)?;
    for (x, y, drawing) in layers {
        let transform = Transform::from_scale(scale, scale).pre_translate(x, y);
        resvg::render(&drawing.0, transform, &mut pixmap.as_mut());
    }
    image(pixmap, Some(under))
}

fn scale_for((w, h): (f32, f32), wanted: f32, most: f32) -> f32 {
    wanted
        .max(LEAST_SCALE)
        .min(LONGEST / w.max(h))
        .min((most / (w * h)).sqrt())
}

/// The sides of a raster at `scale`, in pixels.
fn sides((w, h): (f32, f32), scale: f32) -> (u32, u32) {
    let pixels = |side: f32| saturate::<u32>((side * scale).round().max(1.));
    (pixels(w), pixels(h))
}

fn image(mut pixmap: Pixmap, under: Option<Hsla>) -> Option<Arc<RenderImage>> {
    let (width, height) = (pixmap.width(), pixmap.height());
    if let Some(under) = under.map(Rgba::from) {
        // Laid under what is drawn, not drawn on: a part of the SVG that blends with what is under it
        // would blend with this color too, and look other than on the screen.
        let mut paint = Paint {
            blend_mode: BlendMode::DestinationOver,
            ..Paint::default()
        };
        paint.set_color(Color::from_rgba(under.r, under.g, under.b, 1.)?);
        let all = Rect::from_xywh(0., 0., width as f32, height as f32)?;
        pixmap.fill_rect(all, &paint, Transform::identity(), None);
    }
    // GPUI takes blue first, and colors that are not multiplied by their alpha.
    // A long diagonal stroke has mostly transparent pixels. Convert in
    // place, reserving alpha division for partially covered pixels.
    let mut bgra = pixmap.take();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        let [r, g, b, a] = *pixel;
        match a {
            0 => *pixel = [0; 4],
            255 => pixel.swap(0, 2),
            _ => {
                if let Some(color) = resvg::tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, a) {
                    let color = color.demultiply();
                    *pixel = [color.blue(), color.green(), color.red(), a];
                }
            }
        }
    }
    let buffer = image::RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_layers_leave_their_share_to_the_large_ones() {
        let shape = (600., 400.);
        let many = || std::iter::repeat_n((40., 30.), 999).chain([shape]);
        let sharp = |most| scale_for(shape, 4., most);
        assert_eq!(sharp(layer_budget(many(), 4.)), 4.);
        // Layers that need more than the budget share it, and no more than it.
        let large = vec![(4000., 2000.); 8];
        let most = layer_budget(large.iter().copied(), 4.);
        assert!((most - MOST_PIXELS / 8.).abs() < 1.);
        glint_platform::seeds::run("glint-tabs", "small_layers_leave_their_share", 50, |rng| {
            let side = |rng: &mut glint_platform::seeds::Rng| {
                f32::from(u16::try_from(1 + rng.below(3000)).unwrap())
            };
            let sizes: Vec<_> = (0..1 + rng.below(60))
                .map(|_| (side(rng), side(rng)))
                .collect();
            let most = layer_budget(sizes.iter().copied(), 3.);
            let used: f32 = sizes
                .iter()
                .map(|&(w, h)| w * h * scale_for((w, h), 3., most).powi(2))
                .sum();
            assert!(used <= MOST_PIXELS * 1.01, "{used}");
            // Nobody is held back while there is room.
            let held = sizes
                .iter()
                .any(|&s| scale_for(s, 3., most) < scale_for(s, 3., MOST_PIXELS));
            assert!(!held || used > MOST_PIXELS * 0.99, "{used}");
        });
    }

    #[test]
    fn a_layer_has_clear_pixels_around_it() {
        let svg = r#"<svg width="4" height="3" xmlns="http://www.w3.org/2000/svg"><rect width="4" height="3" fill="red"/></svg>"#;
        let drawing = Drawing::read(svg, &Fonts::load(&[])).unwrap();
        let pixels = drawing.layer(2.).unwrap();
        assert_eq!(pixels.size(0).width.0, 10);
        assert_eq!(pixels.size(0).height.0, 8);
        for (i, pixel) in pixels
            .as_bytes(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
        {
            let (x, y) = (i % 10, i / 10);
            let inside = (1..9).contains(&x) && (1..7).contains(&y);
            let expected = if inside { [0, 0, 255, 255] } else { [0; 4] };
            assert_eq!(*pixel, expected, "{x}, {y}");
        }
    }

    #[test]
    fn the_layer_reuses_its_storage_without_changing_any_pixel() {
        let mut pixmap = Pixmap::new(256, 1).unwrap();
        for (alpha, p) in (0..=255u8).zip(pixmap.pixels_mut()) {
            *p = resvg::tiny_skia::PremultipliedColorU8::from_rgba(
                alpha,
                alpha / 2,
                alpha / 3,
                alpha,
            )
            .unwrap();
        }
        let expected: Vec<_> = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.blue(), c.green(), c.red(), c.alpha()]
            })
            .collect();
        let buffer = pixmap.data().as_ptr();
        let pixels = image(pixmap, None).unwrap();
        let bytes = pixels.as_bytes(0).unwrap();
        assert_eq!(bytes, expected);
        assert_eq!(bytes.as_ptr(), buffer);
    }
}
