//! A select that is alive: where its list opens, and what the pointer and the keys do in it.

use std::cell::RefCell;
use std::rc::Rc;

use glint_kit::select::{Select, SelectOption};
use gpui_kit::{
    Bounds, InteractiveElement as _, IntoElement as _, Modifiers, ParentElement as _, Pixels,
    Styled as _, TestAppContext, VisualTestContext, div, point, px, size,
};

use crate::support::show;

const FRUIT: [&str; 5] = ["Apple", "Banana", "Blueberry", "Cherry", "Date"];

struct Page {
    picked: Rc<RefCell<Vec<usize>>>,
}

/// A window of 400 by 400 with a select `top` px from its top, with `count` answers of which the
/// fourth is off and `selected` is picked. What is picked in it is written down, and picked then.
fn page(
    cx: &mut TestAppContext,
    top: f32,
    count: usize,
    selected: Option<usize>,
) -> (Page, &mut VisualTestContext) {
    let picked: Rc<RefCell<Vec<usize>>> = Rc::default();
    let window = show(cx, {
        let picked = picked.clone();
        move |_, _| {
            let selected = picked.borrow().last().copied().or(selected);
            let picked = picked.clone();
            div()
                .absolute()
                .top(px(top))
                .left(px(100.))
                .debug_selector(|| "select".into())
                .child(
                    Select::new("fruit")
                        .w(px(160.))
                        .placeholder("Pick one")
                        .options((0..count).map(|ix| {
                            let name = FRUIT.get(ix).map_or("Fruit", |name| *name);
                            SelectOption::new(name).disabled(ix == 3)
                        }))
                        .selected(selected)
                        .on_change(move |ix, window, _| {
                            picked.borrow_mut().push(*ix);
                            window.refresh();
                        }),
                )
                .into_any_element()
        }
    });
    window.simulate_resize(size(px(400.), px(400.)));
    window.update(|_, cx| {
        // The list stands still where it opens.
        let mut theme = glint_theme::theme(cx).clone();
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
    });
    window.run_until_parked();
    (Page { picked }, window)
}

fn place(window: &mut VisualTestContext, name: &'static str) -> Option<Bounds<Pixels>> {
    window.debug_bounds(name)
}

fn press(window: &mut VisualTestContext, name: &'static str) {
    let at = place(window, name).expect(name).center();
    window.simulate_click(at, Modifiers::none());
    window.run_until_parked();
}

fn is_open(window: &mut VisualTestContext) -> bool {
    place(window, "select-content").is_some()
}

#[gpui_kit::test]
fn the_list_lies_over_its_button(cx: &mut TestAppContext) {
    let (page, window) = page(cx, 180., 5, Some(2));
    press(window, "select");
    let button = place(window, "select").expect("a button");
    let list = place(window, "select-content").expect("a list");
    let row = place(window, "select-option 2").expect("a row");
    assert!(
        (row.center().y - button.center().y).abs() <= px(0.5),
        "the picked row {row:?} is over {button:?}"
    );
    assert_eq!(list.left(), button.left() + px(1.), "as in shadcn");
    assert_eq!(list.size.width, button.size.width);

    press(window, "select-option 0");
    assert_eq!(*page.picked.borrow(), [0]);
    assert!(!is_open(window));
}

/// A list opened with the pointer gives the keyboard back to the field it was in, however it
/// closes: the next letter, and ⌘↵, are that field's.
#[gpui_kit::test]
fn the_keyboard_goes_back_to_where_it_was(cx: &mut TestAppContext) {
    let (page, window) = page(cx, 180., 5, Some(2));
    let typed = window.update(|window, cx| {
        let typed = cx.focus_handle();
        typed.focus(window, cx);
        typed
    });
    let back = |window: &mut VisualTestContext, how: &str| {
        assert!(!is_open(window), "{how}");
        assert!(
            window.update(|window, _| typed.is_focused(window)),
            "after {how}"
        );
    };
    press(window, "select");
    press(window, "select-option 0");
    assert_eq!(*page.picked.borrow(), [0]);
    back(window, "a pick");
    press(window, "select");
    window.simulate_keystrokes("escape");
    window.run_until_parked();
    back(window, "Escape");
    press(window, "select");
    window.simulate_click(point(px(20.), px(20.)), Modifiers::none());
    window.run_until_parked();
    back(window, "a press elsewhere");
    press(window, "select");
    press(window, "select");
    back(window, "the button again");
}

/// By the edges of the window there is no room for the list to lie over its button.
#[gpui_kit::test]
fn the_list_opens_where_there_is_room(cx: &mut TestAppContext) {
    let (_, window) = page(cx, 10., 5, Some(4));
    press(window, "select");
    let button = place(window, "select").expect("a button");
    let list = place(window, "select-content").expect("a list");
    assert_eq!(list.top(), button.bottom() + px(4.), "under the button");
}

#[gpui_kit::test]
fn a_list_low_in_the_window_opens_over_its_button(cx: &mut TestAppContext) {
    let (_, window) = page(cx, 360., 5, Some(0));
    press(window, "select");
    let button = place(window, "select").expect("a button");
    let list = place(window, "select-content").expect("a list");
    let gap = button.top() - list.bottom();
    assert!((gap - px(4.)).abs() <= px(0.5), "{gap} over the button");
}

#[gpui_kit::test]
fn a_long_list_shows_the_picked_row_and_scrolls(cx: &mut TestAppContext) {
    let (page, window) = page(cx, 100., 40, Some(30));
    press(window, "select");
    let inside = |window: &mut VisualTestContext, name| {
        let list = place(window, "select-content").expect("a list");
        let row = place(window, name).expect("a row");
        assert!(
            row.top() >= list.top() && row.bottom() <= list.bottom(),
            "{name} at {row:?} is seen in {list:?}"
        );
        assert!(list.bottom() <= px(392.), "it fits in the window: {list:?}");
    };
    inside(window, "select-option 30");
    window.simulate_keystrokes("home");
    window.run_until_parked();
    inside(window, "select-option 0");
    window.simulate_keystrokes("end");
    window.run_until_parked();
    inside(window, "select-option 39");
    window.simulate_keystrokes("enter");
    assert_eq!(*page.picked.borrow(), [39]);
}

#[gpui_kit::test]
fn the_keys_pick(cx: &mut TestAppContext) {
    let (page, window) = page(cx, 180., 5, Some(1));
    let focus = |window: &mut VisualTestContext| {
        window.simulate_keystrokes("tab");
        window.update(|window, cx| window.focus_next(cx));
        window.run_until_parked();
    };
    focus(window);
    let button = window
        .update(|window, cx| window.focused(cx))
        .expect("a focus");
    // The first arrow opens it where it is, the next ones go over what is off.
    window.simulate_keystrokes("down");
    window.run_until_parked();
    assert!(is_open(window));
    window.simulate_keystrokes("down down enter");
    window.run_until_parked();
    assert_eq!(*page.picked.borrow(), [4]);
    assert!(!is_open(window));
    assert!(
        window.update(|window, _| button.is_focused(window)),
        "the button has the keyboard again"
    );

    // The picked one again is no change, and Escape is none either.
    window.simulate_keystrokes("space enter");
    window.simulate_keystrokes("enter up escape");
    window.run_until_parked();
    assert!(!is_open(window));
    assert_eq!(*page.picked.borrow(), [4]);
    assert!(window.update(|window, _| button.is_focused(window)));
}

#[gpui_kit::test]
fn typing_finds_a_row(cx: &mut TestAppContext) {
    for (typed, wanted) in [("b l", 2), ("b b", 2), ("d", 4), ("c", 0), ("b", 1)] {
        let (page, window) = page(cx, 180., 5, None);
        press(window, "select");
        window.simulate_keystrokes(typed);
        window.simulate_keystrokes("enter");
        window.run_until_parked();
        assert_eq!(*page.picked.borrow(), [wanted], "after {typed}");
    }
}

#[gpui_kit::test]
fn a_press_elsewhere_closes_it(cx: &mut TestAppContext) {
    let (page, window) = page(cx, 10., 5, Some(4));
    press(window, "select");
    assert!(is_open(window));
    press(window, "select");
    assert!(!is_open(window), "its button closes it");
    press(window, "select");
    // A row that is off is no answer, and leaves the list open.
    press(window, "select-option 3");
    assert!(is_open(window));
    window.simulate_click(point(px(20.), px(380.)), Modifiers::none());
    window.run_until_parked();
    assert!(!is_open(window));
    assert!(page.picked.borrow().is_empty());
}
