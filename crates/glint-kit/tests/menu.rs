//! A menu's rows, and what the pointer and the keys do in it.

use std::cell::RefCell;
use std::rc::Rc;

use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::assets::IconName;
use gpui_kit::{
    Bounds, Entity, Focusable as _, InteractiveElement as _, IntoElement as _, Modifiers,
    MouseButton, ParentElement as _, Pixels, SharedString, Styled as _, TestAppContext,
    VisualTestContext, Window, div, point, px,
};

use crate::support::show;

type Filled = Rc<RefCell<Option<Entity<PopupMenu>>>>;

/// A window with one open menu, which has the keyboard.
fn open(
    cx: &mut TestAppContext,
    fill: impl Fn(PopupMenu, &mut Window, &mut gpui::Context<PopupMenu>) -> PopupMenu + 'static,
) -> &mut VisualTestContext {
    let opened = Filled::default();
    show(cx, move |window, cx| {
        let menu = opened
            .borrow_mut()
            .get_or_insert_with(|| {
                let menu = PopupMenu::build(window, cx, |menu, window, cx| fill(menu, window, cx));
                menu.focus_handle(cx).focus(window, cx);
                menu
            })
            .clone();
        div()
            .absolute()
            .top(px(20.))
            .left(px(20.))
            .child(menu)
            .into_any_element()
    })
}

fn at(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
}

#[gpui_kit::test]
fn labels_stand_on_one_line(cx: &mut TestAppContext) {
    let cx = open(cx, |menu, window, cx| {
        menu.label("Group")
            .item(PopupMenuItem::new("Copy").icon(IconName::Copy))
            .item(PopupMenuItem::new("Plain"))
            .item(PopupMenuItem::new("Ticked").checked(true))
            .submenu("More", window, cx, |menu, _, _| {
                menu.item(PopupMenuItem::new("Inside"))
            })
    });
    let line = at(cx, "menu-content 1").left();
    for selector in ["menu-content 2", "menu-content 3", "menu-content 4"] {
        assert_eq!(at(cx, selector).left(), line, "{selector}");
    }
    // `pl-7`, and the group's name starts there too.
    assert!((line - at(cx, "menu-label 0").left() - px(24.5)).abs() <= px(0.5));
}

#[gpui_kit::test]
fn without_icons_labels_start_at_the_edge(cx: &mut TestAppContext) {
    let cx = open(cx, |menu, _, _| {
        menu.label("Group")
            .item(PopupMenuItem::new("Plain"))
            .item(PopupMenuItem::new("Ticked").checked(true))
    });
    let line = at(cx, "menu-content 1").left();
    assert_eq!(at(cx, "menu-content 2").left(), line);
    // `px-1.5`.
    assert!((line - at(cx, "menu-label 0").left() - px(5.25)).abs() <= px(0.5));
}

type Chosen = Rc<RefCell<Vec<&'static str>>>;

fn row(name: &'static str, chosen: &Chosen) -> PopupMenuItem {
    let chosen = chosen.clone();
    PopupMenuItem::new(name).on_click(move |_, _, _| chosen.borrow_mut().push(name))
}

#[gpui_kit::test]
fn the_arrows_pass_over_what_cannot_be_chosen(cx: &mut TestAppContext) {
    let chosen = Chosen::default();
    let cx = open(cx, {
        let chosen = chosen.clone();
        move |menu, _, _| {
            menu.label("Group")
                .item(row("First", &chosen))
                .separator()
                .item(row("Dimmed", &chosen).disabled(true))
                .item(row("Last", &chosen))
        }
    });
    cx.simulate_keystrokes("down down enter");
    assert_eq!(*chosen.borrow(), ["Last"]);
    // Past the last row comes the first.
    cx.simulate_keystrokes("down down down enter");
    assert_eq!(*chosen.borrow(), ["Last", "First"]);
    // And over the first the last.
    cx.simulate_keystrokes("up enter");
    assert_eq!(*chosen.borrow(), ["Last", "First", "Last"]);
}

#[gpui_kit::test]
fn a_dimmed_row_does_nothing(cx: &mut TestAppContext) {
    let chosen = Chosen::default();
    let cx = open(cx, {
        let chosen = chosen.clone();
        move |menu, _, _| {
            menu.item(row("Dimmed", &chosen).disabled(true))
                .item(row("Live", &chosen))
        }
    });
    let dimmed = at(cx, "menu-content 0").center();
    cx.simulate_click(dimmed, Modifiers::none());
    assert!(chosen.borrow().is_empty());
    let live = at(cx, "menu-content 1").center();
    cx.simulate_click(live, Modifiers::none());
    assert_eq!(*chosen.borrow(), ["Live"]);
}

/// A field that has the keyboard, and in it an element with a context menu.
fn context<'a>(
    cx: &'a mut TestAppContext,
    inner: &'static [&'static str],
) -> (
    &'a mut VisualTestContext,
    Rc<RefCell<Option<gpui::FocusHandle>>>,
) {
    let focus = Rc::new(RefCell::new(None));
    let cx = show(cx, {
        let focus = focus.clone();
        move |window, cx| {
            let handle = focus
                .borrow_mut()
                .get_or_insert_with(|| {
                    let handle = cx.focus_handle();
                    handle.focus(window, cx);
                    handle
                })
                .clone();
            div()
                .id("outer")
                .track_focus(&handle)
                .size(px(400.))
                .child(
                    div()
                        .id("inner")
                        .size(px(200.))
                        .context_menu(move |menu, _, _| {
                            inner.iter().fold(menu, |menu, name| {
                                menu.item(PopupMenuItem::new(SharedString::from(*name)))
                            })
                        }),
                )
                .context_menu(|menu, _, _| {
                    menu.item(PopupMenuItem::new("Outer"))
                        .item(PopupMenuItem::new("Outer too"))
                })
                .into_any_element()
        }
    });
    (cx, focus)
}

fn right_click(cx: &mut VisualTestContext, x: f32, y: f32) {
    cx.simulate_mouse_down(point(px(x), px(y)), MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(point(px(x), px(y)), MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

fn focused(cx: &mut VisualTestContext, focus: &Rc<RefCell<Option<gpui::FocusHandle>>>) -> bool {
    let handle = focus.borrow().clone().expect("the page was drawn");
    cx.update(|window, _| handle.is_focused(window))
}

#[gpui_kit::test]
fn the_innermost_element_opens_its_menu_and_esc_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let (cx, focus) = context(cx, &["Inner"]);
    right_click(cx, 100., 100.);
    assert!(!focused(cx, &focus), "the menu has the keyboard");
    assert!(cx.debug_bounds("menu-content 0").is_some());
    assert!(
        cx.debug_bounds("menu-content 1").is_none(),
        "one menu, one row"
    );
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("menu-content 0").is_none());
    assert!(focused(cx, &focus));
}

#[gpui_kit::test]
fn an_empty_menu_leaves_the_press_to_the_element_around(cx: &mut TestAppContext) {
    let (cx, focus) = context(cx, &[]);
    right_click(cx, 100., 100.);
    assert!(
        cx.debug_bounds("menu-content 1").is_some(),
        "the outer menu"
    );
    // A second press while a menu is open: the keyboard still goes back to where it was first.
    right_click(cx, 120., 300.);
    assert!(cx.debug_bounds("menu-content 1").is_some());
    cx.simulate_keystrokes("escape");
    assert!(focused(cx, &focus));
}

#[gpui_kit::test]
fn shift_f10_opens_the_menu_of_what_has_the_keyboard(cx: &mut TestAppContext) {
    let (cx, _) = context(cx, &["Inner"]);
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("menu-content 1").is_some(),
        "the outer menu"
    );
}

/// Nothing has the keyboard when the menu opens: it goes where the menu itself says.
#[gpui_kit::test]
fn a_menu_says_where_the_keyboard_goes_when_nothing_had_it(cx: &mut TestAppContext) {
    let focus = Rc::new(RefCell::new(None));
    let cx = show(cx, {
        let focus = focus.clone();
        move |_, cx| {
            let handle: gpui::FocusHandle = focus
                .borrow_mut()
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            div()
                .size(px(400.))
                .child(div().id("tool").size(px(10.)).track_focus(&handle))
                .child(
                    div()
                        .id("list")
                        .size(px(200.))
                        .context_menu(move |menu, _, _| {
                            menu.returns_focus_to(handle.clone())
                                .item(PopupMenuItem::new("Row"))
                        }),
                )
                .into_any_element()
        }
    });
    assert!(!focused(cx, &focus));
    right_click(cx, 100., 100.);
    assert!(cx.debug_bounds("menu-content 0").is_some());
    cx.simulate_keystrokes("escape");
    assert!(focused(cx, &focus));
}
