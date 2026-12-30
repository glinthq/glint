//! A field under the pointer: its own menu, the button that empties it, what is pasted into it.
//! What typing does is gpui-base's, and tested there.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glint_kit::input::Input;
use glint_kit::input_group::{InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput};
use glint_kit::textarea::Textarea;
use glint_kit::{FieldWord, FieldWords, set_field_words};
use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{
    AppContext as _, ClipboardItem, Entity, InteractiveElement as _, IntoElement as _, Modifiers,
    MouseButton, ParentElement as _, Styled as _, TestAppContext, VisualTestContext, div, point,
    px,
};

use crate::support::show;

/// A window with what `dress` makes of a field that says `text`.
fn field<'a>(
    cx: &'a mut TestAppContext,
    text: &'static str,
    dress: impl Fn(Input) -> Input + 'static,
) -> (Entity<InputState>, &'a mut VisualTestContext) {
    let state: Rc<RefCell<Option<Entity<InputState>>>> = Rc::default();
    let window = show(cx, {
        let state = state.clone();
        move |window, cx| {
            let state = state
                .borrow_mut()
                .get_or_insert_with(|| cx.new(|cx| InputState::new(window, cx).default_value(text)))
                .clone();
            div()
                .w(px(300.))
                .p(px(20.))
                .child(dress(Input::new(&state)).debug_selector(|| "field".into()))
                .into_any_element()
        }
    });
    let state = state.borrow().clone().expect("the page was drawn");
    (state, window)
}

fn press(window: &mut VisualTestContext, name: &'static str, button: MouseButton) {
    let place = window.debug_bounds(name).expect(name);
    // On the words of a field, not beside them: there a right press takes the selection away.
    let place = if name == "field" {
        place.origin + point(px(20.), px(14.))
    } else {
        place.center()
    };
    window.simulate_mouse_down(place, button, Modifiers::none());
    window.simulate_mouse_up(place, button, Modifiers::none());
    window.run_until_parked();
}

fn value(state: &Entity<InputState>, window: &mut VisualTestContext) -> String {
    window.update(|_, cx| state.read(cx).value().to_string())
}

fn has_keyboard(state: &Entity<InputState>, window: &mut VisualTestContext) -> bool {
    window.update(|window, cx| {
        state
            .read(cx)
            .presentation()
            .focus_handle()
            .is_focused(window)
    })
}

fn clipboard(window: &mut VisualTestContext) -> Option<String> {
    window.read_from_clipboard().and_then(|item| item.text())
}

#[gpui_kit::test]
fn the_menu_of_a_field_edits_its_text(cx: &mut TestAppContext) {
    let (state, window) = field(cx, "words", |field| field);
    window.write_to_clipboard(ClipboardItem::new_string("before".into()));

    // Nothing is selected: there is nothing to cut or to copy.
    press(window, "field", MouseButton::Right);
    press(window, "menu-content 0", MouseButton::Left);
    press(window, "menu-content 1", MouseButton::Left);
    assert_eq!(value(&state, window), "words");
    assert_eq!(clipboard(window).as_deref(), Some("before"));

    press(window, "menu-content 4", MouseButton::Left);
    assert!(
        window.debug_bounds("menu-content 0").is_none(),
        "the menu closes"
    );
    assert!(has_keyboard(&state, window), "the text has the keyboard");
    press(window, "field", MouseButton::Right);
    press(window, "menu-content 1", MouseButton::Left);
    assert_eq!(clipboard(window).as_deref(), Some("words"));
    press(window, "field", MouseButton::Right);
    press(window, "menu-content 0", MouseButton::Left);
    assert_eq!(value(&state, window), "", "it was cut");
    press(window, "field", MouseButton::Right);
    press(window, "menu-content 2", MouseButton::Left);
    assert_eq!(value(&state, window), "words", "it was pasted");
}

/// As under a menu of the system: what waits for the field to lose the keyboard waits on.
#[gpui_kit::test]
fn the_text_keeps_the_keyboard_under_its_menu(cx: &mut TestAppContext) {
    let (state, window) = field(cx, "words", |field| field);
    window.update(|window, _| window.activate_window());
    press(window, "field", MouseButton::Left);
    let blurs: Rc<Cell<usize>> = Rc::default();
    let _heard = window.update(|_, cx| {
        let blurs = blurs.clone();
        cx.subscribe(&state, move |_, event: &InputEvent, _| {
            if matches!(event, InputEvent::Blur) {
                blurs.set(blurs.get() + 1);
            }
        })
    });
    window.write_to_clipboard(ClipboardItem::new_string("before".into()));
    let open = |window: &mut VisualTestContext| window.debug_bounds("menu-content 0").is_some();

    press(window, "field", MouseButton::Right);
    assert!(open(window));
    // A letter is not typed under it; the arrows and Enter are the menu's.
    window.simulate_keystrokes("x");
    window.run_until_parked();
    assert_eq!(value(&state, window), "words");
    window.simulate_keystrokes("up enter");
    window.run_until_parked();
    assert!(!open(window), "Select All closes it");
    press(window, "field", MouseButton::Right);
    window.simulate_keystrokes("down enter");
    window.run_until_parked();
    assert_eq!(
        value(&state, window),
        "",
        "the first row cuts what is selected"
    );
    press(window, "field", MouseButton::Right);
    window.simulate_keystrokes("escape");
    window.run_until_parked();
    assert!(!open(window));
    press(window, "field", MouseButton::Right);
    press(window, "menu-content 2", MouseButton::Left);
    assert_eq!(value(&state, window), "words", "it was pasted");
    assert!(has_keyboard(&state, window));
    assert_eq!(blurs.get(), 0, "the field never lost the keyboard");
    window.simulate_keystrokes("x");
    assert_eq!(
        value(&state, window),
        "wordsx",
        "and the keys are its own again"
    );
}

#[gpui_kit::test]
fn a_field_that_cannot_be_changed_can_be_copied(cx: &mut TestAppContext) {
    let (state, window) = field(cx, "words", |field| field.readonly(true));
    press(window, "field", MouseButton::Right);
    press(window, "menu-content 4", MouseButton::Left);
    press(window, "field", MouseButton::Right);
    press(window, "menu-content 0", MouseButton::Left);
    press(window, "menu-content 2", MouseButton::Left);
    press(window, "menu-content 1", MouseButton::Left);
    assert_eq!(value(&state, window), "words");
    assert_eq!(clipboard(window).as_deref(), Some("words"));
}

/// The words are asked for when the menu opens: the language may have changed since.
#[gpui_kit::test]
fn the_menu_speaks_the_applications_language(cx: &mut TestAppContext) {
    thread_local!(static ASKED: Cell<usize> = const { Cell::new(0) });
    let (_, window) = field(cx, "words", |field| field);
    window.update(|_, cx| {
        set_field_words(
            |_| {
                ASKED.set(ASKED.get() + 1);
                FieldWords {
                    paste: FieldWord {
                        label: "A much longer word than the one it has by itself".into(),
                        key: Some("Ctrl+V".into()),
                    },
                    ..FieldWords::default()
                }
            },
            cx,
        );
    });
    press(window, "field", MouseButton::Right);
    assert_eq!(ASKED.get(), 1);
    let paste = window.debug_bounds("menu-content 2").expect("a row");
    assert!(
        paste.size.width > px(200.),
        "the row has the application's words: {paste:?}"
    );
}

#[gpui_kit::test]
fn a_button_empties_the_field(cx: &mut TestAppContext) {
    let (state, window) = field(cx, "words", |field| field.cleanable(true));
    let icon = |window: &mut VisualTestContext| {
        let color = window.update(|_, cx| glint_kit::tokens::colors(cx).muted_foreground);
        let shown = u32::from(gpui_kit::Rgba::from(color));
        let path = gpui_kit::assets::IconNamed::path(gpui_kit::assets::IconName::X);
        window.debug_bounds(format!("icon {path} #{shown:08x}").leak())
    };
    let place = icon(window).expect("a cross").center();
    window.simulate_click(place, Modifiers::none());
    window.run_until_parked();
    assert_eq!(value(&state, window), "");
    assert!(has_keyboard(&state, window), "one goes on typing");
    assert!(icon(window).is_none(), "there is nothing to take out");
}

#[gpui_kit::test]
fn a_press_beside_the_text_goes_to_the_text(cx: &mut TestAppContext) {
    let state: Rc<RefCell<Option<Entity<InputState>>>> = Rc::default();
    let pressed = Rc::new(Cell::new(0));
    let window = show(cx, {
        let (state, pressed) = (state.clone(), pressed.clone());
        move |window, cx| {
            let state = state
                .borrow_mut()
                .get_or_insert_with(|| cx.new(|cx| InputState::new(window, cx)))
                .clone();
            let pressed = pressed.clone();
            div()
                .w(px(300.))
                .child(
                    InputGroup::new()
                        .input(InputGroupInput::new(&state))
                        .addon(
                            InputGroupAddon::new()
                                .debug_selector(|| "words".into())
                                .child("Words"),
                        )
                        .addon(
                            InputGroupAddon::new().button(
                                InputGroupButton::new("button")
                                    .debug_selector(|| "button".into())
                                    .label("Button")
                                    .on_click(move |_, _, _| pressed.set(pressed.get() + 1)),
                            ),
                        ),
                )
                .into_any_element()
        }
    });
    let state = state.borrow().clone().expect("the page was drawn");
    press(window, "button", MouseButton::Left);
    assert_eq!(pressed.get(), 1);
    assert!(
        !has_keyboard(&state, window),
        "a button in the frame is not the text"
    );
    press(window, "words", MouseButton::Left);
    assert!(has_keyboard(&state, window));
}

#[gpui_kit::test]
fn a_field_that_is_off_takes_no_keyboard(cx: &mut TestAppContext) {
    let (state, window) = field(cx, "words", |field| field.disabled(true).cleanable(true));
    press(window, "field", MouseButton::Left);
    assert!(!has_keyboard(&state, window));
    window.simulate_input("more");
    assert_eq!(value(&state, window), "words");
}

/// A chat takes a pasted picture as a file: what the handler took does not get into the text.
#[gpui_kit::test]
fn what_is_pasted_is_shown_to_the_caller_first(cx: &mut TestAppContext) {
    let takes = Rc::new(Cell::new(true));
    let state: Rc<RefCell<Option<Entity<TextareaState>>>> = Rc::default();
    let window = show(cx, {
        let (state, takes) = (state.clone(), takes.clone());
        move |window, cx| {
            let state = state
                .borrow_mut()
                .get_or_insert_with(|| cx.new(|cx| TextareaState::new(window, cx)))
                .clone();
            let takes = takes.clone();
            Textarea::new(&state)
                .debug_selector(|| "field".into())
                .on_paste(move |_, _, _| takes.get())
                .into_any_element()
        }
    });
    let state = state.borrow().clone().expect("the page was drawn");
    window.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
    let paste = |window: &mut VisualTestContext| {
        press(window, "field", MouseButton::Right);
        press(window, "menu-content 2", MouseButton::Left);
        window.update(|_, cx| state.read(cx).value().to_string())
    };
    assert_eq!(paste(window), "", "the caller took it");
    takes.set(false);
    assert_eq!(paste(window), "pasted");
}
