//! The confirmation for destructive steps (delete, discard, replace all), styled as a
//! shadcn AlertDialog: the whole window dims under the scrim and a centered card
//! asks one question, with Cancel and a destructive confirm button, and optionally a
//! "Don't ask again" box. A card in the corner of a panel was easy to miss.
//!
//! The owning tool answers it by keys: while the dialog shows, the keyboard is in the card,
//! which is in the tool, so the tool's own actions get ↵ and esc ([`keyboard_while_asking`]).

use glint_kit::button::Button;
use std::rc::Rc;

use glint_kit::checkbox::Checkbox;
use glint_ui::DialogCard;
use gpui_kit::{
    App, ClickEvent, FocusHandle, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Window, prelude::FluentBuilder as _, px,
};

/// Puts the keyboard into the tool's question while it shows, so ↵ and esc answer it even
/// when a row button (mouse) asked and focus was elsewhere, and Tab goes between its buttons.
/// Once the question is answered, the tool at `focus` has the keyboard again. Call from the
/// tool's render, and give what it returns to [`ConfirmDialog::new`]; the focus moves after the
/// frame, not during it.
pub fn keyboard_while_asking(
    asking: bool,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    let state = window.use_keyed_state("glint-confirm-keyboard", cx, |_, cx| {
        (cx.focus_handle(), false)
    });
    let (question, asked) = state.read(cx).clone();
    if asking != asked {
        state.update(cx, |state, _| state.1 = asking);
    }
    let next = match asking {
        true => (!question.contains_focused(window, cx)).then_some(&question),
        // Whatever took the keyboard from the answered question keeps it.
        false => (asked && focus.contains_focused(window, cx)).then_some(focus),
    };
    if let Some(next) = next.cloned() {
        window.defer(cx, move |window, cx| window.focus(&next, cx));
    }
    question
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type ToggleHandler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

/// Width of the card: a dialog's width is Glint's own, and a file's path fits in it.
const WIDTH: f32 = 440.;

/// A modal confirmation. Build it in the tool's render while a question is pending.
///
/// shadcn: `AlertDialog`, by a [`DialogCard`] that asks: no ×, as there. Not the kit's
/// `AlertDialog` itself: that keeps the keyboard, and this question belongs to the tool that
/// asks it (its keys answer it, its setting takes "Don't ask again").
#[derive(IntoElement)]
pub struct ConfirmDialog {
    keyboard: FocusHandle,
    title: SharedString,
    detail: Option<SharedString>,
    confirm_label: SharedString,
    cancel_label: SharedString,
    dont_ask: Option<(bool, ToggleHandler)>,
    on_confirm: Option<ClickHandler>,
    on_cancel: Option<ClickHandler>,
}

impl ConfirmDialog {
    /// A question with the label of its confirm button, and with `keyboard` from
    /// [`keyboard_while_asking`].
    pub fn new(
        keyboard: &FocusHandle,
        title: impl Into<SharedString>,
        confirm: impl Into<SharedString>,
    ) -> Self {
        Self {
            keyboard: keyboard.clone(),
            title: title.into(),
            detail: None,
            confirm_label: confirm.into(),
            cancel_label: "Cancel".into(),
            dont_ask: None,
            on_confirm: None,
            on_cancel: None,
        }
    }

    /// The label of the button that dismisses the question ("Cancel" unless set): beside a
    /// confirm button that itself says "Cancel Run", "Keep Running" reads one way only.
    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel_label = label.into();
        self
    }

    /// One or two sentences under the title.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// A "Don't ask again" box at the bottom left; `on_toggle` gets the new value.
    pub fn dont_ask_again(
        mut self,
        checked: bool,
        on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.dont_ask = Some((checked, Rc::new(on_toggle)));
        self
    }

    /// What the confirm button does.
    pub fn on_confirm(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_confirm = Some(Rc::new(handler));
        self
    }

    /// What Cancel does.
    pub fn on_cancel(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ConfirmDialog {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let confirm = Button::new("glint-confirm-ok")
            .label(self.confirm_label)
            .danger()
            .when_some(self.on_confirm, |b, handler| {
                b.on_click(move |event, window, cx| handler(event, window, cx))
            });
        let cancel = Button::new("glint-confirm-cancel")
            .outline()
            .label(self.cancel_label)
            .when_some(self.on_cancel, |b, handler| {
                b.on_click(move |event, window, cx| handler(event, window, cx))
            });
        let dont_ask = self.dont_ask.map(|(checked, handler)| {
            Checkbox::new("glint-confirm-dont-ask")
                .label("Don't ask again")
                .checked(checked)
                .on_change(move |value, window, cx| handler(value, window, cx))
        });
        DialogCard::new("glint-confirm", px(WIDTH))
            .asks()
            .keyboard(&self.keyboard)
            .title(self.title)
            .when_some(self.detail, |this, detail| this.description(detail))
            // Its own row: beside the buttons the label would wrap in narrow windows.
            .children(dont_ask)
            .button(cancel)
            .button(confirm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        Context, Render, ScrollDelta, ScrollEvent, Styled as _, TestAppContext, TouchPhase,
        UniformListScrollHandle, VisualTestContext, div, point, uniform_list,
    };

    /// A tool body as Files, Search and Git lay it out, with its question open.
    struct ListWithQuestion(UniformListScrollHandle, FocusHandle);

    impl Render for ListWithQuestion {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let list = uniform_list("rows", 100, |range, _, _| {
                range
                    .map(|ix| div().h(px(20.)).child(format!("row {ix}")))
                    .collect::<Vec<_>>()
            })
            .track_scroll(&self.0)
            .size_full();
            let t = glint_theme::theme(cx).clone();
            let question = ConfirmDialog::new(&self.1, "Delete 'a.rs'?", "Delete");
            crate::ui::tool_root(&t)
                .size_full()
                .child(div().flex_1().min_h_0().child(list))
                .child(question.detail("Gone for good."))
        }
    }

    fn wheel(cx: &mut VisualTestContext, x: f32, y: f32) {
        cx.simulate_event(ScrollEvent {
            position: point(px(x), px(y)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-100.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    /// The scrim covers the window: a wheel over the card or around it never
    /// scrolls the list behind the question.
    #[gpui_kit::test]
    fn the_question_keeps_the_wheel_from_the_list_behind_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            glint_theme::init(cx);
            glint_ui::init(cx);
        });
        let handle = UniformListScrollHandle::new();
        let (_, cx) = cx.add_window_view({
            let handle = handle.clone();
            move |_, cx| ListWithQuestion(handle, cx.focus_handle())
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let size = cx.update(|window, _| window.viewport_size());
        let (w, h) = (f32::from(size.width), f32::from(size.height));
        let offset = || handle.0.borrow().base_handle.offset().y;
        wheel(cx, w / 2., h / 2.); // the card
        wheel(cx, 10., 10.); // the scrim, over the list
        assert_eq!(offset(), px(0.), "the list behind the question stays put");
    }
}
