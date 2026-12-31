//! The samples of an icon pack: thirty files and folders with the icons Glint gives them.
//!
//! They lie side by side in one PNG, once for a dark window and once for a light one. Where a pack
//! has no icon for a sample, Glint shows its own, and so does the sample. The proportions are those
//! of `glint_ui::FileIcon`: a pack's icon fills the slot, Glint's own glyph is a little larger than
//! the slot and its folder a little smaller. In Glint a glyph may reach out of its slot. Here another
//! sample is beside it, so one whose drawing would be cut is moved, and made smaller if it has to be.
//!
//! GPUI draws an SVG with the machine's fonts. Here the drawing has to come out the same on every
//! machine, so this is a renderer beside it, on the same library: it knows only the fonts that Glint
//! carries, and opens nothing the SVG names.

use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};

use anyhow::{Context as _, Result, bail, ensure};
use glint_extensions::IconTheme;
use glint_platform::num::saturate;
use glint_theme::Theme;
use glint_ui::style::sizes;
use glint_ui::{FileType, IconName};
use gpui_kit::{AssetSource as _, Hsla, Pixels, Rgba};
use image::ImageFormat;
use image::imageops::{self, FilterType};
use resvg::tiny_skia::{ColorU8, IntSize, Pixmap, PixmapPaint, Transform};
use resvg::usvg;
use resvg::usvg::fontdb::Database;

use crate::inside;

/// The side of one sample in the picture, in pixels: Glint's 16 px slot, two and a half times over.
const SIDE: u32 = 40;
/// The same as a length.
const SIDE_F: f32 = 40.;
/// The largest icon file read, as in Glint.
const MAX_ICON_BYTES: u64 = 1024 * 1024;
/// The longest side of a raster picture that is decoded, be it an icon or a picture inside an SVG: a
/// small file can unpack into gigabytes.
const MAX_ICON_SIDE: u32 = 4096;
/// The largest picture the site takes. It refuses the whole file for one that is larger, so a pack
/// that would make one is left out here.
const MAX_PICTURE_BYTES: usize = 100_000;

/// What a sample shows.
enum Sample {
    Folder {
        name: &'static str,
        open: bool,
    },
    File {
        name: &'static str,
        /// The language Glint detects, by which a pack may choose the icon.
        language: Option<&'static str>,
    },
}

const fn folder(name: &'static str) -> Sample {
    Sample::Folder { name, open: false }
}

const fn file(name: &'static str, language: &'static str) -> Sample {
    Sample::File {
        name,
        language: Some(language),
    }
}

const fn plain(name: &'static str) -> Sample {
    Sample::File {
        name,
        language: None,
    }
}

/// How many samples there are.
pub const COUNT: usize = 30;

/// The samples, in the picture's order. The languages are written down, so that the program does not
/// carry every grammar of Glint; a test holds them to what Glint detects.
const SAMPLES: [Sample; COUNT] = [
    Sample::Folder {
        name: "src",
        open: true,
    },
    folder("components"),
    folder("tests"),
    folder("public"),
    folder("docs"),
    folder("assets"),
    folder(".github"),
    folder("node_modules"),
    file("App.tsx", "typescriptreact"),
    file("index.ts", "typescript"),
    file("theme.test.ts", "typescript"),
    file("server.js", "javascript"),
    file("main.py", "python"),
    file("lib.rs", "rust"),
    file("main.go", "go"),
    file("styles.css", "css"),
    file("index.html", "html"),
    file("schema.sql", "sql"),
    file("package.json", "json"),
    file("tsconfig.json", "jsonc"),
    file("Cargo.toml", "toml"),
    file("Dockerfile", "dockerfile"),
    file("deploy.yml", "yaml"),
    file("README.md", "markdown"),
    file(".gitignore", "ignore"),
    file(".env", "dotenv"),
    file("logo.svg", "xml"),
    plain("photo.png"),
    plain("teaser.mp4"),
    plain("LICENSE"),
];

/// The names of the samples, in the picture's order; a folder's ends with a slash.
pub fn names() -> [String; COUNT] {
    SAMPLES.map(|sample| match sample {
        Sample::Folder { name, .. } => format!("{name}/"),
        Sample::File { name, .. } => name.to_string(),
    })
}

/// The language given for the sample file `name`.
pub fn language(name: &str) -> Option<&'static str> {
    SAMPLES.iter().find_map(|sample| match sample {
        Sample::File {
            name: known,
            language,
        } if *known == name => *language,
        _ => None,
    })
}

/// The samples in Glint's own icons, for a dark window or a `light` one: a PNG.
pub fn own(light: bool) -> Result<Vec<u8>> {
    sheet(light, |_| Ok(None))
}

/// The samples in the icons of `icons`, whose files are in the folder `root`, for a dark window or a
/// `light` one: a PNG.
pub fn pack(icons: &IconTheme, root: &Path, light: bool) -> Result<Vec<u8>> {
    let png = sheet(light, |sample| {
        let icon = match *sample {
            Sample::Folder { name, open } => icons.folder(name, open, false, light),
            Sample::File { name, language } => icons.file(name, language, light),
        };
        icon.map(|path| read(root, &path)).transpose()
    })?;
    ensure!(
        png.len() <= MAX_PICTURE_BYTES,
        "the picture of its icons has {} bytes, more than the {MAX_PICTURE_BYTES} that the site takes",
        png.len()
    );
    Ok(png)
}

/// The picture of every sample: what `icon` gives for it, else Glint's own.
fn sheet(light: bool, icon: impl Fn(&Sample) -> Result<Option<Pixmap>>) -> Result<Vec<u8>> {
    let theme = if light { Theme::light() } else { Theme::dark() };
    let mut sheet = pixmap(SIDE * saturate::<u32>(COUNT), SIDE)?;
    let line = pixmap(SIDE, 1)?.data().len();
    for (place, sample) in SAMPLES.iter().enumerate() {
        let tile = match icon(sample)? {
            Some(tile) => tile,
            None => glints_own(sample, &theme)?,
        };
        // Row by row, so that nothing of an icon gets into the sample beside it.
        for (from, to) in tile
            .data()
            .chunks_exact(line)
            .zip(sheet.data_mut().chunks_exact_mut(line * COUNT))
        {
            to[place * line..][..line].copy_from_slice(from);
        }
    }
    sheet.encode_png().context("the picture of the samples")
}

fn pixmap(width: u32, height: u32) -> Result<Pixmap> {
    Pixmap::new(width, height).context("no memory for a picture")
}

/// Glint's own icon for `sample` on `theme`: a glyph or a folder in one color.
fn glints_own(sample: &Sample, theme: &Theme) -> Result<Pixmap> {
    match *sample {
        Sample::Folder { open, .. } => {
            let icon = if open {
                IconName::FolderOpen
            } else {
                IconName::Folder
            };
            tinted(&icon.path(), sizes::ICON_SM, theme.text.muted)
        }
        Sample::File { name, .. } => {
            // Set once and kept: the app does the same with its own detection.
            glint_ui::set_language_detector(language);
            let kind = FileType::from_path(name);
            tinted(&kind.icon_path(), sizes::FILE_GLYPH, kind.color(theme))
        }
    }
}

/// The icon of Glint at `path` in one color, `size` large in a slot of `sizes::FILE_ICON`. Of such an
/// icon GPUI takes only the shape.
fn tinted(path: &str, size: Pixels, color: Hsla) -> Result<Pixmap> {
    let svg = glint_ui::Assets
        .load(path)?
        .with_context(|| format!("Glint has no icon {path}"))?;
    let tree = tree(&svg)?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let shape = tree.root().abs_stroke_bounding_box();
    // A pixel stays free on each side.
    let room = SIDE_F - 2.;
    let scale = (size / sizes::FILE_ICON * SIDE_F / width.max(height))
        .min(room / shape.width())
        .min(room / shape.height());
    // In the middle by its own size, then moved by what the shape sticks out.
    let start = |length: f32, from: f32, to: f32| {
        let start = (SIDE_F - length * scale) / 2.;
        // Not `clamp`: for a shape that fills the room the two ends differ by a rounding error.
        start.min(1. + room - to * scale).max(1. - from * scale)
    };
    let mut tile = pixmap(SIDE, SIDE)?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale).post_translate(
            start(width, shape.left(), shape.right()),
            start(height, shape.top(), shape.bottom()),
        ),
        &mut tile.as_mut(),
    );
    let color = Rgba::from(color);
    let [r, g, b, a] = [color.r, color.g, color.b, color.a];
    let byte = |value: f32| saturate::<u8>((value * 255.).round());
    for pixel in tile.pixels_mut() {
        let alpha = byte(f32::from(pixel.alpha()) / 255. * a);
        *pixel = ColorU8::from_rgba(byte(r), byte(g), byte(b), alpha).premultiply();
    }
    Ok(tile)
}

/// The icon file of a pack at `path`, drawn as large as the sample.
fn read(root: &Path, path: &Path) -> Result<Pixmap> {
    let path = inside(root, path)?;
    let name = || path.display().to_string();
    let size = std::fs::metadata(&path).with_context(name)?.len();
    ensure!(
        size <= MAX_ICON_BYTES,
        "{}: {size} bytes are too many for an icon",
        path.display()
    );
    let bytes = std::fs::read(&path).with_context(name)?;
    let is_svg = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));
    if is_svg {
        drawn(&bytes)
    } else {
        decoded(&bytes)
    }
    .with_context(name)
}

/// The fonts Glint carries, which stand for whatever font an icon names: the machine's own are never
/// asked for, so that a text is the same picture everywhere.
static FONTS: LazyLock<Arc<Database>> = LazyLock::new(|| {
    const FAMILY: &str = "JetBrains Mono";
    let mut fonts = Database::new();
    for font in [
        include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf").as_slice(),
        include_bytes!("../../../assets/fonts/JetBrainsMono-Italic.ttf"),
        include_bytes!("../../../assets/fonts/JetBrainsMono-Medium.ttf"),
        include_bytes!("../../../assets/fonts/JetBrainsMono-SemiBold.ttf"),
        include_bytes!("../../../assets/fonts/JetBrainsMono-Bold.ttf"),
        include_bytes!("../../../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
    ] {
        fonts.load_font_data(font.to_vec());
    }
    // A family that is not there becomes the serif one, in the default way of choosing a font.
    fonts.set_serif_family(FAMILY);
    fonts.set_sans_serif_family(FAMILY);
    fonts.set_monospace_family(FAMILY);
    fonts.set_cursive_family(FAMILY);
    fonts.set_fantasy_family(FAMILY);
    Arc::new(fonts)
});

/// Reads an SVG. Of the files that it names none is opened: only a picture written into the SVG
/// itself is drawn, and that one is held to what a raster icon is. The renderer leaves out a picture
/// that it cannot read and says nothing, so a broken one is looked for here.
fn tree(svg: &[u8]) -> Result<usvg::Tree> {
    let refused = AtomicBool::new(false);
    let by_default = usvg::ImageHrefResolver::default_data_resolver();
    let options = usvg::Options {
        fontdb: FONTS.clone(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|kind, data, options| {
                let picture = by_default(kind, data, options).filter(is_whole);
                if picture.is_none() {
                    refused.store(true, Ordering::Relaxed);
                }
                picture
            }),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(svg, &options)?;
    ensure!(
        !refused.load(Ordering::Relaxed),
        "a picture inside it is broken, or larger than {MAX_ICON_SIDE} pixels"
    );
    Ok(tree)
}

/// Whether a picture inside an SVG can be drawn: an SVG has been read by now, and a raster one has the
/// format that it is said to have, and all of its pixels.
fn is_whole(picture: &usvg::ImageKind) -> bool {
    let (format, bytes) = match picture {
        usvg::ImageKind::SVG(_) => return true,
        usvg::ImageKind::PNG(bytes) => (ImageFormat::Png, bytes),
        usvg::ImageKind::JPEG(bytes) => (ImageFormat::Jpeg, bytes),
        usvg::ImageKind::GIF(bytes) => (ImageFormat::Gif, bytes),
        usvg::ImageKind::WEBP(bytes) => (ImageFormat::WebP, bytes),
    };
    raster(bytes).is_ok_and(|raster| raster.format() == Some(format) && raster.decode().is_ok())
}

/// An SVG in the middle of a sample and as large as it. What it draws outside its own bounds is cut,
/// as in Glint.
fn drawn(svg: &[u8]) -> Result<Pixmap> {
    let tree = tree(svg)?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = SIDE_F / width.max(height);
    let side = |length: f32| saturate::<u32>((length * scale).ceil()).clamp(1, SIDE);
    let mut picture = pixmap(side(width), side(height))?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut picture.as_mut(),
    );
    centered(&picture)
}

/// `bytes` as a picture in one of the formats GPUI reads, which is not decoded yet and is not decoded
/// at all when a side of it is longer than an icon's.
fn raster(bytes: &[u8]) -> Result<image::ImageReader<Cursor<&[u8]>>> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_ICON_SIDE);
    limits.max_image_height = Some(MAX_ICON_SIDE);
    reader.limits(limits);
    Ok(reader)
}

/// `picture`, which is not larger than a sample, in the middle of one.
fn centered(picture: &Pixmap) -> Result<Pixmap> {
    let start = |length: u32| saturate::<i32>((SIDE - length) / 2);
    let mut tile = pixmap(SIDE, SIDE)?;
    tile.draw_pixmap(
        start(picture.width()),
        start(picture.height()),
        picture.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    Ok(tile)
}

/// A PNG, or another picture GPUI reads, in the middle of a sample and as large as it.
fn decoded(bytes: &[u8]) -> Result<Pixmap> {
    let mut picture = raster(bytes)?.decode()?.into_rgba8();
    let (width, height) = picture.dimensions();
    if width == 0 || height == 0 {
        bail!("the picture is empty");
    }
    // A clear pixel has a color too, often black. Multiplied by its transparency first, it leaves no
    // dark edge when the picture is made smaller.
    for pixel in picture.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let color = ColorU8::from_rgba(r, g, b, a).premultiply();
        pixel.0 = [color.red(), color.green(), color.blue(), color.alpha()];
    }
    let longer = width.max(height);
    let scaled = |length: u32| (length * SIDE).div_ceil(longer);
    let (width, height) = (scaled(width), scaled(height));
    let small = imageops::resize(&picture, width, height, FilterType::Triangle);
    let small = IntSize::from_wh(width, height)
        .and_then(|size| Pixmap::from_vec(small.into_raw(), size))
        .context("the picture could not be made smaller")?;
    centered(&small)
}
