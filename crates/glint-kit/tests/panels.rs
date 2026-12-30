//! Panels and navigation in a person's hands: what is found, what closes, where the arrows go, and
//! what folds.

use std::time::Duration;

use glint_kit::button::Button;
use glint_kit::combobox::{Combobox, ComboboxOption};
use glint_kit::drawer::{
    Drawer, DrawerClose, DrawerContent, DrawerDirection, DrawerSnapPoint, DrawerTitle,
    DrawerTrigger,
};
use glint_kit::menu::PopupMenuItem;
use glint_kit::menubar::{Menubar, MenubarMenu};
use glint_kit::navigation_menu::{
    NavigationMenu, NavigationMenuContent, NavigationMenuItem, NavigationMenuLink,
    NavigationMenuList, NavigationMenuTrigger,
};
use glint_kit::sheet::{Sheet, SheetContent, SheetSide, SheetTitle, SheetTrigger};
use glint_kit::sidebar::{
    Sidebar, SidebarCollapsible, SidebarContent, SidebarGroup, SidebarGroupLabel, SidebarInset,
    SidebarMenu, SidebarMenuButton, SidebarMenuItem, SidebarProvider, SidebarRail, SidebarTrigger,
};
use glint_kit::sonner;
use glint_kit::toast::Toaster;
use gpui_kit::assets::IconName;
use gpui_kit::{
    AnyElement, AppContext as _, FocusHandle, InteractiveElement as _, IntoElement as _, Modifiers,
    MouseButton, ParentElement as _, Pixels, Point, SharedString, Styled as _, TestAppContext,
    VisualTestContext, div, point, px, size,
};

use crate::small_parts::{Said, click, is_there, keys, still, tab};
use crate::support::show;

/// A wide window that shows `draw` whole, with things that stand still.
fn wide(
    cx: &mut TestAppContext,
    draw: impl Fn() -> AnyElement + 'static,
) -> &mut VisualTestContext {
    let window = show(cx, move |_, _| draw());
    window.simulate_resize(size(px(900.), px(600.)));
    window.update(|_, cx| {
        let mut theme = glint_theme::theme(cx).clone();
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
    });
    window.run_until_parked();
    window
}

fn place(window: &mut VisualTestContext, name: &'static str) -> gpui_kit::Bounds<Pixels> {
    window.debug_bounds(name).expect(name)
}

/// Time goes by, a frame at a time.
fn wait(window: &mut VisualTestContext, millis: u64) {
    for _ in 0..millis.div_ceil(20) {
        window.executor().advance_clock(Duration::from_millis(20));
        window.update(|window, _| window.refresh());
        window.run_until_parked();
    }
}

/// The pointer takes hold at `from` and lets go `by` farther, `millis` later.
fn pull(window: &mut VisualTestContext, from: Point<Pixels>, by: Point<Pixels>, millis: u64) {
    window.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for part in [0.25, 0.5, 0.75, 1.] {
        window
            .executor()
            .advance_clock(Duration::from_millis(millis / 4));
        window.simulate_mouse_move(
            from + point(by.x * part, by.y * part),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.run_until_parked();
    }
    window.simulate_mouse_up(from + by, MouseButton::Left, Modifiers::none());
    window.run_until_parked();
}

// ------------------------------------------------------------- combobox ----

fn fruit() -> Combobox {
    Combobox::new("fruit").placeholder("Fruit").options([
        ComboboxOption::new("apple").label("Apple"),
        ComboboxOption::new("banana").label("Banana"),
        ComboboxOption::new("blackberry")
            .label("Blackberry")
            .disabled(true),
        ComboboxOption::new("orange").label("Orange"),
    ])
}

fn shown(window: &mut VisualTestContext) -> [bool; 4] {
    [
        "combobox-option Apple",
        "combobox-option Banana",
        "combobox-option Blackberry",
        "combobox-option Orange",
    ]
    .map(|name| is_there(window, name))
}

fn values(said: &Said<Vec<SharedString>>) -> Vec<Vec<String>> {
    said.take()
        .iter()
        .map(|values| values.iter().map(ToString::to_string).collect())
        .collect()
}

/// A combobox made by `draw`, and what it says is chosen.
fn combobox(
    cx: &mut TestAppContext,
    draw: fn() -> Combobox,
) -> (Said<Vec<SharedString>>, &mut VisualTestContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || {
            let hears = said.hears();
            draw()
                .on_value_change(move |values, window, cx| hears(&values.to_vec(), window, cx))
                .into_any_element()
        }
    });
    (said, window)
}

#[gpui_kit::test]
fn a_combobox_finds_what_is_typed_and_takes_it(cx: &mut TestAppContext) {
    let (said, window) = combobox(cx, fruit);
    assert_eq!(shown(window), [false; 4], "closed at first");
    tab(window);
    window.simulate_input("AN");
    window.run_until_parked();
    assert_eq!(
        shown(window),
        [false, true, false, true],
        "found in either case"
    );
    keys(window, "enter");
    assert_eq!(values(&said), [["banana"]], "the first that is found");
    assert_eq!(shown(window), [false; 4], "it closes");

    keys(window, "down");
    assert_eq!(
        shown(window),
        [true; 4],
        "the whole list, whatever is chosen"
    );
    keys(window, "down enter");
    assert_eq!(values(&said), [["orange"]], "past the one that is off");

    keys(window, "down escape");
    assert_eq!(shown(window), [false; 4], "Esc closes it");
    assert!(values(&said).is_empty(), "and chooses nothing");
}

#[gpui_kit::test]
fn a_combobox_says_when_nothing_is_found(cx: &mut TestAppContext) {
    let (said, window) = combobox(cx, || fruit().empty("Nothing"));
    tab(window);
    window.simulate_input("zz");
    window.run_until_parked();
    assert!(is_there(window, "combobox-empty"));
    keys(window, "enter");
    assert!(values(&said).is_empty(), "nothing to take");
}

#[gpui_kit::test]
fn a_combobox_is_chosen_from_with_the_pointer(cx: &mut TestAppContext) {
    let (said, window) = combobox(cx, fruit);
    click(window, "combobox-trigger");
    click(window, "combobox-option Blackberry");
    assert!(values(&said).is_empty(), "one that is off is not taken");
    click(window, "combobox-option Orange");
    assert_eq!(values(&said), [["orange"]]);
    assert_eq!(shown(window), [false; 4]);

    click(window, "combobox-trigger");
    assert_eq!(shown(window), [true; 4]);
    window.simulate_click(point(px(300.), px(400.)), Modifiers::none());
    window.run_until_parked();
    assert_eq!(shown(window), [false; 4], "a press beside it closes it");
}

#[gpui_kit::test]
fn a_combobox_keeps_many_as_chips(cx: &mut TestAppContext) {
    let (said, window) = combobox(cx, || fruit().multiple(true).chips());
    tab(window);
    window.simulate_input("app");
    keys(window, "enter");
    window.simulate_input("ora");
    keys(window, "enter");
    assert_eq!(
        values(&said),
        [vec!["apple"], vec!["apple", "orange"]],
        "one after another"
    );
    assert!(is_there(window, "combobox-chip 1"));
    keys(window, "backspace");
    assert_eq!(values(&said), [["apple"]], "⌫ takes the last one out");
    click(window, "combobox-chip-remove");
    assert_eq!(values(&said), [Vec::<String>::new()], "and its × the first");
}

#[gpui_kit::test]
fn a_combobox_may_be_typed_in_inside_its_list(cx: &mut TestAppContext) {
    let (said, window) = combobox(cx, || {
        fruit().trigger(Button::new("button").debug_selector(|| "button".into()))
    });
    click(window, "button");
    assert!(is_there(window, "combobox-content"));
    window.simulate_input("ban");
    keys(window, "enter");
    assert_eq!(values(&said), [["banana"]]);
    assert!(!is_there(window, "combobox-content"));
}

// ------------------------------------------------------ sheet and drawer ----

fn opener(name: &'static str) -> Button {
    Button::new(name)
        .debug_selector(move || name.into())
        .child("Open")
}

#[gpui_kit::test]
fn a_sheet_closes_by_escape_outside_and_its_cross(cx: &mut TestAppContext) {
    let window = wide(cx, || {
        Sheet::new("sheet")
            .trigger(SheetTrigger::new(opener("open")))
            .content(
                SheetContent::new()
                    .side(SheetSide::Right)
                    .debug_selector(|| "surface".into())
                    .child(SheetTitle::new().child("Words")),
            )
            .into_any_element()
    });
    for closes in ["escape", "outside", "cross"] {
        assert!(!is_there(window, "surface"), "closed before {closes}");
        click(window, "open");
        let surface = place(window, "surface");
        assert_eq!(surface.right(), px(900.), "along the right edge");
        assert_eq!(surface.size, size(px(336.), px(600.)));
        // What is on it does not close it.
        window.simulate_click(surface.center(), Modifiers::none());
        window.run_until_parked();
        assert!(is_there(window, "surface"));
        match closes {
            "escape" => keys(window, "escape"),
            "cross" => click(window, "sheet-close"),
            _ => {
                window.simulate_click(point(px(100.), px(300.)), Modifiers::none());
                window.run_until_parked();
            }
        }
        assert!(!is_there(window, "surface"), "{closes} closes it");
    }
}

/// Every direction, and which way out of the window it is.
const DIRECTIONS: [(DrawerDirection, f32, f32); 4] = [
    (DrawerDirection::Down, 0., 1.),
    (DrawerDirection::Up, 0., -1.),
    (DrawerDirection::Left, -1., 0.),
    (DrawerDirection::Right, 1., 0.),
];

fn drawer(direction: DrawerDirection) -> Drawer {
    Drawer::new("drawer")
        .swipe_direction(direction)
        .show_swipe_handle(true)
        .trigger(DrawerTrigger::new(opener("open")))
        .content(
            DrawerContent::new()
                .debug_selector(|| "surface".into())
                .child(
                    div()
                        .size(px(240.))
                        .child(DrawerTitle::new().child("Words")),
                )
                .child(DrawerClose::new(opener("close"))),
        )
}

#[gpui_kit::test]
fn a_drawer_closes_by_escape_outside_and_a_drag(cx: &mut TestAppContext) {
    let said = Said::<bool>::new();
    let direction = std::rc::Rc::new(std::cell::Cell::new(DrawerDirection::Down));
    let window = wide(cx, {
        let (said, direction) = (said.clone(), direction.clone());
        move || {
            div()
                .p(px(280.))
                .child(drawer(direction.get()).on_open_change(said.hears()))
                .into_any_element()
        }
    });
    for (way, x, y) in DIRECTIONS {
        direction.set(way);
        window.update(|window, _| window.refresh());
        window.run_until_parked();
        for closes in ["escape", "outside", "button", "drag", "fling"] {
            click(window, "open");
            let surface = place(window, "surface");
            let handle = place(window, "drawer-swipe-handle").center();
            assert_eq!(said.take(), [true], "{way:?}: open");
            match closes {
                "escape" => keys(window, "escape"),
                "button" => click(window, "close"),
                "outside" => {
                    // The side of the window opposite to it.
                    let beside = point(px(450. - x * 440.), px(300. - y * 290.));
                    window.simulate_click(beside, Modifiers::none());
                    window.run_until_parked();
                }
                "drag" => {
                    let by = point(surface.size.width * x, surface.size.height * y) * 0.7;
                    pull(window, handle, by, 2000);
                }
                _ => pull(window, handle, point(px(60. * x), px(60. * y)), 60),
            }
            wait(window, 500);
            assert_eq!(said.take(), [false], "{way:?}: {closes} closes it");
            assert!(!is_there(window, "surface"), "{way:?}: gone after {closes}");
        }
        // A short, slow one lets it go back, and so does one the other way.
        click(window, "open");
        let surface = place(window, "surface");
        for by in [30., -80.] {
            let handle = place(window, "drawer-swipe-handle").center();
            pull(window, handle, point(px(by * x), px(by * y)), 2000);
            wait(window, 500);
            assert_eq!(
                place(window, "surface"),
                surface,
                "{way:?}: back in its place"
            );
        }
        keys(window, "escape");
        said.take();
    }
}

#[gpui_kit::test]
fn a_drawer_stops_at_its_heights(cx: &mut TestAppContext) {
    let said = Said::<DrawerSnapPoint>::new();
    let window = wide(cx, {
        let said = said.clone();
        move || {
            Drawer::new("drawer")
                .show_swipe_handle(true)
                .snap_points([DrawerSnapPoint::Height(px(200.)), DrawerSnapPoint::Part(1.)])
                .on_snap_point_change(said.hears())
                .trigger(DrawerTrigger::new(opener("open")))
                .content(
                    DrawerContent::new()
                        .debug_selector(|| "surface".into())
                        .child(div().h(px(100.)).child("Words")),
                )
                .into_any_element()
        }
    });
    click(window, "open");
    let low = place(window, "surface");
    assert_eq!(low.top(), px(400.), "200 px of it stand in the window");
    let handle = place(window, "drawer-swipe-handle").center();
    pull(window, handle, point(px(0.), px(-300.)), 2000);
    wait(window, 500);
    assert_eq!(said.take(), [DrawerSnapPoint::Part(1.)]);
    assert!(
        place(window, "surface").top() < px(150.),
        "and then all of it"
    );
    let handle = place(window, "drawer-swipe-handle").center();
    pull(window, handle, point(px(0.), px(250.)), 2000);
    wait(window, 500);
    assert_eq!(said.take(), [DrawerSnapPoint::Height(px(200.))], "and back");
    assert_eq!(place(window, "surface"), low);
}

// ------------------------------------------------------------- menubar ----

fn bar(said: &Said<&'static str>) -> Menubar {
    let menu = |name: &'static str, rows: [&'static str; 2]| {
        let said = said.clone();
        MenubarMenu::new(name, move |mut menu, _, _| {
            for row in rows {
                let hears = said.hears();
                menu = menu.item(
                    PopupMenuItem::new(row).on_click(move |_, window, cx| hears(&row, window, cx)),
                );
            }
            menu
        })
    };
    Menubar::new("bar")
        .menu(menu("File", ["New", "Open"]))
        .menu(menu("Off", ["No", "Nothing"]).disabled(true))
        .menu(menu("Edit", ["Undo", "Redo"]))
        .menu(menu("View", ["Zoom", "Full"]))
}

/// The left edge of the open menu's first row, by which it is known whose it is.
fn open_at(window: &mut VisualTestContext) -> Option<Pixels> {
    window.debug_bounds("menu-content 0").map(|row| row.left())
}

#[gpui_kit::test]
fn arrows_go_along_a_menu_bar_and_into_its_menus(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || bar(&said).into_any_element()
    });
    tab(window);
    keys(window, "right");
    assert_eq!(open_at(window), None, "they open nothing by themselves");
    keys(window, "down");
    let edit = open_at(window).expect("↓ opens the menu of the name");
    assert!(
        edit > place(window, "menubar Edit").left(),
        "past the one that is off"
    );
    keys(window, "enter");
    assert_eq!(said.take(), ["Undo"], "with its first row lit");
    assert_eq!(open_at(window), None);

    keys(window, "down down enter");
    assert_eq!(said.take(), ["Redo"], "the keyboard is on the name again");
    keys(window, "up enter");
    assert_eq!(said.take(), ["Redo"], "↑ opens it at its last row");

    keys(window, "down right");
    let view = open_at(window).expect("→ goes on to the next menu");
    assert!(view > edit);
    keys(window, "right");
    let file = open_at(window).expect("and from the last to the first");
    assert!(file < edit);
    keys(window, "left left");
    assert_eq!(open_at(window), Some(edit));
    keys(window, "escape");
    assert_eq!(open_at(window), None, "Esc closes it");
    keys(window, "end down enter");
    assert_eq!(said.take(), ["Zoom"], "End is the last name");
}

#[gpui_kit::test]
fn an_open_menu_of_a_bar_goes_where_the_pointer_does(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || bar(&said).into_any_element()
    });
    let hover = |window: &mut VisualTestContext, name| {
        let at = place(window, name).center();
        window.simulate_mouse_move(at, None, Modifiers::none());
        window.run_until_parked();
    };
    hover(window, "menubar Edit");
    assert_eq!(open_at(window), None, "a pointer opens nothing");
    click(window, "menubar File");
    let file = open_at(window).expect("a press does");
    hover(window, "menubar Edit");
    assert!(open_at(window).expect("the next one") > file);
    click(window, "menubar Edit");
    assert_eq!(open_at(window), None, "a second press closes it");
    click(window, "menubar Off");
    assert_eq!(open_at(window), None, "one that is off stays closed");
}

// ----------------------------------------------------- navigation menu ----

#[gpui_kit::test]
fn a_navigation_menu_shows_one_surface_for_its_names(cx: &mut TestAppContext) {
    let window = wide(cx, || {
        let item = |value: &'static str, inside: &'static str, width: f32| {
            NavigationMenuItem::new(value)
                .trigger(
                    NavigationMenuTrigger::new()
                        .debug_selector(move || value.into())
                        .child("Words"),
                )
                .content(move |_, _| {
                    NavigationMenuContent::new().child(
                        NavigationMenuLink::new(inside)
                            .debug_selector(move || inside.into())
                            .w(px(width))
                            .child("Inside"),
                    )
                })
        };
        div()
            .p(px(100.))
            .child(
                NavigationMenu::new("navigation").list(
                    NavigationMenuList::new()
                        .item(item("first", "in first", 200.))
                        .item(item("second", "in second", 300.)),
                ),
            )
            .into_any_element()
    });
    let hover = |window: &mut VisualTestContext, at: Point<Pixels>| {
        window.simulate_mouse_move(at, None, Modifiers::none());
        window.run_until_parked();
        wait(window, 500);
    };
    let first = place(window, "first");
    hover(window, first.center());
    let surface = place(window, "navigation-menu-surface");
    assert_eq!(surface.size.width, px(207.), "as wide as what is in it");
    assert_eq!(surface.left(), first.left());
    assert_eq!(surface.top(), first.bottom() + px(8.));

    let second = place(window, "second");
    hover(window, second.center());
    assert!(!is_there(window, "in first"));
    let surface = place(window, "navigation-menu-surface");
    assert_eq!(
        surface.size.width,
        px(307.),
        "the same surface, under the other name"
    );
    assert_eq!(surface.left(), second.left());

    let inside = place(window, "in second").center();
    hover(window, inside);
    assert!(is_there(window, "in second"), "the pointer may go into it");
    hover(window, point(px(800.), px(500.)));
    assert!(
        !is_there(window, "navigation-menu-surface"),
        "and it closes behind it"
    );

    tab(window);
    keys(window, "enter");
    wait(window, 500);
    assert!(is_there(window, "in first"), "↵ opens it");
    keys(window, "right down");
    wait(window, 500);
    assert!(is_there(window, "in second"), "→ and ↓ open the next");
    keys(window, "escape");
    wait(window, 500);
    assert!(
        !is_there(window, "navigation-menu-surface"),
        "Esc closes it"
    );
}

// ------------------------------------------------------------- sidebar ----

fn page(collapsible: SidebarCollapsible, said: &Said<bool>) -> AnyElement {
    SidebarProvider::new("provider")
        .on_open_change(said.hears())
        .default_open(true)
        .sidebar(
            Sidebar::new("sidebar")
                .collapsible(collapsible)
                .rail(SidebarRail::new().debug_selector(|| "rail".into()))
                .child(
                    SidebarContent::new().child(
                        SidebarGroup::new()
                            .child(SidebarGroupLabel::new().child("Words"))
                            .child(
                                SidebarMenu::new().child(
                                    SidebarMenuItem::new().button(
                                        SidebarMenuButton::new("row")
                                            .debug_selector(|| "row".into())
                                            .icon(IconName::File)
                                            .label("Words"),
                                    ),
                                ),
                            ),
                    ),
                ),
        )
        .child(
            SidebarInset::new().debug_selector(|| "page".into()).child(
                div().flex().child(
                    div()
                        .debug_selector(|| "toggle".into())
                        .child(SidebarTrigger::new("toggle")),
                ),
            ),
        )
        .into_any_element()
}

#[gpui_kit::test]
fn a_sidebar_folds_to_its_icons(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = wide(cx, {
        let said = said.clone();
        move || page(SidebarCollapsible::Icon, &said)
    });
    let widths = |window: &mut VisualTestContext| {
        ["sidebar-container", "row"].map(|name| place(window, name).size.width.as_f32())
    };
    let open = [224., 209.];
    let icons = [42., 28.];
    assert_eq!(widths(window), open);
    click(window, "toggle");
    assert_eq!(widths(window), icons, "the button folds it");
    assert_eq!(
        place(window, "page").left(),
        px(42.),
        "the page takes the room"
    );
    window.simulate_keystrokes("cmd-b");
    window.run_until_parked();
    assert_eq!(widths(window), open, "⌘B opens it");
    window.simulate_keystrokes("ctrl-b ctrl-b");
    window.run_until_parked();
    assert_eq!(widths(window), open, "Ctrl+B does the same");
    click(window, "rail");
    assert_eq!(widths(window), icons, "and its edge folds it");
    assert_eq!(said.take(), [false, true, false, true, false]);
}

#[gpui_kit::test]
fn a_sidebar_leaves_and_in_a_narrow_window_is_a_sheet(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = wide(cx, {
        let said = said.clone();
        move || page(SidebarCollapsible::Offcanvas, &said)
    });
    click(window, "toggle");
    assert_eq!(place(window, "page").left(), px(0.));
    assert!(!is_there(window, "row"), "nothing of it is there");
    click(window, "toggle");
    assert_eq!(place(window, "page").left(), px(224.));
    said.take();

    window.simulate_resize(size(px(600.), px(600.)));
    window.run_until_parked();
    assert!(
        !is_there(window, "row"),
        "a narrow window starts without it"
    );
    assert_eq!(place(window, "page").left(), px(0.));
    click(window, "toggle");
    assert_eq!(place(window, "row").left(), px(7.), "it lies over the page");
    assert_eq!(place(window, "page").left(), px(0.));
    keys(window, "escape");
    assert!(!is_there(window, "row"), "Esc closes it as a sheet");
    assert!(said.take().is_empty(), "a wide window keeps what it had");
}

// -------------------------------------------------------------- sonner ----

/// A page with one of Sonner's toasts, just come.
fn saved(cx: &mut TestAppContext) -> &mut VisualTestContext {
    let toaster = std::rc::Rc::new(std::cell::RefCell::new(None::<gpui_kit::Entity<Toaster>>));
    let window = wide(cx, {
        let toaster = toaster.clone();
        move || {
            div()
                .absolute()
                .top(px(20.))
                .right(px(20.))
                .children(toaster.borrow().clone())
                .into_any_element()
        }
    });
    window.update(|window, cx| {
        let stack = cx.new(sonner::toaster);
        stack.update(cx, |stack, cx| {
            stack.show(1, sonner::toast("Saved").description("Words"), cx);
        });
        *toaster.borrow_mut() = Some(stack);
        window.refresh();
    });
    wait(window, 600);
    window
}

#[gpui_kit::test]
fn a_held_toast_does_not_leave(cx: &mut TestAppContext) {
    let window = saved(cx);
    let at = place(window, "sonner-title").center();
    window.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    // Out of the toasts, which stop for a pointer on them.
    let away = point(px(200.), px(500.));
    window.simulate_mouse_move(
        at + point(px(2.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    window.simulate_mouse_move(away, MouseButton::Left, Modifiers::none());
    wait(window, 9000);
    assert!(is_there(window, "sonner-title"));
}

#[gpui_kit::test]
fn a_sonner_toast_is_pulled_away(cx: &mut TestAppContext) {
    let window = saved(cx);
    let title = place(window, "sonner-title");
    let y = title.center().y;
    pull(window, title.center(), point(px(20.), px(0.)), 2000);
    wait(window, 600);
    assert_eq!(
        place(window, "sonner-title").center().y,
        y,
        "a little is not enough"
    );
    pull(window, title.center(), point(px(120.), px(0.)), 1000);
    wait(window, 600);
    assert!(
        !is_there(window, "sonner-title"),
        "it goes where it was pulled"
    );
}

/// A drawer that leaves the window in reach, over something that takes the keyboard.
fn drawer_beside(cx: &mut TestAppContext) -> (FocusHandle, &mut VisualTestContext) {
    let behind = cx.update(|cx| cx.focus_handle());
    let window = wide(cx, {
        let behind = behind.clone();
        move || {
            let content = DrawerContent::new()
                .debug_selector(|| "surface".into())
                .child(div().h(px(60.)).child(fruit()));
            let drawer = Drawer::new("drawer")
                .modal(false)
                .trigger(DrawerTrigger::new(opener("open")))
                .content(content);
            let behind = div()
                .debug_selector(|| "behind".into())
                .w(px(100.))
                .h(px(40.))
                .track_focus(&behind);
            div()
                .p(px(200.))
                .child(drawer)
                .child(behind)
                .into_any_element()
        }
    });
    (behind, window)
}

#[gpui_kit::test]
fn a_drawer_without_darkness_leaves_the_window_in_reach(cx: &mut TestAppContext) {
    let (behind, window) = drawer_beside(cx);
    click(window, "open");
    assert!(is_there(window, "surface"));
    click(window, "open");
    wait(window, 600);
    assert!(!is_there(window, "surface"), "its trigger closes it");

    click(window, "open");
    click(window, "combobox-trigger");
    click(window, "combobox-option Apple");
    wait(window, 600);
    assert!(
        is_there(window, "surface"),
        "a list it opened is no place beside it"
    );

    click(window, "behind");
    wait(window, 600);
    assert!(!is_there(window, "surface"), "a press beside it closes it");
    assert!(
        window.update(|window, _| behind.is_focused(window)),
        "and reaches what is there"
    );
}

#[gpui_kit::test]
fn a_drawer_is_let_go_of_wherever_the_button_was(cx: &mut TestAppContext) {
    let said = Said::<DrawerSnapPoint>::new();
    let window = wide(cx, {
        let said = said.clone();
        move || {
            Drawer::new("drawer")
                .show_swipe_handle(true)
                .snap_points([DrawerSnapPoint::Height(px(200.)), DrawerSnapPoint::Part(1.)])
                .on_snap_point_change(said.hears())
                .trigger(DrawerTrigger::new(opener("open")))
                .content(
                    DrawerContent::new()
                        .debug_selector(|| "surface".into())
                        .child(div().h(px(100.))),
                )
                .into_any_element()
        }
    });
    click(window, "open");
    let rests = place(window, "surface");
    click(window, "drawer-swipe-handle");
    wait(window, 500);
    assert_eq!(said.take(), [], "a press is no drag");

    let handle = place(window, "drawer-swipe-handle").center();
    window.simulate_mouse_down(handle, MouseButton::Left, Modifiers::none());
    // The button went up outside of the window.
    window.simulate_mouse_move(handle + point(px(0.), px(90.)), None, Modifiers::none());
    window.simulate_mouse_move(handle + point(px(0.), px(150.)), None, Modifiers::none());
    wait(window, 500);
    assert_eq!(place(window, "surface"), rests);
}

fn names<'a>(cx: &'a mut TestAppContext, off: &'static str) -> &'a mut VisualTestContext {
    wide(cx, move || {
        let item = |name: &'static str| {
            NavigationMenuItem::new(name)
                .trigger(
                    NavigationMenuTrigger::new()
                        .disabled(name == off)
                        .debug_selector(move || name.into())
                        .child("Words"),
                )
                .content(move |_, _| {
                    let link = NavigationMenuLink::new(name)
                        .debug_selector(move || format!("inside {name}"))
                        .child("Inside");
                    NavigationMenuContent::new().child(link)
                })
        };
        let list = NavigationMenuList::new()
            .item(item("a"))
            .item(item("b"))
            .item(item("c"));
        div()
            .p(px(100.))
            .child(NavigationMenu::new("names").list(list))
            .into_any_element()
    })
}

#[gpui_kit::test]
fn a_navigation_menu_passes_a_name_that_is_off(cx: &mut TestAppContext) {
    let window = names(cx, "a");
    tab(window);
    keys(window, "down");
    wait(window, 500);
    assert!(
        is_there(window, "inside b"),
        "Tab comes to the first of them"
    );
}

#[gpui_kit::test]
fn arrows_pass_a_name_that_is_off(cx: &mut TestAppContext) {
    let window = names(cx, "b");
    tab(window);
    keys(window, "right down");
    wait(window, 500);
    assert!(is_there(window, "inside c"));
}

#[gpui_kit::test]
fn escape_closes_a_navigation_menu_opened_by_a_press(cx: &mut TestAppContext) {
    let window = names(cx, "");
    click(window, "a");
    wait(window, 500);
    assert!(is_there(window, "inside a"));
    keys(window, "escape");
    wait(window, 500);
    assert!(!is_there(window, "inside a"));
}

#[gpui_kit::test]
fn only_its_own_keys_fold_a_sidebar(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = wide(cx, {
        let said = said.clone();
        move || page(SidebarCollapsible::Icon, &said)
    });
    keys(window, "cmd-shift-b ctrl-alt-b");
    assert!(said.take().is_empty());
    keys(window, "ctrl-b");
    assert_eq!(said.take(), [false]);
}

#[gpui_kit::test]
fn escape_closes_a_comboboxs_list_and_then_what_it_is_in(cx: &mut TestAppContext) {
    let said = Said::<Vec<SharedString>>::new();
    let window = wide(cx, {
        let said = said.clone();
        move || {
            let hears = said.hears();
            let field = fruit()
                .default_value(["orange"])
                .on_value_change(move |values, window, cx| hears(&values.to_vec(), window, cx));
            Sheet::new("sheet")
                .trigger(SheetTrigger::new(opener("open")))
                .content(
                    SheetContent::new()
                        .debug_selector(|| "surface".into())
                        .child(div().pt(px(100.)).child(field)),
                )
                .into_any_element()
        }
    });
    click(window, "open");
    click(window, "combobox-trigger");
    assert!(is_there(window, "combobox-option Apple"));
    keys(window, "escape");
    assert!(!is_there(window, "combobox-option Apple"));
    assert!(is_there(window, "surface"), "only the list");
    keys(window, "escape");
    assert!(!is_there(window, "surface"));
    assert!(values(&said).is_empty(), "what is chosen stays chosen");
}

#[gpui_kit::test]
fn a_long_option_goes_on_in_the_next_line(cx: &mut TestAppContext) {
    let window = wide(cx, || {
        let long = "A name of a fruit that is much longer than the list it stands in is wide";
        let field = Combobox::new("fruit").options([
            ComboboxOption::new("short").label("Short"),
            ComboboxOption::new("long").label(long),
        ]);
        div().w(px(160.)).child(field).into_any_element()
    });
    click(window, "combobox-trigger");
    let short = place(window, "combobox-option Short").size.height;
    let long =
        "combobox-option A name of a fruit that is much longer than the list it stands in is wide";
    assert!(place(window, long).size.height > short * 1.5);
}
