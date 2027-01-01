//! The small parts of the kit in a person's hands: what opens, moves, is typed and is dragged.

use std::cell::{Cell, RefCell};
use std::fmt::Debug;
use std::rc::Rc;
use std::time::Duration;

use glint_kit::accordion::{Accordion, AccordionContent, AccordionItem, AccordionTrigger};
use glint_kit::direction::{self, LayoutDirection};
use glint_kit::input_otp::{InputOtp, InputOtpGroup, InputOtpSlot};
use glint_kit::native_select::{NativeSelect, NativeSelectOptGroup, NativeSelectOption};
use glint_kit::resizable::{ResizableHandle, ResizablePanel, ResizablePanelGroup};
use glint_kit::shimmer::ShimmerText;
use glint_kit::slider::{Slider, SliderOrientation, SliderValue};
use glint_kit::toggle_group::{ToggleGroup, ToggleGroupItem, ToggleGroupOrientation};
use gpui_kit::{
    AnyElement, App, ClipboardItem, InteractiveElement as _, IntoElement as _, KeyUpEvent,
    Keystroke, Modifiers, MouseButton, ParentElement as _, Pixels, SharedString, Styled as _,
    TestAppContext, VisualTestContext, Window, div, point, px, relative,
};

use crate::support::show;

/// What a part said, one after another.
pub struct Said<T>(Rc<RefCell<Vec<T>>>);

impl<T> Clone for Said<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Clone + Debug + 'static> Said<T> {
    pub fn new() -> Self {
        Self(Rc::default())
    }

    /// The listener that keeps it.
    pub fn hears(&self) -> impl Fn(&T, &mut Window, &mut App) + 'static {
        let said = self.0.clone();
        move |what, _, _| said.borrow_mut().push(what.clone())
    }

    /// Keeps one more.
    pub fn add(&self, what: T) {
        self.0.borrow_mut().push(what);
    }

    /// What it said since the last time.
    pub fn take(&self) -> Vec<T> {
        self.0.take()
    }
}

/// A window 300 px wide that shows `draw`, with things that stand still.
pub fn still(
    cx: &mut TestAppContext,
    draw: impl Fn() -> AnyElement + 'static,
) -> &mut VisualTestContext {
    let window = show(cx, move |_, _| {
        div()
            .p(px(20.))
            .w(px(340.))
            .child(draw())
            .into_any_element()
    });
    window.update(|_, cx| {
        let mut theme = glint_theme::theme(cx).clone();
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
    });
    window.run_until_parked();
    window
}

/// Tab, to the first thing it comes to.
pub fn tab(window: &mut VisualTestContext) {
    // The page has no owner of its own for Tab: the window's order is what is asked.
    window.simulate_keystrokes("tab");
    window.update(|window, cx| window.focus_next(cx));
    window.run_until_parked();
}

/// Keys, each let go before the next: it is then that ↵ and Space press what has the keyboard.
pub fn keys(window: &mut VisualTestContext, keys: &'static str) {
    for key in keys.split(' ') {
        window.simulate_keystrokes(key);
        let keystroke = Keystroke::parse(key).expect("a key");
        window.simulate_event(KeyUpEvent { keystroke });
        window.run_until_parked();
    }
}

pub fn click(window: &mut VisualTestContext, name: &'static str) {
    let place = window.debug_bounds(name).expect(name).center();
    window.simulate_click(place, Modifiers::none());
    window.run_until_parked();
}

pub fn is_there(window: &mut VisualTestContext, name: &'static str) -> bool {
    window.debug_bounds(name).is_some()
}

pub fn drag(window: &mut VisualTestContext, from: gpui_kit::Point<Pixels>, by: Pixels) {
    window.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for part in [0.1, 0.5, 1.] {
        window.simulate_mouse_move(
            from + point(by * part, px(0.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.run_until_parked();
    }
    window.simulate_mouse_up(
        from + point(by, px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    window.run_until_parked();
}

fn accordion(multiple: bool) -> Accordion {
    let one = |value: &'static str, trigger: &'static str, inside: &'static str| {
        AccordionItem::new(value)
            .trigger(
                AccordionTrigger::new()
                    .debug_selector(move || trigger.into())
                    .child("Words"),
            )
            .content(
                AccordionContent::new()
                    .child(div().debug_selector(move || inside.into()).child("Inside")),
            )
    };
    Accordion::new("accordion")
        .multiple(multiple)
        .child(one("a", "first", "in first"))
        .child(one("b", "second", "in second"))
        .child(one("c", "off", "in off").disabled(true))
}

#[gpui_kit::test]
fn an_accordion_opens_one_part_and_closes_the_other(cx: &mut TestAppContext) {
    let window = still(cx, || accordion(false).into_any_element());
    let open = |window: &mut VisualTestContext| {
        ["in first", "in second", "in off"].map(|name| is_there(window, name))
    };
    assert_eq!(open(window), [false; 3], "closed at first");
    click(window, "first");
    assert_eq!(open(window), [true, false, false]);
    click(window, "second");
    assert_eq!(open(window), [false, true, false], "one at a time");
    click(window, "second");
    assert_eq!(open(window), [false; 3], "a second press closes it");
    click(window, "off");
    assert_eq!(open(window), [false; 3], "one that is off stays closed");
    tab(window);
    keys(window, "enter");
    assert_eq!(open(window), [true, false, false], "by the keyboard");
}

#[gpui_kit::test]
fn an_accordion_may_hold_many_open(cx: &mut TestAppContext) {
    let window = still(cx, || {
        accordion(true).default_value(["b"]).into_any_element()
    });
    assert!(is_there(window, "in second"), "open from the start");
    click(window, "first");
    assert!(is_there(window, "in first") && is_there(window, "in second"));
}

/// What a slider without an owner says of `keys`, a value for each that moved it.
fn moved(window: &mut VisualTestContext, said: &Said<SliderValue>, keys: &str) -> Vec<(f32, f32)> {
    window.simulate_keystrokes(keys);
    window.run_until_parked();
    let said = said.take();
    said.iter()
        .map(|value| (value.start(), value.end()))
        .collect()
}

#[gpui_kit::test]
fn the_keys_move_a_slider(cx: &mut TestAppContext) {
    let (said, done) = (Said::new(), Said::new());
    let window = still(cx, {
        let (said, done) = (said.clone(), done.clone());
        move || {
            Slider::new("slider")
                .default_value(40.)
                .step(5.)
                .on_change(said.hears())
                .on_commit(done.hears())
                .into_any_element()
        }
    });
    tab(window);
    let ends = |window: &mut _, keys| -> Vec<f32> {
        moved(window, &said, keys)
            .iter()
            .map(|value| value.1)
            .collect()
    };
    assert_eq!(ends(window, "right"), [45.]);
    assert_eq!(ends(window, "left left"), [40., 35.]);
    assert_eq!(ends(window, "up down"), [40., 35.]);
    assert_eq!(ends(window, "pageup"), [85.], "ten steps");
    assert_eq!(ends(window, "home"), [0.]);
    assert_eq!(
        ends(window, "left"),
        [] as [f32; 0],
        "no farther than its end"
    );
    assert_eq!(ends(window, "end"), [100.]);
    assert_eq!(done.take().len(), 8, "a key is a whole move");
}

#[gpui_kit::test]
fn a_range_has_two_thumbs_that_do_not_pass_each_other(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || {
            Slider::new("range")
                .default_value((20., 70.))
                .on_change(said.hears())
                .into_any_element()
        }
    });
    tab(window);
    assert_eq!(
        moved(window, &said, "right"),
        [(21., 70.)],
        "the start first"
    );
    assert_eq!(moved(window, &said, "end"), [(70., 70.)], "up to the other");
    assert_eq!(moved(window, &said, "home"), [(0., 70.)]);
    window.update(|window, cx| window.focus_next(cx));
    assert_eq!(moved(window, &said, "left"), [(0., 69.)], "then the end");
    assert_eq!(moved(window, &said, "home"), [(0., 0.)]);
}

#[gpui_kit::test]
fn a_slider_is_dragged_and_pressed(cx: &mut TestAppContext) {
    let (said, done) = (Said::new(), Said::new());
    let window = still(cx, {
        let (said, done) = (said.clone(), done.clone());
        move || {
            Slider::new("slider")
                .debug_selector(|| "slider".into())
                .on_change(said.hears())
                .on_commit(done.hears())
                .into_any_element()
        }
    });
    let slider = window.debug_bounds("slider").expect("the slider");
    // The middle of the line is the middle of what it can be.
    window.simulate_click(slider.center(), Modifiers::none());
    let at = |said: Vec<SliderValue>| said.last().map(SliderValue::end);
    assert_eq!(at(said.take()), Some(50.), "a press beside the thumb");
    assert_eq!(at(done.take()), Some(50.));
    // 289.5 px from the first value to the last: the thumb stops at the edges.
    drag(window, slider.center(), px(289.5 / 4.));
    assert_eq!(at(said.take()), Some(75.));
    assert_eq!(done.take().len(), 1, "it is done once it is let go");
    drag(
        window,
        slider.center() + point(px(289.5 / 4.), px(0.)),
        px(500.),
    );
    assert_eq!(at(said.take()), Some(100.));
}

/// The owner keeps the value: the slider shows what it is told, whatever it was moved to.
#[gpui_kit::test]
fn a_slider_shows_its_owners_value(cx: &mut TestAppContext) {
    let window = still(cx, || {
        Slider::new("slider")
            .orientation(SliderOrientation::Vertical)
            .value(0.)
            .into_any_element()
    });
    let thumb = window.debug_bounds("slider-end").expect("the thumb");
    tab(window);
    window.simulate_keystrokes("up up up");
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    assert_eq!(window.debug_bounds("slider-end"), Some(thumb));
}

#[gpui_kit::test]
fn a_slider_grows_to_the_left_where_one_reads_from_the_right(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || {
            Slider::new("slider")
                .debug_selector(|| "slider".into())
                .default_value(10.)
                .on_change(said.hears())
                .into_any_element()
        }
    });
    window.update(|window, cx| {
        assert_eq!(direction::current(cx), LayoutDirection::Ltr);
        direction::set(LayoutDirection::Rtl, cx);
        window.refresh();
    });
    window.run_until_parked();
    let slider = window.debug_bounds("slider").expect("the slider");
    let thumb = window.debug_bounds("slider-end").expect("the thumb");
    assert!(thumb.center().x > slider.center().x, "10 is at the right");
    tab(window);
    assert_eq!(moved(window, &said, "left"), [(11., 11.)]);
}

fn code(length: usize) -> InputOtp {
    InputOtp::new("code")
        .debug_selector(|| "code".into())
        .max_length(length)
        .child(InputOtpGroup::new().children((0..length).map(InputOtpSlot::new)))
}

#[gpui_kit::test]
fn a_code_is_typed_and_pasted(cx: &mut TestAppContext) {
    let (said, done) = (Said::<SharedString>::new(), Said::<SharedString>::new());
    let window = still(cx, {
        let (said, done) = (said.clone(), done.clone());
        move || {
            code(4)
                .on_change(said.hears())
                .on_complete(done.hears())
                .into_any_element()
        }
    });
    assert!(!is_there(window, "otp-caret"), "nobody types yet");
    click(window, "code");
    assert!(is_there(window, "otp-caret"), "it waits for the first");
    window.simulate_input("1x2");
    assert_eq!(said.take(), ["1", "12"], "only digits");
    window.simulate_keystrokes("backspace");
    assert_eq!(said.take(), ["1"]);
    window.simulate_input("23");
    assert!(done.take().is_empty(), "three of four");
    window.simulate_input("4");
    assert_eq!(done.take(), ["1234"]);
    assert!(!is_there(window, "otp-caret"), "there is no empty box");
    window.simulate_input("5");
    assert_eq!(done.take(), ["1235"], "the last one is typed over");
    said.take();

    window.simulate_keystrokes("backspace backspace backspace backspace backspace");
    assert_eq!(said.take(), ["123", "12", "1", ""]);
    window.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("98-76 54".into())));
    let paste = if window.update(|_, cx| cx.platform_info().is_mac()) {
        "cmd-v"
    } else {
        "ctrl-v"
    };
    window.simulate_keystrokes(paste);
    assert_eq!(done.take(), ["9876"], "what fits, without what is no digit");
}

#[gpui_kit::test]
fn a_code_that_is_off_takes_nothing(cx: &mut TestAppContext) {
    let said = Said::<SharedString>::new();
    let window = still(cx, {
        let said = said.clone();
        move || {
            code(4)
                .disabled(true)
                .on_change(said.hears())
                .into_any_element()
        }
    });
    click(window, "code");
    window.simulate_input("12");
    assert!(said.take().is_empty());
}

/// Two panels in 301 px, the first a third of it and never less than 60 px.
fn split(said: &Said<Vec<f32>>) -> AnyElement {
    let panel = |name: &'static str| ResizablePanel::new().debug_selector(move || name.into());
    ResizablePanelGroup::new("split")
        .w(px(301.))
        .h(px(100.))
        .panel(
            panel("first")
                .default_size(relative(1. / 3.))
                .min_size(px(60.))
                .max_size(relative(0.8)),
        )
        .handle(ResizableHandle::new().debug_selector(|| "line".into()))
        .panel(panel("second").min_size(relative(0.1)))
        .on_resize(said.hears())
        .into_any_element()
}

fn widths(window: &mut VisualTestContext) -> [f32; 2] {
    ["first", "second"].map(|name| {
        let place = window.debug_bounds(name).expect(name);
        place.size.width.as_f32().round()
    })
}

#[gpui_kit::test]
fn a_split_is_dragged_no_further_than_its_least(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || split(&said)
    });
    assert_eq!(widths(window), [100., 200.]);
    // Its first pixel: the panel before it ends there.
    let line = |window: &mut VisualTestContext| {
        let line = window.debug_bounds("line").expect("the line");
        point(line.left(), line.center().y)
    };
    let from = line(window);
    drag(window, from, px(50.));
    assert_eq!(widths(window), [150., 150.]);
    let told = said.take();
    let [parts] = told.as_slice() else {
        panic!("told once, when it is let go: {told:?}");
    };
    assert!(
        parts.iter().all(|part| (part - 0.5).abs() < 0.01),
        "{parts:?}"
    );
    let from = line(window);
    drag(window, from, px(-300.));
    assert_eq!(widths(window), [60., 240.], "its least");
    let from = line(window);
    drag(window, from, px(300.));
    assert_eq!(widths(window), [240., 60.], "its most");
}

#[gpui_kit::test]
fn the_keys_move_a_split(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || split(&said)
    });
    tab(window);
    window.simulate_keystrokes("right");
    window.run_until_parked();
    assert_eq!(widths(window), [115., 185.], "a twentieth of the group");
    window.simulate_keystrokes("home");
    window.run_until_parked();
    assert_eq!(widths(window), [60., 240.]);
    window.simulate_keystrokes("home left");
    window.simulate_keystrokes("end");
    window.run_until_parked();
    assert_eq!(widths(window), [240., 60.]);
    assert_eq!(said.take().len(), 3);
}

fn toggles(said: &Said<Vec<SharedString>>) -> ToggleGroup {
    let said = said.0.clone();
    let one = |value: &'static str| {
        ToggleGroupItem::new(value)
            .debug_selector(move || value.into())
            .child("Words")
    };
    ToggleGroup::new("group")
        .on_value_change(move |value, _, _| said.borrow_mut().push(value.to_vec()))
        .child(one("a"))
        .child(one("b").disabled(true))
        .child(one("c"))
}

#[gpui_kit::test]
fn a_group_of_toggles_holds_one_or_many(cx: &mut TestAppContext) {
    let said = Said::<Vec<SharedString>>::new();
    let many = Rc::new(std::cell::Cell::new(false));
    let window = still(cx, {
        let (said, many) = (said.clone(), many.clone());
        move || toggles(&said).multiple(many.get()).into_any_element()
    });
    for name in ["a", "b", "c", "c"] {
        click(window, name);
    }
    assert_eq!(said.take(), [vec!["a"], vec!["c"], vec![]], "one at a time");
    many.set(true);
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    for name in ["a", "c", "a"] {
        click(window, name);
    }
    assert_eq!(said.take(), [vec!["a"], vec!["a", "c"], vec!["c"]]);
}

#[gpui_kit::test]
fn the_arrows_go_along_a_group_of_toggles(cx: &mut TestAppContext) {
    let said = Said::<Vec<SharedString>>::new();
    let upright = Rc::new(std::cell::Cell::new(false));
    let window = still(cx, {
        let (said, upright) = (said.clone(), upright.clone());
        move || {
            toggles(&said)
                .orientation(if upright.get() {
                    ToggleGroupOrientation::Vertical
                } else {
                    ToggleGroupOrientation::Horizontal
                })
                .into_any_element()
        }
    });
    tab(window);
    keys(window, "space");
    // Over the one that is off, and round.
    keys(window, "right space right space");
    keys(window, "end space home space");
    assert_eq!(said.take(), [["a"], ["c"], ["a"], ["c"], ["a"]]);
    window.update(|window, cx| window.focus_next(cx));
    keys(window, "space");
    assert_eq!(said.take(), [[] as [&str; 0]], "Tab comes to it once");
    upright.set(true);
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    keys(window, "right space down space");
    assert_eq!(said.take(), [["a"], ["c"]], "a column goes by up and down");
}

#[gpui_kit::test]
fn a_native_select_tells_the_value_that_was_picked(cx: &mut TestAppContext) {
    let said = Said::<SharedString>::new();
    let window = still(cx, {
        let said = said.clone();
        move || {
            div()
                .flex()
                .child(
                    div().debug_selector(|| "select".into()).child(
                        NativeSelect::new("select")
                            .option(NativeSelectOption::new("off", "Off").disabled(true))
                            .option(NativeSelectOption::new("todo", "To do"))
                            .group(
                                NativeSelectOptGroup::new("Closed")
                                    .option(NativeSelectOption::new("done", "Done")),
                            )
                            .on_change(said.hears()),
                    ),
                )
                .into_any_element()
        }
    });
    click(window, "select");
    window.simulate_keystrokes("down enter");
    window.run_until_parked();
    assert_eq!(said.take(), ["done"], "the one after the first that can be");
    // It has no owner, so it keeps what was picked: the first can be picked again.
    click(window, "select");
    window.simulate_keystrokes("up enter");
    window.run_until_parked();
    assert_eq!(said.take(), ["todo"]);
}

/// An owner may give a slider less room than its values have: a key brings them back.
#[gpui_kit::test]
fn a_range_over_its_most_comes_back(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || {
            Slider::new("range")
                .default_value((120., 130.))
                .on_change(said.hears())
                .into_any_element()
        }
    });
    tab(window);
    window.simulate_keystrokes("left");
    window.update(|window, cx| window.focus_next(cx));
    assert_eq!(moved(window, &said, "left").last(), Some(&(100., 120.)));
}

/// Where the two thumbs meet, the one that can go on is under the pointer.
#[gpui_kit::test]
fn the_thumbs_of_a_range_part_again(cx: &mut TestAppContext) {
    let said = Said::new();
    let window = still(cx, {
        let said = said.clone();
        move || {
            Slider::new("range")
                .default_value((100., 100.))
                .on_change(said.hears())
                .into_any_element()
        }
    });
    let thumb = window.debug_bounds("slider-end").expect("the thumb");
    drag(window, thumb.center(), px(-289.5 / 2.));
    let last = said.take().last().map(|value| (value.start(), value.end()));
    assert_eq!(last, Some((50., 100.)));
}

#[gpui_kit::test]
fn a_code_has_the_menu_of_a_field(cx: &mut TestAppContext) {
    let done = Said::<SharedString>::new();
    let window = still(cx, {
        let done = done.clone();
        move || code(4).on_complete(done.hears()).into_any_element()
    });
    window.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("4321".into())));
    let place = window.debug_bounds("code").expect("the code").center();
    window.simulate_mouse_down(place, MouseButton::Right, Modifiers::none());
    window.simulate_mouse_up(place, MouseButton::Right, Modifiers::none());
    window.run_until_parked();
    // There is nothing to cut or to copy yet: Paste is the first row that can be chosen.
    window.simulate_keystrokes("down enter");
    window.run_until_parked();
    assert_eq!(done.take(), ["4321"]);
    window.simulate_input("9");
    assert_eq!(done.take(), ["4329"], "the keyboard is in the code");
}

/// Words that shimmer draw the view they are in 30 times a second, however many there are, and no
/// frame of the screen does: a chat has them for as long as its agent works.
#[gpui_kit::test]
fn lights_move_together_thirty_times_a_second(cx: &mut TestAppContext) {
    let drawn = Rc::new(Cell::new(0));
    let count = drawn.clone();
    let window = show(cx, move |_, _| {
        count.set(count.get() + 1);
        div()
            .child(ShimmerText::new("Running workflow"))
            .child(ShimmerText::new("Working"))
            .into_any_element()
    });
    window.run_until_parked();
    let before = drawn.get();
    for _ in 0..3 {
        window.update(|window, cx| window.simulate_next_frame(cx));
        window.run_until_parked();
    }
    assert_eq!(drawn.get(), before, "a frame draws nothing");
    window
        .executor()
        .advance_clock(Duration::from_millis(1_010));
    window.run_until_parked();
    assert_eq!(drawn.get() - before, 30);
}
