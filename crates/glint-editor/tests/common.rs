//! What these tests share: a window with an editor in it, the keys they press there, and its text
//! marked with the carets and the selections (`ˇ`, `«…»`).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use glint_editor::actions::*;
use glint_editor::{Document, Editor, EditorEvent, EditorOptions, KEY_CONTEXT};
use glint_syntax::LanguageId;
use glint_text::test_support::marked;
use glint_text::{Selection, SelectionSet};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Action, AppContext as _, Entity, Focusable as _, KeyBinding, Modifiers, MouseButton,
    MouseDownEvent, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};

pub use glint_editor::test_support::{put, shown};

/// The app around an editor, with the keys that the tests press bound as Glint's keymap binds them.
pub fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        // The interface follows macOS here, whatever machine runs the tests.
        glint_theme::set_platform(glint_theme::Platform::Mac, cx);
        let mut theme = glint_theme::Theme::dark();
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
        glint_ui::init(cx);
        glint_editor::init(cx);
        let editor = Some(KEY_CONTEXT);
        cx.bind_keys([
            KeyBinding::new("up", MoveUp, editor),
            KeyBinding::new("down", MoveDown, editor),
            KeyBinding::new("left", MoveLeft, editor),
            KeyBinding::new("right", MoveRight, editor),
            KeyBinding::new("home", MoveLineStart, editor),
            KeyBinding::new("end", MoveLineEnd, editor),
            KeyBinding::new("shift-end", SelectLineEnd, editor),
            KeyBinding::new("pageup", PageUp, editor),
            KeyBinding::new("pagedown", PageDown, editor),
            KeyBinding::new("backspace", DeleteLeft, editor),
            KeyBinding::new("delete", DeleteRight, editor),
            KeyBinding::new("cmd-z", Undo, editor),
            KeyBinding::new("cmd-f", Find, editor),
        ]);
    });
}

/// A window with an editor on the marked text, which has the focus.
pub fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    language: Option<LanguageId>,
) -> (Entity<Editor>, &'a mut VisualTestContext) {
    setup(cx);
    let (text, selections) = marked(text);
    let (editor, cx) = cx.add_window_view(move |window, cx| {
        let document = cx.new(|cx| Document::new(&text, language, cx));
        Editor::new(document, window, cx)
    });
    focus(&editor, cx);
    cx.run_until_parked();
    editor.update(cx, |editor, cx| editor.set_selections(selections, cx));
    cx.run_until_parked();
    frame(cx);
    (editor, cx)
}

pub fn focus(editor: &Entity<Editor>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.activate_window();
        let handle = editor.focus_handle(cx);
        window.focus(&handle, cx);
    });
}

pub fn set_options(
    editor: &Entity<Editor>,
    change: impl FnOnce(&mut EditorOptions),
    cx: &mut VisualTestContext,
) {
    editor.update(cx, |editor, cx| {
        let mut options = editor.options().clone();
        change(&mut options);
        editor.set_options(options, cx);
    });
    cx.run_until_parked();
    frame(cx);
}

/// Draws the window.
pub fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.render_frame(cx));
}

/// Presses keys, one after the other.
pub fn keys(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    frame(cx);
}

/// Types text, a character after the other.
pub fn typed(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    frame(cx);
}

/// Runs a command that has no key here.
pub fn run(command: impl Action, cx: &mut VisualTestContext) {
    cx.dispatch_action(command);
    frame(cx);
}

pub fn text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| editor.read(cx).document().read(cx).text().to_string())
}

/// Selects `range`: a caret where it is empty.
pub fn select(editor: &Entity<Editor>, range: Range<usize>, cx: &mut VisualTestContext) {
    let selection = SelectionSet::single(Selection::new(range.start, range.end));
    editor.update(cx, |editor, cx| editor.set_selections(selection, cx));
    frame(cx);
}

/// A point on the character at `offset`, in the window.
pub fn over(editor: &Entity<Editor>, offset: usize, cx: &mut VisualTestContext) -> Point<Pixels> {
    let slot = cx.update(|_, cx| editor.read(cx).position_for_offset(offset, cx));
    slot.expect("the text is on the screen") + point(px(1.), px(5.))
}

/// Clicks `count` times in a row, as a double or a triple click does.
pub fn click_with(
    at: Point<Pixels>,
    modifiers: Modifiers,
    count: usize,
    cx: &mut VisualTestContext,
) {
    for click_count in 1..=count {
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count,
            first_mouse: false,
        });
        cx.simulate_mouse_up(at, MouseButton::Left, modifiers);
    }
    frame(cx);
}

/// What the editor tells its host from here on.
pub fn events(
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<EditorEvent>>> {
    let events: Rc<RefCell<Vec<EditorEvent>>> = Rc::default();
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(editor, move |_, event: &EditorEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    events
}
