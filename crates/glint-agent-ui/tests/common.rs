//! Shared helpers for the view tests: the tools' own, with the keys of Git, the diff,
//! the chat and Changes bound too.

use std::time::{Duration, Instant};

use glint_agent_ui::agent::AgentView;
use glint_platform::timing::HANG_GUARD;
use glint_tools::test_support::views;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, Focusable, Global, IntoElement,
    Pixels, Point, Render, Size, StyleRefinement, Styled as _, TestAppContext, Window,
    WindowBounds, WindowOptions,
};

pub use glint_tools::test_support::views::*;

/// Initializes what [`views::setup`] does and binds this crate's keys, once an app as it does.
pub fn setup(cx: &mut TestAppContext) {
    struct Ready;
    impl Global for Ready {}
    views::setup(cx);
    cx.update(|cx| {
        if cx.has_global::<Ready>() {
            return;
        }
        cx.set_global(Ready);
        glint_git_ui::init(cx);
        glint_agent_ui::init(cx);
    });
}

/// Opens `build` in a headless window, as [`views::open`] does.
pub fn open<V: Render + Focusable + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut gpui_kit::Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    setup(cx);
    views::open(cx, build)
}

/// Draws a chat as a pane draws its item: as a cached view, drawn again only when it asked to
/// be.
pub struct Pane(pub Entity<AgentView>);

impl Render for Pane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0
            .clone()
            .cached(StyleRefinement::default().size_full())
    }
}

/// Shows the chat `chat` makes or hands over in a [`Pane`] of a new window of `size`, under the
/// app's own root, so its text can be selected. The window has drawn its first frame then, and
/// nothing that frame asked for has run.
pub fn show_chat(
    cx: &mut TestAppContext,
    size: Size<Pixels>,
    chat: impl FnOnce(&mut Window, &mut App) -> Entity<AgentView>,
) -> (AnyWindowHandle, Entity<AgentView>) {
    setup(cx);
    let mut shown = None;
    let bounds = Bounds::new(Point::default(), size);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let (window, _pane) = glint_ui::testing::open_window(cx, options, |window, cx| {
        let view = chat(window, cx);
        shown = Some(view.clone());
        cx.new(|_| Pane(view))
    });
    (window, shown.expect("the chat"))
}

/// Waits (at most [`HANG_GUARD`]) until `done` holds, while the agents' threads work, the chat
/// takes in what they did and is drawn. What the chat shows goes with the failure.
pub fn until(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
    what: &str,
    mut done: impl FnMut(&AgentView, &App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.run_until_parked();
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.pump(cx);
                view.pump_sign_in(cx);
            })
        });
        frame(cx, window);
        if cx.update(|cx| done(view.read(cx), cx)) {
            return;
        }
        assert!(
            started.elapsed() < HANG_GUARD,
            "{what}: not in {} s; the chat: {:#?}",
            HANG_GUARD.as_secs(),
            cx.read(|cx| shown(view.read(cx)))
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What the thread shows: each message, reply, call and notice, in its own words.
fn shown(view: &AgentView) -> Vec<String> {
    let entries = view.session().thread().entries().iter();
    entries.map(|entry| format!("{:?}", entry.kind)).collect()
}
