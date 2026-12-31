//! The card of every modal dialog: a scrim over the whole window, and in its middle a
//! card with a title, a body and a footer with the buttons.
//!
//! ```ignore
//! use glint_ui::DialogCard;
//! DialogCard::new("rename-tab", px(440.))
//!     .title("Rename Tab")
//!     .description("The new name shows in the tab and in the list.")
//!     .child(Input::new(&self.name))
//!     .button(Button::new("rename-tab-cancel").outline().label("Cancel").on_click(cancel))
//!     .button(Button::new("rename-tab-ok").primary().label("Rename"))
//!     .on_close(cancel)
//! ```
//!
//! The view that asks owns the card: it draws it, keeps its keyboard, and closes it on Esc
//! (docs/DESIGN.md, "Esc closes every layer"). Keys, focus and drops go on the card
//! itself, which is an [`InteractiveElement`]. Tab and ⇧Tab go round inside the card.

use glint_kit::alert_dialog::{
    AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
};
use glint_kit::dialog::{
    DIALOG_PAD, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogOverlay,
    DialogTitle,
};
use glint_kit::scroll_area::ScrollArea;
use glint_l10n::tr;

use crate::{IconName, icon};
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, InteractiveElement, Interactivity,
    IntoElement, MouseButton, ParentElement, Pixels, Rems, RenderOnce, SharedString, Styled as _,
    Window, anchored, deferred, div, point, px,
};

/// What stays clear between the card and the window's edges, on every side.
const MARGIN: Pixels = px(16.);

/// Between the rows of the body.
const ROW_GAP: Pixels = px(12.);

/// What the title leaves to the × at the end of its line.
const CROSS: Pixels = px(24.);

/// The title's line, whatever stands at its end: a switch is taller.
const TITLE_LINE: Rems = Rems(1.);

/// How far the middle of the × is above the middle of the title's line.
const ABOVE_TITLE: Pixels = px(2.);

/// Room for a field's focus ring, which is painted outside its border: the scrolled body
/// clips what leaves it.
const RING: Pixels = px(3.);

/// A modal dialog: the scrim, which takes every click and wheel, and the card. Its children
/// are the rows of the body. In a low window the body scrolls, and the title and the
/// buttons stay in sight.
///
/// shadcn: the parts of `Dialog`, and of `AlertDialog` for a question ([`Self::asks`]). Not the
/// kit's `Dialog` itself: that keeps the keyboard and closes by its own rules, while each of
/// Glint's dialogs belongs to the view that asks (its keys answer it, a refused form keeps its
/// fields).
#[derive(IntoElement)]
pub struct DialogCard {
    id: SharedString,
    base: DialogContent,
    asks: bool,
    has_cross: bool,
    width: Pixels,
    title: Option<SharedString>,
    title_icon: Option<IconName>,
    title_end: Option<AnyElement>,
    description: Option<SharedString>,
    body: Vec<AnyElement>,
    notice: Option<AnyElement>,
    footer_start: Option<AnyElement>,
    buttons: Vec<AnyElement>,
    keyboard: Option<FocusHandle>,
}

impl DialogCard {
    /// A dialog `width` wide (narrower in a narrow window). Tests find the card by `id`, and
    /// its parts by `<id>-header`, `<id>-body` and `<id>-footer`.
    pub fn new(id: impl Into<SharedString>, width: Pixels) -> Self {
        let id = id.into();
        let selector = id.to_string();
        Self {
            base: DialogContent::new()
                .show_close_button(false)
                .debug_selector(move || selector),
            asks: false,
            has_cross: false,
            id,
            width,
            title: None,
            title_icon: None,
            title_end: None,
            description: None,
            body: Vec::new(),
            notice: None,
            footer_start: None,
            buttons: Vec::new(),
            keyboard: None,
        }
    }

    /// What has the keyboard while nothing in the card has it, for a view that gives the
    /// keyboard to the card as a whole.
    pub fn keyboard(mut self, handle: &FocusHandle) -> Self {
        self.keyboard = Some(handle.clone());
        self
    }

    /// Puts a × in the corner, which does what Cancel does. A question that has to be answered
    /// ([`Self::asks`]) has none.
    pub fn on_close(
        mut self,
        cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.show_close_button(true).on_close(cancel);
        self.has_cross = true;
        self
    }

    /// It is a question to answer yes or no: laid out as an `AlertDialog`.
    pub fn asks(mut self) -> Self {
        self.asks = true;
        self
    }

    /// The title.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// The icon of the thing named by the title, before it. What is under the title stays in line with
    /// its words.
    pub fn title_icon(mut self, glyph: IconName) -> Self {
        self.title_icon = Some(glyph);
        self
    }

    /// What stands at the end of the title's line, before the ×: how the thing named by the title
    /// is doing.
    pub fn title_end(mut self, element: impl IntoElement) -> Self {
        self.title_end = Some(element.into_any_element());
        self
    }

    /// A sentence or two under the title.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// What must be seen wherever the body is scrolled to, over the buttons: why the form
    /// was refused.
    pub fn notice(mut self, notice: impl IntoElement) -> Self {
        self.notice = Some(notice.into_any_element());
        self
    }

    /// What stands at the footer's start, across from the buttons: a hint, a path.
    pub fn footer_start(mut self, element: impl IntoElement) -> Self {
        self.footer_start = Some(element.into_any_element());
        self
    }

    /// Adds a button to the footer, after the ones already there. The last one is the
    /// dialog's own action.
    pub fn button(mut self, button: impl IntoElement) -> Self {
        self.buttons.push(button.into_any_element());
        self
    }
}

impl InteractiveElement for DialogCard {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl ParentElement for DialogCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.body.extend(elements);
    }
}

impl RenderOnce for DialogCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let viewport = window.viewport_size();
        let keyboard = self.keyboard.unwrap_or_else(|| {
            let key = ElementId::Name(format!("{}-keyboard", self.id).into());
            let own = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle());
            own.read(cx).clone()
        });
        let part = |name: &str| format!("{}-{name}", self.id);
        let cross = if self.has_cross { CROSS } else { px(0.) };
        let header = (self.title.is_some() || self.description.is_some()).then(|| {
            let name = part("header");
            if self.asks {
                AlertDialogHeader::new()
                    .debug_selector(move || name)
                    .flex_none()
                    .children(self.title.map(|title| AlertDialogTitle::new().child(title)))
                    .children(
                        self.description
                            .map(|description| AlertDialogDescription::new().child(description)),
                    )
                    .into_any_element()
            } else {
                let words = DialogHeader::new()
                    .debug_selector(move || name)
                    .flex_none()
                    .children(self.title.map(|words| {
                        let title = DialogTitle::new().pr(cross);
                        match self.title_end {
                            None => title.child(words),
                            Some(end) => title.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(ROW_GAP)
                                    .h(TITLE_LINE)
                                    .child(div().min_w_0().child(words))
                                    .child(
                                        div().flex_none().relative().top(-ABOVE_TITLE).child(end),
                                    ),
                            ),
                        }
                    }))
                    .children(
                        self.description
                            .map(|description| DialogDescription::new().child(description)),
                    );
                match self.title_icon {
                    None => words.into_any_element(),
                    Some(glyph) => {
                        let color = glint_theme::theme(cx).text.secondary;
                        div()
                            .flex_none()
                            .flex()
                            .gap(ROW_GAP)
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .h(TITLE_LINE)
                                    .child(icon(glyph, px(16.), color)),
                            )
                            .child(words.flex_1().min_w_0())
                            .into_any_element()
                    }
                }
            }
        });
        let body = (!self.body.is_empty()).then(|| {
            // As tall as its rows, and no taller than what the header and the footer leave.
            // The padding and the negative margin give a focus ring its room, and put the
            // scrollbar at the card's edge.
            let name = part("body");
            div()
                .debug_selector(move || name)
                .flex()
                .flex_col()
                .min_h_0()
                .my(-RING)
                .mx(-DIALOG_PAD)
                .child(
                    ScrollArea::new(SharedString::from(part("scroll"))).child(
                        div()
                            .flex()
                            .flex_col()
                            .py(RING)
                            .px(DIALOG_PAD)
                            .gap(ROW_GAP)
                            .children(self.body),
                    ),
                )
        });
        let footer = (!self.buttons.is_empty() || self.footer_start.is_some()).then(|| {
            let name = part("footer");
            let start = self
                .footer_start
                .map(|start| div().flex_grow(1.).min_w_0().child(start));
            if self.asks {
                AlertDialogFooter::new()
                    .debug_selector(move || name)
                    .children(start)
                    .children(self.buttons)
                    .into_any_element()
            } else {
                DialogFooter::new()
                    .debug_selector(move || name)
                    .children(start)
                    .children(self.buttons)
                    .into_any_element()
            }
        });
        let card = self
            .base
            .close_label(tr!(crate::locale(cx), "Close"))
            .w(self.width)
            .max_w(viewport.width - MARGIN * 2.)
            .max_h(viewport.height - MARGIN * 2.)
            .font_family(glint_kit::tokens::font(cx))
            .whitespace_normal()
            .children(header)
            .children(body)
            .children(self.notice.map(|notice| div().flex_none().child(notice)))
            .children(footer);
        // Over everything, the size of the window: nothing behind the dialog reacts until it
        // is answered. A click beside the card does not dismiss it; Esc, Cancel and × do.
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id(ElementId::Name(format!("{}-scrim", self.id).into()))
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(DialogOverlay::new())
                    // Tab does not leave the card for the window under it.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(card)
                            .focus_trap(ElementId::Name(part("trap").into()), &keyboard),
                    ),
            ),
        )
        .with_priority(2)
    }
}
