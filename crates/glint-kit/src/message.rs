//! `message`: who says something, and what.
//!
//! ```ignore
//! Message::new()
//!     .align(MessageAlign::End)
//!     .content(MessageContent::new().bubble(bubble).footer(MessageFooter::new().child("12:40")))
//! ```

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, FontWeight, IntoElement, ParentElement as _, RenderOnce, Styled as _,
    Window, div, px,
};
use smallvec::SmallVec;

use crate::bubble::{Bubble, BubbleAlign, BubbleVariant};
use crate::part::{dressed, part};
use crate::tokens::{TEXT_SM, TEXT_XS, colors, rem};

/// Messages under one another.
///
/// shadcn: `MessageGroup`.
#[derive(IntoElement)]
pub struct MessageGroup {
    base: Div,
}
part!(MessageGroup);

impl MessageGroup {
    /// Without messages.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for MessageGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex min-w-0 flex-col gap-2`
        dressed(self.base, |base| {
            base.flex().flex_col().min_w_0().gap(rem(0.5))
        })
    }
}

/// On which side a message stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageAlign {
    /// Of the other one.
    #[default]
    Start,
    /// One's own.
    End,
}

/// What somebody says, beside who it is.
///
/// shadcn: `Message`.
#[derive(IntoElement)]
pub struct Message {
    base: Div,
    align: MessageAlign,
    avatar: Option<MessageAvatar>,
    content: Option<MessageContent>,
}
part!(Message, styled);

impl Message {
    /// An empty message.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            align: MessageAlign::Start,
            avatar: None,
            content: None,
        }
    }

    /// On which side it stands.
    pub fn align(mut self, align: MessageAlign) -> Self {
        self.align = align;
        self
    }

    /// Who says it.
    pub fn avatar(mut self, avatar: MessageAvatar) -> Self {
        self.avatar = Some(avatar);
        self
    }

    /// What they say.
    pub fn content(mut self, content: MessageContent) -> Self {
        self.content = Some(content);
        self
    }
}

impl RenderOnce for Message {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let align = self.align;
        let raised = self
            .content
            .as_ref()
            .is_some_and(|content| content.footer.is_some());
        // `relative flex w-full min-w-0 gap-2 text-sm data-[align=end]:flex-row-reverse`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .w_full()
                .min_w_0()
                .gap(rem(0.5))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.1)
                .when(align == MessageAlign::End, |base| base.flex_row_reverse())
        })
        .children(self.avatar.map(|avatar| MessageAvatar { raised, ..avatar }))
        .children(
            self.content
                .map(|content| MessageContent { align, ..content }),
        )
    }
}

/// Who says it: an avatar, at the foot of what they say.
///
/// shadcn: `MessageAvatar`.
#[derive(IntoElement)]
pub struct MessageAvatar {
    base: Div,
    /// The words have a line under them, and it stands beside the words.
    raised: bool,
}
part!(MessageAvatar);

impl MessageAvatar {
    /// An empty circle.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            raised: false,
        }
    }
}

impl RenderOnce for MessageAvatar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fill = colors(cx).muted;
        // `flex w-fit min-w-8 shrink-0 items-center justify-center self-end overflow-hidden
        // rounded-full bg-muted`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .min_w(rem(2.))
                .items_center()
                .justify_center()
                .self_end()
                .overflow_hidden()
                .rounded_full()
                .bg(fill)
                // `group-has-data-[slot=message-footer]/message:-translate-y-8`
                .when(self.raised, |base| base.top(-rem(2.)))
        })
    }
}

/// What is said, with a line over it and a line under it.
///
/// shadcn: `MessageContent`.
#[derive(IntoElement)]
pub struct MessageContent {
    base: Div,
    align: MessageAlign,
    header: Option<MessageHeader>,
    children: SmallVec<[Said; 2]>,
    footer: Option<MessageFooter>,
}
part!(MessageContent, children);

/// Something in a message.
enum Said {
    Bubble(Box<Bubble>),
    Other(AnyElement),
}

impl From<AnyElement> for Said {
    fn from(element: AnyElement) -> Self {
        Self::Other(element)
    }
}

impl MessageContent {
    /// Nothing said.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            align: MessageAlign::Start,
            header: None,
            children: SmallVec::new(),
            footer: None,
        }
    }

    /// A line over it: a name.
    pub fn header(mut self, header: MessageHeader) -> Self {
        self.header = Some(header);
        self
    }

    /// Words in a bubble, on the message's side.
    pub fn bubble(mut self, bubble: Bubble) -> Self {
        self.children.push(Said::Bubble(Box::new(bubble)));
        self
    }

    /// A line under it: a time, what can be done with it.
    pub fn footer(mut self, footer: MessageFooter) -> Self {
        self.footer = Some(footer);
        self
    }
}

impl RenderOnce for MessageContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let at_end = self.align == MessageAlign::End;
        // `group-has-data-[variant=ghost]/message:px-0`: without a bubble around the words the lines
        // start where they do.
        let flush = self
            .children
            .iter()
            .any(|said| matches!(said, Said::Bubble(it) if it.variant == BubbleVariant::Ghost));
        // `flex w-full min-w-0 flex-col gap-2.5 wrap-break-word
        // group-data-[align=end]/message:*:data-slot:self-end`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(rem(0.625))
                .when(at_end, |base| base.items_end())
        })
        .children(self.header.map(|header| MessageHeader { flush, ..header }))
        .children(self.children.into_iter().map(|said| match said {
            Said::Bubble(bubble) if at_end => bubble.align(BubbleAlign::End).into_any_element(),
            Said::Bubble(bubble) => bubble.into_any_element(),
            Said::Other(element) => element,
        }))
        .children(self.footer.map(|footer| MessageFooter {
            flush,
            at_end,
            ..footer
        }))
    }
}

/// `flex max-w-full min-w-0 items-center px-3 text-xs font-medium text-muted-foreground`: a line
/// over or under what is said.
fn line(base: Div, flush: bool, cx: &App) -> Div {
    let color = colors(cx).muted_foreground;
    dressed(base, |base| {
        base.flex()
            .max_w_full()
            .min_w_0()
            .items_center()
            .px(if flush { px(0.) } else { rem(0.75) })
            .text_size(TEXT_XS.0)
            .line_height(TEXT_XS.1)
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
    })
}

/// The line over what is said.
///
/// shadcn: `MessageHeader`.
#[derive(IntoElement)]
pub struct MessageHeader {
    base: Div,
    flush: bool,
}
part!(MessageHeader);

impl MessageHeader {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            flush: false,
        }
    }
}

impl RenderOnce for MessageHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        line(self.base, self.flush, cx)
    }
}

/// The line under what is said.
///
/// shadcn: `MessageFooter`.
#[derive(IntoElement)]
pub struct MessageFooter {
    base: Div,
    flush: bool,
    at_end: bool,
}
part!(MessageFooter);

impl MessageFooter {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            flush: false,
            at_end: false,
        }
    }
}

impl RenderOnce for MessageFooter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `group-data-[align=end]/message:justify-end`
        line(self.base, self.flush, cx).when(self.at_end, |line| line.justify_end())
    }
}
