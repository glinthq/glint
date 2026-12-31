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
pub(super) struct Fonts(Arc<Database>);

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
        for face in SYSTEM.faces() {
            fonts.push_face_info(face.clone());
        }
        fonts.set_serif_family(SYSTEM.family_name(&Family::Serif));
        fonts.set_sans_serif_family(SYSTEM.family_name(&Family::SansSerif));
        fonts.set_monospace_family(SYSTEM.family_name(&Family::Monospace));
        fonts.set_cursive_family(SYSTEM.family_name(&Family::Cursive));
        fonts.set_fantasy_family(SYSTEM.family_name(&Family::Fantasy));
        Self(Arc::new(fonts))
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
        let (w, h) = self.size();
        wanted
            .max(LEAST_SCALE)
            .min(LONGEST / w.max(h))
            .min((MOST_PIXELS / (w * h)).sqrt())
    }

    /// Its pixels at `scale` ([`Drawing::raster_scale`]), with the color `under`, taken as opaque, under
    /// them or with nothing; `None` when it is too thin to have any.
    pub(super) fn raster(&self, scale: f32, under: Option<Hsla>) -> Option<Arc<RenderImage>> {
        let (w, h) = self.size();
        let pixels = |side: f32| saturate::<u32>((side * scale).round().max(1.));
        let (width, height) = (pixels(w), pixels(h));
        let mut pixmap = Pixmap::new(width, height)?;
        let fill = Transform::from_scale(width as f32 / w, height as f32 / h);
        resvg::render(&self.0, fill, &mut pixmap.as_mut());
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
        let mut bgra = Vec::with_capacity(pixmap.data().len());
        for pixel in pixmap.pixels() {
            let color = pixel.demultiply();
            bgra.extend([color.blue(), color.green(), color.red(), color.alpha()]);
        }
        let buffer = image::RgbaImage::from_raw(width, height, bgra)?;
        Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
    }
}
