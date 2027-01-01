//! The clock of a view that says times: a minute's or a second's redraw, while it is drawn.

extern crate gpui_kit as gpui;

use std::time::Duration;

use glint_ui::Clock;
use gpui_kit::{Context, IntoElement, Render, TestAppContext, Window, div};

/// A view that says a time, while `says` holds.
#[derive(Default)]
struct Ages {
    clock: Clock,
    says: bool,
    drawn: usize,
}

impl Render for Ages {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn += 1;
        if self.says {
            Clock::wake(self, |ages| &mut ages.clock, Duration::from_secs(60), cx);
        } else {
            self.clock.stop();
        }
        div()
    }
}

/// It draws the view once each time, however often the view is drawn in between, and no more once
/// the view says no time.
#[gpui_kit::test]
fn a_view_that_says_a_time_is_drawn_again_when_it_changes(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, _| Ages {
        says: true,
        ..Ages::default()
    });
    cx.run_until_parked();
    let mut drawn_after = |seconds, says| {
        view.update(cx, |ages, cx| {
            ages.says = says;
            cx.notify();
        });
        cx.run_until_parked();
        let before = view.read_with(cx, |ages, _| ages.drawn);
        cx.executor().advance_clock(Duration::from_secs(seconds));
        cx.run_until_parked();
        view.read_with(cx, |ages, _| ages.drawn) - before
    };
    assert_eq!(drawn_after(59, true), 0);
    assert_eq!(drawn_after(1, true), 1);
    assert_eq!(drawn_after(120, true), 2);
    assert_eq!(drawn_after(120, false), 0);
}
