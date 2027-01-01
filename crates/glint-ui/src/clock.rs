//! What draws a view again when the times it says ("5m", "Working 12s") are behind.
//!
//! ```ignore
//! fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
//!     Clock::wake(self, |list| &mut list.clock, Duration::from_secs(60), cx);
//!     // ...
//! }
//! ```
//!
//! Nothing else does it: a spinner turns without the view around it being drawn again.

use std::time::Duration;

use gpui_kit::{AsyncApp, Context, Task, WeakEntity};

/// Wakes the view that holds it while that view is drawn.
#[derive(Default)]
pub struct Clock {
    wake: Option<Task<()>>,
}

impl Clock {
    /// Has `view` drawn again in `after`, unless it waits for that already. Called as the view is
    /// drawn, which makes it go on for as long as the view is in sight: one out of sight is woken
    /// once more, and no frame is asked for in between. `clock` is where the view holds it.
    pub fn wake<V: 'static>(
        view: &mut V,
        clock: fn(&mut V) -> &mut Self,
        after: Duration,
        cx: &mut Context<V>,
    ) {
        if clock(view).wake.is_some() {
            return;
        }
        let timer = cx.background_executor().timer(after);
        clock(view).wake = Some(
            cx.spawn(async move |this: WeakEntity<V>, cx: &mut AsyncApp| {
                timer.await;
                // The view may be gone by then.
                this.update(cx, |view, cx| {
                    clock(view).wake = None;
                    cx.notify();
                })
                .ok();
            }),
        );
    }

    /// Nothing the view says changes with the time any more.
    pub fn stop(&mut self) {
        self.wake = None;
    }
}
