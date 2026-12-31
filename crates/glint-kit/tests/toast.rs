//! `toast`: the stack of the toasts lies as shadcn's does, mirrored (it hangs from the top), and a
//! toast's time runs only while nobody is at the stack.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use glint_kit::toast::{ToastClosed, ToastOptions, ToastType, Toaster, toast_action};
use glint_theme::Theme;
use gpui_kit::{
    App, AppContext as _, Bounds, Entity, IntoElement as _, Modifiers, ParentElement as _, Pixels,
    Styled as _, TestAppContext, VisualTestContext, Window, div, point, px, size,
};

use crate::shadcn::{nova, place_of};
use crate::support::show;

/// The corner that the toasts hang from.
const CORNER: (f32, f32) = (560., 40.);

struct Stack<'a> {
    window: &'a mut VisualTestContext,
    toaster: Entity<Toaster>,
    closed: Rc<RefCell<Vec<u64>>>,
}

impl<'a> Stack<'a> {
    fn new(cx: &'a mut TestAppContext, moves: bool) -> Self {
        let shown: Rc<RefCell<Option<Entity<Toaster>>>> = Rc::default();
        let window = show(cx, {
            let shown = shown.clone();
            move |_, _| {
                div()
                    .absolute()
                    .left(px(CORNER.0))
                    .top(px(CORNER.1))
                    .children(shown.borrow().clone())
                    .into_any_element()
            }
        });
        window.simulate_resize(size(px(600.), px(600.)));
        window.simulate_scale_factor_change(4.);
        window.simulate_mouse_move(point(px(5.), px(500.)), None, Modifiers::default());
        let closed: Rc<RefCell<Vec<u64>>> = Rc::default();
        let toaster = window.update(|_, cx| {
            glint_theme::set_theme(Theme::dark(), cx);
            cx.set_reduce_motion(!moves);
            let toaster = cx.new(Toaster::new);
            let closed = closed.clone();
            cx.subscribe(&toaster, move |_, event: &ToastClosed, _| {
                closed.borrow_mut().push(event.0);
            })
            .detach();
            toaster
        });
        *shown.borrow_mut() = Some(toaster.clone());
        Self {
            window,
            toaster,
            closed,
        }
    }

    fn say(&mut self, id: u64, options: ToastOptions) {
        self.window
            .update(|_, cx| self.toaster.update(cx, |t, cx| t.show(id, options, cx)));
        self.pass(0);
    }

    /// Lets `ms` go by, and draws what has come of it.
    fn pass(&mut self, ms: u64) {
        self.window
            .executor()
            .advance_clock(Duration::from_millis(ms));
        // The first frame measures, the second one places.
        for _ in 0..3 {
            self.window.run_until_parked();
            self.window.update(|window, _| window.refresh());
        }
        self.window.run_until_parked();
    }

    fn card(&mut self, id: u64) -> Bounds<Pixels> {
        self.window
            .debug_bounds(format!("toast-card {id}").leak())
            .unwrap_or_else(|| panic!("the toast {id} is drawn"))
    }

    fn toasts(&mut self) -> Vec<u64> {
        self.window
            .update(|_, cx| self.toaster.read(cx).toasts().collect())
    }

    fn point_at(&mut self, id: u64) {
        let card = self.card(id);
        self.window
            .simulate_mouse_move(card.center(), None, Modifiers::default());
        self.pass(0);
    }

    fn leave(&mut self) {
        self.window
            .simulate_mouse_move(point(px(5.), px(500.)), None, Modifiers::default());
        self.pass(0);
    }
}

/// What the measured page says in each of its toasts.
fn said() -> ToastOptions {
    ToastOptions::new("Saved")
        .description("Everything is there")
        .action(|_, _| toast_action("undo").child("Undo"))
}

fn is_as_measured(stack: &mut Stack, case: &str) {
    let nova = nova();
    let parts = &nova["cases"][case]["dark"];
    let front = place_of(&parts["content"]);
    for (id, name) in [(3, "content"), (2, "second"), (1, "third")] {
        let [x, y, width, height] = place_of(&parts[name]);
        // shadcn's stands on its lower edge.
        let wanted = [x, front[3] - (y + height), width, height];
        let card = stack.card(id);
        let drawn = [
            card.left() - px(CORNER.0 - 336.),
            card.top() - px(CORNER.1),
            card.size.width,
            card.size.height,
        ]
        .map(|n| f64::from(n.as_f32()));
        assert!(
            drawn.iter().zip(wanted).all(|(a, b)| (a - b).abs() <= 0.51),
            "{case}: {name} is at {drawn:.2?}, and shadcn's at {wanted:.2?}"
        );
    }
}

#[gpui_kit::test]
fn the_stack_is_shadcns(cx: &mut TestAppContext) {
    let mut stack = Stack::new(cx, false);
    for id in 1..=3 {
        stack.say(id, said());
    }
    is_as_measured(&mut stack, "toast/stack");
    stack.point_at(3);
    is_as_measured(&mut stack, "toast/stack-open");
    // The gap between two belongs to the stack.
    let gap = stack.card(3).bottom() + px(5.);
    let x = stack.card(3).center().x;
    stack
        .window
        .simulate_mouse_move(point(x, gap), None, Modifiers::default());
    stack.pass(0);
    is_as_measured(&mut stack, "toast/stack-open");
    stack.leave();
    is_as_measured(&mut stack, "toast/stack");
}

#[gpui_kit::test]
fn what_stands_beside_the_words_is_level_with_their_first_line(cx: &mut TestAppContext) {
    const LINE: f32 = 17.5;
    let mut stack = Stack::new(cx, false);
    let long = "A title that takes several lines, because it says all there is to say by itself";
    let undo = |_: &mut Window, _: &mut App| toast_action("undo").child("Undo");
    // Whether a button stands beside the words, and whether they are one line.
    for (options, button, one_line) in [
        (ToastOptions::new("Saved"), false, true),
        (ToastOptions::new("Saved").action(undo), true, true),
        (said(), true, false),
        (ToastOptions::new(long), false, false),
        (ToastOptions::new(long).action(undo), false, false),
        (
            ToastOptions::new(long).action(undo).action(undo),
            false,
            false,
        ),
    ] {
        stack.say(1, options.kind(ToastType::Info));
        let card = stack.card(1);
        let mut part = |name: &'static str| {
            let part = stack.window.debug_bounds(name);
            part.unwrap_or_else(|| panic!("{name} is drawn"))
        };
        let first_line = part("toast-title").top() + px(LINE / 2.);
        let mut beside = vec!["toast-icon", "toast-close"];
        if button {
            beside.push("toast-buttons");
        }
        for name in beside {
            let off = part(name).center().y - first_line;
            assert!(off.abs() <= px(0.51), "{name} is {off} off the first line");
        }
        // A toast of one line is as high as shadcn's, with the line in its middle.
        let middle = (first_line - card.center().y).abs() <= px(0.51);
        assert_eq!(middle, one_line, "{card:?}");
        if one_line {
            assert_eq!(card.size.height, px(55.));
        }
    }
}

#[gpui_kit::test]
fn a_button_that_leaves_a_line_no_room_stands_under_the_words(cx: &mut TestAppContext) {
    let mut stack = Stack::new(cx, false);
    let long =
        "Words that would take many short lines beside a button, and a few long ones over it";
    let undo = |_: &mut Window, _: &mut App| toast_action("undo").child("Undo");
    let mut lay = |options: ToastOptions| {
        stack.say(1, options.kind(ToastType::Info));
        let card = stack.card(1);
        let mut part = |name: &'static str| stack.window.debug_bounds(name);
        let words = part("toast-words").expect("words");
        (card, words, part("toast-buttons"))
    };
    for options in [ToastOptions::new("Saved").action(undo), said()] {
        let (_, words, button) = lay(options);
        assert!(button.expect("a button").left() > words.right());
    }
    for options in [
        ToastOptions::new("Saved").description(long),
        ToastOptions::new(long),
        ToastOptions::new(long).description(long),
    ] {
        let (card, alone, _) = lay(options.clone());
        let over_alone = (alone.top() - card.top()).as_f32();
        let (card, words, button) = lay(options.action(undo));
        let button = button.expect("a button");
        assert_eq!(words.size, alone.size, "the words have all of the width");
        assert_eq!(button.left(), words.left());
        let near = |a: Pixels, b: f32| (a - px(b)).abs() <= px(0.51);
        assert!(near(words.top() - card.top(), over_alone), "{words:?}");
        // As far as several buttons are from the words, and then the toast's own padding.
        assert!(near(button.top() - words.bottom(), 7.), "{button:?}");
        assert!(near(card.bottom() - button.bottom(), 15.), "{button:?}");
    }
}

#[gpui_kit::test]
fn a_button_under_words_that_change_keeps_its_place(cx: &mut TestAppContext) {
    let mut stack = Stack::new(cx, false);
    let too_long = "~/a/folder/that/lies/deep/in/another/one/and/has/a/long/name";
    let places = ["Counting: 5%", "Compressing the objects: 100%", too_long].map(|step| {
        let cancel = |_: &mut Window, _: &mut App| toast_action("cancel").child("Cancel");
        let clone = ToastOptions::new("Cloning").description(step);
        stack.say(1, clone.clone().action(cancel));
        let by_room = stack.window.debug_bounds("toast-buttons").map(|b| b.origin);
        stack.say(1, clone.action(cancel).changing());
        let under = stack.window.debug_bounds("toast-buttons").map(|b| b.origin);
        (by_room, under)
    });
    let [(short, first), (line, second), (lines, third)] = places;
    assert_ne!(short, line, "only the longer one leaves it no room");
    assert_ne!(line, lines, "the longest takes several lines");
    assert_eq!([first, second, third], [line; 3], "under a single line");
}

#[gpui_kit::test]
fn a_fourth_takes_the_place_of_the_first(cx: &mut TestAppContext) {
    let mut stack = Stack::new(cx, false);
    for id in 1..=4 {
        stack.say(id, said());
    }
    assert_eq!(stack.toasts(), [2, 3, 4]);
}

#[gpui_kit::test]
fn its_time_stands_still_under_the_pointer(cx: &mut TestAppContext) {
    let mut stack = Stack::new(cx, false);
    stack.say(1, said());
    stack.say(2, said().timeout(None));
    stack.pass(4000);
    stack.point_at(2);
    stack.pass(60_000);
    assert_eq!(stack.toasts(), [1, 2], "none goes under the pointer");
    stack.leave();
    stack.pass(900);
    assert_eq!(
        stack.toasts(),
        [1, 2],
        "four of its five seconds had passed"
    );
    stack.pass(200);
    assert_eq!(stack.toasts(), [2]);
    stack.pass(600_000);
    assert_eq!(stack.toasts(), [2], "one without a time stays");
    assert_eq!(*stack.closed.borrow(), [1], "its owner is told");
}

#[gpui_kit::test]
fn the_cross_closes_it(cx: &mut TestAppContext) {
    let mut stack = Stack::new(cx, false);
    stack.say(1, said());
    let cross = stack.window.debug_bounds("toast-close").expect("a ×");
    stack
        .window
        .simulate_click(cross.center(), Modifiers::default());
    stack.pass(0);
    assert_eq!(stack.toasts(), [] as [u64; 0]);
    assert_eq!(*stack.closed.borrow(), [1]);
}

#[gpui_kit::test]
fn it_comes_from_beyond_the_edge_and_goes_back(cx: &mut TestAppContext) {
    let mut stack = Stack::new(cx, true);
    stack.say(1, said());
    let first = stack.card(1);
    assert!(
        first.bottom() < px(CORNER.1),
        "it starts beyond the edge: {first:?}"
    );
    stack.pass(250);
    let halfway = stack.card(1).top();
    assert!(first.top() < halfway && halfway < px(CORNER.1));
    stack.pass(300);
    assert_eq!(stack.card(1).top(), px(CORNER.1));

    stack
        .window
        .update(|_, cx| stack.toaster.update(cx, |t, cx| t.close(1, cx)));
    stack.pass(0);
    stack.pass(100);
    assert!(stack.card(1).top() < px(CORNER.1), "it is on its way out");
    stack.pass(500);
    assert!(
        stack.window.debug_bounds("toast-card 1").is_none(),
        "it is gone"
    );
}
