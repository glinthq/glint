//! `label`: the name of a control.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    RenderOnce, Styled as _, Window, div,
};

use crate::part::{dressed, part};
use crate::tokens::{TEXT_SM, rem};

/// The name of a control, beside it or over it.
///
/// shadcn: `Label`.
#[derive(IntoElement)]
pub struct Label {
    base: Div,
    disabled: bool,
}
part!(Label);

impl Label {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            disabled: false,
        }
    }

    /// Its control cannot be used now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The control it names (`htmlFor`): pressing the words gives it the keyboard.
    pub fn names(mut self, control: &FocusHandle) -> Self {
        let control = control.clone();
        self.base = self
            .base
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.prevent_default();
                control.focus(window, cx);
            });
        self
    }
}

impl RenderOnce for Label {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex items-center gap-2 text-sm leading-none font-medium select-none
        // group-data-[disabled=true]:opacity-50`
        dressed(self.base, |base| {
            base.flex()
                .items_center()
                .gap(rem(0.5))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.0)
                .font_weight(FontWeight::MEDIUM)
                .when(self.disabled, |base| base.opacity(0.5))
        })
    }
}
