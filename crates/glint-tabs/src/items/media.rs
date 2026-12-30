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

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glint_kit::button::Button;
use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::menu::PopupMenuItem;
use glint_l10n::tr;
use glint_platform::num::saturate;
use glint_ui::{EmptyState, IconName};
use gpui_kit::{
    App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, ImgResourceLoader,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, ParentElement,
    PinchEvent, Pixels, Point, Render, RenderImage, Resource, ScrollEvent, SharedString, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _,
};

use glint_base::item::{ItemEvent, Request, TabIcon, TabItem, display_path};
use glint_base::persistence::SerializedItem;

pub use super::viewer::Zoom;
use super::viewer::{self, Viewer, Views};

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

/// A media file's tab. See the [module docs](self).
pub struct MediaItem {
    path: PathBuf,
    root: Option<PathBuf>,
    kind: MediaKind,
    bytes: Option<u64>,
    focus_handle: FocusHandle,
    /// How its picture is looked at.
    viewer: Viewer,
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
            bytes,
            focus_handle: cx.focus_handle(),
            viewer: Viewer::new(),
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
        self.viewer.zoom()
    }

    /// Sets the zoom.
    pub fn set_zoom(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        self.viewer.set_zoom(zoom);
        cx.notify();
    }

    /// One step in (`+1`) or out (`-1`) from the current scale, about the
    /// middle of the view.
    pub fn step_zoom(&mut self, direction: i32, size: Option<(f32, f32)>, cx: &mut Context<Self>) {
        self.viewer.step_zoom_at(direction, size, None);
        cx.notify();
    }

    /// Where the image is scrolled to (zero or negative, as a scroll offset is).
    pub fn scroll_offset(&self) -> Point<Pixels> {
        self.viewer.scroll_offset()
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
        self.viewer.zoom_at(scale, anchor, size);
        cx.notify();
    }

    /// Fits the image to the view again.
    pub fn zoom_to_fit(&mut self, cx: &mut Context<Self>) {
        self.viewer.zoom_to_fit();
        cx.notify();
    }

    /// A pinch on the trackpad: its delta is the share to grow or shrink by.
    pub fn pinch(&mut self, event: &PinchEvent, size: Option<(f32, f32)>, cx: &mut Context<Self>) {
        self.viewer.pinch(event, size);
        cx.notify();
    }

    /// ⌘ or Ctrl with the wheel: up zooms in, down out.
    pub fn wheel_zoom(
        &mut self,
        event: &ScrollEvent,
        size: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        self.viewer.wheel_zoom(event, size);
        cx.notify();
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
        let display = match (self.zoom(), self.svg.intrinsic) {
            (Zoom::Scale(zoom), _) => zoom,
            (Zoom::Fit, Some(size)) => self.viewer.fit_scale(size),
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
            viewer::clipboard_png(&raster)
        });
        viewer::copy(encoded, cx);
    }

    /// Asks where, then saves a copy of the file there.
    pub fn save_as(&mut self, cx: &mut Context<Self>) {
        viewer::save_as(self.path.clone(), None, cx);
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
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size = pixels.map(|(w, h)| (w as f32, h as f32));
        let image = matches!(self.kind, MediaKind::Image | MediaKind::Svg) && pixels.is_some();
        let locale = glint_ui::locale(cx);
        viewer::toolbar(name, self.info(pixels), viewer::Info::Facts, cx)
            .when(image, |bar| {
                bar.children(viewer::zoom_buttons(&self.viewer, size, cx))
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
                            .label(tr!(locale, "Open in Default App"))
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
                            button
                                .icon(IconName::FileCode)
                                .label(tr!(locale, "Open as Text"))
                        } else {
                            button
                                .icon(IconName::Binary)
                                .label(tr!(locale, "Open as Binary"))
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
        if let Some(error) = error {
            return EmptyState::new("Cannot show this image")
                .icon(IconName::Image)
                .description(error)
                .into_any_element();
        }
        viewer::picture(&self.viewer, source, size, false, cx)
    }

    /// The viewer's keys, for a picture.
    fn zoom_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let taken = self.is_picture() && self.viewer.zoom_key(event);
        if taken {
            cx.notify();
        }
        taken
    }
}

impl Views for MediaItem {
    fn viewer(&mut self) -> &mut Viewer {
        &mut self.viewer
    }
}

impl MediaItem {
    fn end_drags(&mut self, cx: &mut Context<Self>) {
        self.audio_drag_end(cx);
        self.video_drag_end(cx);
        if self.viewer.end_pan() {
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
        self.viewer.picture = match self.kind {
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
                if this.zoom_key(event, cx)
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
                if this.viewer.pan_move(event) {
                    cx.notify();
                }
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
    use super::viewer::png_from_bgra;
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
