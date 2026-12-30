//! The rename box (F2, `editor.action.rename`): a small input under the
//! symbol, holding its name selected. ↵ asks the host to rename
//! ([`EditorEvent::RenameConfirmed`]); Escape, or focus leaving it, closes it.
//!
//! The editor only asks: F2 emits [`EditorEvent::RenameRequested`], and the
//! host (a language server) says what would be renamed with
//! [`Editor::show_rename`].

use std::ops::Range;

use glint_kit::input::Input;
use glint_text::RopeExt as _;
use gpui_kit::base::input::{Escape, InputEvent, InputState};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, Subscription, Window, div, px,
};

use super::{Editor, EditorEvent};

/// The open rename box.
pub(crate) struct RenameBox {
    /// The symbol's bytes in the text.
    range: Range<usize>,
    input: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl Editor {
    /// Opens the rename box under the symbol at `range`, holding `name`
    /// selected and focused.
    pub fn show_rename(
        &mut self,
        range: Range<usize>,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(name.to_string(), window, cx);
            state.select_all(window, cx);
            state.focus(window, cx);
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let new_name = input.read(cx).value().trim().to_string();
                    let Some(rename) = this.rename.as_ref() else {
                        return;
                    };
                    let offset = rename.range.start;
                    let unchanged =
                        this.document.read(cx).text().text_in(rename.range.clone()) == new_name;
                    this.close_rename(window, cx);
                    if !new_name.is_empty() && !unchanged {
                        cx.emit(EditorEvent::RenameConfirmed { offset, new_name });
                    }
                }
            },
        );
        let handle = input.read(cx).focus_handle(cx);
        let blur = cx.on_focus_out(&handle, window, |this, _, window, cx| {
            if this.rename.is_some() {
                this.rename = None;
                this.focus_handle.focus(window, cx);
                cx.notify();
            }
        });
        self.hide_completions(cx);
        self.rename = Some(RenameBox {
            range,
            input,
            _subscriptions: [events, blur],
        });
        cx.notify();
    }

    /// Closes the rename box, the keyboard back in the text.
    pub fn close_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rename.take().is_some() {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    /// Whether the rename box is open.
    pub fn rename_open(&self) -> bool {
        self.rename.is_some()
    }

    /// The name in the rename box (tests).
    pub fn rename_text(&self, cx: &gpui_kit::App) -> Option<String> {
        self.rename
            .as_ref()
            .map(|rename| rename.input.read(cx).value().to_string())
    }

    /// The box, under the symbol.
    pub(crate) fn render_rename(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rename = self.rename.as_ref()?;
        let origin = self.position_for_offset(rename.range.start, cx)?;
        let t = glint_theme::theme(cx).clone();
        let line_height = self.row_height();
        let input = rename.input.clone();
        let frame = div()
            .id("glint-rename")
            .occlude()
            .w(px(280.))
            // Room for the field's focus ring, which the kit draws outside the field.
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .bg(t.surface.elevated)
            .border_1()
            .border_color(t.border.subtle)
            .rounded(t.radius.lg)
            .shadow(t.shadow.popover.clone())
            .font_family(t.font.ui_family.clone())
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                this.close_rename(window, cx);
                cx.stop_propagation();
            }))
            .child(Input::new(&input).font_family(t.font.code_family.clone()))
            .child(
                div()
                    .px(px(6.))
                    .pb(px(2.))
                    .text_size(t.font.ui_size_xs)
                    .text_color(t.text.muted)
                    .child("Enter to rename, Escape to cancel"),
            );
        Some(
            gpui_kit::deferred(
                gpui_kit::anchored()
                    .position(gpui_kit::point(
                        origin.x - px(9.),
                        origin.y + line_height + px(2.),
                    ))
                    .snap_to_window_with_margin(px(8.))
                    .child(frame),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
