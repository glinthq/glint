//! File icon themes from extensions: icons that are image files (SVG or PNG)
//! in their own colors, in place of the built-in Seti glyphs.
//!
//! The app sets the active theme with [`set_file_icon_theme`] (a GPUI global);
//! every [`FileIcon`](super::FileIcon) drawn after that asks it first and falls
//! back to Seti (files) or Lucide (folders) for what it does not cover.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use glint_platform::num::saturate;
use gpui_kit::{App, DevicePixels, Global, RenderImage, SvgSize, size};

/// A file icon theme: which image file each file and folder gets.
pub trait FileIconTheme: Send + Sync {
    /// The icon of a file named `name` whose language (a VS Code language id)
    /// is `language`, on a light or dark theme.
    fn file(&self, name: &str, language: Option<&str>, light: bool) -> Option<Arc<Path>>;

    /// The icon of a folder named `name` (empty: any folder), open or closed;
    /// `root` for a workspace's root folder.
    fn folder(&self, name: &str, open: bool, root: bool, light: bool) -> Option<Arc<Path>>;
}

struct ActiveTheme(Option<Arc<dyn FileIconTheme>>);

impl Global for ActiveTheme {}

/// Makes `theme` the file icon theme (`None`: the built-in Seti glyphs).
/// Windows redraw with it on their next frame; the app refreshes them.
pub fn set_file_icon_theme(theme: Option<Arc<dyn FileIconTheme>>, cx: &mut App) {
    cx.set_global(ActiveTheme(theme));
}

/// The file icon theme, if one is set.
pub fn file_icon_theme(cx: &App) -> Option<Arc<dyn FileIconTheme>> {
    cx.try_global::<ActiveTheme>()
        .and_then(|active| active.0.clone())
}

/// The largest icon file read (an icon is a few kilobytes).
const MAX_ICON_BYTES: u64 = 1024 * 1024;

/// SVG icons by file and size in device pixels (`None`: unreadable).
type Rasterized = HashMap<(Arc<Path>, u32), Option<Arc<RenderImage>>>;

thread_local! {
    /// SVG icons rasterized at a size in device pixels. Kept for the life of
    /// the process: a theme has a bounded number of icons, and switching back
    /// to one finds them ready.
    static IMAGES: RefCell<Rasterized> = RefCell::new(HashMap::new());
}

/// Whether `path` is an SVG (drawn crisp at any size; other images are
/// loaded by GPUI as they are).
pub(crate) fn is_svg(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
}

/// The SVG at `path` rasterized `device_px` wide, or `None` if it cannot be
/// read.
pub(crate) fn svg_image(path: &Arc<Path>, device_px: u32, cx: &App) -> Option<Arc<RenderImage>> {
    let key = (path.clone(), device_px);
    if let Some(hit) = IMAGES.with(|images| images.borrow().get(&key).cloned()) {
        return hit;
    }
    let image = rasterize(path, device_px, cx);
    if image.is_none() {
        log::warn!("file icon {} could not be drawn", path.display());
    }
    IMAGES.with(|images| images.borrow_mut().insert(key, image.clone()));
    image
}

// Reads an icon theme's SVG once per icon and size (the result is cached), and at most 1 MB.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn rasterize(path: &Path, device_px: u32, cx: &App) -> Option<Arc<RenderImage>> {
    if std::fs::metadata(path).ok()?.len() > MAX_ICON_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let renderer = cx.svg_renderer();
    let svg = renderer.parse_svg(&bytes).ok()?;
    let side = DevicePixels(saturate::<i32>(device_px.max(1)));
    renderer
        .render_parsed(&svg, SvgSize::Size(size(side, side)))
        .ok()
}
