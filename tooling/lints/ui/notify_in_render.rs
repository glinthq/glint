// Tests for the `notify_in_render` lint (Glint's: Zed's library has no UI test for it).

#![allow(unused)]

extern crate gpui;

use gpui::*;

// ============================================================
// SHOULD WARN — cx.notify() runs on every render pass
// ============================================================

struct Ticker {
    ticks: u32,
}

impl Render for Ticker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ticks += 1;
        cx.notify();
        ()
    }
}

// Inside a block or a branch of render it still runs during the pass.
struct Branching {
    dirty: bool,
}

impl Render for Branching {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.dirty {
            cx.notify();
        }
        ()
    }
}

// ============================================================
// SHOULD NOT WARN
// ============================================================

// In an event handler: the closure runs later, not during render.
struct Clicker {
    clicks: u32,
}

fn on_click(handler: impl Fn(&mut Context<'_, Clicker>) + 'static) {}

impl Render for Clicker {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        on_click(|cx| cx.notify());
        ()
    }
}

// Outside render: a method that changes state and asks for a redraw.
impl Clicker {
    fn click(&mut self, cx: &mut Context<Self>) {
        self.clicks += 1;
        cx.notify();
    }
}

// A `render` that is not GPUI's `Render::render`.
struct Report;

impl Report {
    fn render(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }
}

fn main() {}
