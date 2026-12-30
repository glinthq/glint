//! The system's own output for the sounds and the badge: the sounds through glint-media's cues, the
//! badge through each system's own call. This is the only `cfg` code of the sounds and the badge:
//! what differs is which call the badge's value reaches.
//!
//! - **macOS**: the Dock icon's badge label (`NSDockTile`). The Dock takes it away as the
//!   app quits.
//! - **Windows**: an overlay on the taskbar button of every window of the app
//!   (`ITaskbarList3::SetOverlayIcon`): a red circle with the count, drawn from SVG, and a
//!   description for screen readers. A taskbar button that groups windows shows the overlay
//!   set last, so every window gets the same one; a new window gets it once its button is
//!   there. It is taken away before the app ends.
//! - **Linux**: the launcher entry's count, the `Update` signal of
//!   `com.canonical.Unity.LauncherEntry` on the session bus, for Glint's desktop entry. A
//!   desktop without a dock that reads it shows nothing. Zero is told before the app ends.

use gpui_kit::App;

use super::{Badge, Output, Quitting, Sound};

/// Glint's sounds on the system's default output, and the badge on the app's icon.
pub(super) struct System {
    cues: glint_media::cue::Cues,
    icon: icon::Icon,
}

impl System {
    pub(super) fn new(cx: &mut App) -> Self {
        System {
            cues: glint_media::cue::Cues::new(),
            icon: icon::Icon::new(cx),
        }
    }
}

impl Output for System {
    fn play(&mut self, sound: Sound) {
        self.cues.play(sound.bytes());
    }

    fn show(&mut self, badge: &Badge, cx: &mut App) {
        self.icon.show(badge, cx);
    }

    fn window_opened(&mut self, _badge: &Badge, cx: &mut App) {
        self.icon.window_opened(cx);
    }

    fn quit(&mut self, cx: &mut App) -> Quitting {
        self.icon.quit(cx)
    }
}

#[cfg(target_os = "macos")]
mod icon {
    use gpui_kit::App;
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    use super::super::{Badge, Quitting};

    /// The Dock icon's badge label.
    pub(super) struct Icon;

    impl Icon {
        pub(super) fn new(_cx: &mut App) -> Self {
            Icon
        }

        pub(super) fn show(&mut self, badge: &Badge, _cx: &mut App) {
            let Badge::DockLabel(label) = badge else {
                return;
            };
            // AppKit is asked on the main thread only; the app's updates run there.
            let Some(main_thread) = MainThreadMarker::new() else {
                return;
            };
            let tile = NSApplication::sharedApplication(main_thread).dockTile();
            let label = label.as_deref().map(NSString::from_str);
            tile.setBadgeLabel(label.as_deref());
        }

        pub(super) fn window_opened(&mut self, _cx: &mut App) {}

        pub(super) fn quit(&mut self, _cx: &mut App) -> Quitting {
            Box::pin(std::future::ready(()))
        }
    }
}

#[cfg(windows)]
mod icon {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::Duration;

    use glint_platform::num::saturate;
    use gpui_kit::{App, DevicePixels, SvgSize, size};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{E_FAIL, HWND};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON,
    };
    use windows::core::{HSTRING, PCWSTR};

    use super::super::{Badge, Quitting};

    /// How long after a window opens its taskbar button is given the overlay: the button
    /// comes once the window shows, which GPUI asks for without waiting.
    const BUTTON_MADE: Duration = Duration::from_millis(500);

    /// The circle's red: Windows 11's own for what needs attention.
    const RED: &str = "#C42B1C";

    /// An overlay drawn and ready: its pixels (BGRA, rows top down, alpha not
    /// premultiplied), its side, and what a screen reader says of it.
    #[derive(Clone)]
    struct Picture {
        bgra: Vec<u8>,
        side: i32,
        description: String,
    }

    /// The overlay on the taskbar buttons of the app's windows.
    pub(super) struct Icon {
        taskbar: Option<ITaskbarList3>,
        /// What every window shows now: no overlay, or this picture.
        shown: Rc<RefCell<Option<Picture>>>,
        /// Counts the overlays asked for: a picture drawn for an older one is not put up.
        asked: Rc<Cell<u64>>,
    }

    impl Icon {
        pub(super) fn new(_cx: &mut App) -> Self {
            // SAFETY: GPUI initialized COM on this thread, the app's main thread, where
            // every call of this module is made.
            let taskbar = unsafe {
                CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
            }
            .and_then(|taskbar| {
                // SAFETY: the same thread, and `taskbar` was just made: `HrInit` is the first
                // call it gets, as ITaskbarList asks.
                unsafe { taskbar.HrInit() }.map(|()| taskbar)
            });
            let taskbar = match taskbar {
                Ok(taskbar) => Some(taskbar),
                Err(error) => {
                    log::debug!("badge: no taskbar to show it on: {error}");
                    None
                }
            };
            Icon {
                taskbar,
                shown: Rc::default(),
                asked: Rc::default(),
            }
        }

        pub(super) fn show(&mut self, badge: &Badge, cx: &mut App) {
            let Badge::Overlay(overlay) = badge else {
                return;
            };
            let Some(taskbar) = self.taskbar.clone() else {
                return;
            };
            let asked = self.asked.get().wrapping_add(1);
            self.asked.set(asked);
            let Some(overlay) = overlay.clone() else {
                *self.shown.borrow_mut() = None;
                put(&taskbar, &windows_of(cx), None);
                return;
            };
            // Drawn away from the window: the first text drawn reads the system's fonts.
            let side = small_icon_side();
            let renderer = cx.svg_renderer();
            let svg = picture_svg(&overlay.text);
            let drawing = cx.background_executor().spawn(async move {
                let parsed = renderer.parse_svg(svg.as_bytes()).ok()?;
                let size = SvgSize::ExactSize(size(DevicePixels(side), DevicePixels(side)));
                let image = renderer.render_parsed(&parsed, size).ok()?;
                image.as_bytes(0).map(<[u8]>::to_vec)
            });
            let (latest, shown) = (self.asked.clone(), self.shown.clone());
            cx.spawn(async move |cx| {
                let Some(bgra) = drawing.await else {
                    log::debug!("badge: the overlay could not be drawn");
                    return;
                };
                // A newer badge was asked for while this one was drawn.
                if latest.get() != asked {
                    return;
                }
                let picture = Picture {
                    bgra,
                    side,
                    description: overlay.description,
                };
                cx.update(|cx| put(&taskbar, &windows_of(cx), Some(&picture)));
                *shown.borrow_mut() = Some(picture);
            })
            .detach();
        }

        pub(super) fn window_opened(&mut self, cx: &mut App) {
            let Some(taskbar) = self.taskbar.clone() else {
                return;
            };
            let shown = self.shown.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(BUTTON_MADE).await;
                let picture = shown.borrow().clone();
                if let Some(picture) = picture {
                    cx.update(|cx| put(&taskbar, &windows_of(cx), Some(&picture)));
                }
            })
            .detach();
        }

        pub(super) fn quit(&mut self, cx: &mut App) -> Quitting {
            if let Some(taskbar) = &self.taskbar
                && self.shown.borrow_mut().take().is_some()
            {
                put(taskbar, &windows_of(cx), None);
            }
            Box::pin(std::future::ready(()))
        }
    }

    /// How wide a small icon is on this system, in pixels: 16 at 100%.
    fn small_icon_side() -> i32 {
        // SAFETY: a plain query of the system's metrics.
        unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64)
    }

    /// The overlay's picture: the count in white on a red circle, smaller when it is "9+".
    fn picture_svg(text: &str) -> String {
        let (font_size, baseline) = if text.chars().count() > 1 {
            (8.5, 11.0)
        } else {
            (11.0, 11.9)
        };
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><circle cx="8" cy="8" r="8" fill="{RED}"/><text x="8" y="{baseline}" text-anchor="middle" font-family="'Segoe UI', sans-serif" font-weight="700" font-size="{font_size}" fill="#FFFFFF">{text}</text></svg>"##
        )
    }

    /// The app's windows, as the system knows them.
    fn windows_of(cx: &mut App) -> Vec<HWND> {
        cx.windows()
            .into_iter()
            .filter_map(|handle| {
                handle
                    .update(cx, |_, window, _| {
                        match HasWindowHandle::window_handle(&*window).ok()?.as_raw() {
                            RawWindowHandle::Win32(handle) => {
                                Some(HWND(handle.hwnd.get() as *mut std::ffi::c_void))
                            }
                            _ => None,
                        }
                    })
                    .ok()
                    .flatten()
            })
            .collect()
    }

    /// Puts `picture` on the taskbar buttons of `windows`, or takes the overlay away.
    fn put(taskbar: &ITaskbarList3, windows: &[HWND], picture: Option<&Picture>) {
        let icon = match picture.map(icon_of).transpose() {
            Ok(icon) => icon,
            Err(error) => {
                log::debug!("badge: the overlay's icon could not be made: {error}");
                return;
            }
        };
        let description = picture.map(|picture| HSTRING::from(picture.description.as_str()));
        for &window in windows {
            // SAFETY: on the main thread, where the taskbar object was made; `window` is one
            // of the app's, and the icon lives until after the call.
            let set = unsafe {
                match (icon, &description) {
                    (Some(icon), Some(description)) => {
                        taskbar.SetOverlayIcon(window, icon, description)
                    }
                    _ => taskbar.SetOverlayIcon(window, HICON::default(), PCWSTR::null()),
                }
            };
            if let Err(error) = set {
                log::debug!("badge: a taskbar button took no overlay: {error}");
            }
        }
        if let Some(icon) = icon {
            // SAFETY: the taskbar made its own copy of the icon; this one is no longer used.
            unsafe { DestroyIcon(icon) }.ok();
        }
    }

    /// An icon of `picture`'s pixels, with their alpha.
    fn icon_of(picture: &Picture) -> windows::core::Result<HICON> {
        let side = picture.side;
        let length = saturate::<usize>(side * side * 4);
        if picture.bgra.len() < length {
            return Err(E_FAIL.into());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: saturate::<u32>(std::mem::size_of::<BITMAPINFOHEADER>()),
                biWidth: side,
                // Negative: the rows run top down, as they were drawn.
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: `info` describes a 32-bit bitmap of `side` by `side`; the system gives its
        // memory in `bits`.
        let color = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) }?;
        if bits.is_null() {
            // SAFETY: the bitmap was made above and is used nowhere.
            let _ = unsafe { DeleteObject(color.into()) };
            return Err(E_FAIL.into());
        }
        // SAFETY: `bits` holds `length` bytes, as `info` asked, and `bgra` at least as many.
        unsafe {
            std::ptr::copy_nonoverlapping(picture.bgra.as_ptr(), bits.cast::<u8>(), length);
        }
        // The mask counts for nothing where the color has alpha, but an icon needs one.
        // SAFETY: a blank 1-bit bitmap of the same size.
        let mask = unsafe { CreateBitmap(side, side, 1, 1, None) };
        let parts = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        // SAFETY: both bitmaps are valid; the icon copies them, so they go right after.
        let icon = unsafe { CreateIconIndirect(&parts) };
        // SAFETY: both bitmaps were made above and nothing else holds them; the icon has its own
        // copies. A null mask (CreateBitmap failed) only makes its call fail.
        unsafe {
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mask.into());
        }
        icon
    }
}

#[cfg(target_os = "linux")]
mod icon {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, PoisonError};

    use gpui_kit::{App, Task};
    use zbus::Variant;

    use super::super::{Badge, Quitting};

    /// Glint's desktop entry (`packaging/linux/dev.glint.Glint.desktop`): the launcher finds
    /// the app's icon by it.
    const APP_URI: &str = "application://dev.glint.Glint.desktop";
    /// Where the signal comes from: a path of the app's own; a dock reads the entry's URI.
    const PATH: &str = "/dev/glint/Glint/LauncherEntry";
    const INTERFACE: &str = "com.canonical.Unity.LauncherEntry";

    /// The launcher entry's count, told on the session bus.
    pub(super) struct Icon {
        /// The session bus, once reached.
        bus: Arc<Mutex<Option<zbus::Connection>>>,
        /// The last count being told: the next waits for it, so they arrive in order.
        telling: Option<Task<()>>,
        /// The last count told.
        told: usize,
    }

    impl Icon {
        pub(super) fn new(_cx: &mut App) -> Self {
            Icon {
                bus: Arc::default(),
                telling: None,
                told: 0,
            }
        }

        pub(super) fn show(&mut self, badge: &Badge, cx: &mut App) {
            if let Badge::LauncherCount(count) = *badge {
                self.tell(count, cx);
            }
        }

        pub(super) fn window_opened(&mut self, _cx: &mut App) {}

        pub(super) fn quit(&mut self, cx: &mut App) -> Quitting {
            if self.told > 0 {
                self.tell(0, cx);
            }
            match self.telling.take() {
                Some(task) => Box::pin(task),
                None => Box::pin(std::future::ready(())),
            }
        }

        /// Tells the launcher `count`, after the counts told before it.
        fn tell(&mut self, count: usize, cx: &mut App) {
            self.told = count;
            let before = self.telling.take();
            let bus = self.bus.clone();
            self.telling = Some(cx.background_executor().spawn(async move {
                if let Some(before) = before {
                    before.await;
                }
                update(&bus, count).await;
            }));
        }
    }

    /// Sends the entry's `Update`: the count, and whether to show it.
    async fn update(bus: &Mutex<Option<zbus::Connection>>, count: usize) {
        let reached = bus.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let connection = match reached {
            Some(connection) => connection,
            None => match zbus::Connection::session().await {
                Ok(connection) => {
                    *bus.lock().unwrap_or_else(PoisonError::into_inner) = Some(connection.clone());
                    connection
                }
                Err(error) => {
                    log::debug!("badge: no session bus to tell the launcher on: {error}");
                    return;
                }
            },
        };
        let mut properties: HashMap<&str, Variant> = HashMap::new();
        properties.insert(
            "count",
            Variant::from(i64::try_from(count).unwrap_or(i64::MAX)),
        );
        properties.insert("count-visible", Variant::from(count > 0));
        let sent = connection
            .emit_signal(
                None::<zbus::names::BusName>,
                PATH,
                INTERFACE,
                "Update",
                &(APP_URI, properties),
            )
            .await;
        if let Err(error) = sent {
            log::debug!("badge: the launcher was not told: {error}");
        }
    }
}

/// A system with none of the three ways: no badge.
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
mod icon {
    use gpui_kit::App;

    use super::super::{Badge, Quitting};

    pub(super) struct Icon;

    impl Icon {
        pub(super) fn new(_cx: &mut App) -> Self {
            Icon
        }

        pub(super) fn show(&mut self, _badge: &Badge, _cx: &mut App) {}

        pub(super) fn window_opened(&mut self, _cx: &mut App) {}

        pub(super) fn quit(&mut self, _cx: &mut App) -> Quitting {
            Box::pin(std::future::ready(()))
        }
    }
}
