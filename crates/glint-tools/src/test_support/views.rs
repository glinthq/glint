//! Shared helpers for the view tests: app setup, opening a view in a headless
//! window, key presses and event recording.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, EventEmitter, Focusable, Global,
    OperatingSystem, PlatformInfo, PlatformTarget, Render, TestAppContext, Window, WindowBounds,
    WindowOptions, point, px, size,
};

/// Initializes Kit, the theme (animations off), glint-ui and the tool keys, once an app: a key bound twice acts
/// twice.
///
/// The keys pressed in these tests are the macOS ones, whatever machine runs them. Glint's
/// platform and the system GPUI reports are both macOS, so a Kit field has its macOS keys too:
/// it answers ⌘↵ as well as the tool around it.
pub fn setup(cx: &mut TestAppContext) {
    struct Ready;
    impl Global for Ready {}
    cx.set_platform_info(PlatformInfo {
        os: OperatingSystem::Mac,
        target: PlatformTarget::Native,
    });
    cx.update(|cx| {
        if cx.has_global::<Ready>() {
            return;
        }
        cx.set_global(Ready);
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_theme::set_platform(glint_theme::Platform::Mac, cx);
        let mut theme = glint_theme::Theme::dark();
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
        glint_ui::init(cx);
        crate::init(cx);
    });
}

/// Opens `build` in a 900×700 headless window, focuses it and renders a frame.
pub fn open<V: Render + Focusable + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut gpui_kit::Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    setup(cx);
    let (window, view) = glint_ui::testing::open_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(900.), px(700.)),
            })),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| build(window, cx)),
    );
    focus(cx, window, &view);
    (window, view)
}

/// Focuses `view` and renders a frame.
pub fn focus<V: Focusable + 'static>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<V>,
) {
    cx.update_window(window, |_, window, cx| {
        let handle = view.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        window.render_frame(cx);
    })
    .expect("window");
}

/// A relative path with `/` between its parts, as the tests write paths on every
/// system (Windows shows `src\caret.rs`).
pub fn slashed(path: &Path) -> String {
    path.iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Renders a frame (after state changes made outside the window).
pub fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("window");
}

/// Presses `key` (GPUI keystroke syntax) at the current focus.
pub fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    cx.update_window(window, |_, window, cx| window.press(key, cx))
        .expect("window");
}

/// Types `text` at the current focus.
pub fn type_text(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    cx.update_window(window, |_, window, cx| window.input(text, cx))
        .expect("window");
}

/// Runs background work and renders.
pub fn settle(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..3 {
        cx.run_until_parked();
        frame(cx, window);
    }
}

/// Records every event `entity` emits.
pub fn record<V, E>(cx: &mut TestAppContext, entity: &Entity<V>) -> Rc<RefCell<Vec<E>>>
where
    V: EventEmitter<E> + 'static,
    E: Clone + 'static,
{
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|cx: &mut App| {
        cx.subscribe(entity, move |_, event: &E, _| {
            sink.borrow_mut().push(event.clone())
        })
        .detach();
    });
    events
}

/// Updates `view` inside its window (for methods that need `&mut Window`).
pub fn with_window<V: 'static, R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<V>,
    f: impl FnOnce(&mut V, &mut Window, &mut gpui_kit::Context<V>) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |v, cx| f(v, window, cx))
    })
    .expect("window")
}
