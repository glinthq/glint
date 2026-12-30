//! ⌘+ / ⌘= / ⌘− / ⌘0 (`workbench.action.zoomIn` / `zoomOut` / `zoomReset`): zoom the
//! whole window, like VS Code and Cursor.
//!
//! The window draws every logical pixel `factor` times larger (GPUI's window zoom, a
//! Glint patch in `vendor/gpui-pre`): layout, text, icons and hit testing all scale
//! together and text stays sharp. Levels follow VS Code's `window.zoomLevel`: each
//! level is 20% (factor 1.2^level), 0 is 100%. The setting is the level every window
//! starts from and Reset Zoom returns to; the commands change the session's level
//! without writing settings (VS Code's `window.zoomPerWindow` behaves the same).

use glint_platform::num::saturate;
use gpui_kit::{App, Global, Window};

use glint_base::actions::{ZoomIn, ZoomOut, ZoomReset};

/// Smallest and largest zoom level (the `window.zoomLevel` schema range).
pub const LEVELS: std::ops::RangeInclusive<f32> = -8.0..=8.0;

/// Each level scales the window by 20% (VS Code's zoom levels).
const STEP: f32 = 1.2;

/// The session's zoom: levels away from the configured `window.zoomLevel`.
/// Observe this global to follow zoom changes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zoom {
    steps: f32,
}

impl Global for Zoom {}

/// Registers the zoom commands (they work wherever focus is, even with no window).
pub fn init(cx: &mut App) {
    cx.on_action(|_: &ZoomIn, cx| step(1., cx));
    cx.on_action(|_: &ZoomOut, cx| step(-1., cx));
    cx.on_action(|_: &ZoomReset, cx| reset(cx));
}

/// The level `window.zoomLevel` configures.
fn configured(cx: &App) -> f32 {
    clamp(glint_base::config::settings(cx).workbench.zoom_level)
}

fn clamp(level: f32) -> f32 {
    if level.is_finite() {
        level.clamp(*LEVELS.start(), *LEVELS.end())
    } else {
        0.
    }
}

/// The current zoom level (0 = 100%).
pub fn level(cx: &App) -> f32 {
    let steps = cx.try_global::<Zoom>().map_or(0., |z| z.steps);
    clamp(configured(cx) + steps)
}

/// The factor the window is scaled by (1.0 = 100%).
pub fn factor(cx: &App) -> f32 {
    STEP.powf(level(cx))
}

/// The zoom as a percentage, as the info bar shows it (`120%`).
pub fn percent(cx: &App) -> u32 {
    saturate::<u32>((factor(cx) * 100.).round())
}

/// Zooms in (`delta` > 0) or out by whole levels, within [`LEVELS`].
pub fn step(delta: f32, cx: &mut App) {
    let current = level(cx);
    let next = clamp(current + delta);
    if next != current {
        let steps = next - configured(cx);
        cx.set_global(Zoom { steps });
    }
}

/// Back to the configured level.
pub fn reset(cx: &mut App) {
    if cx.try_global::<Zoom>().is_some_and(|z| z.steps != 0.) {
        cx.set_global(Zoom::default());
    }
}

/// Applies the current zoom to `window`, and keeps the native traffic lights centered
/// in the title bar, which grows with the zoom while they do not.
pub fn apply(window: &mut Window, cx: &mut App) {
    let factor = factor(cx);
    if window.zoom() == factor {
        return;
    }
    window.set_zoom(factor, cx);
    // Only macOS draws window buttons of its own; elsewhere the title bar draws them
    // and they zoom with it.
    #[cfg(target_os = "macos")]
    {
        let metrics = glint_theme::theme(cx).metrics.clone();
        let lights = gpui_kit::point(
            metrics.traffic_light_x * factor,
            metrics.traffic_light_y + metrics.titlebar_height * ((factor - 1.) / 2.),
        );
        window.set_traffic_light_position(lights);
    }
}
