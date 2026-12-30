//! `select`: a button that opens a list to pick one from.
//!
//! ```ignore
//! Select::new("agent")
//!     .accessibility_label("Agent")
//!     .options(agents.iter().map(|agent| SelectOption::new(agent.name.clone())))
//!     .selected(self.agent)
//!     .on_change(cx.listener(|this, agent: &usize, _, cx| this.set_agent(*agent, cx)))
//! ```
//!
//! An open list lies over its button, the picked row over the picked words; where the window has
//! no room for that, it opens under the button or over it and scrolls. The parts are here too, for
//! a list that something else drives.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectUp};
use gpui_kit::base::{LogicalStyledExt as _, POPUP_PRIORITY, Select as BaseSelect};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, AvailableSpace, Bounds, Context, Div, ElementId, Entity, FocusHandle,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    Pixels, Point, RenderOnce, Role, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement, StyleRefinement, Styled, Subscription, TestSupportExt as _, Window,
    anchored, canvas, deferred, div, point, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::part::{Act, From, comes_in, dressed, own_corner, part};
use crate::separator::Separator;
use crate::tokens::{self, Elevation, TEXT_SM, TEXT_XS, colors, elevation, rem};

/// The key context of a list that is open. It has the keyboard, and Escape closes it alone.
pub const LIST_CONTEXT: &str = "SelectContent";

/// `sideOffset={4}`
const SIDE_OFFSET: Pixels = px(4.);
/// Between the list and the edge of the window.
const WINDOW_MARGIN: Pixels = px(8.);
/// `p-1` of a group.
const PAD: Pixels = rem(0.25);
/// A row: `py-1` and a line of `text-sm`.
const ROW: Pixels = rem(1.75);
/// A heading: `py-1` and a line of `text-xs`.
const HEADING: Pixels = rem(1.5);
/// A line between two groups: `my-1 h-px`.
const LINE: Pixels = px(8.);
/// A row that says there is more: `py-1` and an icon.
const ARROW: Pixels = rem(1.5);
/// How long the letters typed one after another make one word.
const TYPED_TOGETHER: Duration = Duration::from_millis(750);

/// How high the button of a select is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectSize {
    /// 24.5 px.
    Sm,
    /// 28 px, as a field is.
    #[default]
    Default,
}

/// How a trigger is just now.
#[derive(Clone, Copy, Default)]
struct TriggerNow {
    size: SelectSize,
    disabled: bool,
    invalid: bool,
    focused: bool,
    hovered: bool,
    placeholder: bool,
    /// It is words in a line, and not a control of its own ([`Select::in_text`]).
    in_text: bool,
}

/// The classes of `SelectTrigger`, on any element, around `value`.
fn trigger<E: Styled + gpui_kit::ParentElement + IntoElement>(
    mut base: E,
    now: TriggerNow,
    value: impl IntoIterator<Item = AnyElement>,
    window: &Window,
    cx: &App,
) -> E {
    let c = colors(cx).clone();
    let (size, line) = TEXT_SM;
    // `data-[size=default]:h-8 data-[size=sm]:h-7
    // data-[size=sm]:rounded-[min(var(--radius-md),10px)]`
    let (height, corner) = match now.size {
        SelectSize::Default => (rem(2.), tokens::rounded_lg(cx)),
        SelectSize::Sm => (rem(1.75), tokens::rounded_md(cx).min(px(10.))),
    };
    let corner = own_corner(&mut base, corner, window);
    // `bg-transparent dark:bg-input/30 dark:hover:bg-input/50`
    let fill: Hsla = match (tokens::is_dark(cx), now.hovered) {
        (false, _) => gpui_kit::transparent_black(),
        (true, false) => c.input.opacity(0.3),
        (true, true) => c.input.opacity(0.5),
    };
    let (refused_border, refused) = tokens::refused(cx);
    let (border, ring) = if now.invalid {
        // `aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20`
        (refused_border, Some(refused))
    } else if now.focused {
        // `focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50`
        (c.ring, Some(c.ring.opacity(0.5)))
    } else {
        (c.input, None)
    };
    // `data-placeholder:text-muted-foreground`
    let text = if now.placeholder {
        c.muted_foreground
    } else {
        c.foreground
    };
    if now.in_text {
        // The caption of a calendar: `flex items-center gap-1 rounded-(--cell-radius) text-sm
        // [&>svg]:size-3.5 [&>svg]:text-muted-foreground`. Its ring is the kit's: the original's
        // list takes the keyboard and shows nothing.
        let corner = tokens::rounded_md(cx);
        return dressed(base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .flex_row_dir(cx)
                .items_center()
                .gap(rem(0.25))
                .rounded(corner)
                .text_size(size)
                .line_height(line)
                .whitespace_nowrap()
                .when(now.disabled, |base| base.cursor_not_allowed().opacity(0.5))
        })
        .children(value)
        .child(
            Icon::new(IconName::ChevronDown)
                .size(rem(0.875))
                .color(c.muted_foreground),
        )
        .children(
            ring.map(|color| tokens::ring_line(px(3.), color, tokens::Outline::bare(corner))),
        );
    }
    // `flex w-fit items-center justify-between gap-1.5 rounded-lg border border-input
    // bg-transparent py-2 pr-2 pl-2.5 text-sm whitespace-nowrap select-none`
    dressed(base, |base| {
        base.relative()
            .flex()
            .flex_none()
            .flex_row_dir(cx)
            .items_center()
            .justify_between()
            .gap(rem(0.375))
            .h(height)
            .ps(rem(0.625), cx)
            .pe(rem(0.5), cx)
            .rounded(corner)
            .border_1()
            .border_color(border)
            .bg(fill)
            .text_size(size)
            .line_height(line)
            .text_color(text)
            .whitespace_nowrap()
            // `disabled:cursor-not-allowed disabled:opacity-50`
            .when(now.disabled, |base| base.cursor_not_allowed().opacity(0.5))
    })
    .children(value)
    // `size-4 text-muted-foreground`
    .child(Icon::new(IconName::ChevronDown).color(c.muted_foreground))
    .children(ring.map(|color| tokens::ring_line(px(3.), color, corner)))
}

/// The button of a select by itself, for a list that something else drives. [`Select`] has its own.
///
/// shadcn: `SelectTrigger`.
#[derive(IntoElement)]
pub struct SelectTrigger {
    base: Stateful<Div>,
    now: TriggerNow,
    focus: Option<FocusHandle>,
    children: SmallVec<[AnyElement; 1]>,
}
part!(SelectTrigger, children);
impl StatefulInteractiveElement for SelectTrigger {}

impl SelectTrigger {
    /// An empty one. What is picked is its child, a [`SelectValue`].
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            now: TriggerNow::default(),
            focus: None,
            children: SmallVec::new(),
        }
    }

    /// How high it is.
    pub fn size(mut self, size: SelectSize) -> Self {
        self.now.size = size;
        self
    }

    /// Nothing can be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.now.disabled = disabled;
        self
    }

    /// What is picked was refused (`aria-invalid`).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.now.invalid = invalid;
        self
    }

    /// Nothing is picked yet: its words say what to pick.
    pub fn placeholder(mut self, placeholder: bool) -> Self {
        self.now.placeholder = placeholder;
        self
    }

    /// Its focus.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self.base = self.base.track_focus(&focus.clone().tab_stop(true));
        self
    }
}

impl RenderOnce for SelectTrigger {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut now = self.now;
        now.focused = self
            .focus
            .is_some_and(|focus| focus.is_focused(window) && window.last_input_was_keyboard());
        let over = colors(cx).input.opacity(0.5);
        let hovers = tokens::is_dark(cx) && !now.disabled;
        trigger(self.base, now, self.children, window, cx)
            .when(hovers, |base| base.hover(move |base| base.bg(over)))
    }
}

/// What is picked, in the button: words, and an icon before them.
///
/// shadcn: `SelectValue`.
#[derive(IntoElement)]
pub struct SelectValue {
    base: Div,
}
part!(SelectValue);

impl SelectValue {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SelectValue {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `flex flex-1 text-left`, `line-clamp-1 flex items-center gap-1.5`
        dressed(self.base, |base| {
            base.flex()
                .flex_row_dir(cx)
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .gap(rem(0.375))
        })
    }
}

/// The surface of the list.
///
/// shadcn: `SelectContent`.
#[derive(IntoElement)]
pub struct SelectContent {
    base: Div,
    from: Option<From>,
}
part!(SelectContent);

impl SelectContent {
    /// An empty one, that lies over its button.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            from: None,
        }
    }

    /// It opens beside its button: it slides in `from` there.
    fn from(mut self, from: Option<From>) -> Self {
        self.from = from;
        self
    }
}

impl RenderOnce for SelectContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let shadow = elevation(Elevation::Md, cx);
        // `relative min-w-36 overflow-x-hidden overflow-y-auto rounded-lg bg-popover
        // text-popover-foreground shadow-md ring-1 ring-foreground/10 duration-100`
        let surface = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_col()
                .min_w(rem(9.))
                .overflow_hidden()
                .rounded(tokens::rounded_lg(cx))
                .bg(c.popover)
                .text_color(c.popover_foreground)
                .shadow(shadow.clone())
        });
        match self.from {
            // `data-[align-trigger=true]:animate-none`
            None => surface.into_any_element(),
            Some(from) => comes_in(
                surface,
                "select-enter",
                move || from,
                shadow,
                tokens::ENTER,
                cx,
            ),
        }
    }
}

/// Rows that belong together.
///
/// shadcn: `SelectGroup`.
#[derive(IntoElement)]
pub struct SelectGroup {
    base: Div,
}
part!(SelectGroup);

impl SelectGroup {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SelectGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `p-1`
        dressed(self.base, |base| base.flex().flex_none().flex_col().p(PAD))
    }
}

/// The heading of a group.
///
/// shadcn: `SelectLabel`.
#[derive(IntoElement)]
pub struct SelectLabel {
    base: Div,
}
part!(SelectLabel);

impl SelectLabel {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SelectLabel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_XS;
        // `px-1.5 py-1 text-xs text-muted-foreground`
        dressed(self.base, |base| {
            base.flex_none()
                .px(rem(0.375))
                .py(rem(0.25))
                .text_size(size)
                .line_height(line)
                .whitespace_nowrap()
                .text_color(colors(cx).muted_foreground)
        })
    }
}

/// A row to pick.
///
/// shadcn: `SelectItem`.
#[derive(IntoElement)]
pub struct SelectItem {
    base: Stateful<Div>,
    picked: bool,
    active: bool,
    disabled: bool,
    children: SmallVec<[AnyElement; 2]>,
}
part!(SelectItem, children);
impl StatefulInteractiveElement for SelectItem {}

impl SelectItem {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            picked: false,
            active: false,
            disabled: false,
            children: SmallVec::new(),
        }
    }

    /// Whether it is the picked one: it has a tick.
    pub fn picked(mut self, picked: bool) -> Self {
        self.picked = picked;
        self
    }

    /// Whether the keyboard or the pointer is on it (`focus`).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// It cannot be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for SelectItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let (size, line) = TEXT_SM;
        // `relative flex w-full items-center gap-1.5 rounded-md py-1 pr-8 pl-1.5 text-sm
        // select-none focus:bg-accent focus:text-accent-foreground`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .flex_row_dir(cx)
                .w_full()
                .items_center()
                .h(ROW)
                .ps(rem(0.375), cx)
                .pe(rem(2.), cx)
                .rounded(tokens::rounded_md(cx))
                .text_size(size)
                .line_height(line)
                .when(self.active, |base| {
                    base.bg(c.accent).text_color(c.accent_foreground)
                })
                // `data-disabled:opacity-50`
                .when(self.disabled, |base| base.opacity(0.5))
        })
        .test_support()
        .role(Role::ListBoxOption)
        .aria_selected(self.picked)
        .when(self.active, |base| base.aria_active_descendant())
        // `flex flex-1 shrink-0 gap-2 whitespace-nowrap`
        .child(
            div()
                .flex()
                .flex_1()
                .flex_shrink_0()
                .flex_row_dir(cx)
                .items_start()
                .gap(rem(0.5))
                .whitespace_nowrap()
                .children(self.children),
        )
        .when(self.picked, |base| {
            let rtl = gpui_kit::base::LayoutDirection::global(cx).is_rtl();
            // `absolute right-2 flex size-4 items-center justify-center`
            let tick = div()
                .absolute()
                .top(rem(0.375))
                .flex()
                .size(rem(1.))
                .child(Icon::new(IconName::Check));
            base.child(if rtl {
                tick.left(rem(0.5))
            } else {
                tick.right(rem(0.5))
            })
        })
    }
}

/// A line between two groups.
///
/// shadcn: `SelectSeparator`.
#[derive(IntoElement)]
pub struct SelectSeparator {
    base: Div,
}
part!(SelectSeparator, styled);

impl SelectSeparator {
    /// The line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SelectSeparator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `pointer-events-none -mx-1 my-1 h-px bg-border`
        dressed(self.base, |base| {
            base.flex_none()
                .mx(-rem(0.25))
                .my((LINE - px(1.)) / 2.)
                .h(px(1.))
        })
        .child(Separator::new())
    }
}

/// The classes that the two rows at the ends of a long list share.
fn arrow(base: Stateful<Div>, icon: IconName, cx: &App) -> Stateful<Div> {
    // `z-10 flex w-full cursor-default items-center justify-center bg-popover py-1`
    dressed(base, |base| {
        base.absolute()
            .left_0()
            .flex()
            .w_full()
            .items_center()
            .justify_center()
            .py(rem(0.25))
            .bg(colors(cx).popover)
    })
    .child(Icon::new(icon))
}

/// Says that there is more over the first row that is seen.
///
/// shadcn: `SelectScrollUpButton`.
#[derive(IntoElement)]
pub struct SelectScrollUpButton {
    base: Stateful<Div>,
}
part!(SelectScrollUpButton, styled);
impl StatefulInteractiveElement for SelectScrollUpButton {}

impl SelectScrollUpButton {
    /// The row.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("select-up"),
        }
    }
}

impl RenderOnce for SelectScrollUpButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `top-0`
        arrow(self.base, IconName::ChevronUp, cx).top_0()
    }
}

/// Says that there is more under the last row that is seen.
///
/// shadcn: `SelectScrollDownButton`.
#[derive(IntoElement)]
pub struct SelectScrollDownButton {
    base: Stateful<Div>,
}
part!(SelectScrollDownButton, styled);
impl StatefulInteractiveElement for SelectScrollDownButton {}

impl SelectScrollDownButton {
    /// The row.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("select-down"),
        }
    }
}

impl RenderOnce for SelectScrollDownButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `bottom-0`
        arrow(self.base, IconName::ChevronDown, cx).bottom_0()
    }
}

/// One of the answers of a [`Select`].
pub struct SelectOption {
    label: SharedString,
    icon: Option<Icon>,
    disabled: bool,
    content: Option<AnyElement>,
}

impl SelectOption {
    /// An answer in words.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            disabled: false,
            content: None,
        }
    }

    /// An icon before the words.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// It cannot be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What its row shows in place of its icon and its words, one line high. The words are still
    /// what the button says, what typing finds and what assistive technology reads.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }
}

/// What a list has from its top to its bottom.
enum Entry {
    Option(SelectOption),
    Heading(SharedString),
    Line,
}

type OnChange = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// A button that opens a list to pick one from.
///
/// Styling it styles the button. The list is as wide as the button, and wider where its rows are.
///
/// shadcn: `Select`.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    style: StyleRefinement,
    now: TriggerNow,
    entries: Vec<Entry>,
    selected: Option<usize>,
    placeholder: SharedString,
    value: Option<AnyElement>,
    label: Option<SharedString>,
    on_change: Option<OnChange>,
}

impl Styled for Select {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Select {
    /// One with nothing to pick yet.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            now: TriggerNow::default(),
            entries: Vec::new(),
            selected: None,
            placeholder: SharedString::default(),
            value: None,
            label: None,
            on_change: None,
        }
    }

    /// An answer more.
    pub fn option(mut self, option: SelectOption) -> Self {
        self.entries.push(Entry::Option(option));
        self
    }

    /// Answers more. They are counted from 0 through all the groups.
    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.entries.extend(options.into_iter().map(Entry::Option));
        self
    }

    /// The heading of the answers after it.
    pub fn heading(mut self, heading: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Heading(heading.into()));
        self
    }

    /// A line between the answers before it and after it.
    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Line);
        self
    }

    /// Which answer is picked.
    pub fn selected(mut self, selected: impl Into<Option<usize>>) -> Self {
        self.selected = selected.into();
        self
    }

    /// What the button says while nothing is picked.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// What the button shows in place of the picked answer's icon and words.
    pub fn value(mut self, value: impl IntoElement) -> Self {
        self.value = Some(value.into_any_element());
        self
    }

    /// How high the button is.
    pub fn size(mut self, size: SelectSize) -> Self {
        self.now.size = size;
        self
    }

    /// Its button is words in a line with an arrow after them, without a frame.
    pub(crate) fn in_text(mut self) -> Self {
        self.now.in_text = true;
        self
    }

    /// Nothing can be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.now.disabled = disabled;
        self
    }

    /// What is picked was refused (`aria-invalid`).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.now.invalid = invalid;
        self
    }

    /// What it is to pick, for assistive technology.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Told which answer was picked, when it is another one.
    pub fn on_change(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

/// What a select remembers from one frame to the next.
struct SelectState {
    open: bool,
    hovered: bool,
    /// The row the keyboard or the pointer is on.
    active: Option<usize>,
    trigger: FocusHandle,
    list: FocusHandle,
    /// What had the keyboard before the list did, and gets it back.
    before: Option<FocusHandle>,
    scroll: ScrollHandle,
    /// The active row has to be brought into view.
    reveals: bool,
    /// Which way the pointer on an arrow scrolls the list: down is 1.
    rolls: f32,
    typed: String,
    typed_at: Option<Instant>,
    _left: Subscription,
}

impl SelectState {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.focus_handle();
        let this = cx.weak_entity();
        // The keyboard went elsewhere: to another control, to another window.
        let left = window.on_focus_out(&list, cx, move |_, _, cx| {
            this.update(cx, |this, cx| this.close(cx)).ok();
        });
        Self {
            open: false,
            hovered: false,
            active: None,
            trigger: cx.focus_handle(),
            list,
            before: None,
            scroll: ScrollHandle::new(),
            reveals: false,
            rolls: 0.,
            typed: String::new(),
            typed_at: None,
            _left: left,
        }
    }

    fn open(&mut self, active: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        self.before = window.focused(cx).filter(|focused| *focused != self.list);
        self.hovered = false;
        self.active = active;
        self.scroll = ScrollHandle::new();
        self.reveals = true;
        self.rolls = 0.;
        self.typed.clear();
        self.list.focus(window, cx);
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    /// Closes the list, and the keyboard goes back to where it was: the pointer opens a list from a
    /// field that is typed in, and the next letter is the field's.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
        let before = self.before.take();
        before
            .unwrap_or_else(|| self.trigger.clone())
            .focus(window, cx);
    }

    fn go_to(&mut self, active: Option<usize>, cx: &mut Context<Self>) {
        if active.is_some() {
            self.active = active;
            self.reveals = true;
            cx.notify();
        }
    }

    /// The letters typed so far, with `letter`.
    fn typed(&mut self, letter: &str) -> String {
        let now = Instant::now();
        let together = self
            .typed_at
            .is_some_and(|before| now.duration_since(before) < TYPED_TOGETHER);
        if !together {
            self.typed.clear();
        }
        self.typed_at = Some(now);
        self.typed.push_str(&letter.to_lowercase());
        self.typed.clone()
    }
}

/// An answer, without what its row shows.
#[derive(Clone)]
struct Answer {
    label: SharedString,
    disabled: bool,
}

/// The next answer from `from` that can be picked, `by` rows further.
fn step(answers: &[Answer], from: Option<usize>, by: isize) -> Option<usize> {
    let count = answers.len();
    let mut ix = match from {
        Some(from) => from.checked_add_signed(by)?,
        None if by > 0 => 0,
        None => count.checked_sub(1)?,
    };
    while answers.get(ix)?.disabled {
        ix = ix.checked_add_signed(by)?;
    }
    Some(ix)
}

/// The answer that starts with what was `typed`. The same letter again goes from one such answer
/// to the next.
fn find(answers: &[Answer], from: Option<usize>, typed: &str) -> Option<usize> {
    let count = answers.len();
    let first = typed.chars().next()?;
    let again = typed.chars().all(|letter| letter == first);
    let wanted = if again {
        first.to_string()
    } else {
        typed.to_owned()
    };
    // A longer word may still be the row it is on.
    let start = from.map_or(0, |from| from + usize::from(again));
    (0..count).map(|ix| (start + ix) % count).find(|ix| {
        let answer = &answers[*ix];
        !answer.disabled && answer.label.to_lowercase().starts_with(&wanted)
    })
}

/// Where the rows are in the list, from its top, and how high the list is.
fn tops(entries: &[Entry]) -> (Vec<Pixels>, Pixels) {
    let mut tops = Vec::new();
    let mut y = PAD;
    for entry in entries {
        match entry {
            Entry::Option(_) => {
                tops.push(y);
                y += ROW;
            }
            Entry::Heading(_) => y += HEADING,
            Entry::Line => y += PAD + LINE + PAD,
        }
    }
    (tops, y + PAD)
}

/// Where an open list goes.
struct Placed {
    corner: Anchor,
    at: Point<Pixels>,
    height: Pixels,
    from: Option<From>,
}

impl Placed {
    /// `picked` is the middle of the picked row, from the top of a list `total` high.
    fn new(
        trigger: Bounds<Pixels>,
        picked: Option<Pixels>,
        total: Pixels,
        window: &Window,
        cx: &App,
    ) -> Self {
        let bottom = window.viewport_size().height - WINDOW_MARGIN;
        if let Some(picked) = picked {
            let top = trigger.center().y - picked;
            if top >= WINDOW_MARGIN && top + total <= bottom {
                // The words of the row, `p-1` and `pl-1.5` from the list's edge, are over the
                // button's, `pl-2.5` and a border from its own.
                let rtl = gpui_kit::base::LayoutDirection::global(cx).is_rtl();
                let (corner, x) = if rtl {
                    (Anchor::TopRight, trigger.right() - px(1.))
                } else {
                    (Anchor::TopLeft, trigger.left() + px(1.))
                };
                return Self {
                    corner,
                    at: point(x, top),
                    height: total,
                    from: None,
                };
            }
        }
        let under = bottom - trigger.bottom() - SIDE_OFFSET;
        let over = trigger.top() - SIDE_OFFSET - WINDOW_MARGIN;
        let x = trigger.center().x;
        if total <= under || under >= over {
            Self {
                corner: Anchor::TopCenter,
                at: point(x, trigger.bottom() + SIDE_OFFSET),
                height: total.min(under.max(ROW)),
                from: Some(From::Above),
            }
        } else {
            Self {
                corner: Anchor::BottomCenter,
                at: point(x, trigger.top() - SIDE_OFFSET),
                height: total.min(over.max(ROW)),
                from: Some(From::Below),
            }
        }
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state((self.id.clone(), "select"), cx, SelectState::new);
        let answers: Rc<[Answer]> = self
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Option(option) => Some(Answer {
                    label: option.label.clone(),
                    disabled: option.disabled,
                }),
                _ => None,
            })
            .collect();
        let selected = self.selected.filter(|ix| *ix < answers.len());
        let picked = self.entries.iter().filter_map(|entry| match entry {
            Entry::Option(option) => Some(option),
            _ => None,
        });
        let picked = selected.and_then(|ix| picked.clone().nth(ix));
        let words = picked.map_or(self.placeholder, |option| option.label.clone());

        let disabled = self.now.disabled;
        let (open, trigger_focus, list_focus, hovered) = {
            let state = state.read(cx);
            (
                state.open && !disabled,
                state.trigger.clone(),
                state.list.clone(),
                state.hovered,
            )
        };
        let now = TriggerNow {
            focused: trigger_focus.is_focused(window) && window.last_input_was_keyboard(),
            hovered: hovered && !disabled,
            placeholder: selected.is_none() && self.value.is_none(),
            ..self.now
        };
        let value = SelectValue::new().map(|value| match self.value {
            Some(own) => value.child(own),
            None => value
                .children(picked.and_then(|option| option.icon.clone()))
                .child(div().min_w_0().truncate().child(words.clone())),
        });

        let opens: Act = {
            let (state, answers) = (state.clone(), answers.clone());
            Rc::new(move |window, cx| {
                let active = selected.or_else(|| step(&answers, None, 1));
                state.update(cx, |state, cx| state.open(active, window, cx));
            })
        };
        let popup = open.then(|| Popup {
            state: state.clone(),
            entries: self.entries,
            answers,
            selected,
            on_change: self.on_change,
        });

        let mut root = BaseSelect::new(self.id);
        *root.style() = self.style;
        trigger(root, now, [value.into_any_element()], window, cx)
            .open(open)
            .disabled(disabled)
            .focus_handle(&trigger_focus)
            .content_focus_handle(&list_focus)
            .when_some(self.label, |root, label| root.accessibility_label(label))
            .accessibility_value(words)
            .on_open_change({
                let (state, opens) = (state.clone(), opens.clone());
                move |open, window, cx| {
                    if open {
                        opens(window, cx);
                    } else {
                        state.update(cx, |state, cx| state.close(cx));
                    }
                }
            })
            .when(!disabled, |root| {
                // The root takes no pointer by itself.
                root.child(
                    div()
                        .id("press")
                        .absolute()
                        .inset(px(-1.))
                        .on_hover({
                            let state = state.clone();
                            move |over, _, cx| {
                                state.update(cx, |state, cx| {
                                    state.hovered = *over;
                                    cx.notify();
                                });
                            }
                        })
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            if open {
                                state.update(cx, |state, cx| state.leave(window, cx));
                            } else {
                                opens(window, cx);
                            }
                        }),
                )
            })
            .children(popup.map(Popup::over))
    }
}

/// The list of a select that is open.
struct Popup {
    state: Entity<SelectState>,
    entries: Vec<Entry>,
    answers: Rc<[Answer]>,
    selected: Option<usize>,
    on_change: Option<OnChange>,
}

impl Popup {
    /// The list, over the button this is a child of. It is made once the button has its place:
    /// where it opens says how high it may be.
    fn over(self) -> impl IntoElement {
        canvas(
            move |button, window, cx| {
                // The canvas is in the button's border.
                let mut list = self.draw(button.dilate(px(1.)), window, cx);
                list.prepaint_as_root(button.origin, AvailableSpace::min_size(), window, cx);
                list
            },
            |_, mut list, window, cx| list.paint(window, cx),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// How far the list is scrolled, once the active row is in view and an arrow has moved it.
    fn scrolled(
        &self,
        tops: &[Pixels],
        total: Pixels,
        height: Pixels,
        window: &Window,
        cx: &mut App,
    ) -> Pixels {
        let last = (total - height).max(px(0.));
        self.state.update(cx, |state, _| {
            let mut offset = -state.scroll.offset().y;
            if let Some(top) = state.active.and_then(|ix| tops.get(ix))
                && state.reveals
            {
                // Clear of the arrows.
                offset = offset.max(*top + ROW + ARROW - height).min(*top - ARROW);
            }
            state.reveals = false;
            if state.rolls != 0. {
                offset += px(4.) * state.rolls;
                if (px(0.)..=last).contains(&offset) {
                    window.request_animation_frame();
                } else {
                    state.rolls = 0.;
                }
            }
            let offset = offset.min(last).max(px(0.));
            state.scroll.set_offset(point(px(0.), -offset));
            offset
        })
    }

    fn draw(self, button: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> AnyElement {
        let (tops, total) = tops(&self.entries);
        let picked = self.selected.map(|ix| tops[ix] + ROW / 2.);
        let placed = Placed::new(button, picked, total, window, cx);
        let height = placed.height;
        let offset = self.scrolled(&tops, total, height, window, cx);
        let (active, list, scroll) = {
            let state = self.state.read(cx);
            (state.active, state.list.clone(), state.scroll.clone())
        };

        let picks: OnChange = {
            let (state, answers) = (self.state.clone(), self.answers.clone());
            let (selected, on_change) = (self.selected, self.on_change);
            Rc::new(move |ix, window, cx| {
                if answers.get(*ix).is_none_or(|answer| answer.disabled) {
                    return;
                }
                state.update(cx, |state, cx| state.leave(window, cx));
                if let Some(on_change) = on_change.as_ref().filter(|_| selected != Some(*ix)) {
                    on_change(ix, window, cx);
                }
            })
        };

        let mut groups = Vec::new();
        let mut group = SelectGroup::new();
        let mut ix = 0;
        for entry in self.entries {
            match entry {
                Entry::Heading(words) => group = group.child(SelectLabel::new().child(words)),
                Entry::Line => {
                    groups.push(std::mem::replace(&mut group, SelectGroup::new()));
                }
                Entry::Option(option) => {
                    group =
                        group.child(row(ix, option, self.selected, active, &self.state, &picks));
                    ix += 1;
                }
            }
        }
        groups.push(group);

        let rows = div()
            .id("select-list")
            .key_context(LIST_CONTEXT)
            .role(Role::ListBox)
            .track_focus(&list)
            .flex()
            .flex_col()
            .max_h(height)
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .children(groups.into_iter().enumerate().flat_map(|(ix, group)| {
                let line = (ix > 0).then(|| SelectSeparator::new().into_any_element());
                line.into_iter().chain([group.into_any_element()])
            }))
            .map(|rows| with_keys(rows, &self.state, &self.answers, &picks))
            .test_support();

        let rolls = |by: f32| {
            let state = self.state.clone();
            move |over: &bool, _: &mut Window, cx: &mut App| {
                let by = if *over { by } else { 0. };
                state.update(cx, |state, cx| {
                    state.rolls = by;
                    cx.notify();
                });
            }
        };
        let state = self.state.clone();
        let content = SelectContent::new()
            .from(placed.from)
            // `w-(--anchor-width)`
            .min_w(button.size.width.max(rem(9.)))
            .debug_selector(|| "select-content".into())
            .on_mouse_down_out(move |press, window, cx| {
                // The button closes it by itself.
                if !button.contains(&press.position) {
                    state.update(cx, |state, cx| state.leave(window, cx));
                }
            })
            .child(rows)
            .when(offset > px(0.), |list| {
                list.child(SelectScrollUpButton::new().on_hover(rolls(-1.)))
            })
            .when(offset + height < total, |list| {
                list.child(SelectScrollDownButton::new().on_hover(rolls(1.)))
            });
        deferred(
            anchored()
                .position(placed.at)
                .anchor(placed.corner)
                .snap_to_window_with_margin(WINDOW_MARGIN)
                .child(
                    div()
                        .occlude()
                        // It is a child of the button only in the tree.
                        .font_family(tokens::font(cx))
                        .child(content),
                ),
        )
        .with_priority(POPUP_PRIORITY)
        .into_any_element()
    }
}

/// A row of a list that is open.
fn row(
    ix: usize,
    option: SelectOption,
    selected: Option<usize>,
    active: Option<usize>,
    state: &Entity<SelectState>,
    picks: &OnChange,
) -> SelectItem {
    let disabled = option.disabled;
    let label = option.label.clone();
    let (state, picks) = (state.clone(), picks.clone());
    SelectItem::new(("select-option", ix))
        .debug_selector(move || format!("select-option {ix}"))
        .picked(selected == Some(ix))
        .active(active == Some(ix))
        .disabled(disabled)
        .aria_label(label.clone())
        .map(|row| match option.content {
            Some(content) => row.child(content),
            None => row.children(option.icon).child(label),
        })
        .when(!disabled, |row| {
            row.on_mouse_move(move |_, _, cx| {
                if state.read(cx).active != Some(ix) {
                    state.update(cx, |state, cx| {
                        state.active = Some(ix);
                        cx.notify();
                    });
                }
            })
            .on_click(move |_, window, cx| picks(&ix, window, cx))
        })
}

/// What the keyboard does in a list that is open.
fn with_keys(
    list: Stateful<Div>,
    state: &Entity<SelectState>,
    answers: &Rc<[Answer]>,
    picks: &OnChange,
) -> Stateful<Div> {
    let moves = |by: isize| {
        let (state, answers) = (state.clone(), answers.clone());
        move |cx: &mut App| {
            state.update(cx, |state, cx| {
                state.go_to(step(&answers, state.active, by), cx);
            });
        }
    };
    let (up, down) = (moves(-1), moves(1));
    let leaves = state.clone();
    let (state, answers, picks) = (state.clone(), answers.clone(), picks.clone());
    list.on_action(move |_: &Cancel, window, cx| {
        leaves.update(cx, |state, cx| state.leave(window, cx));
    })
    .on_action(move |_: &SelectUp, _, cx| up(cx))
    .on_action(move |_: &SelectDown, _, cx| down(cx))
    .on_action({
        let state = state.clone();
        move |_: &Confirm, window, cx| {
            if let Some(active) = state.read(cx).active {
                picks(&active, window, cx);
            }
        }
    })
    .on_key_down(move |event: &KeyDownEvent, _, cx| {
        let key = &event.keystroke;
        let bare = !key.modifiers.modified();
        let to = match key.key.as_str() {
            "home" if bare => step(&answers, None, 1),
            "end" if bare => step(&answers, None, -1),
            _ => {
                let letter = key.key_char.as_deref().filter(|letter| {
                    !key.modifiers.control
                        && !key.modifiers.platform
                        && letter.chars().all(|it| !it.is_control() && it != ' ')
                });
                let Some(letter) = letter else { return };
                state.update(cx, |state, _| {
                    let typed = state.typed(letter);
                    find(&answers, state.active, &typed)
                })
            }
        };
        cx.stop_propagation();
        state.update(cx, |state, cx| state.go_to(to, cx));
    })
}
