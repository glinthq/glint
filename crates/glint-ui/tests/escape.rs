//! Esc closes the topmost registered layer before any key binding sees it
//! (glint_ui::escape): even when the focused element binds Esc itself and stops it,
//! newest layer first, and not while a menu or picker that handles Esc has the
//! keyboard.

extern crate gpui_kit as gpui;

use glint_ui::escape::{focus_is_in_popup, register};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyBinding, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window,
    actions, div,
};

actions!(escape_test, [EditorCancel]);

/// A window with an "editor" that binds Esc and never lets it go, like Glint's
/// editor, and two layers of its own that do not hold the keyboard.
struct Host {
    editor: FocusHandle,
    menu: FocusHandle,
    /// How often the editor's own Esc ran.
    editor_escapes: usize,
    /// The older layer is open.
    lower: bool,
    /// The newer layer is open.
    upper: bool,
    /// A layer that holds the keyboard and handles Esc itself is shown.
    own_menu: bool,
}

impl Host {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            editor: cx.focus_handle(),
            menu: cx.focus_handle(),
            editor_escapes: 0,
            lower: false,
            upper: false,
            own_menu: false,
        }
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = div()
            .key_context("Editor")
            .track_focus(&self.editor)
            .on_action(cx.listener(|this, _: &EditorCancel, _, _| this.editor_escapes += 1))
            .size_full();
        let menu = || div().key_context("PopupMenu").track_focus(&self.menu);
        div()
            .size_full()
            .child(editor)
            .when(self.own_menu, |this| this.child(menu().size_full()))
    }
}

/// A window with the keyboard in its editor. Its layers are registered oldest first.
fn open(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    let (host, cx) = cx.add_window_view(|window, cx| {
        let host = Host::new(cx);
        window.focus(&host.editor, cx);
        register(cx.weak_entity(), window, cx, |this: &mut Host, _, cx| {
            cx.notify();
            std::mem::take(&mut this.lower)
        });
        register(cx.weak_entity(), window, cx, |this: &mut Host, _, cx| {
            cx.notify();
            std::mem::take(&mut this.upper)
        });
        host
    });
    cx.run_until_parked();
    (host, cx)
}

#[gpui_kit::test]
fn esc_closes_the_newest_layer_and_leaves_a_menu_its_own(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys([KeyBinding::new("escape", EditorCancel, Some("Editor"))]);
    });
    let mut app = cx.clone();
    let (host, cx) = open(cx);
    // Newer than this window's layers: those of another window, and one that is gone.
    let (elsewhere, _) = open(&mut app);
    cx.update(|window, cx| {
        elsewhere.update(cx, |host, _| host.upper = true);
        let gone = cx.new(Host::new);
        register(gone.downgrade(), window, cx, |_: &mut Host, _, _| true);
    });
    let show = |change: fn(&mut Host), cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            host.update(cx, |host, cx| {
                change(host);
                cx.notify();
            })
        });
        cx.run_until_parked();
    };
    let state = |cx: &mut VisualTestContext| {
        let host = host.read_with(cx, |host, _| (host.lower, host.upper, host.editor_escapes));
        cx.run_until_parked();
        host
    };

    show(|host| (host.lower, host.upper) = (true, true), cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx), (true, false, 0), "the newer layer closes first");
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx), (false, false, 0), "then the older one");
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx), (false, false, 1), "then Esc is the editor's");
    assert!(elsewhere.read_with(cx, |host, _| host.upper));

    show(|host| host.upper = true, cx);
    cx.simulate_keystrokes("shift-escape");
    assert_eq!(state(cx), (false, true, 1), "another key closes nothing");

    // An island that turns to whatever holds the keyboard must not turn to a menu opened from one
    // of its tabs (the title used to switch folders while a model picker was open).
    assert!(!cx.update(|window, _| focus_is_in_popup(window)));
    show(|host| host.own_menu = true, cx);
    cx.update(|window, cx| {
        let menu = host.read(cx).menu.clone();
        window.focus(&menu, cx);
    });
    cx.run_until_parked();
    assert!(cx.update(|window, _| focus_is_in_popup(window)));
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx), (false, true, 1), "Esc is left to the menu");
}

/// A dialog with a select in it.
struct Asks {
    shown: bool,
}

impl Render for Asks {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p_4().child(
            div().debug_selector(|| "asks".into()).w_40().child(
                glint_kit::select::Select::new("asks")
                    .options(["One", "Two"].map(glint_kit::select::SelectOption::new)),
            ),
        )
    }
}

/// A list opened in a dialog closes by itself: what was typed in the dialog stays.
#[gpui_kit::test]
fn a_select_in_a_dialog_closes_before_the_dialog(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let (dialog, cx) = cx.add_window_view(|window, cx| {
        glint_ui::escape::register(cx.weak_entity(), window, cx, |this: &mut Asks, _, _| {
            std::mem::take(&mut this.shown)
        });
        Asks { shown: true }
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("asks").expect("the select").center();
    cx.simulate_click(button, gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("select-content").is_some(),
        "the list opens"
    );

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("select-content").is_none(),
        "the list closes"
    );
    assert!(cx.update(|_, cx| dialog.read(cx).shown), "the dialog stays");
    cx.simulate_keystrokes("escape");
    assert!(!cx.update(|_, cx| dialog.read(cx).shown), "then the dialog");
}
