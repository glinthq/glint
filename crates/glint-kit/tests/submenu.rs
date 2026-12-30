//! A submenu opens on the side it fits from the first frame it shows, and stays
//! there.
//!
//! gpui-component 0.10 chose the side of a submenu that had never been drawn from its parent's
//! width. The submenu asked its parent to draw again once it knew its own width, but it asked while
//! the window was drawing, and GPUI drops such a request. So "Effort: Extra ›" in the agent chat's
//! model menu opened on the left, then jumped to the right when the pointer moved. Glint patched it
//! until gpui-component 0.13, which places a submenu with its real width while its row is drawn.
//!
//! These tests move the pointer (or press keys) and let the app settle. They
//! draw no extra frame of their own before they look, since an extra frame
//! would hide the bug, and they check every frame the window drew, since a
//! submenu shown for one frame on the wrong side is the jump.

extern crate gpui_kit as gpui;

use std::cell::RefCell;
use std::rc::Rc;

use glint_kit::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::test::{ElementSnapshot, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    Bounds, Context, ElementId, Entity, Focusable as _, IntoElement, Modifiers, ParentElement as _,
    Pixels, Render, Styled as _, TestAppContext, VisualTestContext, Window, canvas, deferred, div,
    px, size,
};

// What the application's `glint_ui::init` does for the kit.
use crate::support as glint_ui;

const WINDOW_WIDTH: f32 = 800.;
const SUBMENU_ROW: &str = "Effort: Extra";

/// What one frame drew of the submenu.
#[derive(Clone, Copy, Debug)]
struct Frame {
    /// Whether the submenu showed.
    visible: bool,
    /// Where it was laid out, shown or not.
    bounds: Bounds<Pixels>,
}

/// Every frame that had a submenu in it, in order.
type FrameLog = Rc<RefCell<Vec<Frame>>>;

/// A window that shows `menu` with its left edge at `left`, and writes down
/// what every frame drew of its submenu.
struct Host {
    menu: Entity<PopupMenu>,
    left: Pixels,
    frames: FrameLog,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let frames = self.frames.clone();
        div()
            .size_full()
            .child(
                div()
                    .absolute()
                    .left(self.left)
                    .top(px(100.))
                    .child(self.menu.clone()),
            )
            // Deferred draws paint in order of priority, so this one paints
            // after the menus and reads the submenu as this frame drew it.
            .child(
                deferred(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            if let Some(submenu) = window.try_find("submenu") {
                                frames.borrow_mut().push(Frame {
                                    visible: submenu.visible(),
                                    bounds: submenu.bounds(),
                                });
                            }
                        },
                    )
                    .absolute()
                    .size_0(),
                )
                .with_priority(10_000),
            )
    }
}

/// A menu open in a window, with the log of its submenu's frames.
struct Opened<'a> {
    menu: Entity<PopupMenu>,
    frames: FrameLog,
    cx: &'a mut VisualTestContext,
}

/// An 800px window with a menu `parent` px wide (at least) whose right edge is
/// about `room` px from the window's. The menu has an item and then the
/// submenu row "Effort: Extra", whose submenu is at least `submenu` px wide.
fn open_menu(cx: &mut TestAppContext, parent: f32, submenu: f32, room: f32) -> Opened<'_> {
    let frames = FrameLog::default();
    let (host, cx) = cx.add_window_view({
        let frames = frames.clone();
        move |window, cx| {
            let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
                menu.min_w(px(parent))
                    .item(PopupMenuItem::new("Opus 5.5"))
                    .submenu(SUBMENU_ROW, window, cx, move |sub, _, _| {
                        sub.min_w(px(submenu))
                            .item(PopupMenuItem::new("Default"))
                            .item(PopupMenuItem::new("High"))
                            .item(PopupMenuItem::new("Extra"))
                    })
            });
            Host {
                menu,
                left: px(WINDOW_WIDTH - room - parent),
                frames,
            }
        }
    });
    cx.simulate_resize(size(px(WINDOW_WIDTH), px(600.)));
    cx.run_until_parked();
    let menu = host.read_with(cx, |host, _| host.menu.clone());
    Opened { menu, frames, cx }
}

/// The parent menu, drawn alone before anything opens.
fn parent_bounds(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.update(|window, _| window.find("popup-menu").bounds())
}

/// The submenu row. Its open submenu carries the row's label too (gpui-component
/// 0.13 draws a submenu inside its row), so the row is the match outside it.
fn row_bounds(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let inside = ElementId::from("submenu");
    cx.update(|window, _| {
        window
            .find_all_by_label(SUBMENU_ROW)
            .into_iter()
            .find(|row| !row.path().contains(&inside))
            .expect("the submenu row")
            .bounds()
    })
}

/// The open submenu as the last frame drew it.
fn submenu(cx: &mut VisualTestContext) -> ElementSnapshot {
    cx.update(|window, _| window.find("submenu"))
}

/// Whether the keyboard focus is in the open submenu.
fn submenu_focused(cx: &mut VisualTestContext) -> bool {
    let inside = ElementId::from("submenu");
    cx.update(|window, _| {
        window
            .find_all("popup-menu")
            .into_iter()
            .find(|menu| menu.path().contains(&inside))
            .and_then(|menu| menu.focused())
            == Some(true)
    })
}

/// Hovers the submenu row of `opened` and returns the submenu where it ends up,
/// after checking that no frame showed it anywhere else and that a redraw
/// leaves it there.
fn hover_row(opened: &mut Opened<'_>) -> Bounds<Pixels> {
    let row = row_bounds(opened.cx);
    opened.frames.borrow_mut().clear();
    opened
        .cx
        .simulate_mouse_move(row.center(), None, Modifiers::none());
    opened.cx.run_until_parked();

    let shown = submenu(opened.cx);
    assert!(shown.visible(), "the submenu shows: {shown:?}");
    let shown = shown.bounds();
    let frames = opened.frames.borrow().clone();
    assert!(
        frames
            .iter()
            .all(|frame| !frame.visible || frame.bounds == shown),
        "every frame that showed the submenu showed it at {shown:?}: {frames:?}"
    );

    opened.cx.update(|window, cx| window.render_frame(cx));
    assert_eq!(
        submenu(opened.cx).bounds(),
        shown,
        "the submenu moved on a redraw"
    );
    shown
}

/// A submenu shows on the right of its row when it fits there and on the left when it does not,
/// at once and whatever its parent's own width; the arrow that points at it enters it, the other
/// one leaves it.
#[gpui_kit::test]
fn a_submenu_opens_where_it_fits_and_the_arrows_follow(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    // The parent's width, the submenu's and the room on the right, where only one of the two
    // fits; the side, and the keys in and out.
    for (parent, wide, room, right, enter, leave) in [
        (240., 140., 180., true, "right", "left"),
        (140., 320., 200., false, "left", "right"),
    ] {
        let on_its_side = |row: Bounds<Pixels>, shown: Bounds<Pixels>| {
            if right {
                shown.left() >= row.right()
            } else {
                shown.right() <= row.left()
            }
        };
        let mut opened = open_menu(cx, parent, wide, room);
        let menu = parent_bounds(opened.cx);
        let row = row_bounds(opened.cx);
        let shown = hover_row(&mut opened);
        let room = px(WINDOW_WIDTH) - menu.right();
        assert_eq!(
            (shown.size.width < room, menu.size.width < room),
            (right, !right),
            "the case under test: {shown:?} and {menu:?} with {room:?} on the right"
        );
        assert!(on_its_side(row, shown), "{shown:?} beside {row:?}");

        // By the keys, in a window where nothing has opened yet.
        let Opened { menu, cx, .. } = open_menu(cx, parent, wide, f32::from(room));
        cx.update(|window, cx| menu.read(cx).focus_handle(cx).focus(window, cx));
        cx.simulate_keystrokes("down down");
        let (row, shown) = (row_bounds(cx), submenu(cx).bounds());
        assert!(on_its_side(row, shown), "{shown:?} beside {row:?}");
        cx.simulate_keystrokes(enter);
        assert!(submenu_focused(cx), "{enter} enters the submenu");
        cx.simulate_keystrokes(leave);
        assert!(!submenu_focused(cx), "{leave} goes back to the menu");
        assert!(submenu(cx).visible(), "and the submenu stays open");
    }
}
