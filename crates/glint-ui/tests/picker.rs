//! The picker in a headless window: its keys and clicks, headings, long lists, late results.

extern crate gpui_kit as gpui;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glint_ui::picker::{DemoDelegate, DemoItem, Picker, PickerDelegate};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, DismissEvent, ElementId, Entity, Modifiers,
    TestAppContext, WindowBounds, WindowOptions, point, px, size,
};

/// Three tabs: four files, two commands and a search for text.
fn three_tabs() -> DemoDelegate {
    let files = [
        "src/editor.rs",
        "src/element.rs",
        "src/caret.rs",
        "Cargo.toml",
    ];
    let commands = ["Format Document", "Toggle Terminal"];
    let line = DemoItem::new("fn visible_rows()").location("element.rs:16");
    DemoDelegate::new()
        .mode("Go to", "Go to file", files.map(DemoItem::file).into())
        .mode(
            "Actions",
            "Run an action",
            commands.map(DemoItem::new).into(),
        )
        .text_mode("Text", "Search text", vec![line])
}

/// One tab, whose rows stand in groups; the last group is empty.
fn grouped() -> DemoDelegate {
    DemoDelegate::new().mode(
        "Go to",
        "Go to file",
        vec![
            DemoItem::heading("Recent"),
            DemoItem::file("src/editor.rs"),
            DemoItem::heading("Files"),
            DemoItem::file("src/element.rs"),
            DemoItem::file("src/caret.rs"),
            DemoItem::heading("Empty group at the end"),
        ],
    )
}

/// The kit, Glint's theme without animations and the keys of a Mac, whatever machine runs the
/// tests.
fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_theme::set_platform(glint_theme::Platform::Mac, cx);
        let mut theme = glint_theme::Theme::dark();
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
        glint_ui::init(cx);
    });
}

/// A window of 900×700 px at the corner of the screen.
fn options() -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(900.), px(700.)),
        })),
        ..Default::default()
    }
}

/// An open picker with the keyboard in its field; `closed` counts how often it asked to close.
struct Fixture<D: PickerDelegate> {
    window: AnyWindowHandle,
    picker: Entity<Picker<D>>,
    closed: Rc<Cell<usize>>,
}

fn open<D: PickerDelegate>(delegate: D, cx: &mut TestAppContext) -> Fixture<D> {
    let (window, picker) = glint_ui::testing::open_window(cx, options(), |window, cx| {
        cx.new(|cx| Picker::new(delegate, window, cx))
    });
    let closed = Rc::new(Cell::new(0));
    let counter = closed.clone();
    cx.update(|cx| {
        cx.subscribe(&picker, move |_, _: &DismissEvent, _| {
            counter.set(counter.get() + 1)
        })
        .detach();
    });
    cx.update_window(window, |_, window, cx| {
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        window.render_frame(cx);
    })
    .expect("window");
    Fixture {
        window,
        picker,
        closed,
    }
}

impl<D: PickerDelegate> Fixture<D> {
    fn press(&self, key: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.press(key, cx))
            .expect("window");
    }

    fn typed(&self, text: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.input(text, cx))
            .expect("window");
    }

    fn click(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.click(id, cx))
            .expect("window");
    }

    fn query(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| self.picker.read(cx).query(cx).to_string())
    }

    fn selected(&self, cx: &mut TestAppContext) -> usize {
        cx.update(|cx| self.picker.read(cx).delegate.selected_index())
    }
}

impl Fixture<DemoDelegate> {
    /// The row that was chosen last, and whether the other way (⌘).
    fn chosen(&self, cx: &mut TestAppContext) -> Option<(usize, bool)> {
        cx.update(|cx| self.picker.read(cx).delegate.confirmed)
    }
}

#[gpui_kit::test]
fn the_keys_move_switch_tabs_filter_and_confirm(cx: &mut TestAppContext) {
    init(cx);
    let f = open(three_tabs(), cx);
    assert_eq!(f.selected(cx), 0);
    // Four rows: a step goes round the ends, a page stops at them.
    #[rustfmt::skip]
    let steps = [
        ("down", 1), ("down", 2), ("up", 1), ("up", 0), ("up", 3), ("down", 0),
        ("pagedown", 3), ("pageup", 0), ("down", 1),
    ];
    for (key, row) in steps {
        f.press(key, cx);
        assert_eq!(f.selected(cx), row, "{key}");
    }
    // Three tabs, round both ends, each with its own rows and words in the empty field.
    for (key, tab, rows, words) in [
        ("tab", 1, 2, "Run an action"),
        ("tab", 2, 0, "Search text"),
        ("tab", 0, 4, "Go to file"),
        ("shift-tab", 2, 0, "Search text"),
        ("ctrl-tab", 0, 4, "Go to file"),
        ("ctrl-shift-tab", 2, 0, "Search text"),
    ] {
        f.press(key, cx);
        let (active, count) = cx.update(|cx| {
            let delegate = &f.picker.read(cx).delegate;
            (delegate.active_mode(), delegate.match_count())
        });
        assert_eq!((active, count), (tab, rows), "{key}");
        cx.update_window(f.window, |_, window, _| window.find_by_label(words))
            .expect(words);
    }

    // A click on a tab leaves the keyboard in the field.
    f.click(("glint-picker-mode", 0_usize), cx);
    f.typed("elem", cx);
    assert_eq!(f.query(cx), "elem");
    let labels = cx.update(|cx| f.picker.read(cx).delegate.match_labels());
    assert_eq!(labels, ["element.rs"]);
    for (key, chosen, closed) in [
        ("enter", Some((1, false)), 1),
        ("cmd-enter", Some((1, true)), 2),
        ("escape", Some((1, true)), 3),
    ] {
        f.press(key, cx);
        assert_eq!((f.chosen(cx), f.closed.get()), (chosen, closed), "{key}");
    }

    // The same from code, which may name a row that is not there.
    cx.update_window(f.window, |_, window, cx| {
        f.picker.update(cx, |picker, cx| {
            picker.set_query("rs", window, cx);
            picker.set_selected(99, window, cx);
        })
    })
    .expect("window");
    assert_eq!((f.query(cx), f.selected(cx)), ("rs".into(), 2));
}

/// With no row to choose, or with one tab or none, every key is taken and does nothing, and
/// Esc still closes the picker.
#[gpui_kit::test]
fn a_picker_with_nothing_to_choose_takes_every_key(cx: &mut TestAppContext) {
    init(cx);
    let one_tab = |item| DemoDelegate::new().mode("Files", "Go to file", vec![item]);
    for (delegate, text) in [
        (grouped(), "é🦀\u{301}ßİ"),
        (one_tab(DemoItem::file("a.rs")), "zzzz"),
        (one_tab(DemoItem::heading("Recent")), ""),
        (DemoDelegate::new(), ""),
    ] {
        let f = open(delegate, cx);
        f.typed(text, cx);
        #[rustfmt::skip]
        let keys = ["down", "up", "pagedown", "pageup", "enter", "cmd-enter", "tab", "shift-tab"];
        for key in keys {
            f.press(key, cx);
        }
        assert_eq!((f.chosen(cx), f.closed.get()), (None, 0), "{text:?}");
        assert_eq!(f.query(cx), text);
        let tabs = |window: &mut gpui_kit::Window| window.try_find(("glint-picker-mode", 0_usize));
        let tab = cx.update_window(f.window, |_, window, _| tabs(window).is_some());
        assert_eq!(tab.ok(), Some(false), "{text:?}: one tab is not drawn");
        f.press("escape", cx);
        assert_eq!(f.closed.get(), 1, "{text:?}");
    }
}

#[gpui_kit::test]
fn headings_are_never_selected(cx: &mut TestAppContext) {
    init(cx);
    let f = open(grouped(), cx);
    assert_eq!(f.selected(cx), 1, "the first row below the first heading");
    // A heading named from code moves on to the next row, the last one back.
    for (row, wanted) in [(2, 3), (5, 4)] {
        cx.update_window(f.window, |_, window, cx| {
            f.picker
                .update(cx, |picker, cx| picker.set_selected(row, window, cx))
        })
        .expect("window");
        assert_eq!(f.selected(cx), wanted);
    }
    f.click(("glint-picker-heading", 2_usize), cx);
    assert_eq!((f.chosen(cx), f.selected(cx)), (None, 4));
    f.click(("glint-picker-row", 3_usize), cx);
    assert_eq!((f.chosen(cx), f.closed.get()), (Some((3, false)), 1));
}

/// A delegate that finds its matches on a timer, as a search in the background does.
struct SlowDelegate {
    items: Vec<String>,
    matches: Vec<String>,
    selected: usize,
    /// How many searches came to their end.
    applied: usize,
    /// The rows it was asked to draw.
    drawn: RefCell<Vec<usize>>,
    /// It says that its rows are not the query's until the search ends.
    says_when: bool,
    searching: bool,
    chosen: Vec<(String, bool)>,
}

/// How long a [`SlowDelegate`] searches.
const SEARCH: std::time::Duration = std::time::Duration::from_millis(50);

impl SlowDelegate {
    fn new(items: Vec<String>) -> Self {
        Self {
            items,
            matches: Vec::new(),
            selected: 0,
            applied: 0,
            drawn: RefCell::default(),
            says_when: false,
            searching: false,
            chosen: Vec::new(),
        }
    }
}

impl PickerDelegate for SlowDelegate {
    fn placeholder(&self) -> gpui_kit::SharedString {
        "slow".into()
    }
    fn match_count(&self) -> usize {
        self.matches.len()
    }
    fn selected_index(&self) -> usize {
        self.selected
    }
    fn settled(&self) -> bool {
        !(self.says_when && self.searching)
    }
    fn set_selected_index(
        &mut self,
        ix: usize,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Picker<Self>>,
    ) {
        self.selected = ix;
    }
    fn update_matches(
        &mut self,
        query: &str,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Picker<Self>>,
    ) -> gpui_kit::Task<()> {
        let mut found = self.items.clone();
        found.retain(|item| item.contains(query));
        self.searching = true;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SEARCH).await;
            this.update_in(cx, |picker, window, cx| {
                picker.delegate.applied += 1;
                picker.delegate.searching = false;
                picker.delegate.matches = found;
                picker.matches_updated(window, cx);
            })
            .ok();
        })
    }
    fn render_match(
        &self,
        ix: usize,
        _: bool,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Picker<Self>>,
    ) -> gpui_kit::AnyElement {
        use gpui_kit::IntoElement as _;
        self.drawn.borrow_mut().push(ix);
        self.matches[ix].clone().into_any_element()
    }
    fn confirm(
        &mut self,
        secondary: bool,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Picker<Self>>,
    ) {
        let row = self.matches[self.selected].clone();
        self.chosen.push((row, secondary));
    }
}

/// Of 100,000 results only the rows in sight are drawn: a list that draws every row takes
/// seconds a frame.
///
/// Budget (`cargo perf-test`): a frame with one of the last rows selected under 500 ms. One
/// iteration a process: the window is the test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn large_result_lists_render_virtualized(cx: &mut TestAppContext) {
    init(cx);
    let files = (0..100_000).map(|ix| format!("crates/module_{ix}/src/file_{ix}.rs"));
    let f = open(SlowDelegate::new(files.collect()), cx);
    cx.executor().advance_clock(SEARCH);
    cx.run_until_parked();
    // Five frames, each with the other of the last two rows, so none finds its frame drawn.
    for row in [99_999, 99_998, 99_999, 99_998, 99_999] {
        let drawn = cx.update_window(f.window, |_, window, cx| {
            f.picker.update(cx, |picker, cx| {
                picker.set_selected(row, window, cx);
                picker.delegate.drawn.take();
            });
            window.render_frame(cx);
            f.picker.read(cx).delegate.drawn.take()
        });
        // The list measures its first row.
        let mut drawn = drawn.expect("window");
        drawn.retain(|row| *row != 0);
        assert_eq!(drawn, Vec::from_iter(99_990..100_000));
    }
}

#[gpui_kit::test]
fn superseded_searches_are_cancelled(cx: &mut TestAppContext) {
    init(cx);
    let words = ["alpha", "beta", "alphabet"].map(String::from);
    let f = open(SlowDelegate::new(words.into()), cx);
    let found = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(SEARCH);
        cx.run_until_parked();
        cx.update(|cx| {
            let delegate = &f.picker.read(cx).delegate;
            (delegate.applied, delegate.matches.clone())
        })
    };
    cx.update_window(f.window, |_, window, cx| {
        f.picker.update(cx, |picker, cx| {
            // The first search is still on, and two more follow: only the last may land.
            picker.set_query("al", window, cx);
            picker.set_query("bet", window, cx);
        });
    })
    .expect("window");
    let wanted = ["beta", "alphabet"].map(String::from).to_vec();
    assert_eq!(found(cx), (1, wanted.clone()));

    // A closed picker waits for nothing.
    cx.update_window(f.window, |_, window, cx| {
        f.picker.update(cx, |picker, cx| {
            picker.set_query("alpha", window, cx);
            picker.dismiss(cx);
        });
    })
    .expect("window");
    assert_eq!(found(cx), (1, wanted));
}

/// ↵ right after the last letter opens what that query finds, and not the row that the query before
/// it left on the screen. Another letter takes the ↵ back.
#[gpui_kit::test]
fn enter_waits_for_the_rows_of_what_was_typed(cx: &mut TestAppContext) {
    init(cx);
    let mut delegate = SlowDelegate::new(["alpha", "beta"].map(String::from).into());
    delegate.says_when = true;
    let f = open(delegate, cx);
    let found = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(SEARCH);
        cx.run_until_parked();
        cx.update(|cx| f.picker.read(cx).delegate.chosen.clone())
    };
    assert!(found(cx).is_empty());

    f.typed("b", cx);
    f.press("enter", cx);
    let before = cx.update(|cx| f.picker.read(cx).delegate.chosen.clone());
    assert!(before.is_empty(), "{before:?}");
    assert_eq!(found(cx), [("beta".to_string(), false)]);

    f.typed("e", cx);
    f.press("enter", cx);
    f.typed("t", cx);
    assert_eq!(found(cx).len(), 1, "the ↵ was for another query");
}

/// The picker over a window, with the scrim around it; `closed` counts its presses.
struct Host {
    picker: Entity<Picker<DemoDelegate>>,
    closed: Rc<Cell<usize>>,
}

impl gpui_kit::Render for Host {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        use gpui_kit::{ParentElement as _, Styled as _};
        let closed = self.closed.clone();
        gpui_kit::div().size_full().relative().child(
            glint_ui::picker::PickerOverlay::new(self.picker.clone())
                .on_dismiss(move |_, _| closed.set(closed.get() + 1)),
        )
    }
}

/// A press at `position` and its release; `click_count` is 2 for the second press of a
/// double-click.
fn press_at(
    window: &mut gpui_kit::Window,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    click_count: usize,
    modifiers: Modifiers,
    cx: &mut gpui_kit::App,
) {
    use gpui_kit::{InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    let button = MouseButton::Left;
    let events = [
        MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }
        .to_platform_input(),
        MouseDownEvent {
            button,
            position,
            modifiers,
            click_count,
            first_mouse: false,
        }
        .to_platform_input(),
        MouseUpEvent {
            button,
            position,
            modifiers,
            click_count,
        }
        .to_platform_input(),
    ];
    for event in events {
        window.dispatch_event(event, cx);
        window.render_frame(cx);
    }
}

/// The second press of a double-click on a button that opens the picker lands on whatever the
/// picker draws under the pointer, so only the first press of a click acts.
#[gpui_kit::test]
fn a_click_acts_once_and_the_scrim_closes_the_popup(cx: &mut TestAppContext) {
    init(cx);
    let closed = Rc::new(Cell::new(0));
    let counter = closed.clone();
    let (window, host) = glint_ui::testing::open_window(cx, options(), move |window, cx| {
        let picker = cx.new(|cx| Picker::new(three_tabs(), window, cx));
        cx.new(|_| Host {
            picker,
            closed: counter,
        })
    });
    let places = cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let popup = window.find("glint-picker").bounds();
        assert_eq!(popup.origin.y, px(82.), "at the top of the islands");
        let ids = [
            ("glint-picker-row", 1),
            ("glint-picker-mode", 1),
            ("glint-picker-mode", 0),
        ];
        ids.map(|id: (&'static str, usize)| window.find(id).bounds().center())
    });
    let [row, second_tab, first_tab] = places.expect("window");
    let scrim = point(px(10.), px(10.));
    let (none, command) = (Modifiers::none(), Modifiers::command());
    // The place, which press it is and with what key held; then the tab, the chosen row and how
    // often the scrim was pressed.
    for (place, press, held, wanted) in [
        (row, 2, none, (0, None, 0)),
        (second_tab, 2, none, (0, None, 0)),
        (scrim, 2, none, (0, None, 0)),
        (second_tab, 1, none, (1, None, 0)),
        (first_tab, 1, none, (0, None, 0)),
        (row, 1, none, (0, Some((1, false)), 0)),
        (row, 1, command, (0, Some((1, true)), 0)),
        (scrim, 1, none, (0, Some((1, true)), 1)),
    ] {
        cx.update_window(window, |_, window, cx| {
            press_at(window, place, press, held, cx)
        })
        .expect("window");
        let (tab, chosen) = cx.update(|cx| {
            let delegate = &host.read(cx).picker.read(cx).delegate;
            (delegate.active_mode(), delegate.confirmed)
        });
        assert_eq!(
            (tab, chosen, closed.get()),
            wanted,
            "press {press} at {place:?}"
        );
    }
}

/// GPUI keeps the hover state of an element with an id only: an element without one is
/// restyled whenever the view happens to redraw, and the fill stayed on the first row the
/// pointer met.
#[gpui_kit::test]
fn the_hover_fill_follows_the_pointer_from_row_to_row(cx: &mut TestAppContext) {
    init(cx);
    let f = open(three_tabs(), cx);
    let hover = |row: usize, cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, window, cx| {
            window.hover(("glint-picker-row", row), cx)
        })
        .expect("window")
    };
    hover(0, cx);
    let repaints = Rc::new(Cell::new(0));
    let counter = repaints.clone();
    cx.update(|cx| {
        cx.observe(&f.picker, move |_, _| counter.set(counter.get() + 1))
            .detach()
    });
    hover(2, cx);
    assert!(repaints.get() > 0, "the picker draws itself again");
}

/// A row in a box `width` wide, named `label`, with `detail` after it and a
/// version at its right edge.
struct RowBox {
    width: f32,
    label: &'static str,
    detail: Option<&'static str>,
}

impl gpui_kit::Render for RowBox {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        use gpui_kit::{InteractiveElement as _, ParentElement as _, Styled as _};
        let label = glint_ui::HighlightedLabel::new(self.label, Vec::new());
        let mut row = glint_ui::picker::PickerRow::new(label).trailing_text("0.37.0");
        if let Some(detail) = self.detail {
            row = row.detail(detail);
        }
        gpui_kit::div()
            .flex()
            .w(px(self.width))
            .debug_selector(|| "row-box".into())
            .child(row)
    }
}

/// Where the box, the row's name and its version are drawn.
fn row_bounds(cx: &mut TestAppContext, row: RowBox) -> [Bounds<gpui_kit::Pixels>; 3] {
    let window = cx.add_window(|_, _| row);
    let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    ["row-box", "picker-row-label", "picker-row-trailing"]
        .map(|selector| visual.debug_bounds(selector).expect(selector))
}

/// The ACP Registry showed "Auggie C…" beside a whole description: a name
/// keeps its full width while the detail beside it can give way, and a name
/// longer than the row ends in "…" with the trailing text still in sight.
#[gpui_kit::test]
fn row_name_gives_way_last(cx: &mut TestAppContext) {
    init(cx);
    let name = |detail| RowBox {
        width: 600.,
        label: "Auggie CLI",
        detail,
    };
    let [_, alone, _] = row_bounds(cx, name(None));
    let [_, beside, trailing] = row_bounds(
        cx,
        name(Some(
            "Augment Code · Augment Code's powerful software agent, backed by industry-leading \
             context engineering, now in your favourite editor through the Agent Client Protocol",
        )),
    );
    assert_eq!(beside.size.width, alone.size.width);
    assert!(trailing.size.width > px(0.));

    let [row, long, trailing] = row_bounds(
        cx,
        RowBox {
            width: 300.,
            label: "feat/NT-1248/Shared-Notebooks-edit-the-people-and-their-roles-in-one-window",
            detail: Some("just now"),
        },
    );
    assert!(long.right() <= trailing.left(), "{long:?}, {trailing:?}");
    assert!(
        trailing.right() <= row.right() + px(0.5),
        "the version stays in the row"
    );
}

// ----- the window is shadcn's Command in a Dialog -----

/// The numbers of the spec's table: the window's corner and fill; the tabs; the field in its box; a
/// heading; a row and what it keeps to its sides. The colors are the theme's shadcn colors, and
/// that the kit's parts are shadcn's own is `glint-kit`'s `shadcn.rs`.
#[gpui_kit::test]
fn the_window_is_shadcns_command(cx: &mut TestAppContext) {
    init(cx);
    let recent = vec![
        DemoItem::heading("Recent"),
        DemoItem::file("src/editor.rs").location("Open"),
        DemoItem::file("src/caret.rs"),
    ];
    let f = open(three_tabs().mode("Recent", "Go to file", recent), cx);
    let mut cx = gpui_kit::VisualTestContext::from_window(f.window, cx);
    // At 14 px to a rem the lengths are quarters of a pixel, which such a screen shows whole.
    cx.simulate_scale_factor_change(4.);
    cx.update(|window, cx| {
        f.picker
            .update(cx, |picker, cx| picker.set_mode(3, window, cx));
    });
    cx.run_until_parked();
    let (colors, window, tab, heading, row, quads) = cx.update(|window, cx| {
        window.render_frame(cx);
        let quads: Vec<_> = window
            .painted_quads()
            .iter()
            .map(|quad| {
                let real = |length: gpui_kit::ScaledPixels| px(length.as_f32() / 4.);
                let place = Bounds {
                    origin: quad.bounds.origin.map(real),
                    size: quad.bounds.size.map(real),
                };
                let radius = real(quad.corner_radii.top_left);
                (place, radius, quad.background.as_solid())
            })
            .collect();
        (
            glint_theme::theme(cx).shadcn.clone(),
            window.find("glint-picker").bounds(),
            window.find(("glint-picker-mode", 3usize)).bounds(),
            window.find(("glint-picker-heading", 0usize)).bounds(),
            window.find(("glint-picker-row", 1usize)).bounds(),
            quads,
        )
    });
    let painted = |place: Bounds<gpui_kit::Pixels>, radius: f32, fill: gpui_kit::Hsla| {
        quads.iter().any(|(at, corner, color)| {
            *at == place && *corner == px(radius) && *color == Some(fill)
        })
    };

    assert!(painted(window, 12.25, colors.popover), "the window");

    // The field has no box, and goes from side to side over a line.
    let field = cx.debug_bounds("picker-input").expect("the field");
    assert_eq!(field.size.height, px(36.));
    assert_eq!(field.left(), window.left());
    assert_eq!(field.right(), window.right());
    assert!(
        !quads
            .iter()
            .any(|(at, _, color)| at.size.height == px(28.)
                && *color == Some(colors.input.opacity(0.3))),
        "a box around the field"
    );

    // The tabs' strip is 28 high with 3 px around the tabs, and 3.5 over the field.
    let strip = quads
        .iter()
        .find(|(at, corner, color)| {
            at.contains(&tab.center()) && *corner == px(8.75) && *color == Some(colors.muted)
        })
        .map(|(at, ..)| *at)
        .expect("the tabs' strip");
    assert_eq!(strip.size.height, px(28.));
    assert_eq!(strip.origin - window.origin, point(px(7.), px(7.)));
    assert_eq!(field.top() - strip.bottom(), px(3.5));
    assert!(tab.top() > strip.top() && tab.bottom() < strip.bottom());

    // A heading ends where its rows begin, and is as high as they are (the list needs it).
    let words = cx.debug_bounds("picker-heading").expect("the heading");
    assert_eq!(heading.size.height, px(28.));
    assert_eq!(words.size.height, px(24.5), "10.5/14 with 5.25 around it");
    assert_eq!(words.bottom(), row.top());

    // A row is lit from side to side, and its words keep 7 px to its edges.
    assert_eq!(row.size.height, px(28.));
    assert_eq!(row.left() - window.left(), px(7.));
    assert_eq!(window.right() - row.right(), px(7.));
    assert!(painted(row, 8.75, colors.muted), "the selected row");
    let end = cx.debug_bounds("picker-row-trailing").expect("Open");
    assert_eq!(row.right() - end.right(), px(7.));
}
