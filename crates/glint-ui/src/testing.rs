//! Helpers for tests and headless renders (screenshots) that open windows.

use std::future::Future as _;

use gpui_kit::base::Root;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Pixels, Render, Size, Task,
    TestAppContext, Window, WindowOptions,
};

/// Opens a window in a test the way `gpui_kit::open_window` does in the app (the view
/// inside GPUI Kit's `Root`), but at once: the window and its first frame exist when
/// this returns.
///
/// Since gpui-pre 0.3.16 `gpui_kit::open_window` opens the window on a later turn of the event loop
/// and needs a `'static` builder. Tests check what the first frame shows and fill slots the test
/// owns from the builder, so they open their windows through the test platform's own synchronous
/// call instead, as GPUI Kit's tests do.
///
/// Of `options` only the size of `window_bounds` is used (the test platform places a
/// window at the origin); without bounds the window fills the test display.
pub fn open_window<V: Render + 'static>(
    cx: &mut TestAppContext,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (AnyWindowHandle, Entity<V>) {
    let mut content = None;
    let build = |window: &mut Window, cx: &mut gpui_kit::Context<Root>| {
        let view = build(window, cx);
        content = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = match options.window_bounds {
        Some(bounds) => cx.open_window(bounds.get_bounds().size, build),
        None => cx.add_window(build),
    };
    // The test platform runs the builder before it returns the window.
    let view = content.expect("the window ran its builder");
    (window.into(), view)
}

/// Opens a hidden window of `size` in a headless app (screenshot tools), with the view
/// inside GPUI Kit's `Root`, at once: like [`open_window`], for a [`HeadlessAppContext`].
pub fn open_headless_window<V: Render + 'static>(
    cx: &mut HeadlessAppContext,
    size: Size<Pixels>,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> anyhow::Result<(AnyWindowHandle, Entity<V>)> {
    let mut content = None;
    let window = cx.open_window(size, |window, cx| {
        let view = build(window, cx);
        content = Some(view.clone());
        cx.new(|cx| Root::new(view, window, cx))
    })?;
    let view = content.ok_or_else(|| anyhow::anyhow!("the window did not run its builder"))?;
    Ok((window.into(), view))
}

/// What `task` gives, once the test has run every task that can run: for a window that
/// `App::open_window` or the app's own window calls open on a later turn of the event
/// loop. Panics when the task is still waiting then.
pub fn finish<T: 'static>(cx: &TestAppContext, task: Task<T>) -> T {
    cx.run_until_parked();
    let mut task = std::pin::pin!(task);
    match task
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("the task waits for something the test never does"),
    }
}
