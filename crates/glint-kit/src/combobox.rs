//! `combobox`: a field that finds one of many answers by what is typed.
//!
//! ```ignore
//! Combobox::new("framework")
//!     .accessibility_label("Framework")
//!     .placeholder("Select a framework")
//!     .options(frameworks.iter().map(|it| ComboboxOption::new(it.id.clone()).label(it.name.clone())))
//!     .value(self.framework.clone())
//!     .on_value_change(cx.listener(|this, value: &[SharedString], _, cx| this.set(value, cx)))
//! ```
//!
//! It is one of three: a field with its list under it; with [`Combobox::chips`], a field that keeps
//! what is chosen in it, as chips; with [`Combobox::trigger`], a button, and the field is at the
//! top of the list it opens. The parts are here too, for a list that something else drives.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::input::{
    Backspace, Delete, Enter, Escape, InputEvent, InputMode, InputState, MoveDown, MoveLeft,
    MoveRight, MoveUp,
};
use gpui_kit::base::{LayoutDirection, LogicalStyledExt as _, POPUP_PRIORITY};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, AvailableSpace, Bounds, Context, Div, ElementId,
    Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Pixels, RenderOnce, Role, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement, StyleRefinement, Styled, Subscription,
    TestSupportExt as _, Window, anchored, canvas, deferred, div, point, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::{Button, ButtonSize};
use crate::chosen::{Chosen, Settle, chooses, pressed};
use crate::input_group::{
    InputGroup, InputGroupAddon, InputGroupAddonAlign, InputGroupButton, InputGroupButtonSize,
    InputGroupInput, clear_with,
};
use crate::part::{Act, From, comes_in, dressed, own_corner, part};
use crate::select::LIST_CONTEXT;
use crate::separator::Separator;
use crate::tokens::{self, Elevation, TEXT_SM, TEXT_XS, colors, elevation, rem};
use crate::typing::{Typing, typing_methods};

/// `sideOffset={6}`
const SIDE_OFFSET: Pixels = px(6.);
/// Between the list and the edge of the window.
const WINDOW_MARGIN: Pixels = px(5.);
/// `p-1` of the list.
const PAD: Pixels = rem(0.25);
/// A row: `py-1` and a line of `text-sm`.
const ROW: Pixels = rem(1.75);
/// A heading: `py-1.5` and a line of `text-xs`.
const HEADING: Pixels = rem(1.75);
/// A line between two groups: `my-1 h-px`.
const LINE: Pixels = px(8.);
/// The words of an empty list: `py-2` and a line of `text-sm`.
const EMPTY: Pixels = rem(2.25);
/// The field over the rows: `m-1 mb-0 h-8`.
const FIELD: Pixels = rem(2.25);
/// `max-h-[min(calc(--spacing(72)---spacing(9)),calc(var(--available-height)---spacing(9)))]`
const MOST: Pixels = rem(18. - 2.25);

/// A field that finds an answer, in its frame: with a button that opens the list, and with one
/// that lets go of what is chosen.
///
/// shadcn: `ComboboxInput`.
#[derive(IntoElement)]
pub struct ComboboxInput {
    base: Div,
    typing: Typing<InputMode>,
    show_trigger: bool,
    clears: Option<Act>,
    toggles: Option<Act>,
    in_content: bool,
}
part!(ComboboxInput, styled);
typing_methods!(ComboboxInput);

impl ComboboxInput {
    /// The text in `state`.
    pub fn new(state: &Entity<InputState>) -> Self {
        let mut typing = Typing::new(state);
        typing.role = Some(Role::EditableComboBox);
        Self {
            base: div(),
            typing,
            show_trigger: true,
            clears: None,
            toggles: None,
            in_content: false,
        }
    }

    /// Whether it has the button that opens the list. One that lets go of what is chosen stands in
    /// its place.
    pub fn show_trigger(mut self, show: bool) -> Self {
        self.show_trigger = show;
        self
    }

    /// It is at the top of the list, over the rows.
    pub fn in_content(mut self, in_content: bool) -> Self {
        self.in_content = in_content;
        self
    }

    /// What the button that opens the list does.
    pub fn on_toggle(mut self, toggles: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.toggles = Some(Rc::new(toggles));
        self
    }

    /// There is something chosen, and this lets go of it.
    ///
    /// shadcn: `ComboboxClear`.
    pub fn on_clear(mut self, clears: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.clears = Some(Rc::new(clears));
        self
    }
}

impl RenderOnce for ComboboxInput {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let disabled = self.typing.disabled;
        let muted = colors(cx).muted_foreground;
        // `group-has-data-[slot=combobox-clear]/input-group:hidden`
        let beside = match (self.clears, self.show_trigger) {
            (Some(clears), _) => Some(
                clear_with(move |window, cx| clears(window, cx), cx)
                    .debug_selector(|| "input-group-clear".into())
                    .disabled(disabled),
            ),
            (None, true) => Some(
                InputGroupButton::new("combobox-trigger")
                    .size(InputGroupButtonSize::IconXs)
                    // `size-4 text-muted-foreground`
                    .icon(Icon::new(IconName::ChevronDown).size(rem(1.)).color(muted))
                    .debug_selector(|| "combobox-trigger".into())
                    .disabled(disabled)
                    .passed_by()
                    .when_some(self.toggles, |button, toggles| {
                        button.on_click(move |_, window, cx| toggles(window, cx))
                    }),
            ),
            (None, false) => None,
        };
        // `w-auto`; in the list `m-1 mb-0 h-8 border-input/30 bg-input/30`
        let mut base = self.base;
        let own = std::mem::take(base.style());
        let mut base = base.when(self.in_content, |base| {
            base.w_auto().flex_none().mx(PAD).mt(PAD)
        });
        gpui_kit::Refineable::refine(base.style(), &own);
        InputGroup::around(base, false)
            .when(self.in_content, InputGroup::in_command)
            .input(InputGroupInput::of(self.typing))
            // The original has this around the buttons even when there are none.
            .addon(
                InputGroupAddon::new()
                    .align(InputGroupAddonAlign::InlineEnd)
                    .when_some(beside, InputGroupAddon::button),
            )
    }
}

/// The button of a combobox that is not typed in itself: [`Button`] with a chevron at its end.
///
/// shadcn: `ComboboxTrigger`.
#[derive(IntoElement)]
pub struct ComboboxTrigger {
    base: Button,
}

impl ComboboxTrigger {
    /// Dresses `button`, whose child is a [`ComboboxValue`].
    pub fn new(button: Button) -> Self {
        Self { base: button }
    }
}

impl RenderOnce for ComboboxTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `pointer-events-none size-4 text-muted-foreground`
        let chevron = Icon::new(IconName::ChevronDown)
            .size(rem(1.))
            .color(colors(cx).muted_foreground);
        self.base.child(chevron)
    }
}

/// What is chosen, in words, or what to choose.
///
/// shadcn: `ComboboxValue`.
#[derive(IntoElement)]
pub struct ComboboxValue {
    base: Div,
}
part!(ComboboxValue);

impl ComboboxValue {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ComboboxValue {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        dressed(self.base, |base| base.min_w_0().truncate())
    }
}

/// The surface of the list.
///
/// shadcn: `ComboboxContent`.
#[derive(IntoElement)]
pub struct ComboboxContent {
    base: Div,
    from: Option<From>,
}
part!(ComboboxContent);

impl ComboboxContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            from: None,
        }
    }

    /// It slides in `from` there as it opens.
    fn from(mut self, from: From) -> Self {
        self.from = Some(from);
        self
    }
}

impl RenderOnce for ComboboxContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let shadow = elevation(Elevation::Md, cx);
        // `relative overflow-hidden rounded-lg bg-popover text-popover-foreground shadow-md ring-1
        // ring-foreground/10 duration-100`
        let surface = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded(tokens::rounded_lg(cx))
                .bg(c.popover)
                .text_color(c.popover_foreground)
                .shadow(shadow.clone())
        });
        match self.from {
            None => surface.into_any_element(),
            Some(from) => comes_in(
                surface,
                "combobox-enter",
                move || from,
                shadow,
                tokens::ENTER,
                cx,
            ),
        }
    }
}

/// The rows, which scroll when there are more than fit.
///
/// shadcn: `ComboboxList`.
#[derive(IntoElement)]
pub struct ComboboxList {
    base: Stateful<Div>,
    children: SmallVec<[AnyElement; 4]>,
}
part!(ComboboxList, children);
impl StatefulInteractiveElement for ComboboxList {}

impl ComboboxList {
    /// An empty one, which has no height.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            children: SmallVec::new(),
        }
    }
}

impl RenderOnce for ComboboxList {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let empty = self.children.is_empty();
        // `no-scrollbar overflow-y-auto overscroll-contain p-1 data-empty:p-0`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .max_h(MOST)
                .overflow_y_scroll()
                .when(!empty, |base| base.p(PAD))
        })
        .test_support()
        .role(Role::ListBox)
        .children(self.children)
    }
}

/// An answer to choose.
///
/// shadcn: `ComboboxItem`.
#[derive(IntoElement)]
pub struct ComboboxItem {
    base: Stateful<Div>,
    chosen: bool,
    highlighted: bool,
    disabled: bool,
}
part!(ComboboxItem);
impl StatefulInteractiveElement for ComboboxItem {}

impl ComboboxItem {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            chosen: false,
            highlighted: false,
            disabled: false,
        }
    }

    /// Whether it is chosen: it has a tick.
    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    /// Whether ↵ chooses it.
    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }

    /// It cannot be chosen now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for ComboboxItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let (size, line) = TEXT_SM;
        // `relative flex w-full cursor-default items-center gap-2 rounded-md py-1 pr-8 pl-1.5
        // text-sm select-none data-highlighted:bg-accent
        // data-highlighted:text-accent-foreground data-disabled:opacity-50`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .flex_row_dir(cx)
                .w_full()
                .items_center()
                .gap(rem(0.5))
                .min_h(ROW)
                .py(rem(0.25))
                .ps(rem(0.375), cx)
                .pe(rem(2.), cx)
                .rounded(tokens::rounded_md(cx))
                .text_size(size)
                .line_height(line)
                .cursor_default()
                .when(self.highlighted, |base| {
                    base.bg(c.accent).text_color(c.accent_foreground)
                })
                .when(self.disabled, |base| base.opacity(0.5))
        })
        .test_support()
        .role(Role::ListBoxOption)
        .aria_selected(self.chosen)
        .when(self.chosen, |base| {
            // `absolute right-2 flex size-4 items-center justify-center`
            let tick = div()
                .absolute()
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(Icon::new(IconName::Check));
            base.child(if LayoutDirection::global(cx).is_rtl() {
                tick.left(rem(0.5))
            } else {
                tick.right(rem(0.5))
            })
        })
    }
}

/// Answers that belong together, under a [`ComboboxLabel`].
///
/// shadcn: `ComboboxGroup`.
#[derive(IntoElement)]
pub struct ComboboxGroup {
    base: Div,
}
part!(ComboboxGroup);

impl ComboboxGroup {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ComboboxGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        dressed(self.base, |base| base.flex().flex_none().flex_col())
    }
}

/// The name of a group.
///
/// shadcn: `ComboboxLabel`.
#[derive(IntoElement)]
pub struct ComboboxLabel {
    base: Div,
}
part!(ComboboxLabel);

impl ComboboxLabel {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ComboboxLabel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_XS;
        // `px-2 py-1.5 text-xs text-muted-foreground`
        dressed(self.base, |base| {
            base.flex_none()
                .px(rem(0.5))
                .py(rem(0.375))
                .min_h(HEADING)
                .text_size(size)
                .line_height(line)
                .whitespace_nowrap()
                .text_color(colors(cx).muted_foreground)
        })
    }
}

/// What the list says when nothing is found.
///
/// shadcn: `ComboboxEmpty`.
#[derive(IntoElement)]
pub struct ComboboxEmpty {
    base: Div,
}
part!(ComboboxEmpty);

impl ComboboxEmpty {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ComboboxEmpty {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `flex w-full justify-center py-2 text-center text-sm text-muted-foreground`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .w_full()
                .justify_center()
                .py(rem(0.5))
                .text_center()
                .text_size(size)
                .line_height(line)
                .text_color(colors(cx).muted_foreground)
        })
    }
}

/// A line between two groups.
///
/// shadcn: `ComboboxSeparator`.
#[derive(IntoElement)]
pub struct ComboboxSeparator {
    base: Div,
}
part!(ComboboxSeparator, styled);

impl ComboboxSeparator {
    /// The line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ComboboxSeparator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `-mx-1 my-1 h-px bg-border`
        dressed(self.base, |base| {
            base.flex_none().mx(-PAD).my((LINE - px(1.)) / 2.).h(px(1.))
        })
        .child(Separator::new())
    }
}

/// The frame of a field that keeps what is chosen in it: chips, and a line to type in after them.
///
/// shadcn: `ComboboxChips`.
#[derive(IntoElement)]
pub struct ComboboxChips {
    base: Div,
    chips: SmallVec<[ComboboxChip; 4]>,
    input: Option<ComboboxChipsInput>,
}
part!(ComboboxChips, styled);

impl ComboboxChips {
    /// One with nothing in it.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            chips: SmallVec::new(),
            input: None,
        }
    }

    /// One of what is chosen.
    pub fn chip(mut self, chip: ComboboxChip) -> Self {
        self.chips.push(chip);
        self
    }

    /// The line to type in.
    pub fn input(mut self, input: ComboboxChipsInput) -> Self {
        self.input = Some(input);
        self
    }
}

impl RenderOnce for ComboboxChips {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let (size, line) = TEXT_SM;
        let corner = own_corner(&mut self.base, tokens::rounded_lg(cx), window);
        let typing = self.input.as_ref().map(|input| &input.typing);
        let focused = typing.is_some_and(|typing| typing.is_focused(window, cx));
        let invalid = typing.is_some_and(|typing| typing.invalid);
        let (border, ring) = if invalid {
            // `has-aria-invalid:border-destructive has-aria-invalid:ring-3
            // has-aria-invalid:ring-destructive/20 dark:has-aria-invalid:border-destructive/50
            // dark:has-aria-invalid:ring-destructive/40`
            let (border, ring) = tokens::refused(cx);
            (border, Some(ring))
        } else if focused {
            // `focus-within:border-ring focus-within:ring-3 focus-within:ring-ring/50`
            (c.ring, Some(c.ring.opacity(0.5)))
        } else {
            (c.input, None)
        };
        // `bg-transparent dark:bg-input/30`
        let fill = if tokens::is_dark(cx) {
            c.input.opacity(0.3)
        } else {
            gpui_kit::transparent_black()
        };
        // `has-data-[slot=combobox-chip]:px-1`
        let pad = if self.chips.is_empty() {
            rem(0.625)
        } else {
            rem(0.25)
        };
        // `flex min-h-8 flex-wrap items-center gap-1 rounded-lg border border-input
        // bg-clip-padding px-2.5 py-1 text-sm`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_wrap()
                .flex_row_dir(cx)
                .items_center()
                .gap(rem(0.25))
                .min_h(rem(2.))
                .px(pad)
                .py(rem(0.25))
                .rounded(corner)
                .border_1()
                .border_color(border)
                .text_size(size)
                .line_height(line)
        })
        // `bg-clip-padding`: the fill ends where the border starts.
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded((corner - px(1.)).max(px(0.)))
                .bg(fill),
        )
        .children(self.chips)
        .children(self.input)
        .children(ring.map(|color| tokens::ring_line(px(3.), color, corner)))
    }
}

/// One of what is chosen, in a field with chips.
///
/// shadcn: `ComboboxChip`.
#[derive(IntoElement)]
pub struct ComboboxChip {
    base: Stateful<Div>,
    label: SharedString,
    disabled: bool,
    focused: bool,
    show_remove: bool,
    remove_label: SharedString,
    removes: Option<Act>,
}
part!(ComboboxChip, styled);

impl ComboboxChip {
    /// A chip that says `label`, with a button that takes it out.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            base: div().id(id),
            label: label.into(),
            disabled: false,
            focused: false,
            show_remove: true,
            remove_label: "Remove".into(),
            removes: None,
        }
    }

    /// It cannot be taken out now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The keyboard is on it: ⌫ takes it out.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Whether it has the button.
    pub fn show_remove(mut self, show: bool) -> Self {
        self.show_remove = show;
        self
    }

    /// The name of the button for assistive technology, before what the chip says.
    pub fn remove_label(mut self, label: impl Into<SharedString>) -> Self {
        self.remove_label = label.into();
        self
    }

    /// What the button does.
    pub fn on_remove(mut self, removes: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.removes = Some(Rc::new(removes));
        self
    }
}

impl RenderOnce for ComboboxChip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let (size, line) = TEXT_XS;
        let corner = tokens::rounded_sm(cx);
        let pad = rem(0.375);
        // `flex h-[calc(--spacing(5.25))] w-fit items-center justify-center gap-1 rounded-sm
        // bg-muted px-1.5 text-xs font-medium whitespace-nowrap text-foreground
        // has-disabled:cursor-not-allowed has-disabled:opacity-50
        // has-data-[slot=combobox-chip-remove]:pr-0`
        let chip = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .flex_row_dir(cx)
                .items_center()
                .justify_center()
                .gap(rem(0.25))
                .h(rem(1.3125))
                .rounded(corner)
                .bg(c.muted)
                .ps(pad, cx)
                .pe(if self.show_remove { px(0.) } else { pad }, cx)
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.foreground)
                .whitespace_nowrap()
                .when(self.disabled, |base| base.cursor_not_allowed().opacity(0.5))
        })
        .child(self.label.clone())
        .when(self.focused, |chip| {
            chip.child(tokens::ring_line(px(2.), c.ring.opacity(0.5), corner))
        });
        if !self.show_remove {
            return chip.into_any_element();
        }
        let label = format!("{} {}", self.remove_label, self.label);
        let removes = self.removes;
        // `-ml-1 opacity-50 hover:opacity-100`
        chip.child(
            div()
                .debug_selector(|| "combobox-chip-remove".into())
                .id("remove")
                .flex_none()
                .ms(-rem(0.25), cx)
                .opacity(0.5)
                .hover(|base| base.opacity(1.))
                .child(
                    Button::new("remove")
                        .ghost()
                        .size(ButtonSize::IconXs)
                        .icon(IconName::X)
                        .accessibility_label(label)
                        .disabled(self.disabled)
                        .tab_stop(false)
                        .on_click(move |_, window, cx| {
                            if let Some(removes) = &removes {
                                removes(window, cx);
                            }
                        }),
                ),
        )
        .into_any_element()
    }
}

/// The line to type in after the chips.
///
/// shadcn: `ComboboxChipsInput`.
#[derive(IntoElement)]
pub struct ComboboxChipsInput {
    base: Div,
    typing: Typing<InputMode>,
}
part!(ComboboxChipsInput, styled);
typing_methods!(ComboboxChipsInput);

impl ComboboxChipsInput {
    /// The text in `state`.
    pub fn new(state: &Entity<InputState>) -> Self {
        let mut typing = Typing::new(state);
        typing.role = Some(Role::EditableComboBox);
        Self {
            base: div(),
            typing,
        }
    }
}

impl RenderOnce for ComboboxChipsInput {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (_, line) = TEXT_SM;
        // `min-w-16 flex-1 outline-none`
        dressed(self.base, |base| {
            base.flex().flex_1().flex_row_dir(cx).min_w(rem(4.)).h(line)
        })
        .child(InputGroupInput::of(self.typing).in_one_piece().p_0())
    }
}

/// Draws what an answer shows in place of its words.
type Draw = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// One of the answers of a [`Combobox`].
#[derive(Clone)]
pub struct ComboboxOption {
    value: SharedString,
    label: Option<SharedString>,
    icon: Option<Icon>,
    disabled: bool,
    content: Option<Draw>,
}

impl ComboboxOption {
    /// The answer `value`, which says what it is.
    pub fn new(value: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: None,
            icon: None,
            disabled: false,
            content: None,
        }
    }

    /// What it says, and what typing finds, where that is not the value.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// An icon before the words.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// It cannot be chosen now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What its row shows in place of its icon and its words, one line high.
    pub fn content<E: IntoElement>(
        mut self,
        content: impl Fn(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.content = Some(Rc::new(move |window, cx| {
            content(window, cx).into_any_element()
        }));
        self
    }

    fn says(&self) -> &SharedString {
        self.label.as_ref().unwrap_or(&self.value)
    }
}

/// What a list has from its top to its bottom.
#[derive(Clone)]
enum Entry {
    Option(ComboboxOption),
    Heading(SharedString),
    Line,
}

/// What a combobox is typed in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Field,
    Chips,
    /// A button; the field is in the list.
    Button,
}

/// A field that finds one of many answers, or a few of them, by what is typed.
///
/// Styling it styles the field, or the button.
///
/// shadcn: `Combobox`.
#[derive(IntoElement)]
pub struct Combobox {
    id: ElementId,
    style: StyleRefinement,
    form: Form,
    button: Option<Button>,
    entries: Vec<Entry>,
    chosen: Chosen,
    placeholder: SharedString,
    search_placeholder: Option<SharedString>,
    remove_label: SharedString,
    empty: SharedString,
    label: Option<SharedString>,
    show_trigger: bool,
    show_clear: bool,
    auto_highlight: bool,
    disabled: bool,
    readonly: bool,
    invalid: bool,
}
chooses!(Combobox);

impl Styled for Combobox {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Combobox {
    /// One with nothing to choose yet.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            form: Form::Field,
            button: None,
            entries: Vec::new(),
            chosen: Chosen::default(),
            placeholder: SharedString::default(),
            search_placeholder: None,
            remove_label: "Remove".into(),
            empty: "No items found.".into(),
            label: None,
            show_trigger: true,
            show_clear: false,
            auto_highlight: true,
            disabled: false,
            readonly: false,
            invalid: false,
        }
    }

    /// Many can be chosen, and the field keeps them as chips.
    ///
    /// shadcn: `useComboboxAnchor`: the list stands under the chips.
    pub fn chips(mut self) -> Self {
        self.form = Form::Chips;
        self.chosen.multiple = true;
        self
    }

    /// It is this button, which says what is chosen; the field is at the top of the list.
    pub fn trigger(mut self, button: Button) -> Self {
        self.form = Form::Button;
        self.button = Some(button);
        self
    }

    /// An answer more.
    pub fn option(mut self, option: ComboboxOption) -> Self {
        self.entries.push(Entry::Option(option));
        self
    }

    /// Answers more.
    ///
    /// shadcn: `ComboboxCollection`.
    pub fn options(mut self, options: impl IntoIterator<Item = ComboboxOption>) -> Self {
        self.entries.extend(options.into_iter().map(Entry::Option));
        self
    }

    /// The name of the answers after it. It goes when none of them is found.
    pub fn heading(mut self, heading: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Heading(heading.into()));
        self
    }

    /// A line between the answers before it and after it.
    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Line);
        self
    }

    /// What it says while nothing is chosen.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// What the field in the list of a [`Self::trigger`] says while it is empty.
    pub fn search_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.search_placeholder = Some(placeholder.into());
        self
    }

    /// What the list says when nothing is found: "No items found." otherwise.
    pub fn empty(mut self, words: impl Into<SharedString>) -> Self {
        self.empty = words.into();
        self
    }

    /// The name of the button of a chip, before what the chip says: "Remove" otherwise.
    pub fn remove_label(mut self, label: impl Into<SharedString>) -> Self {
        self.remove_label = label.into();
        self
    }

    /// Whether the field has the button that opens the list.
    pub fn show_trigger(mut self, show: bool) -> Self {
        self.show_trigger = show;
        self
    }

    /// Whether there is a button that lets go of what is chosen, while something is.
    pub fn show_clear(mut self, show: bool) -> Self {
        self.show_clear = show;
        self
    }

    /// Whether typing goes to the first answer it finds, so that ↵ chooses it.
    pub fn auto_highlight(mut self, highlight: bool) -> Self {
        self.auto_highlight = highlight;
        self
    }

    /// Nothing can be chosen now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What is chosen can be read, and not changed.
    pub fn readonly(mut self, readonly: bool) -> Self {
        self.readonly = readonly;
        self
    }

    /// What is chosen was refused (`aria-invalid`).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// What it is to choose, for assistive technology.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// What a combobox was told when it was drawn last: what its keys and its text act on.
struct Told {
    form: Form,
    entries: Rc<[Entry]>,
    chosen: Vec<SharedString>,
    multiple: bool,
    auto_highlight: bool,
    /// Nothing can be chosen, by anything.
    refuses: bool,
    settle: Settle,
}

impl Told {
    /// The answers, in their order.
    fn options(&self) -> impl Iterator<Item = &ComboboxOption> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Option(option) => Some(option),
            _ => None,
        })
    }

    /// What the answer with this value says: its value, when there is no such answer.
    fn says(&self, value: &SharedString) -> SharedString {
        let known = self.options().find(|option| option.value == *value);
        known.map_or_else(|| value.clone(), |option| option.says().clone())
    }

    /// What the field says by itself.
    fn words(&self) -> SharedString {
        match (self.form, self.chosen.first()) {
            (Form::Field, Some(value)) if !self.multiple => self.says(value),
            _ => SharedString::default(),
        }
    }
}

/// The entries that `query` finds. A heading and a line stay only between answers that do.
fn found(entries: &[Entry], query: &str) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return entries.to_vec();
    }
    let mut found = Vec::new();
    let (mut line, mut heading) = (false, None);
    for entry in entries {
        match entry {
            Entry::Line => {
                line = !found.is_empty();
                heading = None;
            }
            Entry::Heading(_) => heading = Some(entry.clone()),
            Entry::Option(option) if option.says().to_lowercase().contains(&query) => {
                if std::mem::take(&mut line) {
                    found.push(Entry::Line);
                }
                found.extend(heading.take());
                found.push(entry.clone());
            }
            Entry::Option(_) => {}
        }
    }
    found
}

/// What a combobox remembers from one frame to the next.
struct ComboboxState {
    input: Entity<InputState>,
    open: bool,
    /// The text is what the person typed, not what is chosen.
    typed: bool,
    /// The answer ↵ chooses.
    active: Option<SharedString>,
    /// The chip that the keyboard is on.
    chip: Option<usize>,
    trigger: FocusHandle,
    scroll: ScrollHandle,
    /// The active row has to be brought into view.
    reveals: bool,
    told: Option<Rc<Told>>,
    _heard: Subscription,
}

impl ComboboxState {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let heard = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::Change => this.is_typed_in(window, cx),
            InputEvent::Blur => this.close(window, cx),
            _ => {}
        });
        Self {
            input,
            open: false,
            typed: false,
            active: None,
            chip: None,
            trigger: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            reveals: false,
            told: None,
            _heard: heard,
        }
    }

    /// What is in the list now.
    fn found(&self, cx: &App) -> Vec<Entry> {
        let Some(told) = &self.told else {
            return Vec::new();
        };
        // A field that says what is chosen shows every answer until it is typed in.
        let query = if self.typed {
            self.input.read(cx).value()
        } else {
            SharedString::default()
        };
        found(&told.entries, &query)
    }

    /// Those of them that can be chosen.
    fn choices(&self, cx: &App) -> Vec<SharedString> {
        self.found(cx)
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Option(option) if !option.disabled => Some(option.value),
                _ => None,
            })
            .collect()
    }

    fn is_typed_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(told) = self.told.clone() else {
            return;
        };
        self.typed = true;
        self.chip = None;
        let text = self.input.read(cx).value();
        // A field that says what is chosen, and says nothing now: nothing is chosen.
        if text.is_empty() && told.form == Form::Field && !told.multiple && !told.chosen.is_empty()
        {
            let settle = told.settle.clone();
            window.defer(cx, move |window, cx| settle(Vec::new(), window, cx));
        }
        let asks = !text.trim().is_empty();
        self.open |= asks && !told.refuses;
        self.active = self
            .choices(cx)
            .into_iter()
            .next()
            .filter(|_| asks && told.auto_highlight);
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(told) = self.told.clone().filter(|told| !told.refuses) else {
            return;
        };
        self.input.update(cx, |input, cx| input.focus(window, cx));
        if self.open {
            return;
        }
        self.open = true;
        self.chip = None;
        self.active = told.chosen.first().cloned();
        self.scroll = ScrollHandle::new();
        self.reveals = true;
        cx.notify();
    }

    /// Closes the list. What was typed and not chosen goes with it.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chip = None;
        self.active = None;
        self.open = false;
        if std::mem::take(&mut self.typed) {
            let words = self.told.as_ref().map(|told| told.words());
            self.says(words.unwrap_or_default(), window, cx);
        }
        cx.notify();
    }

    /// Closes it, and the button has the keyboard again.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        if self
            .told
            .as_ref()
            .is_some_and(|told| told.form == Form::Button)
        {
            self.trigger.focus(window, cx);
        }
    }

    fn says(&mut self, words: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).value() != words {
            self.input
                .update(cx, |input, cx| input.set_value(words, window, cx));
        }
    }

    /// Goes to the next answer, or the one before. Past the last there is none for a step: the
    /// keyboard is back in the text.
    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            self.open(window, cx);
            if self.active.is_some() {
                return;
            }
        }
        let choices = self.choices(cx);
        let at = self
            .active
            .as_ref()
            .and_then(|active| choices.iter().position(|value| value == active));
        let to = match at {
            Some(at) => at.checked_add_signed(by),
            None if by > 0 => Some(0),
            None => choices.len().checked_sub(1),
        };
        self.active = to.and_then(|to| choices.get(to)).cloned();
        self.reveals = true;
        cx.notify();
    }

    /// Chooses an answer, or lets go of one of many.
    fn choose(&mut self, value: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let Some(told) = self.told.clone().filter(|told| !told.refuses) else {
            return;
        };
        if !self.choices(cx).contains(value) {
            return;
        }
        if told.multiple {
            let next = pressed(told.chosen.clone(), value, true);
            // The rows stay where they are, but for what was typed: it has found what it was for.
            if self.typed && !self.input.read(cx).value().trim().is_empty() {
                if told.form == Form::Button {
                    self.typed = false;
                    self.says(SharedString::default(), window, cx);
                    self.active = Some(value.clone());
                    self.reveals = true;
                    cx.notify();
                } else {
                    self.close(window, cx);
                }
            }
            self.settle(&told, next, window, cx);
        } else {
            if told.form == Form::Field {
                self.says(told.says(value), window, cx);
            }
            // The text is what is chosen: closing has nothing to put back.
            self.typed = false;
            if told.form == Form::Button {
                self.says(SharedString::default(), window, cx);
            }
            self.leave(window, cx);
            if !told.chosen.contains(value) {
                self.settle(&told, vec![value.clone()], window, cx);
            }
        }
    }

    /// Tells the owner once this is done with: the owner may read it, or draw it anew.
    fn settle(
        &self,
        told: &Told,
        next: Vec<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settle = told.settle.clone();
        window.defer(cx, move |window, cx| settle(next, window, cx));
    }

    /// Takes a chip out.
    fn remove(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(told) = self.told.clone().filter(|told| !told.refuses) else {
            return;
        };
        if ix < told.chosen.len() {
            let mut next = told.chosen.clone();
            next.remove(ix);
            self.settle(&told, next, window, cx);
        }
    }

    /// Lets go of everything, and of what was typed.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(told) = self.told.clone().filter(|told| !told.refuses) else {
            return;
        };
        self.typed = false;
        self.active = None;
        self.chip = None;
        self.says(SharedString::default(), window, cx);
        if !told.chosen.is_empty() {
            self.settle(&told, Vec::new(), window, cx);
        }
        cx.notify();
    }

    /// Whether ⌫ and ← are for the chips: there is nothing before the caret.
    fn is_at_start(&self, cx: &App) -> bool {
        self.input.read(cx).selected_range() == (0..0)
    }

    /// Goes along the chips, `by` further. Says whether the key was for them.
    fn walk(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let count = match &self.told {
            Some(told) if told.form == Form::Chips && !told.refuses => told.chosen.len(),
            _ => return false,
        };
        let to = match self.chip {
            None if by < 0 && self.is_at_start(cx) => count.checked_sub(1),
            None => return false,
            Some(at) => Some(at.saturating_add_signed(by)).filter(|to| *to < count),
        };
        if to.is_none() && self.chip.is_none() {
            return false;
        }
        self.chip = to;
        cx.notify();
        true
    }

    /// ⌫ or Delete. Says whether the key was for the chips.
    fn erase(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(told) = &self.told else {
            return false;
        };
        let count = told.chosen.len();
        if told.form != Form::Chips || told.refuses || count == 0 {
            return false;
        }
        let empty = self.input.read(cx).value().is_empty();
        let ix = match self.chip {
            Some(ix) => ix,
            None if back && empty => count - 1,
            None => return false,
        };
        // The next one takes its place, and at the end the one before.
        self.chip = self.chip.and_then(|ix| Some(ix.min(count.checked_sub(2)?)));
        self.active = None;
        self.remove(ix, window, cx);
        cx.notify();
        true
    }
}

/// The keys of a combobox, on what is around its field. They are heard before the text hears them.
fn with_keys(around: Stateful<Div>, state: &Entity<ComboboxState>) -> Stateful<Div> {
    /// Hears `A`: `does` says whether it was for the combobox.
    macro_rules! hears {
        ($around:expr, $action:ty, $does:expr) => {{
            let state = state.clone();
            $around.capture_action(move |_: &$action, window, cx| {
                let does: fn(&mut ComboboxState, &mut Window, &mut Context<ComboboxState>) -> bool =
                    $does;
                if state.update(cx, |state, cx| does(state, window, cx)) {
                    cx.stop_propagation();
                }
            })
        }};
    }
    let around = hears!(around, MoveDown, |state, window, cx| {
        state.step(1, window, cx);
        true
    });
    let around = hears!(around, MoveUp, |state, window, cx| {
        state.step(-1, window, cx);
        true
    });
    let around = hears!(around, Enter, |state, window, cx| {
        match state.active.clone().filter(|_| state.open) {
            Some(active) => {
                state.choose(&active, window, cx);
                true
            }
            // Nothing to choose: the form around it may be done with.
            None => {
                state.leave(window, cx);
                false
            }
        }
    });
    let around = hears!(around, Escape, |state, window, cx| {
        if state.open {
            state.leave(window, cx);
            return true;
        }
        // Closed, it leaves the key to what it is in: the original lets go of what is chosen.
        false
    });
    let around = hears!(around, Backspace, |state, window, cx| {
        state.erase(true, window, cx)
    });
    let around = hears!(around, Delete, |state, window, cx| {
        state.erase(false, window, cx)
    });
    let around = hears!(around, MoveLeft, |state, _, cx| state.walk(-1, cx));
    let around = hears!(around, MoveRight, |state, _, cx| state.walk(1, cx));
    let state = state.clone();
    // A space is a letter only in a text that has one before it.
    around.capture_key_down(move |event: &KeyDownEvent, window, cx| {
        if event.keystroke.key != "space" || event.keystroke.modifiers.modified() {
            return;
        }
        state.update(cx, |state, cx| {
            if !state.open || !state.input.read(cx).value().is_empty() {
                return;
            }
            if let Some(active) = state.active.clone() {
                state.choose(&active, window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
        });
    })
}

impl RenderOnce for Combobox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state((self.id.clone(), "combobox"), cx, ComboboxState::new);
        let multiple = self.chosen.multiple;
        let (chosen, _, settle) = self.chosen.settled(&self.id, window, cx);
        let refuses = self.disabled || self.readonly;
        let told = Rc::new(Told {
            form: self.form,
            entries: self.entries.into(),
            chosen,
            multiple,
            auto_highlight: self.auto_highlight,
            refuses,
            settle,
        });
        let search = match self.form {
            Form::Button => self.search_placeholder.unwrap_or_default(),
            // `placeholder={values.length > 0 ? "" : …}` is the caller's in the original.
            _ => self.placeholder.clone(),
        };
        let (input, open, chip, trigger) = state.update(cx, |state, cx| {
            state.told = Some(told.clone());
            state.open &= !refuses;
            if !state.typed {
                state.says(told.words(), window, cx);
            }
            state.input.update(cx, |input, cx| {
                if *input.presentation().placeholder() != search {
                    input.set_placeholder(search, window, cx);
                }
            });
            (
                state.input.clone(),
                state.open,
                state.chip,
                state.trigger.clone(),
            )
        });
        let acts = |act: fn(&mut ComboboxState, &mut Window, &mut Context<ComboboxState>)| -> Act {
            let state = state.clone();
            Rc::new(move |window, cx| state.update(cx, |state, cx| act(state, window, cx)))
        };
        let opens = acts(ComboboxState::open);
        let toggles = acts(|state, window, cx| {
            if state.open {
                state.leave(window, cx);
            } else {
                state.open(window, cx);
            }
        });

        let popup = open.then(|| Popup {
            state: state.clone(),
            told: told.clone(),
            empty: self.empty,
            label: self.label.clone(),
        });
        let around = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_col()
            // An open list has Escape for itself.
            .when(open, |around| around.key_context(LIST_CONTEXT));
        let control = match self.form {
            Form::Field => {
                let mut field = ComboboxInput::new(&input)
                    .show_trigger(self.show_trigger)
                    .disabled(self.disabled)
                    .readonly(self.readonly)
                    .invalid(self.invalid);
                *field.style() = self.style;
                field.typing.name = self.label;
                field.typing.on_press = Some(opens);
                field.toggles = Some(toggles);
                field.clears = (self.show_clear && !told.chosen.is_empty())
                    .then(|| acts(ComboboxState::clear_and_type));
                field.into_any_element()
            }
            Form::Chips => {
                let mut line = ComboboxChipsInput::new(&input)
                    .disabled(self.disabled)
                    .readonly(self.readonly)
                    .invalid(self.invalid);
                line.typing.name = self.label;
                line.typing.on_press = Some(opens.clone());
                let mut chips = ComboboxChips::new().input(line);
                *chips.style() = self.style;
                for (ix, value) in told.chosen.iter().enumerate() {
                    let state = state.clone();
                    chips = chips.chip(
                        ComboboxChip::new(("combobox-chip", ix), told.says(value))
                            .debug_selector(move || format!("combobox-chip {ix}"))
                            .disabled(self.disabled)
                            .remove_label(self.remove_label.clone())
                            .focused(chip == Some(ix))
                            .on_remove(move |window, cx| {
                                state.update(cx, |state, cx| {
                                    state.remove(ix, window, cx);
                                    state.input.update(cx, |input, cx| input.focus(window, cx));
                                });
                            }),
                    );
                }
                // The frame is the text's own: a press beside the words is on them.
                div()
                    .when(!refuses, |frame| {
                        frame.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            if !window.default_prevented() {
                                opens(window, cx);
                                window.prevent_default();
                            }
                        })
                    })
                    .child(chips)
                    .into_any_element()
            }
            Form::Button => {
                let mut button = self.button.unwrap_or_else(|| Button::new("combobox"));
                gpui_kit::Refineable::refine(button.style(), &self.style);
                let words: Vec<_> = told.chosen.iter().map(|value| told.says(value)).collect();
                let words = if words.is_empty() {
                    self.placeholder
                } else {
                    words.join(", ").into()
                };
                let button = button
                    .disabled(self.disabled)
                    .open(open)
                    .track_focus(&trigger)
                    .when(self.invalid, |button| button.invalid(true))
                    .when_some(self.label, Button::accessibility_label)
                    .when(!self.readonly, |button| {
                        button.on_click(move |_, window, cx| toggles(window, cx))
                    })
                    .child(ComboboxValue::new().flex_1().text_left().child(words));
                let steps = state.clone();
                div()
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let key = &event.keystroke;
                        if key.modifiers.modified() || !matches!(key.key.as_str(), "down" | "up") {
                            return;
                        }
                        cx.stop_propagation();
                        steps.update(cx, |state, cx| {
                            if !state.open {
                                state.step(if key.key == "up" { -1 } else { 1 }, window, cx);
                            }
                        });
                    })
                    .child(ComboboxTrigger::new(button))
                    .into_any_element()
            }
        };
        with_keys(around, &state)
            .child(control)
            .children(popup.map(Popup::over))
    }
}

impl ComboboxState {
    /// The button with a cross: the field is empty, and has the keyboard.
    fn clear_and_type(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear(window, cx);
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }
}

/// The list of a combobox that is open.
struct Popup {
    state: Entity<ComboboxState>,
    told: Rc<Told>,
    empty: SharedString,
    label: Option<SharedString>,
}

/// Where the answers are in the list, from its top, and how high all of it is.
fn tops(entries: &[Entry]) -> (Vec<(SharedString, Pixels)>, Pixels) {
    let mut tops = Vec::new();
    let mut y = PAD;
    for entry in entries {
        match entry {
            Entry::Option(option) => {
                tops.push((option.value.clone(), y));
                y += ROW;
            }
            Entry::Heading(_) => y += HEADING,
            Entry::Line => y += LINE,
        }
    }
    (tops, y + PAD)
}

impl Popup {
    /// The list beside what this is a child of. It is made once that has its place: where it opens
    /// says how high it may be.
    fn over(self) -> impl IntoElement {
        canvas(
            move |control, window, cx| {
                let mut list = self.draw(control, window, cx);
                list.prepaint_as_root(control.origin, AvailableSpace::min_size(), window, cx);
                list
            },
            |_, mut list, window, cx| list.paint(window, cx),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn draw(self, control: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> AnyElement {
        let entries = self.state.read(cx).found(cx);
        let (tops, total) = tops(&entries);
        let field = if self.told.form == Form::Button {
            FIELD
        } else {
            px(0.)
        };
        let rows = if entries.is_empty() {
            EMPTY
        } else {
            total.min(MOST)
        };
        let under = window.viewport_size().height - WINDOW_MARGIN - control.bottom() - SIDE_OFFSET;
        let over = control.top() - SIDE_OFFSET - WINDOW_MARGIN;
        let below = field + rows <= under || under >= over;
        let room = if below { under } else { over };
        let height = rows.min(room - FIELD).max(ROW);
        let (corner, y, from) = if below {
            (Anchor::TopLeft, control.bottom() + SIDE_OFFSET, From::Above)
        } else {
            (Anchor::BottomLeft, control.top() - SIDE_OFFSET, From::Below)
        };
        let rtl = LayoutDirection::global(cx).is_rtl();
        let (corner, x) = match (rtl, corner) {
            (false, corner) => (corner, control.left()),
            (true, Anchor::TopLeft) => (Anchor::TopRight, control.right()),
            (true, _) => (Anchor::BottomRight, control.right()),
        };
        let (active, scroll, input) = self.state.update(cx, |state, _| {
            let at = tops
                .iter()
                .find(|(value, _)| Some(value) == state.active.as_ref());
            if let Some((_, top)) = at
                && std::mem::take(&mut state.reveals)
            {
                // `scroll-py-1`
                let last = (total - height).max(px(0.));
                let offset = -state.scroll.offset().y;
                let offset = offset.max(*top + ROW + PAD - height).min(*top - PAD);
                let offset = offset.min(last).max(px(0.));
                state.scroll.set_offset(point(px(0.), -offset));
            }
            (
                state.active.clone(),
                state.scroll.clone(),
                state.input.clone(),
            )
        });

        let mut list = ComboboxList::new("combobox-list")
            .max_h(height)
            .track_scroll(&scroll)
            .debug_selector(|| "combobox-list".into());
        let nothing = entries.is_empty();
        let mut group = ComboboxGroup::new();
        let mut grouped = false;
        for entry in entries {
            match entry {
                Entry::Line => {
                    if std::mem::take(&mut grouped) {
                        list = list.child(std::mem::replace(&mut group, ComboboxGroup::new()));
                    }
                    list = list.child(ComboboxSeparator::new());
                }
                Entry::Heading(words) => {
                    if std::mem::take(&mut grouped) {
                        list = list.child(std::mem::replace(&mut group, ComboboxGroup::new()));
                    }
                    group = group.child(ComboboxLabel::new().child(words));
                    grouped = true;
                }
                Entry::Option(option) => {
                    group = group.child(self.row(option, active.as_ref(), window, cx));
                    grouped = true;
                }
            }
        }
        if grouped {
            list = list.child(group);
        }

        let leaves = self.state.clone();
        // `w-(--anchor-width) min-w-[calc(var(--anchor-width)+--spacing(7))]
        // data-[chips=true]:min-w-(--anchor-width)`
        let wider = if self.told.form == Form::Chips {
            px(0.)
        } else {
            rem(1.75)
        };
        let search = (self.told.form == Form::Button).then(|| {
            let mut search = ComboboxInput::new(&input)
                .show_trigger(false)
                .in_content(true);
            search.typing.name = self.label.clone();
            with_keys(
                div().id("combobox-search").key_context(LIST_CONTEXT),
                &self.state,
            )
            .flex_none()
            .child(search)
        });
        let content = ComboboxContent::new()
            .from(from)
            .w(control.size.width + wider)
            .debug_selector(|| "combobox-content".into())
            .on_mouse_down_out(move |press, window, cx| {
                // What it stands beside opens and closes it by itself.
                if !control.contains(&press.position) {
                    leaves.update(cx, |state, cx| state.close(window, cx));
                }
            })
            // A press on a row leaves the keyboard with the text.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .children(search)
            .when(nothing, |content| {
                content.child(
                    ComboboxEmpty::new()
                        .debug_selector(|| "combobox-empty".into())
                        .child(self.empty.clone()),
                )
            })
            .child(list);
        deferred(
            anchored()
                .position(point(x, y))
                .anchor(corner)
                .snap_to_window_with_margin(WINDOW_MARGIN)
                .child(
                    div()
                        .occlude()
                        // It is a child of the control only in the tree.
                        .font_family(tokens::font(cx))
                        .child(content),
                ),
        )
        .with_priority(POPUP_PRIORITY)
        .into_any_element()
    }

    fn row(
        &self,
        option: ComboboxOption,
        active: Option<&SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> ComboboxItem {
        let (label, value, disabled) =
            (option.says().clone(), option.value.clone(), option.disabled);
        let (over, picks) = (self.state.clone(), self.state.clone());
        let entered = value.clone();
        let named = label.clone();
        ComboboxItem::new(ElementId::Name(format!("combobox-option {value}").into()))
            .debug_selector(move || format!("combobox-option {named}"))
            .chosen(self.told.chosen.contains(&value))
            .highlighted(active == Some(&value))
            .disabled(disabled)
            .aria_label(label.clone())
            .map(|row| match option.content {
                Some(content) => row.child(content(window, cx)),
                // Words that do not fit go on in the next line.
                None => row
                    .children(option.icon)
                    .child(div().flex_1().min_w_0().child(label)),
            })
            .when(!disabled, |row| {
                row.on_mouse_move(move |_, _, cx| {
                    if over.read(cx).active.as_ref() != Some(&entered) {
                        over.update(cx, |state, cx| {
                            state.active = Some(entered.clone());
                            cx.notify();
                        });
                    }
                })
                .on_click(move |_, window, cx| {
                    picks.update(cx, |state, cx| state.choose(&value, window, cx));
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<Entry> {
        let option = |label: &'static str| Entry::Option(ComboboxOption::new(label));
        vec![
            Entry::Heading("Fruit".into()),
            option("Apple"),
            option("Pear"),
            Entry::Line,
            Entry::Heading("Nuts".into()),
            option("Pecan"),
            Entry::Line,
            option("Rice"),
        ]
    }

    fn said(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| match entry {
                Entry::Option(option) => option.says().to_string(),
                Entry::Heading(words) => format!("# {words}"),
                Entry::Line => "--".into(),
            })
            .collect()
    }

    #[test]
    fn a_heading_and_a_line_go_with_the_answers_they_are_for() {
        let of = |query| said(&found(&entries(), query));
        assert_eq!(of(" PE "), ["# Fruit", "Pear", "--", "# Nuts", "Pecan"]);
        assert_eq!(of("rice"), ["Rice"]);
        assert_eq!(of("app"), ["# Fruit", "Apple"]);
        assert!(of("zzz").is_empty());
        assert_eq!(of("  ").len(), entries().len());
    }
}
