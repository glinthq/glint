//! The app icon and "About Glint".
//!
//! macOS: a `cargo run` binary has no bundle, so the Dock, ⌘Tab and the About panel
//! would show a generic executable. [`install_app_icon`] hands AppKit the brand icon
//! (`assets/brand/png/app-icon-512.png`, built by `assets/brand/build.py`) and
//! [`show_about`] opens the standard About panel.
//!
//! Windows takes the window's icon from the executable's resources (`build.rs`) and
//! Linux from the desktop entry named by the window's app id; there [`show_about`]
//! asks the window to say the same in a prompt.

/// The app icon, 512 px (the Dock magnifies to 256 pt).
pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/brand/png/app-icon-512.png");

/// The product name shown by the About panel.
pub const APP_NAME: &str = "Glint";

/// How wide the native traffic lights of the app's windows are, in window
/// points, from the left edge of the first to the right edge of the last, as
/// GPUI lays them out (their own width and spacing); `None` before a window
/// exists, and off macOS.
pub fn traffic_light_span() -> Option<f32> {
    #[cfg(target_os = "macos")]
    {
        imp::traffic_light_span()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{AnyThread as _, MainThreadMarker};
    use objc2_app_kit::{
        NSAboutPanelOptionApplicationName, NSAboutPanelOptionApplicationVersion,
        NSAboutPanelOptionCredits, NSApplication, NSImage,
    };
    use objc2_foundation::{NSAttributedString, NSData, NSDictionary, NSString};

    pub(super) fn app_icon() -> Option<Retained<NSImage>> {
        let data = NSData::with_bytes(super::APP_ICON_PNG);
        NSImage::initWithData(NSImage::alloc(), &data)
    }

    pub(super) fn install_app_icon() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(icon) = app_icon() else {
            log::warn!("the app icon does not decode");
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: on the main thread, with a valid image.
        unsafe { app.setApplicationIconImage(Some(&icon)) };
    }

    pub(super) fn traffic_light_span() -> Option<f32> {
        use objc2_app_kit::NSWindowButton;
        let mtm = MainThreadMarker::new()?;
        let app = NSApplication::sharedApplication(mtm);
        app.windows().iter().find_map(|window| {
            let close = window.standardWindowButton(NSWindowButton::CloseButton)?;
            let minimize = window.standardWindowButton(NSWindowButton::MiniaturizeButton)?;
            let (close, minimize) = (close.frame(), minimize.frame());
            let width = close.size.width;
            let gap = minimize.origin.x - close.origin.x - width;
            // Three buttons and the two gaps between them.
            let span = 3. * width + 2. * gap;
            // Points on screen, some tens of them: an `f32` holds that exactly enough.
            #[allow(clippy::cast_possible_truncation)]
            let points = span as f32;
            (width > 0. && gap >= 0.).then_some(points)
        })
    }

    pub(super) fn show_about_panel() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let name = NSString::from_str(super::APP_NAME);
        let version = NSString::from_str(env!("CARGO_PKG_VERSION"));
        let credits = NSAttributedString::from_nsstring(&NSString::from_str("A fast native IDE."));
        // SAFETY: AppKit's own option keys (immutable statics).
        let keys = unsafe {
            [
                NSAboutPanelOptionApplicationName,
                NSAboutPanelOptionApplicationVersion,
                NSAboutPanelOptionCredits,
            ]
        };
        let values: [&AnyObject; 3] = [&name, &version, &credits];
        let options = NSDictionary::from_slices(&keys, &values);
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: on the main thread; every value has the type its key documents
        // (NSString name and version, NSAttributedString credits).
        unsafe { app.orderFrontStandardAboutPanelWithOptions(&options) };
    }
}

/// Gives the Dock, ⌘Tab and the About panel the brand icon (call once the
/// application runs, on the main thread).
pub fn install_app_icon() {
    #[cfg(target_os = "macos")]
    imp::install_app_icon();
}

/// The app icon as pixels, for a window that carries its icon itself: an X11
/// window (the title bar of a server-decorated window, the task list). A Wayland
/// window takes its icon from the `.desktop` file its `app_id` names, a Windows
/// window from the executable, and macOS from [`install_app_icon`].
pub fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    static ICON: std::sync::OnceLock<Option<std::sync::Arc<image::RgbaImage>>> =
        std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let icon = image::load_from_memory(APP_ICON_PNG).ok()?.into_rgba8();
        // Window managers show it at 16–64 px; 256 covers a HiDPI task switcher.
        Some(std::sync::Arc::new(image::imageops::thumbnail(
            &icon,
            WINDOW_ICON_SIZE,
            WINDOW_ICON_SIZE,
        )))
    })
    .clone()
}

/// The side of [`window_icon`], in pixels.
const WINDOW_ICON_SIZE: u32 = 256;

/// What "About Glint" says under the name.
pub fn about_text() -> String {
    format!(
        "Version {}\nA fast native IDE.\nhttps://tryglint.dev",
        env!("CARGO_PKG_VERSION")
    )
}

/// "About Glint": the standard About panel on macOS (icon, name, version); elsewhere
/// a prompt in the active window with the same.
pub fn show_about(cx: &mut gpui_kit::App) {
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        imp::show_about_panel();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
            return;
        };
        window
            .update(cx, |_, window, cx| {
                // Answered or dismissed, there is nothing to do with the choice.
                drop(window.prompt(
                    gpui_kit::PromptLevel::Info,
                    APP_NAME,
                    Some(&about_text()),
                    &["OK"],
                    cx,
                ));
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_window_icon_is_the_app_icon_made_smaller() {
        let icon = super::window_icon().expect("decodes");
        assert_eq!((icon.width(), icon.height()), (256, 256));
        // The squircle leaves the corners clear and fills the middle.
        assert_eq!(icon.get_pixel(0, 0).0[3], 0);
        assert_eq!(icon.get_pixel(128, 128).0[3], 255);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn app_icon_decodes_in_appkit() {
        assert!(super::imp::app_icon().is_some());
    }
}
