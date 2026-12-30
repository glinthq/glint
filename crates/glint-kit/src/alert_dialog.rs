//! `alert-dialog`: a question that has to be answered. It has no ×, and a press beside it does
//! not close it.
//!
//! ```ignore
//! AlertDialog::new(cx).handle(self.asks.clone()).content(
//!     AlertDialogContent::new()
//!         .child(
//!             AlertDialogHeader::new()
//!                 .child(AlertDialogTitle::new().child("Delete “a.rs”?"))
//!                 .child(AlertDialogDescription::new().child("It goes to the trash.")),
//!         )
//!         .child(
//!             AlertDialogFooter::new()
//!                 .child(alert_dialog_cancel("cancel").child("Cancel").on_click(close))
//!                 .child(alert_dialog_action("ok").child("Delete").on_click(delete)),
//!         ),
//! )
//! ```

use gpui_kit::base::AlertDialog as BaseDialog;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::{Button, ButtonVariant};
use crate::dialog::{DialogChangeReason, DialogHandle, DialogOverlay, strip, surface};
use crate::part::{From, comes_in, dressed, part};
use crate::tokens::{self, Elevation, TEXT_BASE, TEXT_SM, colors, elevation, rem};

/// A question over the window while it is open.
///
/// shadcn: `AlertDialog`.
#[derive(IntoElement)]
pub struct AlertDialog {
    base: BaseDialog,
    content: Option<AlertDialogContent>,
}

impl AlertDialog {
    /// One that is open as its handle or [`Self::open`] says.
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

    /// What it asks.
    pub fn content(mut self, content: AlertDialogContent) -> Self {
        self.content = Some(content);
        self
    }
}

impl RenderOnce for AlertDialog {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base
            .backdrop(AlertDialogOverlay::new())
            .when_some(self.content, |dialog, content| dialog.popup(content))
    }
}

/// Opens a question from the element inside.
///
/// shadcn: `AlertDialogTrigger`.
pub type AlertDialogTrigger = gpui_kit::base::AlertDialogTrigger;

/// The darkened window behind a question.
///
/// shadcn: `AlertDialogOverlay`.
pub type AlertDialogOverlay = DialogOverlay;

/// How a question is laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlertDialogSize {
    /// Its words along the left edge, its buttons at the right.
    #[default]
    Default,
    /// Narrow, its words in the middle, its two buttons as wide as it is.
    Sm,
}

/// The surface of a question.
///
/// shadcn: `AlertDialogContent`.
#[derive(IntoElement)]
pub struct AlertDialogContent {
    base: Div,
    size: AlertDialogSize,
}
part!(AlertDialogContent);

impl AlertDialogContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: AlertDialogSize::Default,
        }
    }

    /// How it is laid out. Its header and its footer are told the same.
    pub fn size(mut self, size: AlertDialogSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for AlertDialogContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `grid w-full gap-4 rounded-xl bg-popover p-4 text-popover-foreground ring-1
        // ring-foreground/10 duration-100 data-[size=sm]:max-w-xs
        // data-[size=default]:sm:max-w-sm`
        let base = dressed(self.base, |base| {
            base.when(self.size == AlertDialogSize::Sm, |base| {
                base.max_w(rem(20.))
            })
        });
        let shadow = elevation(Elevation::Ring, cx);
        comes_in(
            surface(base, cx),
            "dialog-enter",
            || From::Nowhere,
            shadow,
            tokens::ENTER,
            cx,
        )
    }
}

/// A picture, the title and the description.
///
/// shadcn: `AlertDialogHeader`.
#[derive(IntoElement)]
pub struct AlertDialogHeader {
    base: Div,
    size: AlertDialogSize,
    media: Option<AlertDialogMedia>,
    children: SmallVec<[AnyElement; 2]>,
}
part!(AlertDialogHeader, children);

impl AlertDialogHeader {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: AlertDialogSize::Default,
            media: None,
            children: SmallVec::new(),
        }
    }

    /// The size of the question it is in.
    pub fn size(mut self, size: AlertDialogSize) -> Self {
        self.size = size;
        self
    }

    /// The picture: beside the words, or over them in a small one.
    pub fn media(mut self, media: AlertDialogMedia) -> Self {
        self.media = Some(media);
        self
    }
}

impl RenderOnce for AlertDialogHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let gap = rem(0.375);
        if self.size == AlertDialogSize::Sm {
            // `grid place-items-center gap-1.5 text-center`
            return dressed(self.base, |base| {
                base.flex().flex_col().items_center().gap(gap).text_center()
            })
            .children(self.media)
            .children(self.children);
        }
        // `place-items-start text-left`, and with a picture `gap-x-4 grid-rows-[auto_1fr]`
        dressed(self.base, |base| base.flex().items_start().gap(rem(1.)))
            .children(self.media)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap(gap)
                    .children(self.children),
            )
    }
}

/// An icon on a gray square beside a question.
///
/// shadcn: `AlertDialogMedia`.
#[derive(IntoElement)]
pub struct AlertDialogMedia {
    base: Div,
    icon: Icon,
}
part!(AlertDialogMedia, styled);

impl AlertDialogMedia {
    /// One with `icon`.
    pub fn new(icon: impl Into<Icon>) -> Self {
        Self {
            base: div(),
            icon: icon.into(),
        }
    }
}

impl RenderOnce for AlertDialogMedia {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `mb-2 inline-flex size-10 items-center justify-center rounded-md bg-muted
        // *:[svg:not([class*='size-'])]:size-6`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .items_center()
                .justify_center()
                .mb(rem(0.5))
                .size(rem(2.5))
                .rounded(tokens::rounded_md(cx))
                .bg(colors(cx).muted)
        })
        .child(self.icon.size_unless_set(rem(1.5)))
    }
}

/// The buttons, on a strip along the bottom.
///
/// shadcn: `AlertDialogFooter`.
#[derive(IntoElement)]
pub struct AlertDialogFooter {
    base: Div,
    size: AlertDialogSize,
    children: SmallVec<[AnyElement; 2]>,
}
part!(AlertDialogFooter, children);

impl AlertDialogFooter {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: AlertDialogSize::Default,
            children: SmallVec::new(),
        }
    }

    /// The size of the question it is in.
    pub fn size(mut self, size: AlertDialogSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for AlertDialogFooter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let strip = strip(self.base, cx);
        if self.size == AlertDialogSize::Default {
            return strip.children(self.children);
        }
        // `grid grid-cols-2`
        strip.children(
            self.children
                .into_iter()
                .map(|button| div().flex().flex_col().flex_1().min_w_0().child(button)),
        )
    }
}

/// What it asks.
///
/// shadcn: `AlertDialogTitle`.
#[derive(IntoElement)]
pub struct AlertDialogTitle {
    base: Div,
}
part!(AlertDialogTitle);

impl AlertDialogTitle {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for AlertDialogTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_BASE;
        // `text-base font-medium`
        dressed(self.base, |base| {
            base.text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
        })
    }
}

/// What happens then.
///
/// shadcn: `AlertDialogDescription`.
#[derive(IntoElement)]
pub struct AlertDialogDescription {
    base: Div,
}
part!(AlertDialogDescription);

impl AlertDialogDescription {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for AlertDialogDescription {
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

/// The button that does what is asked about.
///
/// shadcn: `AlertDialogAction`.
pub fn alert_dialog_action(id: impl Into<ElementId>) -> Button {
    Button::new(id)
}

/// The button that leaves things as they are.
///
/// shadcn: `AlertDialogCancel`.
pub fn alert_dialog_cancel(id: impl Into<ElementId>) -> Button {
    Button::new(id).variant(ButtonVariant::Outline)
}
