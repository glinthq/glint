//! `code-block`: code in a frame, with its language and what can be done with it.
//!
//! ```ignore
//! CodeBlock::new("snippet")
//!     .header(
//!         CodeBlockHeader::new()
//!             .title(CodeBlockTitle::new().child("rust"))
//!             .actions(CodeBlockActions::new().button(CodeBlockCopyButton::new("copy", code))),
//!     )
//!     .content(CodeBlockContent::new().text(code))
//! ```

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Axis, ClipboardItem, Div, ElementId, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::fade::scroll_fade;
use crate::part::{dressed, own_corner, part};
use crate::tokens::{self, TEXT_SM, TEXT_XS, colors, rem};
use crate::tooltip::{Tooltip, TooltipTrigger as _};

/// The group of a block: the buttons of one without a header come with the pointer.
const GROUP: &str = "code-block";
/// How long a button says that it copied.
const COPIED: Duration = Duration::from_secs(2);

/// What a block looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CodeBlockVariant {
    /// Code.
    #[default]
    Default,
    /// Red: an error, as a program printed it.
    Destructive,
}

/// How big the code is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CodeBlockSize {
    /// 12.25 px.
    #[default]
    Default,
    /// 10.5 px.
    Sm,
}

impl CodeBlockSize {
    /// `text-sm`, `text-xs`
    fn text(self) -> (Pixels, Pixels) {
        match self {
            Self::Default => TEXT_SM,
            Self::Sm => TEXT_XS,
        }
    }

    /// `px-3`, `px-2.5`: the room around what is in it.
    pub(crate) fn pad(self) -> Pixels {
        match self {
            Self::Default => rem(0.75),
            Self::Sm => rem(0.625),
        }
    }
}

/// Code in a frame.
///
/// shadcn: `CodeBlock`.
#[derive(IntoElement)]
pub struct CodeBlock {
    base: Div,
    id: ElementId,
    variant: CodeBlockVariant,
    size: CodeBlockSize,
    ground: Option<Hsla>,
    header: Option<CodeBlockHeader>,
    content: Option<CodeBlockContent>,
    footer: Option<CodeBlockFooter>,
    actions: Option<CodeBlockActions>,
}
part!(CodeBlock, styled);

impl CodeBlock {
    /// An empty frame.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            variant: CodeBlockVariant::Default,
            size: CodeBlockSize::Default,
            ground: None,
            header: None,
            content: None,
            footer: None,
            actions: None,
        }
    }

    /// What it looks like.
    pub fn variant(mut self, variant: CodeBlockVariant) -> Self {
        self.variant = variant;
        self
    }

    /// How big the code is.
    pub fn size(mut self, size: CodeBlockSize) -> Self {
        self.size = size;
        self
    }

    /// `sm`.
    pub fn small(self) -> Self {
        self.size(CodeBlockSize::Sm)
    }

    /// The color it lies on, which long lines go into; the page's, unless it is said.
    pub fn ground(mut self, ground: Hsla) -> Self {
        self.ground = Some(ground);
        self
    }

    /// What the code is, over it.
    pub fn header(mut self, header: CodeBlockHeader) -> Self {
        self.header = Some(header);
        self
    }

    /// The code.
    pub fn content(mut self, content: CodeBlockContent) -> Self {
        self.content = Some(content);
        self
    }

    /// What is said about it, under it.
    pub fn footer(mut self, footer: CodeBlockFooter) -> Self {
        self.footer = Some(footer);
        self
    }

    /// Buttons over the corner of the code, which come with the pointer: for a block without a
    /// header.
    pub fn actions(mut self, actions: CodeBlockActions) -> Self {
        self.actions = Some(actions);
        self
    }
}

/// `border border-input dark:bg-input/30`, and of a red one `border-destructive/30
/// dark:border-destructive/40`: the border and the fill of a block.
pub fn code_block_colors(variant: CodeBlockVariant, cx: &App) -> (Hsla, Hsla) {
    let c = colors(cx);
    let dark = tokens::is_dark(cx);
    match variant {
        CodeBlockVariant::Default => (c.input, tokens::field_fill(false, cx)),
        CodeBlockVariant::Destructive => (
            c.destructive.opacity(if dark { 0.4 } else { 0.3 }),
            gpui_kit::transparent_black(),
        ),
    }
}

impl RenderOnce for CodeBlock {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, variant) = (self.size, self.variant);
        let c = colors(cx).clone();
        let (border, fill) = code_block_colors(variant, cx);
        let destructive = variant == CodeBlockVariant::Destructive;
        // `rounded-lg`
        let corner = own_corner(&mut self.base, tokens::rounded_lg(cx), window);
        let ground = self.ground.unwrap_or(c.background);
        let ground = tokens::mixed(ground, fill.opacity(1.), fill.a);
        let focus = window.use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| {
            (cx.focus_handle(), cx.focus_handle().tab_stop(true))
        });
        let (within, content_focus) = focus.read(cx).clone();
        // `group-focus-within/code-block:opacity-100`
        let has_focus = within.contains_focused(window, cx);
        let (header, footer) = (self.header.is_some(), self.footer.is_some());
        let (text, line) = size.text();
        // `relative flex w-full min-w-0 flex-col overflow-hidden rounded-lg text-sm`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .rounded(corner)
                .border_1()
                .bg(fill)
                .text_size(text)
                .line_height(line)
                .text_color(if destructive {
                    c.destructive
                } else {
                    c.foreground
                })
        })
        .id(self.id.clone())
        .group(GROUP)
        .track_focus(&within)
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .children(self.header.map(|it| CodeBlockHeader {
            size,
            destructive,
            ..it
        }))
        .children(self.content.map(|it| CodeBlockContent {
            within: Within {
                size,
                header,
                footer,
                ground,
            },
            place: Some((self.id, content_focus.clone())),
            ..it
        }))
        .children(self.footer.map(|it| CodeBlockFooter { size, ..it }))
        .children(self.actions.map(|it| CodeBlockActions {
            over: Some((size, has_focus)),
            ..it
        }))
        // `has-[>[data-slot=code-block-content]:focus-visible]:ring-3
        // has-[>[data-slot=code-block-content]:focus-visible]:ring-ring/50
        // has-[>[data-slot=code-block-content]:focus-visible]:border-ring`
        .child(tokens::lines_while(
            corner,
            vec![(px(3.), c.ring.opacity(0.5))],
            Some((border, if destructive { border } else { c.ring })),
            move |window| content_focus.is_focused(window) && window.last_input_was_keyboard(),
        ))
    }
}

/// What the code is, and what can be done with it.
///
/// shadcn: `CodeBlockHeader`.
#[derive(IntoElement)]
pub struct CodeBlockHeader {
    base: Div,
    size: CodeBlockSize,
    destructive: bool,
    title: Option<CodeBlockTitle>,
    children: SmallVec<[AnyElement; 1]>,
    actions: Option<CodeBlockActions>,
}
part!(CodeBlockHeader, children);

impl CodeBlockHeader {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: CodeBlockSize::Default,
            destructive: false,
            title: None,
            children: SmallVec::new(),
            actions: None,
        }
    }

    /// Its size, for a header that stands outside of a [`CodeBlock`].
    pub fn size(mut self, size: CodeBlockSize) -> Self {
        self.size = size;
        self
    }

    /// What the code is: its language, its file.
    pub fn title(mut self, title: CodeBlockTitle) -> Self {
        self.title = Some(title);
        self
    }

    /// The buttons at its end.
    pub fn actions(mut self, actions: CodeBlockActions) -> Self {
        self.actions = Some(actions);
        self
    }
}

impl RenderOnce for CodeBlockHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        // `text-muted-foreground group-data-[variant=destructive]/code-block:text-destructive`
        let color = if self.destructive {
            c.destructive
        } else {
            c.muted_foreground
        };
        let (size, destructive) = (self.size, self.destructive);
        // `flex min-w-0 shrink-0 items-center gap-2 px-3 pt-3
        // group-data-[size=sm]/code-block:px-2.5 group-data-[size=sm]/code-block:pt-2.5`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .min_w_0()
                .items_center()
                .gap(rem(0.5))
                .px(size.pad())
                .pt(size.pad())
                .text_color(color)
        })
        .children(self.title.map(|title| CodeBlockTitle {
            size,
            destructive,
            ..title
        }))
        .children(self.children)
        .children(self.actions)
    }
}

/// What the code is: its language, its file.
///
/// shadcn: `CodeBlockTitle`.
#[derive(IntoElement)]
pub struct CodeBlockTitle {
    base: Div,
    size: CodeBlockSize,
    destructive: bool,
    icon: Option<Icon>,
}
part!(CodeBlockTitle);

impl CodeBlockTitle {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: CodeBlockSize::Default,
            destructive: false,
            icon: None,
        }
    }

    /// An icon before its words.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

impl RenderOnce for CodeBlockTitle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        // `text-foreground group-data-[variant=destructive]/code-block:text-destructive`
        let color = if self.destructive {
            c.destructive
        } else {
            c.foreground
        };
        let (text, line) = self.size.text();
        let font = tokens::font(cx);
        // `min-w-0 truncate font-sans text-sm font-medium group-data-[size=sm]/code-block:text-xs`
        let title = dressed(self.base, |base| {
            base.min_w_0()
                .truncate()
                .font_family(font)
                .text_size(text)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
        });
        let Some(icon) = self.icon else {
            return title.into_any_element();
        };
        // `[&_svg:not([class*='size-'])]:size-3.5 *:[svg]:me-1.5`
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(rem(0.375))
            .text_color(color)
            .child(icon.size_unless_set(rem(0.875)))
            .child(title)
            .into_any_element()
    }
}

/// The buttons of a block.
///
/// shadcn: `CodeBlockActions`.
#[derive(IntoElement)]
pub struct CodeBlockActions {
    base: Div,
    buttons: SmallVec<[ActionButton; 2]>,
    /// They are over the code, of this size; and whether something in the block has the focus.
    over: Option<(CodeBlockSize, bool)>,
}
part!(CodeBlockActions, styled);

/// A button among [`CodeBlockActions`].
pub enum ActionButton {
    /// Any button of the size `icon-xs`.
    Button(Box<Button>),
    /// The one that copies.
    Copy(Box<CodeBlockCopyButton>),
    /// Something else, which draws itself.
    Other(AnyElement),
}

impl From<Button> for ActionButton {
    fn from(button: Button) -> Self {
        Self::Button(Box::new(button))
    }
}

impl From<CodeBlockCopyButton> for ActionButton {
    fn from(button: CodeBlockCopyButton) -> Self {
        Self::Copy(Box::new(button))
    }
}

impl From<AnyElement> for ActionButton {
    fn from(element: AnyElement) -> Self {
        Self::Other(element)
    }
}

impl CodeBlockActions {
    /// Without buttons.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            buttons: SmallVec::new(),
            over: None,
        }
    }

    /// A button after those it has.
    pub fn button(mut self, button: impl Into<ActionButton>) -> Self {
        self.buttons.push(button.into());
        self
    }
}

impl RenderOnce for CodeBlockActions {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (ground, ring) = (c.background, c.foreground.opacity(0.1));
        // A ghost's `hover:bg-muted dark:hover:bg-muted/50` holds over that ground.
        let (hover, text) = if tokens::is_dark(cx) {
            (c.muted.opacity(0.5), c.foreground)
        } else {
            (c.muted, c.foreground)
        };
        let corner = ButtonSize::IconXs.corner(cx);
        let over = self.over;
        let buttons = self.buttons.into_iter().map(move |button| {
            if over.is_none() {
                return match button {
                    ActionButton::Button(button) => button.into_any_element(),
                    ActionButton::Copy(button) => button.into_any_element(),
                    ActionButton::Other(element) => element,
                };
            }
            // `*:[button]:bg-background *:[button]:ring-1 *:[button]:ring-foreground/10`
            let button = match button {
                ActionButton::Button(button) => {
                    button.colors(ground, hover, text).into_any_element()
                }
                ActionButton::Copy(button) => {
                    button.on_ground(ground, hover, text).into_any_element()
                }
                ActionButton::Other(element) => element,
            };
            div()
                .relative()
                .child(button)
                .child(tokens::ring_line(
                    px(1.),
                    ring,
                    tokens::Outline::bare(corner),
                ))
                .into_any_element()
        });
        // `flex shrink-0 items-center gap-1`
        dressed(self.base, |base| {
            let base = base.flex().flex_none().items_center().gap(rem(0.25));
            match over {
                // `-my-1 ms-auto -me-1.5`
                None => base.my(-rem(0.25)).ml_auto().mr(-rem(0.375)),
                // `absolute end-2 top-2 z-10 m-0 opacity-0 transition-opacity`, and of the size `sm`
                // `end-1.5 top-1.5`
                Some((size, has_focus)) => {
                    let at = match size {
                        CodeBlockSize::Default => rem(0.5),
                        CodeBlockSize::Sm => rem(0.375),
                    };
                    base.absolute()
                        .top(at)
                        .right(at)
                        .opacity(if has_focus { 1. } else { 0. })
                }
            }
        })
        // What has no id learns nothing of the pointer.
        .id("actions")
        // `group-hover/code-block:opacity-100`
        .when(over.is_some(), |base| {
            base.group_hover(GROUP, |base| base.opacity(1.))
        })
        .children(buttons)
    }
}

/// The button that copies the code, and says so for two seconds.
///
/// shadcn: `CodeBlockCopyButton`.
#[derive(IntoElement)]
pub struct CodeBlockCopyButton {
    base: Button,
    id: ElementId,
    value: SharedString,
    words: (SharedString, SharedString),
    /// Whether the pointer reads them too.
    tip: bool,
}
part!(CodeBlockCopyButton, styled);

impl CodeBlockCopyButton {
    /// It copies `value`.
    pub fn new(id: impl Into<ElementId>, value: impl Into<SharedString>) -> Self {
        let id = id.into();
        Self {
            base: Button::new(id.clone()).ghost().size(ButtonSize::IconXs),
            id,
            value: value.into(),
            words: ("Copy".into(), "Copied".into()),
            tip: false,
        }
    }

    /// What it looks like.
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.base = self.base.variant(variant);
        self
    }

    /// How big it is.
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.base = self.base.size(size);
        self
    }

    /// Over the code: on a ground of its own.
    fn on_ground(mut self, ground: Hsla, hover: Hsla, text: Hsla) -> Self {
        self.base = self.base.colors(ground, hover, text);
        self
    }

    /// What it says, to the pointer and to assistive technology: before it copied, and after.
    pub fn words(mut self, copy: impl Into<SharedString>, copied: impl Into<SharedString>) -> Self {
        self.words = (copy.into(), copied.into());
        self.tip = true;
        self
    }
}

impl RenderOnce for CodeBlockCopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // How many times it copied, and whether it says so now.
        let copied = window.use_keyed_state((self.id, "copied"), cx, |_, _| (0_u32, false));
        let (_, says) = *copied.read(cx);
        let (copy, done) = self.words;
        let (icon, name) = if says {
            (IconName::Check, done)
        } else {
            (IconName::Copy, copy)
        };
        let value = self.value;
        self.base
            .icon(icon)
            .accessibility_label(name.clone())
            .when(self.tip, |button| {
                button.tip(move |_, _| Tooltip::new(name.clone()))
            })
            .on_click(move |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
                let time = copied.update(cx, |copied, cx| {
                    *copied = (copied.0.wrapping_add(1), true);
                    cx.notify();
                    copied.0
                });
                let copied = copied.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(COPIED).await;
                        copied
                            .update(cx, |copied, cx| {
                                // It copied again meanwhile, and that time counts.
                                if copied.0 == time {
                                    copied.1 = false;
                                    cx.notify();
                                }
                            })
                            .ok();
                    })
                    .detach();
            })
    }
}

/// What the code goes by in its block.
#[derive(Clone, Copy)]
struct Within {
    size: CodeBlockSize,
    header: bool,
    footer: bool,
    /// The color behind it.
    ground: Hsla,
}

/// The code, which scrolls when it is wider or higher than its place.
///
/// shadcn: `CodeBlockContent`.
#[derive(IntoElement)]
pub struct CodeBlockContent {
    base: Div,
    within: Within,
    /// The block's name and the focus it gave the code.
    place: Option<(ElementId, FocusHandle)>,
    wrap: bool,
    line_numbers: bool,
    start_line: usize,
    font: Option<SharedString>,
    lines: Vec<CodeBlockLine>,
    children: SmallVec<[AnyElement; 1]>,
}
part!(CodeBlockContent, children);

impl CodeBlockContent {
    /// Without code.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            within: Within {
                size: CodeBlockSize::Default,
                header: false,
                footer: false,
                ground: gpui_kit::transparent_black(),
            },
            place: None,
            wrap: false,
            line_numbers: false,
            start_line: 1,
            font: None,
            lines: Vec::new(),
            children: SmallVec::new(),
        }
    }

    /// Whether a long line goes on under itself, in place of scrolling.
    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    /// Whether its lines have numbers.
    pub fn line_numbers(mut self, line_numbers: bool) -> Self {
        self.line_numbers = line_numbers;
        self
    }

    /// The number of its first line.
    pub fn start_line(mut self, start_line: usize) -> Self {
        self.start_line = start_line;
        self
    }

    /// `font-mono`: the family its code is in, for a caller that has one of its own.
    pub fn font(mut self, font: impl Into<SharedString>) -> Self {
        self.font = Some(font.into());
        self
    }

    /// A line after those it has.
    pub fn line(mut self, line: CodeBlockLine) -> Self {
        self.lines.push(line);
        self
    }

    /// The lines of `code`.
    pub fn text(mut self, code: &str) -> Self {
        let code = code.strip_suffix('\n').unwrap_or(code);
        self.lines.extend(code.split('\n').map(|line| {
            CodeBlockLine::new().when(!line.is_empty(), |it| it.child(line.to_owned()))
        }));
        self
    }
}

impl RenderOnce for CodeBlockContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Within {
            size,
            header,
            footer,
            ground,
        } = self.within;
        let small = size == CodeBlockSize::Sm;
        let (id, focus) = self
            .place
            .unwrap_or_else(|| ("code".into(), cx.focus_handle()));
        let scroll = window.use_keyed_state((id.clone(), "scroll"), cx, |_, _| ScrollHandle::new());
        let scroll = scroll.read(cx).clone();
        let font = self.font.unwrap_or_else(|| tokens::mono_font(cx));
        let last = self.start_line + self.lines.len().saturating_sub(1);
        let numbers = self
            .line_numbers
            .then(|| number_width(&font, size, last, window, cx));
        let (wrap, start) = (self.wrap, self.start_line);
        let (text, _) = size.text();
        // `grid min-h-lh min-w-max content-start in-data-wrap:min-w-0`
        let code = div()
            .flex()
            .flex_col()
            .min_w_full()
            .min_h(relative_line(text))
            .map(|code| {
                if wrap {
                    code.w_full().whitespace_normal()
                } else {
                    code.flex_none().whitespace_nowrap()
                }
            })
            .children(
                self.lines
                    .into_iter()
                    .enumerate()
                    .map(|(ix, line)| CodeBlockLine {
                        size,
                        number: numbers.map(|width| (start + ix, width)),
                        ..line
                    }),
            )
            .children(self.children);
        // `min-h-0 min-w-0 scrollbar-thin overflow-auto px-3 py-3 text-start font-mono
        // leading-relaxed outline-none`
        let content = dressed(self.base, |base| {
            base.flex()
                .items_start()
                .min_h_0()
                .min_w_0()
                .w_full()
                .px(size.pad())
                // `group-has-data-[slot=code-block-header]/code-block:pt-2`, of the size `sm`
                // `pt-1.5`
                .pt(match (header, small) {
                    (true, false) => rem(0.5),
                    (true, true) => rem(0.375),
                    (false, _) => size.pad(),
                })
                // `group-has-data-[slot=code-block-footer]/code-block:pb-2`; of the size `sm`
                // `py-2.5` comes after it and holds.
                .pb(if footer && !small {
                    rem(0.5)
                } else {
                    size.pad()
                })
                .font_family(font)
                .line_height(relative(LINE))
        })
        .id((id, "content"))
        .track_focus(&focus)
        .overflow_scroll()
        .track_scroll(&scroll)
        .child(code);
        // Lines that do not wrap go into the ground at the sides, and those that do below.
        let axis = if wrap {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .child(content)
            .child(scroll_fade(&scroll, axis, ground))
    }
}

/// `leading-relaxed`
const LINE: f32 = 1.625;

/// `1lh` of code of the size `text`.
fn relative_line(text: Pixels) -> Pixels {
    text * LINE
}

/// How wide the numbers up to `last` are: `min-w-6`, and as much as they need.
fn number_width(
    font: &SharedString,
    size: CodeBlockSize,
    last: usize,
    window: &Window,
    cx: &App,
) -> Pixels {
    let mut style = window.text_style();
    style.font_family = font.clone();
    let font = cx.text_system().resolve_font(&style.font());
    let (text, _) = size.text();
    let digit = cx.text_system().ch_advance(font, text).unwrap_or(text);
    let digits = std::iter::successors(Some(last), |left| (*left >= 10).then_some(left / 10));
    digits.fold(px(0.), |width, _| width + digit).max(rem(1.5))
}

/// What a line of code is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CodeBlockLineVariant {
    /// A line.
    #[default]
    Default,
    /// One that a change added.
    Added,
    /// One that it took out.
    Removed,
    /// One to look at.
    Highlighted,
}

/// A line of code.
///
/// shadcn: `CodeBlockLine`.
#[derive(IntoElement)]
pub struct CodeBlockLine {
    base: Div,
    size: CodeBlockSize,
    variant: CodeBlockLineVariant,
    /// Its number, and how wide the numbers are.
    number: Option<(usize, Pixels)>,
    children: SmallVec<[AnyElement; 1]>,
}
part!(CodeBlockLine, children);

impl CodeBlockLine {
    /// An empty line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: CodeBlockSize::Default,
            variant: CodeBlockLineVariant::Default,
            number: None,
            children: SmallVec::new(),
        }
    }

    /// What it is.
    pub fn variant(mut self, variant: CodeBlockLineVariant) -> Self {
        self.variant = variant;
        self
    }
}

impl RenderOnce for CodeBlockLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let gray = c.muted_foreground;
        let (fill, mark) = match self.variant {
            CodeBlockLineVariant::Default => (None, None),
            // `bg-muted after:content-['+']`
            CodeBlockLineVariant::Added => (Some(c.muted), Some(("+", gray))),
            // `bg-destructive/10 after:text-destructive after:content-['−']`
            CodeBlockLineVariant::Removed => {
                (Some(c.destructive.opacity(0.1)), Some(("−", c.destructive)))
            }
            // `bg-muted`
            CodeBlockLineVariant::Highlighted => (Some(c.muted), None),
        };
        let pad = self.size.pad();
        // `relative -mx-3 block min-h-lh px-3 group-data-[size=sm]/code-block:-mx-2.5
        // group-data-[size=sm]/code-block:px-2.5`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .mx(-pad)
                .px(pad)
                .min_h(relative_line(self.size.text().0))
                .when_some(fill, |base, fill| base.bg(fill))
        })
        // `after:absolute after:start-1 after:top-0 after:text-muted-foreground`
        .children(mark.map(|(mark, color)| {
            div()
                .absolute()
                .left(rem(0.25))
                .top_0()
                .text_color(color)
                .child(mark)
        }))
        // `before:min-w-6 before:text-end before:text-muted-foreground in-data-numbered:gap-x-3`
        .children(self.number.map(|(number, width)| {
            div()
                .flex_none()
                .w(width)
                .mr(rem(0.75))
                .text_right()
                .text_color(gray)
                .child(number.to_string())
        }))
        .child(div().min_w_0().children(self.children))
    }
}

/// What is said about the code.
///
/// shadcn: `CodeBlockFooter`.
#[derive(IntoElement)]
pub struct CodeBlockFooter {
    base: Div,
    size: CodeBlockSize,
}
part!(CodeBlockFooter);

impl CodeBlockFooter {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: CodeBlockSize::Default,
        }
    }
}

impl RenderOnce for CodeBlockFooter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).muted_foreground;
        // `flex min-w-0 shrink-0 items-center gap-2 px-3 pb-3 text-muted-foreground
        // group-data-[size=sm]/code-block:px-2.5 group-data-[size=sm]/code-block:pb-2.5`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .min_w_0()
                .items_center()
                .gap(rem(0.5))
                .px(self.size.pad())
                .pb(self.size.pad())
                .text_color(color)
        })
    }
}
