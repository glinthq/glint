//! Images and other media, opened in a viewer instead of the "Binary file" placeholder
//! (as VS Code's image preview).
//!
//! - **Images** (every format GPUI decodes: PNG, JPEG, GIF, WebP, BMP, ICO, TIFF, TGA,
//!   QOI, …; on macOS also AVIF, HEIC/HEIF, JPEG XL, JPEG 2000, PSD, ICNS and camera
//!   RAW through the system decoder, which also retries files GPUI's decoder rejects):
//!   fitted to the view (small ones keep their size), or zoomed: a pinch on the
//!   trackpad, ⌘ or Ctrl with the scroll wheel, − / + in the toolbar and on the
//!   keyboard (0 fits, 1 is 100%), a click (⌥-click zooms out). A zoom keeps the
//!   point under the pointer where it is. A zoomed image moves with a two-finger
//!   scroll or a drag. The toolbar shows the size in pixels and bytes and the
//!   format.
//! - **SVG**: the same viewer, the vector image rasterized in the background at the
//!   screen's density × the zoom (so it stays sharp zoomed in); Open as Text opens it
//!   in the editor.
//! - **Audio** (MP3, WAV, Ogg Vorbis/Opus, FLAC, M4A/AAC, AIFF, CAF): played in the
//!   tab — see [`audio`].
//! - **Video** (MP4, M4V, MOV, 3GP through AVFoundation; WebM and MKV through
//!   `glint-video`'s own pipeline): played in the tab — see [`video`].
//! - **PDF**, and audio or video no decoder reads: the view says what the file is and
//!   offers Open in Default App.
//!
//! A right click (or ⌘C for the first item) offers **Copy** — the picture itself
//! goes to the clipboard, as its own file when every app reads the format (PNG,
//! JPEG, GIF, TIFF), else as a PNG of what is shown — **Save As…**, Copy Path and
//! Reveal in Finder (the file manager of the system Glint runs on).
//!
//! Every media view has **Open as Binary**: the tab becomes the text editor with the
//! file opened anyway (read-only, as a binary file opens).

mod audio;
mod video;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glint_kit::button::Button;
use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::menu::PopupMenuItem;
use glint_l10n::tr;
use glint_platform::num::saturate;
use glint_ui::Says as _;
use glint_ui::{EmptyState, FileIcon, IconButton, IconName};
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, DispatchPhase, EventEmitter, FocusHandle, Focusable,
    FontWeight, HitboxBehavior, ImgResourceLoader, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement, PinchEvent, Pixels,
    Point, Render, RenderImage, Resource, ScrollDelta, ScrollEvent, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, StyledImage as _, Subscription, Window, canvas, div, img,
    point, prelude::FluentBuilder as _, px,
};

use glint_base::item::{ItemEvent, Request, TabIcon, TabItem, display_path};
use glint_base::notifications::Notification;
use glint_base::persistence::SerializedItem;

/// What a media file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    /// Shown in the viewer.
    Image,
    /// A vector image: shown in the viewer, rasterized at the screen's density and the
    /// zoom (its "Open as Text" opens the editor).
    Svg,
    /// Opened in the default app.
    Video,
    /// Played in the tab when a decoder reads it, else opened in the default app.
    Audio,
    /// Opened in the default app.
    Pdf,
}

/// Formats GPUI's image decoder reads (its `image` crate features).
const IMAGE: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "ico", "tif", "tiff", "tga", "qoi",
    "dds", "exr", "hdr", "pnm", "pbm", "pgm", "ppm",
];
const VIDEO: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "flv", "mpeg", "mpg", "3gp", "ogv",
];
const AUDIO: &[&str] = &[
    "mp3", "wav", "wave", "ogg", "oga", "opus", "flac", "m4a", "m4b", "aac", "aif", "aiff", "aifc",
    "caf", "wma", "mid", "midi",
];

/// The media kind of `path` by its extension (`None`: a text or other file).
pub fn media_kind(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let ext = ext.as_str();
    // An image only a system decoder reads is an image on every platform: where
    // there is no such decoder the tab says so, instead of showing bytes as text.
    if IMAGE.contains(&ext) || glint_media::image::needs_system_decoder(ext) {
        Some(MediaKind::Image)
    } else if ext == "svg" {
        Some(MediaKind::Svg)
    } else if VIDEO.contains(&ext) {
        Some(MediaKind::Video)
    } else if AUDIO.contains(&ext) {
        Some(MediaKind::Audio)
    } else if ext == "pdf" {
        Some(MediaKind::Pdf)
    } else {
        None
    }
}

/// Whether this build has a decoder for the image at `path`: GPUI's own, or the
/// system's for the formats that take one.
fn decodes_here(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_none_or(|ext| {
        !glint_media::image::needs_system_decoder(ext) || glint_media::image::is_system_image(ext)
    })
}

/// What the tab says about a file it cannot play or show. Video and the images of
/// a system decoder work on macOS only so far: elsewhere the text says so.
fn unsupported_description(kind: MediaKind, platform: glint_theme::Platform) -> String {
    let here_only = matches!(kind, MediaKind::Video | MediaKind::Image) && !platform.is_mac();
    if here_only {
        format!("Glint cannot show it on {platform} yet; open it in the default app.")
    } else {
        "Glint cannot play or show it; open it in the default app.".to_string()
    }
}

/// The format an image file goes to the clipboard as when it goes as it is: the
/// ones every app pastes. Everything else is copied as a PNG.
fn clipboard_format(extension: &str) -> Option<gpui_kit::ImageFormat> {
    Some(match extension {
        "png" => gpui_kit::ImageFormat::Png,
        "jpg" | "jpeg" | "jpe" | "jfif" => gpui_kit::ImageFormat::Jpeg,
        "gif" => gpui_kit::ImageFormat::Gif,
        "tif" | "tiff" => gpui_kit::ImageFormat::Tiff,
        _ => return None,
    })
}

/// A PNG of BGRA pixels (the layout of GPUI's rasters).
fn png_from_bgra(bgra: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut rgba = bgra.to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let image = ::image::RgbaImage::from_raw(width, height, rgba)?;
    let mut png = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut png),
            ::image::ImageFormat::Png,
        )
        .ok()?;
    Some(png)
}

/// Zoom levels of − / + (VS Code's image preview steps).
const ZOOM_STEPS: &[f32] = &[
    0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.5, 2.0, 3.0, 5.0, 7.0, 10.0, 15.0, 20.0,
];
/// Room around an image in the view.
const PADDING: f32 = 24.;
/// The closest a pinch or the wheel zooms in (the last of [`ZOOM_STEPS`]).
const MAX_ZOOM: f32 = 20.;
/// The farthest they zoom out, unless fitting the view takes less.
const MIN_ZOOM: f32 = 0.1;
/// How much a wheel zooms per pixel scrolled (a notch of a mouse wheel is about
/// a tenth; a trackpad swipe is smooth).
const WHEEL_ZOOM: f32 = 0.005;
/// A press that moves farther than this is a drag, not a click.
const DRAG_SLOP: f32 = 4.;

/// Where an image `image` wide (or tall) starts in a view `view` wide: in the
/// middle while it fits, at the padding once it does not (so all of it can be
/// scrolled to).
fn image_start(view: f32, image: f32) -> f32 {
    ((view - image) / 2.).max(PADDING)
}

/// A drag that moves a zoomed image.
#[derive(Clone, Copy)]
struct Pan {
    /// Where the button went down.
    from: Point<Pixels>,
    /// The scroll offset then.
    offset: Point<Pixels>,
    /// It has moved far enough to be a drag.
    moved: bool,
}

/// How an image is sized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// Fitted to the view, never enlarged.
    Fit,
    /// This many view pixels per image pixel.
    Scale(f32),
}

/// A media file's tab. See the [module docs](self).
pub struct MediaItem {
    path: PathBuf,
    root: Option<PathBuf>,
    kind: MediaKind,
    zoom: Zoom,
    bytes: Option<u64>,
    focus_handle: FocusHandle,
    /// The view's size at the last frame (the scale "Fit" gives, for − / +).
    view: Rc<Cell<gpui_kit::Size<Pixels>>>,
    /// Where a zoomed image is scrolled to.
    scroll: ScrollHandle,
    /// The size of the picture shown (its pixels, an SVG's units), for the keys.
    picture: Option<(f32, f32)>,
    /// A drag moving the image.
    pan: Option<Pan>,
    /// An SVG rasterized for the current zoom.
    svg: SvgRaster,
    /// An image decoded by the system decoder.
    system: SystemRaster,
    /// The image as GPUI decoded it (what Copy turns into a PNG for formats
    /// other apps don't read).
    shown: Option<Arc<RenderImage>>,
    /// The player of a playable audio file.
    audio: Option<audio::AudioState>,
    /// The player of a playable video file.
    video: Option<video::VideoState>,
    /// Frees the rasters' GPU memory when the tab closes.
    _release: Subscription,
}

/// An image the system decoder decoded: one only it reads (AVIF, HEIC, RAW, …), or
/// one GPUI's decoder rejected.
#[derive(Default)]
struct SystemRaster {
    started: bool,
    image: Option<Arc<RenderImage>>,
    /// The image's full size (the raster may be scaled down).
    pixels: Option<(u32, u32)>,
    error: Option<SharedString>,
    _task: Option<gpui_kit::Task<()>>,
}

/// The longest side of a system-decoded raster: a 45-megapixel RAW is shown from a
/// scaled-down copy instead of a quarter gigabyte of texture.
const MAX_SYSTEM_PIXELS: u32 = 8192;

/// An SVG's raster and the work to redo it at a new scale.
#[derive(Default)]
struct SvgRaster {
    /// Device pixels per SVG pixel the image was drawn at.
    scale: f32,
    image: Option<Arc<gpui_kit::RenderImage>>,
    /// The SVG's own size (its pixels at scale 1).
    intrinsic: Option<(f32, f32)>,
    error: Option<SharedString>,
    /// The scale being rendered.
    pending: Option<f32>,
    _task: Option<gpui_kit::Task<()>>,
}

/// The largest raster side for an SVG (a zoomed-in SVG is drawn at most this big).
const MAX_SVG_PIXELS: f32 = 4096.;

impl EventEmitter<ItemEvent> for MediaItem {}

impl Focusable for MediaItem {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MediaItem {
    /// A viewer of `path`, which is of `kind`.
    // One stat for the file's size when a media tab opens.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub fn new(
        path: PathBuf,
        kind: MediaKind,
        root: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let bytes = std::fs::metadata(&path).ok().map(|m| m.len());
        let playable = kind == MediaKind::Audio
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(glint_media::audio::can_play);
        let audio = playable.then(|| audio::AudioState::new(&path, cx));
        let video = (kind == MediaKind::Video && glint_video::can_play(&path))
            .then(|| video::VideoState::new(&path));
        // Rasters live in the window's texture atlas until dropped from it.
        let release = cx.on_release(|this, cx| {
            for image in [this.svg.image.take(), this.system.image.take()]
                .into_iter()
                .flatten()
            {
                cx.drop_image(image, None);
            }
        });
        Self {
            path,
            root,
            kind,
            zoom: Zoom::Fit,
            bytes,
            focus_handle: cx.focus_handle(),
            view: Rc::new(Cell::new(gpui_kit::Size::default())),
            scroll: ScrollHandle::new(),
            picture: None,
            pan: None,
            svg: SvgRaster::default(),
            system: SystemRaster::default(),
            shown: None,
            audio,
            video,
            _release: release,
        }
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What it is.
    pub fn kind(&self) -> MediaKind {
        self.kind
    }

    /// The full size of an image the system decoder decoded.
    pub fn system_image_size(&self) -> Option<(u32, u32)> {
        self.system.pixels
    }

    /// The current zoom.
    pub fn zoom(&self) -> Zoom {
        self.zoom
    }

    /// Sets the zoom.
    pub fn set_zoom(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        self.zoom = zoom;
        cx.notify();
    }

    /// The scale an image of `size` image pixels shows at under "Fit".
    fn fit_scale(&self, size: (f32, f32)) -> f32 {
        let view = self.view.get();
        let (w, h) = (
            (f32::from(view.width) - 2. * PADDING).max(1.),
            (f32::from(view.height) - 2. * PADDING).max(1.),
        );
        (w / size.0.max(1.)).min(h / size.1.max(1.)).min(1.)
    }

    /// One step in (`+1`) or out (`-1`) from the current scale, about the
    /// middle of the view.
    pub fn step_zoom(&mut self, direction: i32, size: Option<(f32, f32)>, cx: &mut Context<Self>) {
        self.step_zoom_at(direction, size, None, cx);
    }

    /// The scale the image shows at.
    fn scale(&self, size: Option<(f32, f32)>) -> f32 {
        match self.zoom {
            Zoom::Scale(scale) => scale,
            Zoom::Fit => size.map_or(1., |s| self.fit_scale(s)),
        }
    }

    /// Where the image is scrolled to (zero or negative, as a scroll offset is).
    pub fn scroll_offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }

    /// Zooms to `scale`, keeping the image's point under `anchor` (a position
    /// in the window; the middle of the view without one) where it is.
    pub fn zoom_at(
        &mut self,
        scale: f32,
        anchor: Option<Point<Pixels>>,
        size: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        let old = self.scale(size);
        // Fitting a very large image may take less than the least step.
        let least = size.map_or(MIN_ZOOM, |s| self.fit_scale(s).min(MIN_ZOOM));
        let scale = scale.clamp(least, MAX_ZOOM);
        if let Some((w, h)) = size {
            let view = self.scroll.bounds();
            let anchor = anchor.map_or(
                (
                    f32::from(view.size.width) / 2.,
                    f32::from(view.size.height) / 2.,
                ),
                |at| {
                    (
                        f32::from(at.x - view.origin.x),
                        f32::from(at.y - view.origin.y),
                    )
                },
            );
            let offset = self.scroll.offset();
            let axis = |anchor: f32, view: f32, image: f32, offset: f32| {
                // The image's own point under the anchor, then where the
                // content has to be for it to be there at the new scale.
                let at = (anchor - offset - image_start(view, image * old)) / old.max(f32::EPSILON);
                let wanted = anchor - image_start(view, image * scale) - at * scale;
                let farthest = (image * scale + 2. * PADDING - view).max(0.);
                wanted.clamp(-farthest, 0.)
            };
            self.scroll.set_offset(point(
                px(axis(
                    anchor.0,
                    f32::from(view.size.width),
                    w,
                    f32::from(offset.x),
                )),
                px(axis(
                    anchor.1,
                    f32::from(view.size.height),
                    h,
                    f32::from(offset.y),
                )),
            ));
        }
        self.set_zoom(Zoom::Scale(scale), cx);
    }

    /// Fits the image to the view again.
    pub fn zoom_to_fit(&mut self, cx: &mut Context<Self>) {
        self.scroll.set_offset(Point::default());
        self.set_zoom(Zoom::Fit, cx);
    }

    /// A pinch on the trackpad: its delta is the share to grow or shrink by.
    pub fn pinch(&mut self, event: &PinchEvent, size: Option<(f32, f32)>, cx: &mut Context<Self>) {
        let scale = self.scale(size) * (1. + event.delta);
        self.zoom_at(scale, Some(event.position), size, cx);
    }

    /// ⌘ or Ctrl with the wheel: up zooms in, down out.
    pub fn wheel_zoom(
        &mut self,
        event: &ScrollEvent,
        size: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        let scrolled = match event.delta {
            ScrollDelta::Pixels(delta) => f32::from(delta.y),
            ScrollDelta::Lines(delta) => delta.y * 20.,
        };
        if scrolled == 0. {
            return;
        }
        let scale = self.scale(size) * (scrolled * WHEEL_ZOOM).exp();
        self.zoom_at(scale, Some(event.position), size, cx);
    }

    /// A drag moves the image with the pointer.
    fn pan_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(pan) = &mut self.pan else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            self.pan = None;
            cx.notify();
            return;
        }
        let moved = event.position - pan.from;
        if !pan.moved && f32::from(moved.x).hypot(f32::from(moved.y)) <= DRAG_SLOP {
            return;
        }
        pan.moved = true;
        let offset = pan.offset + moved;
        self.scroll
            .set_offset(point(offset.x.min(px(0.)), offset.y.min(px(0.))));
        cx.notify();
    }

    /// One step in (`+1`) or out (`-1`) from the current scale, about `anchor`.
    fn step_zoom_at(
        &mut self,
        direction: i32,
        size: Option<(f32, f32)>,
        anchor: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let current = self.scale(size);
        let next = if direction > 0 {
            ZOOM_STEPS
                .iter()
                .copied()
                .find(|s| *s > current + 1e-3)
                .unwrap_or(current)
        } else {
            ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|s| *s < current - 1e-3)
                .unwrap_or(current)
        };
        self.zoom_at(next, anchor, size, cx);
    }

    /// The viewer's own keys for a picture: + and − step the zoom, 0 fits, 1 is
    /// 100%. (⌘+ and ⌘− zoom the whole window, as everywhere.)
    fn zoom_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;
        if !self.is_picture() || m.platform || m.control || m.alt {
            return false;
        }
        let size = self.picture;
        match keystroke.key.as_str() {
            "=" | "+" => self.step_zoom(1, size, cx),
            "-" => self.step_zoom(-1, size, cx),
            "0" => self.zoom_to_fit(cx),
            "1" => self.zoom_at(1., None, size, cx),
            _ => return false,
        }
        true
    }

    fn info(&self, pixels: Option<(u32, u32)>) -> String {
        let mut parts = Vec::new();
        if let Some((w, h)) = pixels {
            parts.push(format!("{w} × {h}"));
        }
        if let Some(audio) = &self.audio {
            parts.extend(audio.details());
        }
        if let Some(video) = &self.video {
            parts.extend(video.details().1);
        }
        if let Some(bytes) = self.bytes {
            parts.push(glint_editor::io::human_size(bytes));
        }
        if let Some(ext) = self.path.extension() {
            parts.push(ext.to_string_lossy().to_uppercase());
        }
        parts.join(" · ")
    }

    /// Rasterizes the SVG (in the background) when the zoom or the screen asks for a
    /// sharper or smaller raster than the one shown (more than a quarter off).
    fn ensure_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.svg.error.is_some() {
            return;
        }
        let display = match (self.zoom, self.svg.intrinsic) {
            (Zoom::Scale(zoom), _) => zoom,
            (Zoom::Fit, Some(size)) => self.fit_scale(size),
            (Zoom::Fit, None) => 1.,
        };
        let mut wanted = window.scale_factor() * display;
        if let Some((w, h)) = self.svg.intrinsic {
            wanted = wanted.min(MAX_SVG_PIXELS / w.max(h).max(1.));
        }
        let wanted = wanted.max(0.05);
        let current = self.svg.pending.unwrap_or(self.svg.scale);
        let shown = self.svg.image.is_some() || self.svg.pending.is_some();
        if shown && current > 0. && (wanted / current - 1.).abs() < 0.25 {
            return;
        }
        self.svg.pending = Some(wanted);
        let path = self.path.clone();
        let renderer = cx.svg_renderer();
        let raster = cx.background_spawn(async move {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            renderer
                .render_single_frame(&bytes, wanted)
                .map_err(|e| e.to_string())
        });
        self.svg._task = Some(cx.spawn(async move |this, cx| {
            let result = raster.await;
            this.update(cx, |this, cx| {
                this.svg.pending = None;
                match result {
                    Ok(image) => {
                        let size = image.size(0);
                        this.svg.intrinsic = Some((
                            size.width.0.max(1) as f32 / wanted,
                            size.height.0.max(1) as f32 / wanted,
                        ));
                        this.svg.scale = wanted;
                        if let Some(old) = this.svg.image.replace(image) {
                            cx.drop_image(old, None);
                        }
                    }
                    Err(error) => this.svg.error = Some(error.into()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Decodes the image with the system decoder in the background (once).
    fn ensure_system_raster(&mut self, cx: &mut Context<Self>) {
        if self.system.started {
            return;
        }
        self.system.started = true;
        let path = self.path.clone();
        let decoded = cx.background_spawn(async move {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let image =
                glint_media::image::decode(&bytes, MAX_SYSTEM_PIXELS).map_err(|e| e.to_string())?;
            let pixels = (image.source_width, image.source_height);
            let buffer = ::image::RgbaImage::from_raw(image.width, image.height, image.bgra)
                .ok_or_else(|| "the decoded image has the wrong size".to_string())?;
            let frame = ::image::Frame::new(buffer);
            Ok::<_, String>((Arc::new(RenderImage::new([frame])), pixels))
        });
        self.system._task = Some(cx.spawn(async move |this, cx| {
            let result = decoded.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((image, pixels)) => {
                        this.system.image = Some(image);
                        this.system.pixels = Some(pixels);
                    }
                    Err(error) => this.system.error = Some(error.into()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Whether the tab shows a picture (so Copy has something to copy).
    pub fn is_picture(&self) -> bool {
        matches!(self.kind, MediaKind::Image | MediaKind::Svg) && !self.undecodable()
    }

    /// An image in a format only a system decoder reads (HEIC, AVIF, camera RAW),
    /// on a system where Glint has no such decoder yet.
    fn undecodable(&self) -> bool {
        self.kind == MediaKind::Image && !decodes_here(&self.path)
    }

    /// Puts the picture on the clipboard: the file's own bytes when every app
    /// reads the format, else a PNG of the raster shown.
    pub fn copy_image(&mut self, cx: &mut Context<Self>) {
        if !self.is_picture() {
            return;
        }
        let as_file = self
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(|ext| clipboard_format(&ext.to_ascii_lowercase()));
        let raster = self
            .system
            .image
            .clone()
            .or_else(|| self.svg.image.clone())
            .or_else(|| self.shown.clone());
        let path = self.path.clone();
        let encoded = cx.background_spawn(async move {
            if let Some(format) = as_file {
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                return Ok(gpui_kit::Image::from_bytes(format, bytes));
            }
            let raster = raster.ok_or_else(|| "the image is not loaded yet".to_string())?;
            let size = raster.size(0);
            let bgra = raster
                .as_bytes(0)
                .ok_or_else(|| "the image has no pixels".to_string())?;
            let png = png_from_bgra(bgra, saturate(size.width.0), saturate(size.height.0))
                .ok_or_else(|| "the image could not be encoded".to_string())?;
            Ok::<_, String>(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, png))
        });
        cx.spawn(async move |this, cx| {
            let result = encoded.await;
            this.update(cx, |_, cx| match result {
                Ok(image) => {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(&image));
                    cx.emit(ItemEvent::Notify(Notification::success("Image copied")));
                }
                Err(error) => cx.emit(ItemEvent::Notify(
                    Notification::error("Could not copy the image").message(error),
                )),
            })
            .ok();
        })
        .detach();
    }

    /// Asks where, then saves a copy of the file there.
    pub fn save_as(&mut self, cx: &mut Context<Self>) {
        let directory = self
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let chosen = cx.prompt_for_new_path(&directory, name.as_deref());
        let source = self.path.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(target))) = chosen.await else {
                return;
            };
            if target == source {
                return;
            }
            let copy = cx
                .background_spawn(async move { std::fs::copy(&source, &target).map(|_| target) })
                .await;
            this.update(cx, |_, cx| {
                cx.emit(ItemEvent::Notify(match copy {
                    Ok(target) => Notification::success(format!(
                        "Saved {}",
                        target
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    )),
                    Err(error) => {
                        Notification::error("Could not save the file").message(error.to_string())
                    }
                }));
            })
            .ok();
        })
        .detach();
    }

    fn copy_path(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
            self.path.display().to_string(),
        ));
    }

    fn open_as_binary(&mut self, cx: &mut Context<Self>) {
        cx.emit(ItemEvent::Request(Request::OpenAsText {
            path: self.path.clone(),
        }));
    }

    fn render_toolbar(
        &self,
        pixels: Option<(u32, u32)>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let t = glint_theme::theme(cx).clone();
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size = pixels.map(|(w, h)| (w as f32, h as f32));
        let image = matches!(self.kind, MediaKind::Image | MediaKind::Svg) && pixels.is_some();
        let zoom_label = match self.zoom {
            Zoom::Fit => "Fit".to_string(),
            Zoom::Scale(scale) => format!("{}%", saturate::<i32>((scale * 100.).round())),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(40.))
            .px(px(14.))
            .border_b_1()
            .border_color(t.border.divider)
            .child(FileIcon::for_path(&name))
            // The name and its facts give way to the buttons: the facts first, then the name, each
            // ending in "…".
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .overflow_hidden()
                    .child(
                        div()
                            .debug_selector(|| "media-name".into())
                            .flex_none()
                            .max_w_full()
                            .truncate()
                            .text_color(t.text.primary)
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child(self.info(pixels)),
                    ),
            )
            .when(image, |bar| {
                bar.child(
                    IconButton::new("media-zoom-out", IconName::ZoomOut)
                        .tooltip("Zoom Out")
                        .on_click(cx.listener(move |this, _, _, cx| this.step_zoom(-1, size, cx))),
                )
                .child(
                    Button::new("media-zoom-level")
                        .ghost()
                        .xsmall()
                        .min_w(px(44.))
                        .says("Fit / 100%")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.zoom == Zoom::Fit {
                                this.zoom_at(1., None, size, cx);
                            } else {
                                this.zoom_to_fit(cx);
                            }
                        }))
                        .label(zoom_label),
                )
                .child(
                    IconButton::new("media-zoom-in", IconName::ZoomIn)
                        .tooltip("Zoom In")
                        .on_click(cx.listener(move |this, _, _, cx| this.step_zoom(1, size, cx))),
                )
            })
            .when(
                !matches!(self.kind, MediaKind::Image | MediaKind::Svg) || self.undecodable(),
                |bar| {
                    let playable = self.audio.as_ref().is_some_and(|a| a.player.is_ok())
                        || self.video.as_ref().is_some_and(|v| v.playable());
                    bar.child(
                        Button::new("media-open-default")
                            .map(|b| if playable { b.outline() } else { b.primary() })
                            .small()
                            .icon(IconName::ExternalLink)
                            .label("Open in Default App")
                            .on_click(
                                cx.listener(|this, _, _, cx| cx.open_with_system(&this.path)),
                            ),
                    )
                },
            )
            .child(
                Button::new("media-open-binary")
                    .outline()
                    .small()
                    .map(|button| {
                        // An SVG is text: it opens in the editor as any text file.
                        if self.kind == MediaKind::Svg {
                            button.icon(IconName::FileCode).label("Open as Text")
                        } else {
                            button.icon(IconName::Binary).label("Open as Binary")
                        }
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.open_as_binary(cx))),
            )
            .into_any_element()
    }

    /// Draws `source`, whose own size is `size` (the image's pixels, an SVG's units).
    fn render_image(
        &self,
        source: gpui_kit::ImageSource,
        size: Option<(f32, f32)>,
        error: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let t = glint_theme::theme(cx);
        if let Some(error) = error {
            return EmptyState::new("Cannot show this image")
                .icon(IconName::Image)
                .description(error)
                .into_any_element();
        }
        let view = self.view.clone();
        let entity = cx.entity_id();
        // The view's size, for the "Fit" scale: a change draws again with it.
        // Not with `window.refresh()`, which GPUI drops while it is drawing: the
        // view would stay empty until the next input. The view is redrawn once
        // this frame is done.
        let measure = canvas(
            move |bounds, _, cx| {
                if view.get() != bounds.size {
                    view.set(bounds.size);
                    cx.defer(move |cx| cx.notify(entity));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        // More of the image than the view holds: a drag moves it.
        let max = self.scroll.max_offset();
        let movable = max.x > px(0.) || max.y > px(0.);
        let root = div()
            .id("media-view")
            .debug_selector(|| "media-view".into())
            .relative()
            .size_full()
            .bg(t.surface.editor)
            .cursor(if self.pan.is_some_and(|pan| pan.moved) {
                gpui_kit::CursorStyle::ClosedHand
            } else if movable {
                gpui_kit::CursorStyle::OpenHand
            } else if self.zoom == Zoom::Fit {
                gpui_kit::CursorStyle::PointingHand
            } else {
                gpui_kit::CursorStyle::Arrow
            })
            // A click zooms in, ⌥-click out (VS Code's image preview), about
            // the point clicked. The end of a drag is not a click.
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if let ClickEvent::Mouse(mouse) = event {
                    let moved = mouse.up.position - mouse.down.position;
                    if f32::from(moved.x).hypot(f32::from(moved.y)) > DRAG_SLOP {
                        return;
                    }
                }
                let out = event.modifiers().alt;
                let at = matches!(event, ClickEvent::Mouse(_)).then(|| event.position());
                this.step_zoom_at(if out { -1 } else { 1 }, size, at, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.pan = Some(Pan {
                        from: event.position,
                        offset: this.scroll.offset(),
                        moved: false,
                    });
                }),
            )
            .child(measure);
        // A pinch on the trackpad, and ⌘ or Ctrl with the wheel, zoom about the
        // pointer. Both are taken here, over the view and before the scrolling
        // sees them, and by where the pointer is alone: after a key press an
        // element counts as hovered only once the pointer moves, and a pinch
        // does not move it.
        let gestures = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            {
                let this = cx.entity().downgrade();
                move |_, hitbox: gpui_kit::Hitbox, window, _| {
                    window.on_mouse_event({
                        let (this, hitbox) = (this.clone(), hitbox.clone());
                        move |event: &ScrollEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture
                                && (event.modifiers.platform || event.modifiers.control)
                                && hitbox.should_handle_scroll(window)
                            {
                                this.update(cx, |this, cx| this.wheel_zoom(event, size, cx))
                                    .ok();
                                cx.stop_propagation();
                            }
                        }
                    });
                    window.on_mouse_event(move |event: &PinchEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                            this.update(cx, |this, cx| this.pinch(event, size, cx)).ok();
                            cx.stop_propagation();
                        }
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let framed = |root: gpui_kit::Stateful<gpui_kit::Div>| {
            div()
                .relative()
                .size_full()
                .child(root)
                .child(gestures)
                .into_any_element()
        };
        let Some((w, h)) = size else {
            return framed(root);
        };
        let scale = match self.zoom {
            Zoom::Scale(scale) => scale,
            // Before the view is measured nothing is drawn (one frame).
            Zoom::Fit if f32::from(self.view.get().width) <= 0. => return framed(root),
            Zoom::Fit => self.fit_scale((w, h)),
        };
        // The image is placed by hand, in content as large as the view or the image
        // with its padding: centered while it fits, from the padding once it does
        // not, so all of it can be scrolled to (auto margins center an overflowing
        // image across the row, out of reach). It gets its exact size: GPUI's own
        // fitting of a full-size image box is not reliable.
        let view = self.view.get();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let (image_w, image_h) = (w * scale, h * scale);
        framed(
            root.overflow_scroll().track_scroll(&self.scroll).child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(view_w.max(image_w + 2. * PADDING)))
                    .h(px(view_h.max(image_h + 2. * PADDING)))
                    .child(
                        img(source)
                            .debug_selector(|| "media-image".into())
                            .absolute()
                            .left(px(image_start(view_w, image_w)))
                            .top(px(image_start(view_h, image_h)))
                            .w(px(image_w))
                            .h(px(image_h))
                            .object_fit(ObjectFit::Fill),
                    ),
            ),
        )
    }
}

impl MediaItem {
    fn end_drags(&mut self, cx: &mut Context<Self>) {
        self.audio_drag_end(cx);
        self.video_drag_end(cx);
        if self.pan.take().is_some() {
            cx.notify();
        }
    }

    /// An image's size in pixels and the error that keeps it from showing; starts
    /// the system decoder for formats only it reads, or when GPUI's decoder fails.
    fn image_pixels(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<(u32, u32)>, Option<SharedString>) {
        if self.undecodable() {
            // No decoder to ask: the tab says the format is not shown here.
            return (None, None);
        }
        let system_only = self
            .path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(glint_media::image::is_system_image);
        let gpui_error = if system_only {
            None
        } else {
            let resource = Resource::Path(Arc::from(self.path.as_path()));
            match window.use_asset::<ImgResourceLoader>(&resource, cx) {
                Some(Ok(image)) => {
                    let size = image.size(0);
                    let pixels = (saturate(size.width.0), saturate(size.height.0));
                    self.shown = Some(image);
                    return (Some(pixels), None);
                }
                Some(Err(error)) => Some(SharedString::from(error.to_string())),
                None => return (None, None),
            }
        };
        if !cfg!(target_os = "macos") {
            return (None, gpui_error);
        }
        self.ensure_system_raster(cx);
        match (&self.system.pixels, &self.system.error) {
            (Some(pixels), _) => (Some(*pixels), None),
            // GPUI's error says more about a PNG than ImageIO's does.
            (None, Some(error)) => (None, Some(gpui_error.unwrap_or_else(|| error.clone()))),
            (None, None) => (None, None),
        }
    }
}

impl Render for MediaItem {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        if self.kind == MediaKind::Svg {
            self.ensure_svg(window, cx);
        }
        let (pixels, error) = if self.kind == MediaKind::Svg {
            (
                self.svg
                    .intrinsic
                    .map(|(w, h)| (saturate(w.round()), saturate(h.round()))),
                self.svg.error.clone(),
            )
        } else if self.kind == MediaKind::Image {
            self.image_pixels(window, cx)
        } else if let Some(video) = &self.video {
            (video.details().0, None)
        } else {
            (None, None)
        };
        self.picture = match self.kind {
            MediaKind::Image => pixels.map(|(w, h)| (w as f32, h as f32)),
            MediaKind::Svg => self.svg.image.as_ref().and(self.svg.intrinsic),
            _ => None,
        };
        let body = match self.kind {
            MediaKind::Image if !self.undecodable() => {
                let size = pixels.map(|(w, h)| (w as f32, h as f32));
                let source = match self.system.image.clone() {
                    Some(raster) => gpui_kit::ImageSource::Render(raster),
                    None => self.path.clone().into(),
                };
                self.render_image(source, size, error, cx)
            }
            MediaKind::Audio if self.audio.is_some() => self.render_audio(window, cx),
            MediaKind::Video if self.video.is_some() => self.render_video(window, cx),
            MediaKind::Svg => match self.svg.image.clone() {
                Some(raster) => self.render_image(
                    gpui_kit::ImageSource::Render(raster),
                    self.svg.intrinsic,
                    error,
                    cx,
                ),
                None => self.render_image(self.path.clone().into(), None, error, cx),
            },
            kind => {
                let (title, icon) = match kind {
                    MediaKind::Video => ("Video file", IconName::Film),
                    MediaKind::Audio => ("Audio file", IconName::Music),
                    MediaKind::Image => ("Image file", IconName::Image),
                    _ => ("PDF document", IconName::FileText),
                };
                // What this build can do, so the system it was built for.
                let description = unsupported_description(kind, glint_theme::Platform::native());
                div()
                    .size_full()
                    .bg(t.surface.editor)
                    .child(EmptyState::new(title).icon(icon).description(description))
                    .into_any_element()
            }
        };
        div()
            .id("media-item")
            .track_focus(&self.focus_handle)
            // ⌘C and Edit's Copy: the window hands them on as a text field's Copy
            // (`Workspace::route_edit`), and never as a key.
            .on_action(cx.listener(|this, _: &gpui_kit::base::input::Copy, _, cx| {
                if this.is_picture() {
                    this.copy_image(cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.zoom_key_down(event, cx)
                    || this.audio_key_down(event, cx)
                    || this.video_key_down(event, cx)
                {
                    cx.stop_propagation();
                }
            }))
            // A drag on a seek bar or a volume goes on anywhere in the tab.
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.audio_drag_move(event, cx);
                this.video_drag_move(event, cx);
                this.pan_move(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_drags(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_drags(cx)),
            )
            .size_full()
            .flex()
            .flex_col()
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.secondary)
            .child(self.render_toolbar(pixels, cx))
            .child(div().flex_1().min_h_0().child(body))
            // A right click (two fingers on a trackpad).
            .context_menu({
                let this = cx.entity().downgrade();
                let picture = self.is_picture();
                let locale = glint_ui::locale(cx);
                let reveal =
                    glint_l10n::platform_word(locale, glint_theme::platform(cx).reveal_label());
                move |menu, _, _| {
                    let item = |label: &'static str, run: fn(&mut Self, &mut Context<Self>)| {
                        let this = this.clone();
                        PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            this.update(cx, run).ok();
                        })
                    };
                    let menu = if picture {
                        menu.item(item(tr!(locale, "Copy"), Self::copy_image))
                    } else {
                        menu
                    };
                    menu.item(item(tr!(locale, "Save As…"), Self::save_as))
                        .separator()
                        .item(item(tr!(locale, "Copy Path"), Self::copy_path))
                        .item(item(reveal, |this, cx| cx.reveal_path(&this.path)))
                }
            })
    }
}

impl TabItem for MediaItem {
    fn tab_title(&self, _: &App) -> SharedString {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into()
    }

    fn tab_icon(&self, cx: &App) -> TabIcon {
        TabIcon::File(self.tab_title(cx))
    }

    fn tab_tooltip(&self, _: &App) -> Option<SharedString> {
        Some(display_path(&self.path, self.root.as_deref()).into())
    }

    fn project_path(&self, _: &App) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        let path = match &self.root {
            Some(root) => self
                .path
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| self.path.display().to_string()),
            None => self.path.display().to_string(),
        };
        Some(SerializedItem::File {
            path,
            preview: false,
            line: 0,
            column: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_reach_the_clipboard_as_themselves_or_as_png() {
        assert_eq!(clipboard_format("png"), Some(gpui_kit::ImageFormat::Png));
        assert_eq!(clipboard_format("jpeg"), Some(gpui_kit::ImageFormat::Jpeg));
        assert_eq!(clipboard_format("tiff"), Some(gpui_kit::ImageFormat::Tiff));
        // Formats few apps paste are converted.
        for other in ["webp", "heic", "avif", "svg", "bmp", "ico"] {
            assert_eq!(clipboard_format(other), None, "{other}");
        }
        // BGRA in, the same picture out as a PNG (red, then half-transparent blue).
        let bgra = [0, 0, 255, 255, 255, 0, 0, 128];
        let png = png_from_bgra(&bgra, 2, 1).expect("png");
        assert!(png.starts_with(b"\x89PNG"));
        let decoded = ::image::load_from_memory(&png).expect("decodes").to_rgba8();
        assert_eq!(decoded.dimensions(), (2, 1));
        assert_eq!(decoded.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(decoded.get_pixel(1, 0).0, [0, 0, 255, 128]);
        assert!(png_from_bgra(&bgra, 3, 3).is_none(), "wrong size");
    }

    #[test]
    fn media_kinds_by_extension() {
        assert_eq!(media_kind(Path::new("a/icon.PNG")), Some(MediaKind::Image));
        assert_eq!(media_kind(Path::new("photo.jpeg")), Some(MediaKind::Image));
        assert_eq!(media_kind(Path::new("clip.mov")), Some(MediaKind::Video));
        assert_eq!(media_kind(Path::new("song.flac")), Some(MediaKind::Audio));
        assert_eq!(media_kind(Path::new("doc.pdf")), Some(MediaKind::Pdf));
        assert_eq!(media_kind(Path::new("logo.svg")), Some(MediaKind::Svg));
        assert_eq!(media_kind(Path::new("track.opus")), Some(MediaKind::Audio));
        assert_eq!(media_kind(Path::new("demo.webm")), Some(MediaKind::Video));
        // Images of a system decoder are images everywhere; whether this build
        // shows them is another question.
        for system in ["photo.HEIC", "cover.avif", "raw.cr3"] {
            assert_eq!(media_kind(Path::new(system)), Some(MediaKind::Image));
            assert_eq!(decodes_here(Path::new(system)), cfg!(target_os = "macos"));
        }
        assert!(decodes_here(Path::new("a/icon.PNG")));
        assert!(decodes_here(Path::new("Makefile")));
        assert_eq!(media_kind(Path::new("main.rs")), None);
        assert_eq!(media_kind(Path::new("Makefile")), None);
    }

    #[test]
    fn what_cannot_be_shown_says_where_it_can() {
        use glint_theme::Platform;
        let anywhere = "Glint cannot play or show it; open it in the default app.";
        for kind in [MediaKind::Video, MediaKind::Image] {
            assert_eq!(unsupported_description(kind, Platform::Mac), anywhere);
            assert_eq!(
                unsupported_description(kind, Platform::Linux),
                "Glint cannot show it on Linux yet; open it in the default app."
            );
            assert!(unsupported_description(kind, Platform::Windows).contains("on Windows yet"));
        }
        // A PDF, or audio no decoder reads, is the same everywhere.
        for platform in Platform::ALL {
            assert_eq!(unsupported_description(MediaKind::Pdf, platform), anywhere);
            assert_eq!(
                unsupported_description(MediaKind::Audio, platform),
                anywhere
            );
        }
    }
}
