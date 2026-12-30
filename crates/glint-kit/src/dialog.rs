//! `dialog`: a question or a form over the darkened window.
//!
//! ```ignore
//! Dialog::new(cx).handle(self.dialog.clone()).content(
//!     DialogContent::new()
//!         .child(
//!             DialogHeader::new()
//!                 .child(DialogTitle::new().child("Rename Tab"))
//!                 .child(DialogDescription::new().child("The name shows in the tab.")),
//!         )
//!         .child(field)
//!         .child(DialogFooter::new().child(Button::new("ok").child("Rename"))),
//! )
//! ```
//!
//! [`Dialog`] keeps the keyboard inside, closes on Esc, on a press beside it and on its ×: that
//! is gpui-base's. An application that places its dialogs itself takes [`DialogOverlay`] and
//! [`DialogContent`] alone.

use gpui_kit::base::{Dialog as BaseDialog, DialogClose as BaseClose};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Styled, Window, div, relative,
};
use smallvec::SmallVec;

pub use gpui_kit::base::{DialogChangeReason, DialogHandle};

use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::part::{From, comes_in, dressed, part};
use crate::tokens::{self, Elevation, TEXT_BASE, TEXT_SM, colors, elevation, rem};

/// What is around the parts of a dialog, and between them (`p-4 gap-4`).
pub const DIALOG_PAD: gpui_kit::Pixels = rem(1.);

type Pressed = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A dialog over the window while it is open.
///
/// shadcn: `Dialog`.
#[derive(IntoElement)]
pub struct Dialog {
    base: BaseDialog,
    content: Option<DialogContent>,
}

impl Dialog {
    /// A closed one, until its handle or [`Self::open`] says otherwise.
    pub fn new(cx: &mut App) -> Self {
        Self {
            base: BaseDialog::new(cx),
            content: None,
        }
    }

    /// Whether it is open, for a caller that keeps it.
    pub fn open(mut self, open: bool) -> Self {
        self.base = self.base.open(open);
        self
    }

    /// What opens and closes it from elsewhere.
    pub fn handle(mut self, handle: DialogHandle) -> Self {
        self.base = self.base.handle(handle);
        self
    }

    /// Told as it opens or closes, and why.
    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, DialogChangeReason, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_open_change(handler);
        self
    }

    /// The name assistive technology reads: its title.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// What it shows.
    pub fn content(mut self, content: DialogContent) -> Self {
        self.content = Some(content);
        self
    }
}

impl RenderOnce for Dialog {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base
            .backdrop(DialogOverlay::new())
            .when_some(self.content, |dialog, content| dialog.popup(content))
    }
}

/// Opens a dialog from the element inside.
///
/// shadcn: `DialogTrigger`.
pub type DialogTrigger = gpui_kit::base::DialogTrigger;

/// Closes the dialog it is in, as Esc does.
///
/// shadcn: `DialogClose`.
pub type DialogClose = BaseClose;

/// The darkened window behind a dialog.
///
/// shadcn: `DialogOverlay`.
#[derive(IntoElement)]
pub struct DialogOverlay {
    base: Div,
}
part!(DialogOverlay);

impl DialogOverlay {
    /// One as large as what it is in.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DialogOverlay {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `fixed inset-0 bg-black/10 duration-100 animate-in fade-in-0`
        let overlay = dressed(self.base, |base| {
            base.absolute().inset_0().bg(tokens::scrim(cx))
        });
        comes_in(
            overlay,
            "dialog-overlay-enter",
            || From::Nowhere,
            Vec::new(),
            tokens::ENTER,
            cx,
        )
    }
}

/// The surface of a dialog. With nothing said about it, it has a × that closes the [`Dialog`]
/// it is in.
///
/// shadcn: `DialogContent`.
#[derive(IntoElement)]
pub struct DialogContent {
    base: Div,
    children: SmallVec<[AnyElement; 4]>,
    cross: bool,
    on_cross: Option<Pressed>,
    cross_label: SharedString,
}
part!(DialogContent, children);

impl DialogContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
            cross: true,
            on_cross: None,
            cross_label: "Close".into(),
        }
    }

    /// Whether it has a × (`showCloseButton`).
    pub fn show_close_button(mut self, show: bool) -> Self {
        self.cross = show;
        self
    }

    /// What its × does, for content outside of a [`Dialog`].
    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_cross = Some(Box::new(handler));
        self
    }

    /// What assistive technology calls the ×: "Close", unless said in another language.
    pub fn close_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cross_label = label.into();
        self
    }
}

impl RenderOnce for DialogContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `<Button variant="ghost" size="icon-sm" className="absolute top-2 right-2">`
        let label = self.cross_label;
        let cross = |button: Button| {
            button
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::IconSm)
                .icon(gpui_kit::assets::IconName::X)
                .accessibility_label(label)
                .debug_selector(|| "dialog-close".into())
        };
        let place = |div: Div| div.absolute().top(rem(0.5)).right(rem(0.5));
        let cross = self.cross.then(|| match self.on_cross {
            Some(handler) => place(div())
                .child(cross(Button::new("dialog-close")).on_click(handler))
                .into_any_element(),
            None => place(div())
                .child(BaseClose::new().trigger(|button| cross(Button::on(button))))
                .into_any_element(),
        });
        // `grid w-full gap-4 rounded-xl bg-popover p-4 text-sm text-popover-foreground ring-1
        // ring-foreground/10 duration-100 sm:max-w-sm`
        let content = surface(self.base, cx)
            .children(self.children)
            .children(cross);
        let shadow = elevation(Elevation::Ring, cx);
        comes_in(
            content,
            "dialog-enter",
            || From::Nowhere,
            shadow,
            tokens::ENTER,
            cx,
        )
    }
}

/// The surface that `dialog` and `alert-dialog` share.
pub(crate) fn surface(base: Div, cx: &App) -> Div {
    let (size, line) = TEXT_SM;
    dressed(base, |base| {
        base.relative()
            .flex()
            .flex_col()
            .w_full()
            .max_w(rem(24.))
            .gap(DIALOG_PAD)
            .p(DIALOG_PAD)
            .rounded(tokens::rounded_xl(cx))
            .bg(colors(cx).popover)
            .shadow(elevation(Elevation::Ring, cx))
            .text_color(colors(cx).popover_foreground)
            .text_size(size)
            .line_height(line)
            .occlude()
    })
}

/// The strip at the bottom that `dialog` and `alert-dialog` share.
pub(crate) fn strip(base: Div, cx: &App) -> Div {
    let corner = tokens::rounded_xl(cx);
    // `-mx-4 -mb-4 flex gap-2 rounded-b-xl border-t bg-muted/50 p-4 sm:flex-row sm:justify-end`
    dressed(base, |base| {
        base.flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(rem(0.5))
            .mx(-DIALOG_PAD)
            .mb(-DIALOG_PAD)
            .p(DIALOG_PAD)
            .rounded_bl(corner)
            .rounded_br(corner)
            .border_t_1()
            .border_color(colors(cx).border)
            .bg(colors(cx).muted.opacity(0.5))
    })
}

/// The title and the description.
///
/// shadcn: `DialogHeader`.
#[derive(IntoElement)]
pub struct DialogHeader {
    base: Div,
}
part!(DialogHeader);

impl DialogHeader {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DialogHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex flex-col gap-2`
        dressed(self.base, |base| base.flex().flex_col().gap(rem(0.5)))
    }
}

/// The buttons, on a strip along the bottom.
///
/// shadcn: `DialogFooter`.
#[derive(IntoElement)]
pub struct DialogFooter {
    base: Div,
}
part!(DialogFooter);

impl DialogFooter {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DialogFooter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        strip(self.base, cx)
    }
}

/// What it asks, or what it is.
///
/// shadcn: `DialogTitle`.
#[derive(IntoElement)]
pub struct DialogTitle {
    base: Div,
}
part!(DialogTitle);

impl DialogTitle {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DialogTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `text-base leading-none font-medium`
        dressed(self.base, |base| {
            base.text_size(TEXT_BASE.0)
                .line_height(relative(1.))
                .font_weight(FontWeight::MEDIUM)
        })
    }
}

/// A sentence or two under the title.
///
/// shadcn: `DialogDescription`.
#[derive(IntoElement)]
pub struct DialogDescription {
    base: Div,
}
part!(DialogDescription);

impl DialogDescription {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for DialogDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `text-sm text-muted-foreground`
        dressed(self.base, |base| {
            base.text_size(size)
                .line_height(line)
                .text_color(colors(cx).muted_foreground)
        })
    }
}
