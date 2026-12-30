//! The platform whose conventions the interface follows.
//!
//! Normally that is the system Glint runs on. It is a value kept per application, so a
//! test or a headless screenshot can ask for another one: the Windows title bar and
//! the Linux keymap are drawn and exercised on any machine.
//!
//! ```ignore
//! use glint_theme::{Platform, platform, set_platform};
//! set_platform(Platform::Windows, cx);            // before the app's own init
//! assert_eq!(platform(cx).primary_modifier(), "ctrl");
//! ```

use gpui_kit::{App, Global, OperatingSystem};

pub use glint_platform::Platform;

/// A platform chosen with [`set_platform`].
struct Pinned(Platform);

impl Global for Pinned {}

/// The platform this application follows: the one pinned with [`set_platform`], else
/// the system GPUI reports (which is the build's own outside tests).
pub fn platform(cx: &App) -> Platform {
    if let Some(pinned) = cx.try_global::<Pinned>() {
        return pinned.0;
    }
    match cx.platform_info().os {
        OperatingSystem::Mac | OperatingSystem::Ios => Platform::Mac,
        OperatingSystem::Windows => Platform::Windows,
        OperatingSystem::Linux | OperatingSystem::FreeBsd | OperatingSystem::Android => {
            Platform::Linux
        }
        OperatingSystem::Unknown => Platform::native(),
    }
}

/// Makes this application follow `platform`'s conventions (keys, labels, window
/// buttons, wording) whatever system it runs on. Call it before the interface is
/// built: key bindings and windows read it when they are created.
pub fn set_platform(platform: Platform, cx: &mut App) {
    cx.set_global(Pinned(platform));
}

/// Whether a platform was pinned with [`set_platform`].
pub fn is_platform_pinned(cx: &App) -> bool {
    cx.has_global::<Pinned>()
}
