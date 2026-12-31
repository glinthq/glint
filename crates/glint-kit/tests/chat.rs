//! What the parts of a chat do: a copied block says so, a step opens, a file's × is not the file,
//! and a conversation follows its end until one scrolls away from it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use glint_kit::attachment::{
    Attachment, AttachmentActions, AttachmentContent, AttachmentTitle, AttachmentTrigger,
    attachment_action,
};
use glint_kit::code_block::{CodeBlock, CodeBlockActions, CodeBlockContent, CodeBlockCopyButton};
use glint_kit::message_scroller::{MessageScroller, MessageScrollerState};
use glint_kit::trace::{
    TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceLine, TraceTitle,
};
use gpui_kit::assets::IconName;
use gpui_kit::{
    AppContext as _, InteractiveElement as _, IntoElement as _, Modifiers, ParentElement as _,
    Rgba, Styled as _, TestAppContext, VisualTestContext, div, px, red,
};

use crate::support::show;

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let place = cx.debug_bounds(name).expect(name).center();
    cx.simulate_click(place, Modifiers::none());
    cx.run_until_parked();
}

/// The clock goes on, and the window is drawn as it is then.
fn wait(cx: &mut VisualTestContext, milliseconds: u64) {
    cx.executor()
        .advance_clock(Duration::from_millis(milliseconds));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// Copy puts the code on the clipboard, and has its check mark for two seconds after the last
/// press, not after the first.
#[gpui_kit::test]
fn copy_shows_a_check_mark_for_two_seconds(cx: &mut TestAppContext) {
    let window = show(cx, |_, cx| {
        let copy = CodeBlockCopyButton::new("copy", "let x = 1;").debug_selector(|| "copy".into());
        div()
            .w(px(300.))
            .text_color(glint_kit::tokens::colors(cx).foreground)
            .child(
                CodeBlock::new("block")
                    .content(CodeBlockContent::new().text("let x = 1;"))
                    .actions(CodeBlockActions::new().button(copy)),
            )
            .into_any_element()
    });
    let checked = |cx: &mut VisualTestContext| {
        let color = cx.update(|_, cx| glint_kit::tokens::colors(cx).foreground);
        let [check, copy] = [IconName::Check, IconName::Copy].map(|icon| {
            let name = format!("icon {} #{:08x}", icon.path(), u32::from(Rgba::from(color)));
            cx.debug_bounds(name.leak()).is_some()
        });
        assert_ne!(check, copy, "it has one of the two icons");
        check
    };
    assert!(!checked(window));
    click(window, "copy");
    let copied = window.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("let x = 1;"));
    assert!(checked(window));
    wait(window, 1_500);
    click(window, "copy");
    wait(window, 1_500);
    assert!(checked(window), "the second press counts from its own time");
    wait(window, 600);
    assert!(!checked(window));
}

/// A press on a step opens what is in it, and another one puts it away.
#[gpui_kit::test]
fn a_step_opens_and_closes(cx: &mut TestAppContext) {
    let window = show(cx, |_, _| {
        let line = TraceLine::new()
            .debug_selector(|| "step".into())
            .title(TraceTitle::text("Read"));
        let inside = div().debug_selector(|| "inside".into()).h(px(40.));
        div()
            .w(px(300.))
            .child(
                TraceCollapsible::new("trace")
                    .trigger(TraceCollapsibleTrigger::new().line(line))
                    .content(TraceCollapsibleContent::new().child(inside)),
            )
            .into_any_element()
    });
    assert!(window.debug_bounds("inside").is_none());
    click(window, "step");
    wait(window, 300);
    assert!(window.debug_bounds("inside").is_some());
    click(window, "step");
    wait(window, 300);
    wait(window, 1);
    assert!(window.debug_bounds("inside").is_none());
}

/// The whole of a file can be pressed, and its × is still a button of its own.
#[gpui_kit::test]
fn the_cross_of_a_file_does_not_open_it(cx: &mut TestAppContext) {
    let pressed: Rc<RefCell<Vec<&str>>> = Rc::default();
    let window = show(cx, {
        let pressed = pressed.clone();
        move |_, _| {
            let act = |name: &'static str| {
                let pressed = pressed.clone();
                move |_: &_, _: &mut _, _: &mut _| pressed.borrow_mut().push(name)
            };
            div()
                .flex()
                .child(
                    Attachment::new("file")
                        .content(AttachmentContent::new().title(
                            AttachmentTitle::text("caret.rs").debug_selector(|| "name".into()),
                        ))
                        .actions(
                            AttachmentActions::new().child(
                                attachment_action("cross")
                                    .icon(IconName::X)
                                    .debug_selector(|| "cross".into())
                                    .on_click(act("cross")),
                            ),
                        )
                        .trigger(AttachmentTrigger::new("open", act("open"))),
                )
                .into_any_element()
        }
    });
    click(window, "cross");
    assert_eq!(*pressed.borrow(), ["cross"]);
    click(window, "name");
    assert_eq!(*pressed.borrow(), ["cross", "open"]);
}

/// New rows keep the end in sight, unless one went back to read; going to the end follows again.
#[gpui_kit::test]
fn a_conversation_follows_its_end_until_one_scrolls_away(cx: &mut TestAppContext) {
    let state = cx.new(|cx| MessageScrollerState::new(20, cx));
    let window = show(cx, {
        let state = state.clone();
        move |_, _| {
            div()
                .size(px(300.))
                .child(
                    MessageScroller::new("chat", state.clone(), |ix, _, _| {
                        div().h(px(50.)).debug_selector(move || format!("row {ix}"))
                    })
                    .size_full(),
                )
                .into_any_element()
        }
    });
    wait(window, 1);
    assert!(window.debug_bounds("row 19").is_some());
    state.update(window, |state, cx| state.append(5, cx));
    wait(window, 1);
    assert!(window.debug_bounds("row 24").is_some(), "it follows");
    state.update(window, |state, cx| state.scroll_to_item(0, cx));
    wait(window, 1);
    state.update(window, |state, cx| state.append(5, cx));
    wait(window, 1);
    assert!(state.read_with(window, |state, _| state.is_scrolled_up()));
    assert!(window.debug_bounds("row 0").is_some(), "it stays");
    state.update(window, |state, cx| state.scroll_to_end(cx));
    wait(window, 1);
    assert!(window.debug_bounds("row 29").is_some());
}

/// A row is cut where the fade over it ends, at every zoom and height: a line of pixels left below it
/// would show slices of letters at their full brightness.
#[gpui_kit::test]
fn no_line_of_a_row_shows_under_the_fade(cx: &mut TestAppContext) {
    let state = cx.new(|cx| MessageScrollerState::new(2, cx));
    let height = Rc::new(Cell::new(px(200.)));
    let window = show(cx, {
        let (state, height) = (state.clone(), height.clone());
        move |_, _| {
            div()
                .w(px(300.))
                .h(height.get())
                .child(
                    MessageScroller::new("chat", state.clone(), |_, _, _| {
                        div().h(px(900.)).bg(red())
                    })
                    .size_full(),
                )
                .into_any_element()
        }
    });
    for zoom in [1., 1.2, 1.44, 1.728] {
        window.update(|window, cx| window.set_zoom(zoom, cx));
        for high in 200..300_u16 {
            height.set(px(f32::from(high)));
            state.update(window, |state, cx| state.scroll_to_item(0, cx));
            wait(window, 1);
            let quads = window.update(|window, _| window.painted_quads());
            let fade = quads
                .iter()
                .find(|quad| quad.background.as_solid().is_none())
                .expect("a fade");
            let row = quads
                .iter()
                .find(|quad| quad.background.as_solid() == Some(red()))
                .expect("a row");
            let shown = row.bounds.intersect(&row.content_mask.bounds);
            assert_eq!(shown.bottom(), fade.bounds.bottom(), "{high} px at {zoom}");
        }
    }
}
