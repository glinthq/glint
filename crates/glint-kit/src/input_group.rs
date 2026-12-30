//! `input-group`: a field with words, icons and buttons in its frame.
//!
//! ```ignore
//! InputGroup::new()
//!     .input(InputGroupInput::new(&self.query))
//!     .addon(InputGroupAddon::new().icon(IconName::Search))
//!     .addon(
//!         InputGroupAddon::new()
//!             .align(InputGroupAddonAlign::InlineEnd)
//!             .button(InputGroupButton::new("whole-word").icon(IconName::WholeWord)),
//!     )
//! ```

use gpui_kit::assets::IconName;
use gpui_kit::base::input::{InputBaseState, InputMode, InputState, TextareaMode, TextareaState};
use gpui_kit::base::{InputBase, LogicalStyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, Edges, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce,
    SharedString, Styled, Window, div, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::{Button, ButtonVariant};
use crate::kbd::Kbd;
use crate::part::{dressed, own_corner, part};
use crate::tokens::{self, TEXT_SM, colors, rem};
use crate::typing::{self, Typing, typing_methods};

/// Where an [`InputGroupAddon`] stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputGroupAddonAlign {
    /// Before the text.
    #[default]
    InlineStart,
    /// After it.
    InlineEnd,
    /// Over it, in a row of its own.
    BlockStart,
    /// Under it.
    BlockEnd,
}

/// The control in a group.
enum Control {
    Line(InputGroupInput),
    Lines(InputGroupTextarea),
}

/// The frame of a field: its text, and what stands around it.
///
/// shadcn: `InputGroup`.
#[derive(IntoElement)]
pub struct InputGroup {
    base: Div,
    control: Option<Control>,
    addons: SmallVec<[InputGroupAddon; 2]>,
    children: SmallVec<[AnyElement; 1]>,
    alone: bool,
    in_command: bool,
}
part!(InputGroup, children);

impl InputGroup {
    /// An empty frame. What it takes as a child stands where the text does.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self::around(div(), false)
    }

    /// The frame `base`; `alone` when there is nothing in it but the text: shadcn's `Input`, which
    /// is dressed a little differently from a group.
    pub(crate) fn around(base: Div, alone: bool) -> Self {
        Self {
            base,
            control: None,
            addons: SmallVec::new(),
            children: SmallVec::new(),
            alone,
            in_command: false,
        }
    }

    /// The frame that `command` and the list of a `combobox` have around their field.
    pub(crate) fn in_command(mut self) -> Self {
        self.in_command = true;
        self
    }

    /// A line to type in.
    pub fn input(mut self, input: InputGroupInput) -> Self {
        self.control = Some(Control::Line(input));
        self
    }

    /// A few lines to type in.
    pub fn textarea(mut self, textarea: InputGroupTextarea) -> Self {
        self.control = Some(Control::Lines(textarea));
        self
    }

    /// What stands beside the text, over it or under it.
    pub fn addon(mut self, addon: InputGroupAddon) -> Self {
        self.addons.push(addon);
        self
    }
}

/// How a control is just now, for the frame around it.
#[derive(Clone, Copy, Default)]
struct Now {
    focused: bool,
    disabled: bool,
    invalid: bool,
}

impl RenderOnce for InputGroup {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use InputGroupAddonAlign as Align;
        let c = colors(cx).clone();
        let (size, line) = TEXT_SM;
        let has = |align| self.addons.iter().any(|addon| addon.align == align);
        let beside = Beside {
            start: has(Align::InlineStart),
            end: has(Align::InlineEnd),
            over: has(Align::BlockStart),
            under: has(Align::BlockEnd),
        };
        let column = beside.over || beside.under;
        let lines = matches!(self.control, Some(Control::Lines(_)));
        let (now, focuses) = match &self.control {
            None => (Now::default(), None),
            Some(Control::Line(input)) => {
                (input.typing.now(window, cx), Some(input.typing.focuses()))
            }
            Some(Control::Lines(input)) => {
                (input.typing.now(window, cx), Some(input.typing.focuses()))
            }
        };
        let focuses = focuses.filter(|_| !now.disabled);
        // The room a caller gives the frame of a text is the words' own.
        let own = match &self.control {
            Some(_) => std::mem::take(&mut self.base.style().padding),
            None => Default::default(),
        };
        let control = self.control.map(|control| match control {
            Control::Line(mut input) => {
                input.beside = beside;
                input.base.style().padding = own;
                input.into_any_element()
            }
            Control::Lines(mut textarea) => {
                textarea.base.style().padding = own;
                textarea.into_any_element()
            }
        });
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for addon in self.addons {
            match addon.align {
                Align::InlineStart | Align::BlockStart => before.push(addon),
                Align::InlineEnd | Align::BlockEnd => after.push(addon),
            }
        }

        let corner = own_corner(&mut self.base, tokens::rounded_lg(cx), window);
        let (rest, fill) = if self.in_command {
            // `border-input/30 bg-input/30`
            (c.input.opacity(0.3), c.input.opacity(0.3))
        } else {
            (c.input, tokens::field_fill(now.disabled, cx))
        };
        let (refused_alone, refused) = tokens::refused(cx);
        let (border, ring) = if now.invalid {
            // `border-destructive ring-3 ring-destructive/20 dark:ring-destructive/40`, and of an
            // `Input` by itself `dark:aria-invalid:border-destructive/50`. Both come after the
            // focus.
            let border = if self.alone {
                refused_alone
            } else {
                c.destructive
            };
            (border, Some(refused))
        } else if now.focused && self.in_command {
            // `in-data-[slot=combobox-content]:focus-within:border-inherit
            // in-data-[slot=combobox-content]:focus-within:ring-0`
            (c.border, None)
        } else if now.focused {
            // `focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50`
            (c.ring, Some(c.ring.opacity(0.5)))
        } else {
            (rest, None)
        };
        // `relative flex h-8 w-full min-w-0 items-center rounded-lg border border-input`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .w_full()
                .min_w_0()
                .rounded(corner)
                .border_1()
                .border_color(border)
                .bg(fill)
                .text_size(size)
                .line_height(line)
                .text_color(c.foreground)
                .map(|base| match (column, lines) {
                    // `has-[>[data-align=block-end]]:h-auto has-[>[data-align=block-end]]:flex-col`
                    (true, _) => base.flex_col(),
                    // `has-[>textarea]:h-auto`
                    (false, true) => base.flex_row_dir(cx).items_stretch().min_h(rem(4.)),
                    (false, false) => base.flex_row_dir(cx).items_center().h(rem(2.)),
                })
                // `has-disabled:opacity-50`
                .when(now.disabled, |base| base.opacity(0.5))
        })
        .when_some(focuses, |frame, focuses| {
            frame.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // A button in the frame, and the text, say that the press was theirs.
                if !window.default_prevented() {
                    focuses(window, cx);
                    window.prevent_default();
                }
            })
        })
        .children(before)
        .children(control)
        .children(self.children)
        .children(after)
        .children(ring.map(|color| tokens::ring_line(px(3.), color, corner)))
    }
}

impl<M: gpui_kit::base::input::InputModeKind> Typing<M> {
    fn now(&self, window: &Window, cx: &App) -> Now {
        Now {
            focused: self.is_focused(window, cx),
            disabled: self.disabled,
            invalid: self.invalid,
        }
    }
}

/// What there is around a line of text.
#[derive(Clone, Copy, Default)]
struct Beside {
    start: bool,
    end: bool,
    over: bool,
    under: bool,
}

/// The line of a group: only the text, with no frame of its own. It can stand by itself too, where
/// the surface it is on is its frame.
///
/// shadcn: `InputGroupInput`.
#[derive(IntoElement)]
pub struct InputGroupInput {
    base: InputBase,
    typing: Typing<InputMode>,
    beside: Beside,
    in_group: bool,
}
part!(InputGroupInput, styled);
typing_methods!(InputGroupInput);

impl InputGroupInput {
    /// The text in `state`.
    pub fn new(state: &Entity<InputState>) -> Self {
        Self::of(Typing::new(state))
    }

    pub(crate) fn of(typing: Typing<InputMode>) -> Self {
        Self {
            base: typing.base(),
            typing,
            beside: Beside::default(),
            in_group: true,
        }
    }

    /// It and its frame are one: shadcn's `Input` is as high as it is, and faded once.
    pub(crate) fn in_one_piece(mut self) -> Self {
        self.in_group = false;
        self
    }
}

impl RenderOnce for InputGroupInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        let Beside {
            start,
            end,
            over,
            under,
        } = self.beside;
        // `px-2.5`, and beside something `pl-1.5`, `pr-1.5`
        let pad = |beside: bool| if beside { rem(0.375) } else { rem(0.625) };
        let faded = self.in_group && self.typing.disabled;
        let text = colors(cx).foreground;
        // `flex-1 rounded-none border-0 bg-transparent`
        let base = dressed(self.base, |base| {
            base.relative()
                .flex()
                .items_center()
                .min_w_0()
                .ps(pad(start), cx)
                .pe(pad(end), cx)
                .text_size(size)
                .line_height(line)
                .text_color(text)
                .map(|base| {
                    if over || under {
                        // `has-[>[data-align=block-end]]:[&>input]:pt-3
                        // has-[>[data-align=block-start]]:[&>input]:pb-3`, else `py-1`. The browser
                        // gives a line of words that is as high as it likes 16 px.
                        let top = if under { rem(0.75) } else { rem(0.25) };
                        let bottom = if over { rem(0.75) } else { rem(0.25) };
                        base.flex_none()
                            .w_full()
                            .pt(top)
                            .pb(bottom)
                            .h(top + bottom + px(16.))
                    } else {
                        // `h-8`
                        base.flex_1().map(|base| match self.in_group {
                            true => base.h(rem(2.)),
                            false => base.h_full(),
                        })
                    }
                })
                // `disabled:opacity-50`
                .when(faded, |base| base.opacity(0.5))
        });
        self.typing.fill(base, Edges::default(), window, cx)
    }
}

/// The lines of a group: only the text, with no frame of its own. It can stand by itself too,
/// where the surface it is on is its frame.
///
/// Its padding is the room around the words, and scrolls with them.
///
/// shadcn: `InputGroupTextarea`.
#[derive(IntoElement)]
pub struct InputGroupTextarea {
    base: InputBase,
    typing: Typing<TextareaMode>,
    in_group: bool,
}
part!(InputGroupTextarea, styled);
typing_methods!(InputGroupTextarea);

impl InputGroupTextarea {
    /// The text in `state`.
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self::of(Typing::new(state))
    }

    pub(crate) fn of(typing: Typing<TextareaMode>) -> Self {
        Self {
            base: typing.base(),
            typing,
            in_group: true,
        }
    }

    /// It and its frame are one: shadcn's `Textarea` is as high as it is, and faded once.
    pub(crate) fn in_one_piece(mut self) -> Self {
        self.in_group = false;
        self
    }
}

impl RenderOnce for InputGroupTextarea {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `px-2.5 py-2`
        let rest = Edges {
            top: rem(0.5),
            right: rem(0.625),
            bottom: rem(0.5),
            left: rem(0.625),
        };
        let own = std::mem::take(&mut self.base.style().padding);
        let paddings = typing::pads(&own, rest, window);
        let faded = self.in_group && self.typing.disabled;
        let text = colors(cx).foreground;
        // `flex min-h-16 w-full flex-1 resize-none rounded-none border-0 bg-transparent`
        let base = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_col()
                .flex_1()
                .w_full()
                .min_w_0()
                .when(self.in_group, |base| base.min_h(rem(4.)))
                .text_size(size)
                .line_height(line)
                .text_color(text)
                // `disabled:opacity-50`
                .when(faded, |base| base.opacity(0.5))
        });
        self.typing.fill(base, paddings, window, cx)
    }
}

/// What makes an addon stand a little closer to the frame's edge.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    Button,
    Key,
}

/// Words, icons, keys and buttons beside the text of a group. Pressing it gives the text the
/// keyboard, but for a button in it.
///
/// shadcn: `InputGroupAddon`.
#[derive(IntoElement)]
pub struct InputGroupAddon {
    base: Div,
    align: InputGroupAddonAlign,
    holds: Option<Holds>,
    ruled: bool,
    children: SmallVec<[AnyElement; 2]>,
}
part!(InputGroupAddon, children);

impl InputGroupAddon {
    /// An empty one, before the text.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            align: InputGroupAddonAlign::default(),
            holds: None,
            ruled: false,
            children: SmallVec::new(),
        }
    }

    /// Where it stands.
    pub fn align(mut self, align: InputGroupAddonAlign) -> Self {
        self.align = align;
        self
    }

    /// An icon.
    pub fn icon(self, icon: impl Into<Icon>) -> Self {
        self.child(icon.into())
    }

    /// A button.
    pub fn button(mut self, button: InputGroupButton) -> Self {
        self.holds = Some(Holds::Button);
        self.child(button)
    }

    /// A key.
    pub fn kbd(mut self, key: Kbd) -> Self {
        self.holds.get_or_insert(Holds::Key);
        self.child(KeyInGroup(key))
    }

    /// Whether a line parts it from the text, for a row over it or under it (`border-b`,
    /// `border-t`).
    pub fn ruled(mut self, ruled: bool) -> Self {
        self.ruled = ruled;
        self
    }
}

/// `[&>kbd]:rounded-[calc(var(--radius)-5px)]`
#[derive(IntoElement)]
struct KeyInGroup(Kbd);

impl RenderOnce for KeyInGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let corner = (tokens::rounded_lg(cx) - px(5.)).max(px(0.));
        dressed(self.0, |key| key.rounded(corner))
    }
}

impl RenderOnce for InputGroupAddon {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use InputGroupAddonAlign as Align;
        let (size, line) = TEXT_SM;
        let c = colors(cx).clone();
        // `has-[>button]:ml-[-0.3rem] has-[>kbd]:ml-[-0.15rem]`
        let closer = match self.holds {
            None => px(0.),
            Some(Holds::Button) => -rem(0.3),
            Some(Holds::Key) => -rem(0.15),
        };
        // `flex h-auto cursor-text items-center justify-center gap-2 py-1.5 text-sm font-medium
        // text-muted-foreground select-none`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .flex_row_dir(cx)
                .cursor_text()
                .items_center()
                .gap(rem(0.5))
                .py(rem(0.375))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.muted_foreground)
                .map(|base| match self.align {
                    // `pl-2`, `pr-2`
                    Align::InlineStart => base.justify_center().ps(rem(0.5), cx).ms(closer, cx),
                    Align::InlineEnd => base.justify_center().pe(rem(0.5), cx).me(closer, cx),
                    // `w-full justify-start px-2.5 pt-2 [.border-b]:pb-2`
                    Align::BlockStart => base
                        .w_full()
                        .px(rem(0.625))
                        .pt(rem(0.5))
                        .when(self.ruled, |base| {
                            base.pb(rem(0.5)).border_b_1().border_color(c.border)
                        }),
                    // `w-full justify-start px-2.5 pb-2 [.border-t]:pt-2`
                    Align::BlockEnd => base
                        .w_full()
                        .px(rem(0.625))
                        .pb(rem(0.5))
                        .when(self.ruled, |base| {
                            base.pt(rem(0.5)).border_t_1().border_color(c.border)
                        }),
                })
        })
        .children(self.children)
    }
}

/// How large an [`InputGroupButton`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputGroupButtonSize {
    /// 21 px, for beside the text.
    #[default]
    Xs,
    /// As high as the frame.
    Sm,
    /// [`Self::Xs`], square, for an icon alone.
    IconXs,
    /// [`Self::Sm`], square, for an icon alone.
    IconSm,
}

/// A button in the frame of a field.
///
/// shadcn: `InputGroupButton`.
#[derive(IntoElement)]
pub struct InputGroupButton {
    base: Button,
    size: InputGroupButtonSize,
    icon: Option<Icon>,
    children: SmallVec<[AnyElement; 1]>,
}
part!(InputGroupButton, children);
impl gpui_kit::StatefulInteractiveElement for InputGroupButton {}

impl InputGroupButton {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: Button::new(id).ghost(),
            size: InputGroupButtonSize::default(),
            icon: None,
            children: SmallVec::new(),
        }
    }

    /// How large it is.
    pub fn size(mut self, size: InputGroupButtonSize) -> Self {
        self.size = size;
        self
    }

    /// How it looks, where a ghost is not enough.
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.base = self.base.variant(variant);
        self
    }

    /// Its icon, before the words.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Its words, which assistive technology reads too.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.children.push(label.clone().into_any_element());
        self.accessibility_label(label)
    }

    /// The name assistive technology reads, for a button that is only an icon.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// It cannot be pressed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.base = self.base.disabled(disabled);
        self
    }

    /// What pressing it does.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_click(handler);
        self
    }

    /// Tab goes by it, from field to field.
    pub(crate) fn passed_by(mut self) -> Self {
        self.base = self.base.tab_stop(false);
        self
    }
}

impl RenderOnce for InputGroupButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use InputGroupButtonSize as Size;
        // `rounded-[calc(var(--radius)-3px)]`
        let corner = (tokens::rounded_lg(cx) - px(3.)).max(px(0.));
        let inside = |pad: Pixels, gap: Pixels, button: Button| button.px(pad).gap(gap);
        // `flex items-center gap-2 text-sm shadow-none`
        let button = dressed(self.base, |button| match self.size {
            // `h-6 gap-1 rounded-[calc(var(--radius)-3px)] px-1.5`
            Size::Xs => inside(rem(0.375), rem(0.25), button)
                .h(rem(1.5))
                .rounded(corner),
            Size::Sm => inside(rem(0.625), rem(0.5), button),
            // `size-6 rounded-[calc(var(--radius)-3px)] p-0`
            Size::IconXs => button.p_0().h(rem(1.5)).w(rem(1.5)).rounded(corner),
            // `size-8 p-0`
            Size::IconSm => button.p_0().h(rem(2.)).w(rem(2.)),
        });
        // `[&>svg:not([class*='size-'])]:size-3.5`
        let icon = if self.size == Size::Xs {
            rem(0.875)
        } else {
            tokens::ICON
        };
        button
            .children(self.icon.map(|it| it.size_unless_set(icon)))
            .children(self.children)
    }
}

/// The button that empties the field with the text in `state`.
pub(crate) fn clear_button(state: Entity<InputBaseState<InputMode>>, cx: &App) -> InputGroupButton {
    clear_with(
        move |window, cx| {
            state.update(cx, |state, cx| {
                state.clean(window, cx);
                state.focus(window, cx);
            });
        },
        cx,
    )
}

/// The button that empties a field in the way of `clears`.
pub(crate) fn clear_with(
    clears: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> InputGroupButton {
    InputGroupButton::new("clear")
        .size(InputGroupButtonSize::IconXs)
        .icon(IconName::X)
        .accessibility_label(typing::field_words(cx).clear)
        .on_click(move |_, window, cx| clears(window, cx))
        .passed_by()
}

/// Words beside the text of a group.
///
/// shadcn: `InputGroupText`.
#[derive(IntoElement)]
pub struct InputGroupText {
    base: Div,
}
part!(InputGroupText);

impl InputGroupText {
    /// None yet.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for InputGroupText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `flex items-center gap-2 text-sm text-muted-foreground`
        dressed(self.base, |base| {
            base.flex()
                .items_center()
                .gap(rem(0.5))
                .text_size(size)
                .line_height(line)
                .text_color(colors(cx).muted_foreground)
        })
    }
}
