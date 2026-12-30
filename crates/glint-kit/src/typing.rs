//! Where a person types: what the text of `input`, `textarea` and `input-group` does, whatever
//! frame it is in.
//!
//! Ported from gpui-component 0.13.0 (`input/input.rs`), Apache-2.0, Copyright Longbridge: how a
//! frame hands its press, its paste and its menu to the text. The editing itself, the keys, the
//! undo and the input methods are gpui-base's. Changed for Glint: the look is shadcn's, and the menu is
//! the kit's own on every system, with the words the program gives it (`set_field_words`).

use std::rc::Rc;

use gpui_kit::base::input::{
    Copy, Cut, InputAccessibility, InputBaseState, InputContextMenuCapabilities, InputEditorStyle,
    InputModeKind, Paste, SelectAll,
};
use gpui_kit::base::{InputBase, LayoutDirection, POPUP_PRIORITY, RoleOverride, logical_anchor};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, Anchor, App, ClipboardItem, DefiniteLength, DismissEvent, Edges, EdgesRefinement,
    Entity, FocusHandle, Global, InteractiveElement as _, MouseButton, ParentElement as _, Pixels,
    Point, Role, SharedString, Styled as _, Subscription, TextAlign, WeakEntity, Window, anchored,
    deferred, div, px,
};

use crate::menu::{KEY_CONTEXT, PopupMenu, PopupMenuItem};
use crate::part::{Act, dressed};
use crate::tokens::{self, colors};

/// Between the menu and the edge of the window.
const WINDOW_MARGIN: Pixels = px(8.);

/// What a paste is shown to first. It says whether it took it.
pub(crate) type PasteHandler = Rc<dyn Fn(&ClipboardItem, &mut Window, &mut App) -> bool>;

/// A row of a field's own menu.
#[derive(Clone, Debug)]
pub struct FieldWord {
    /// What it says.
    pub label: SharedString,
    /// The key that does the same, as it is to be read.
    pub key: Option<SharedString>,
}

impl From<&'static str> for FieldWord {
    fn from(label: &'static str) -> Self {
        Self {
            label: label.into(),
            key: None,
        }
    }
}

/// What a field says by itself: the rows of its menu, and the name of the button that empties it.
#[derive(Clone, Debug)]
pub struct FieldWords {
    /// Takes the selected words out, into the clipboard.
    pub cut: FieldWord,
    /// Takes them into the clipboard.
    pub copy: FieldWord,
    /// Puts in what the clipboard has.
    pub paste: FieldWord,
    /// Selects everything.
    pub select_all: FieldWord,
    /// Empties the field.
    pub clear: SharedString,
}

impl Default for FieldWords {
    fn default() -> Self {
        Self {
            cut: "Cut".into(),
            copy: "Copy".into(),
            paste: "Paste".into(),
            select_all: "Select All".into(),
            clear: "Clear".into(),
        }
    }
}

struct SaidBy(fn(&App) -> FieldWords);

impl Global for SaidBy {}

/// Lets the application say a field's own words, in its language and with its keys. They are asked
/// for each time they are shown.
pub fn set_field_words(words: fn(&App) -> FieldWords, cx: &mut App) {
    cx.set_global(SaidBy(words));
}

pub(crate) fn field_words(cx: &App) -> FieldWords {
    cx.try_global::<SaidBy>()
        .map_or_else(FieldWords::default, |said| said.0(cx))
}

/// The menu of a field while it is open.
#[derive(Default)]
struct OpenMenu(Option<Opened>);

struct Opened {
    position: Point<Pixels>,
    menu: Entity<PopupMenu>,
    /// The keys come through these while it is open, and it goes when the field loses them.
    _heard: [Subscription; 2],
}

/// What every field can be told, whatever frame it has.
macro_rules! typing_methods {
    ($name:ty) => {
        impl $name {
            /// Nothing can be typed or picked in it now.
            pub fn disabled(mut self, disabled: bool) -> Self {
                self.typing.disabled = disabled;
                self
            }

            /// Its words can be selected and copied, and not changed.
            pub fn readonly(mut self, readonly: bool) -> Self {
                self.typing.readonly = readonly;
                self
            }

            /// What it says was refused (`aria-invalid`).
            pub fn invalid(mut self, invalid: bool) -> Self {
                self.typing.invalid = invalid;
                self
            }

            /// The name assistive technology reads, in place of the placeholder.
            pub fn accessibility_label(mut self, label: impl Into<gpui_kit::SharedString>) -> Self {
                self.typing.name = Some(label.into());
                self
            }

            /// Shown what is pasted before the field takes it. It says whether it took it itself:
            /// a picture, files.
            pub fn on_paste(
                mut self,
                handler: impl Fn(
                    &gpui_kit::ClipboardItem,
                    &mut gpui_kit::Window,
                    &mut gpui_kit::App,
                ) -> bool
                + 'static,
            ) -> Self {
                self.typing.on_paste = Some(std::rc::Rc::new(handler));
                self
            }
        }
    };
}
pub(crate) use typing_methods;

/// The text of a field, and what its frame has to know about it.
pub(crate) struct Typing<M: InputModeKind> {
    pub(crate) state: Entity<InputBaseState<M>>,
    pub(crate) disabled: bool,
    pub(crate) readonly: bool,
    pub(crate) invalid: bool,
    pub(crate) name: Option<SharedString>,
    pub(crate) on_paste: Option<PasteHandler>,
    /// What a press on the text does besides, before the text hears of it.
    pub(crate) on_press: Option<Act>,
    /// What the field is, where it is more than a place to type.
    pub(crate) role: Option<Role>,
}

impl<M: InputModeKind> Typing<M> {
    pub(crate) fn new(state: &Entity<InputBaseState<M>>) -> Self {
        Self {
            state: state.clone(),
            disabled: false,
            readonly: false,
            invalid: false,
            name: None,
            on_paste: None,
            on_press: None,
            role: None,
        }
    }

    /// Whether the keyboard is in it, or in the menu it opened.
    pub(crate) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        !self.disabled && self.state.read(cx).has_selection_focus(window, cx)
    }

    /// Whether there is something in it that may be taken out.
    pub(crate) fn can_be_cleared(&self, cx: &App) -> bool {
        !self.disabled && !self.readonly && self.state.read(cx).text().len() > 0
    }

    /// Gives the keyboard to the text.
    pub(crate) fn focuses(&self) -> Act {
        let state = self.state.clone();
        Rc::new(move |window, cx| {
            state.update(cx, |state, cx| {
                if !state.presentation().focus_handle().is_focused(window) {
                    state.focus(window, cx);
                }
            });
        })
    }

    /// An empty element for the text: [`Self::fill`] puts it in.
    pub(crate) fn base(&self) -> InputBase {
        InputBase::new(("input", self.state.entity_id()))
    }

    /// Puts the text into `base`. `paddings` are between the edge of a text of many lines and its
    /// words: they scroll with them, so they are the text's own.
    pub(crate) fn fill(
        self,
        base: InputBase,
        paddings: Edges<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> InputBase {
        let c = colors(cx).clone();
        let id = self.state.entity_id();
        let menu = window.use_keyed_state(("input-menu", id), cx, |_, _| OpenMenu::default());
        let style = InputEditorStyle {
            foreground: c.foreground,
            // `placeholder:text-muted-foreground`
            muted_foreground: c.muted_foreground,
            background: c.background,
            border: c.border,
            selection: tokens::selection(cx),
            caret: tokens::caret(cx),
            ..InputEditorStyle::default()
        };
        let align = if LayoutDirection::global(cx).is_rtl() {
            TextAlign::Right
        } else {
            TextAlign::Left
        };
        let (focused, disabled) = (self.is_focused(window, cx), self.disabled);
        let editable = self.state.update(cx, |state, cx| {
            state.set_disabled(self.disabled, cx);
            state.set_readonly(self.readonly, cx);
            state.set_editor_style(style);
            state.set_editor_paddings(paddings);
            state.set_text_align(align, cx);
            let shown = state.presentation();
            state.install_token_presentation(None, None, shown.is_masked());
            let role = self
                .role
                .unwrap_or(match (shown.is_multi_line(), shown.is_masked()) {
                    (true, _) => Role::MultilineTextInput,
                    (false, true) => Role::PasswordInput,
                    (false, false) => Role::TextInput,
                });
            let placeholder = Some(shown.placeholder().clone()).filter(|it| !it.is_empty());
            state.set_accessibility(
                InputAccessibility::new(Some(role))
                    .with_label(self.name.clone().or_else(|| placeholder.clone()))
                    .with_placeholder(placeholder)
                    .with_value_exposed(!shown.is_masked()),
            );
            let field = shown.focus_handle().clone();
            let menu = menu.downgrade();
            state.on_context_menu(Rc::new(move |_, may, position, window, cx| {
                open_menu(&menu, &field, may, position, window, cx);
            }));
            shown.is_editable()
        });
        let opened = menu.read(cx).0.as_ref();
        let opened = opened.map(|open| (open.position, open.menu.clone()));
        let press = self.focuses();
        // `placeholder:text-muted-foreground disabled:cursor-not-allowed`
        dressed(base, |base| {
            if disabled {
                base.cursor_not_allowed()
            } else {
                base.cursor_text()
            }
        })
        .semantic_owner(id)
        // The text says itself what it is.
        .role(RoleOverride::Presentational)
        .focused(focused)
        .disabled(disabled)
        .when(!disabled, |base| {
            base.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // The text takes a press on itself; this is one beside it. What is in the frame
                // with it, a button, says that the press was its own.
                if !window.default_prevented() {
                    press(window, cx);
                    window.prevent_default();
                }
            })
        })
        // The text opens its menu at the release; what it is in has a menu of its own, which would
        // open at the press.
        .when(!disabled, |base| {
            base.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        })
        .when(disabled, |base| {
            base.capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
        })
        .when_some(self.on_press.filter(|_| !disabled), |base, acts| {
            base.capture_any_mouse_down(move |press, window, cx| {
                if press.button == MouseButton::Left {
                    acts(window, cx);
                }
            })
        })
        .when_some(self.on_paste.filter(|_| editable), |base, handler| {
            base.capture_action(move |_: &Paste, window, cx| {
                let taken = cx
                    .read_from_clipboard()
                    .is_some_and(|clipboard| handler(&clipboard, window, cx));
                if taken {
                    cx.stop_propagation();
                }
            })
        })
        .child(self.state)
        // The keyboard is in a menu, as far as Escape and the panels around can tell.
        .when(opened.is_some(), |base| base.key_context(KEY_CONTEXT))
        .children(opened.map(|(position, menu)| {
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(WINDOW_MARGIN)
                    .anchor(logical_anchor(Anchor::TopLeft, LayoutDirection::global(cx)))
                    // A press on it leaves the keyboard with the text.
                    .child(
                        div()
                            .capture_any_mouse_down(|_, window, _| window.prevent_default())
                            .child(menu),
                    ),
            )
            .with_priority(POPUP_PRIORITY)
        }))
    }
}

/// Opens a field's own menu. The text keeps the keyboard, as under a menu of the system: a field
/// that is done when it loses it, a file's new name, is not done yet. The menu hears the keys
/// before the text does.
fn open_menu(
    slot: &WeakEntity<OpenMenu>,
    field: &FocusHandle,
    may: InputContextMenuCapabilities,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let words = field_words(cx);
    let editable = !may.is_disabled() && !may.is_readonly();
    let row = |word: FieldWord, can: bool, action: Box<dyn Action>| {
        let field = field.clone();
        let item = PopupMenuItem::new(word.label)
            .disabled(!can)
            .on_click(move |_, window, cx| field.dispatch_action(&*action, window, cx));
        match word.key {
            Some(key) => item.shortcut(key),
            None => item,
        }
    };
    let menu = PopupMenu::build_at_pointer(window, cx, |menu, _, _| {
        menu.returns_focus_to(field.clone())
            .item(row(words.cut, editable && may.is_copyable(), Box::new(Cut)))
            .item(row(words.copy, may.is_copyable(), Box::new(Copy)))
            // Not asked first whether the clipboard has something: an empty one pastes nothing.
            .item(row(words.paste, editable, Box::new(Paste)))
            .separator()
            .item(row(words.select_all, true, Box::new(SelectAll)))
    });
    let closed = slot.clone();
    window
        .subscribe(&menu, cx, move |menu, _: &DismissEvent, _, cx| {
            closed
                .update(cx, |open, cx| {
                    // Another right click may have opened the next one already.
                    if open.0.as_ref().is_some_and(|shown| shown.menu == menu) {
                        open.0 = None;
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    let (of, menus) = (window.window_handle(), menu.downgrade());
    let keys = cx.intercept_keystrokes(move |event, window, cx| {
        if window.window_handle() != of {
            return;
        }
        let taken = menus.update(cx, |menu, cx| {
            menu.pressed_elsewhere(&event.keystroke, window, cx)
        });
        if taken.unwrap_or(false) {
            cx.stop_propagation();
        }
    });
    let left = slot.clone();
    let left = window.on_focus_out(field, cx, move |_, _, cx| {
        left.update(cx, |open, cx| {
            open.0 = None;
            cx.notify();
        })
        .ok();
    });
    slot.update(cx, |open, cx| {
        open.0 = Some(Opened {
            position,
            menu,
            _heard: [keys, left],
        });
        cx.notify();
    })
    .ok();
    window.refresh();
}

/// The room a caller gave around the words, or `rest` where it gave none.
pub(crate) fn pads(
    own: &EdgesRefinement<DefiniteLength>,
    rest: Edges<Pixels>,
    window: &Window,
) -> Edges<Pixels> {
    let of = |own: Option<DefiniteLength>, rest: Pixels| match own {
        Some(DefiniteLength::Absolute(own)) => own.to_pixels(window.rem_size()),
        _ => rest,
    };
    Edges {
        top: of(own.top, rest.top),
        right: of(own.right, rest.right),
        bottom: of(own.bottom, rest.bottom),
        left: of(own.left, rest.left),
    }
}
