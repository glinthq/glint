//! `input-otp`: a code of a few characters, each in a box of its own.
//!
//! ```ignore
//! InputOtp::new("code")
//!     .max_length(6)
//!     .child(InputOtpGroup::new().child(InputOtpSlot::new(0)).child(InputOtpSlot::new(1)).child(InputOtpSlot::new(2)))
//!     .child(InputOtpSeparator::new())
//!     .child(InputOtpGroup::new().child(InputOtpSlot::new(3)).child(InputOtpSlot::new(4)).child(InputOtpSlot::new(5)))
//!     .on_complete(cx.listener(|this, code: &SharedString, _, cx| this.check(code, cx)))
//! ```
//!
//! It is typed from the first box to the last, or pasted whole. ⌫ takes the last character back.
//! The typing is written here and not taken from gpui-base: its `OtpInput` cannot be pasted into,
//! takes digits only, and refuses a key when it is full, where the original types over the last
//! character.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, ClipboardItem, CursorStyle, Div, ElementId,
    Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    RenderOnce, Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};

use crate::Icon;
use crate::context_menu::ContextMenuExt as _;
use crate::menu::{PopupMenu, PopupMenuItem};
use crate::part::{dressed, part};
use crate::tokens::{self, Outline, TEXT_SM, colors, rem, ring_line};
use crate::typing::{FieldWord, field_words};

/// `animate-caret-blink`: how long the caret takes to go and come back.
pub const CARET_BLINK: Duration = Duration::from_millis(1250);

type Tell = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type Allowed = Rc<dyn Fn(char) -> bool>;

/// What a code keeps from one frame to the next.
struct Kept {
    value: SharedString,
    focus: FocusHandle,
}

/// What the boxes show.
struct Shown {
    characters: Vec<char>,
    /// The box the next character goes into, while the keyboard is here.
    active: Option<usize>,
    /// It is empty, so the caret is in it.
    caret: bool,
    invalid: bool,
}

enum Child {
    Group(InputOtpGroup),
    Other(AnyElement),
}

/// A child of an [`InputOtp`]: a group of boxes, or what stands between two.
pub struct InputOtpChild(Child);

impl From<InputOtpGroup> for InputOtpChild {
    fn from(group: InputOtpGroup) -> Self {
        Self(Child::Group(group))
    }
}

impl From<InputOtpSeparator> for InputOtpChild {
    fn from(separator: InputOtpSeparator) -> Self {
        Self(Child::Other(separator.into_any_element()))
    }
}

impl From<AnyElement> for InputOtpChild {
    fn from(element: AnyElement) -> Self {
        Self(Child::Other(element))
    }
}

/// A code of a few characters, each in a box of its own.
///
/// shadcn: `InputOTP`.
#[derive(IntoElement)]
pub struct InputOtp {
    base: Stateful<Div>,
    id: ElementId,
    length: usize,
    value: Option<SharedString>,
    default_value: SharedString,
    allowed: Allowed,
    invalid: bool,
    disabled: bool,
    accessibility_label: Option<SharedString>,
    children: Vec<InputOtpChild>,
    on_change: Option<Tell>,
    on_complete: Option<Tell>,
}
part!(InputOtp, styled);

impl InputOtp {
    /// Six digits, and no boxes for them yet.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: div().id(id.clone()),
            id,
            length: 6,
            value: None,
            default_value: SharedString::default(),
            allowed: Rc::new(|character| character.is_ascii_digit()),
            invalid: false,
            disabled: false,
            accessibility_label: None,
            children: Vec::new(),
            on_change: None,
            on_complete: None,
        }
    }

    /// How many characters the code has.
    pub fn max_length(mut self, length: usize) -> Self {
        self.length = length;
        self
    }

    /// Which characters can be in it: digits, if nothing else is said (`pattern`).
    pub fn pattern(mut self, allowed: impl Fn(char) -> bool + 'static) -> Self {
        self.allowed = Rc::new(allowed);
        self
    }

    /// What has been typed: its owner keeps it.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// What is in it at first. It keeps by itself what is typed after.
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        self.default_value = value.into();
        self
    }

    /// The code was refused (`aria-invalid` on every slot).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Nothing can be typed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Which code it is, for assistive technology.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }

    /// One more group, or what stands between two.
    pub fn child(mut self, child: impl Into<InputOtpChild>) -> Self {
        self.children.push(child.into());
        self
    }

    /// Told what is in it at every change.
    pub fn on_change(
        mut self,
        tell: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(tell));
        self
    }

    /// Told the code when its last character is there.
    pub fn on_complete(
        mut self,
        tell: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_complete = Some(Rc::new(tell));
        self
    }
}

/// `value` with `more` typed or pasted after it: only what is `allowed`, and no more than `length`.
/// Where there is no more room the last character is typed over, as it is in the original.
fn typed(value: &str, more: &str, length: usize, allowed: &dyn Fn(char) -> bool) -> String {
    let more: Vec<char> = more.chars().filter(|c| allowed(*c)).take(length).collect();
    let mut now: Vec<char> = value.chars().take(length).collect();
    if !more.is_empty() && now.len() == length {
        now.pop();
    }
    now.into_iter().chain(more).take(length).collect()
}

impl RenderOnce for InputOtp {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let first = self.default_value;
        let kept = window.use_keyed_state((self.id, "code"), cx, |_, cx| Kept {
            value: first,
            focus: cx.focus_handle().tab_stop(true),
        });
        let focus = kept.read(cx).focus.clone();
        let owned = self.value.is_some();
        let value = self.value.unwrap_or_else(|| kept.read(cx).value.clone());
        let length = self.length;
        let characters: Vec<char> = value.chars().take(length).collect();
        let typed_so_far = characters.len();
        let shown = Shown {
            active: (focus.is_focused(window) && !self.disabled && length > 0)
                .then(|| typed_so_far.min(length - 1)),
            caret: typed_so_far < length,
            characters,
            invalid: self.invalid,
        };
        let children: Vec<AnyElement> = self
            .children
            .into_iter()
            .map(|child| match child.0 {
                Child::Group(group) => group.draw(&shown, cx),
                Child::Other(element) => element,
            })
            .collect();
        // `flex items-center has-disabled:opacity-50`, `disabled:cursor-not-allowed`
        let base = dressed(self.base, |base| base.flex().flex_none().items_center())
            .role(Role::TextInput)
            .aria_value(value.clone())
            .when_some(self.accessibility_label, |base, label| {
                base.aria_label(label)
            })
            .children(children);
        if self.disabled {
            return base.opacity(0.5).cursor_not_allowed().into_any_element();
        }
        let editing = Rc::new(Editing {
            kept: (!owned).then_some(kept),
            value,
            length,
            allowed: self.allowed,
            on_change: self.on_change,
            on_complete: self.on_complete,
        });
        base.track_focus(&focus)
            .cursor(CursorStyle::IBeam)
            .on_key_down({
                let editing = editing.clone();
                move |event, window, cx| editing.key(event, window, cx)
            })
            .context_menu(move |menu, _, cx| editing.menu(menu, &focus, cx))
            .into_any_element()
    }
}

/// What changes a code: the keys, and its own menu, which has the rows that every field has.
struct Editing {
    /// Where the code is kept when it has no owner.
    kept: Option<Entity<Kept>>,
    value: SharedString,
    length: usize,
    allowed: Allowed,
    on_change: Option<Tell>,
    on_complete: Option<Tell>,
}

impl Editing {
    fn key(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.secondary(cx) && keystroke.key == "v" {
            self.paste(window, cx);
        } else if modifiers.control || modifiers.platform {
            return;
        } else if keystroke.key == "backspace" {
            let mut now: Vec<char> = self.value.chars().collect();
            now.pop();
            self.becomes(now.into_iter().collect(), window, cx);
        } else if let Some(character) = &keystroke.key_char
            && character.chars().any(|c| !c.is_control())
        {
            self.add(character, window, cx);
        } else {
            // Tab, ↵ and Esc are for what the code is in.
            return;
        }
        cx.stop_propagation();
    }

    fn menu(self: &Rc<Self>, menu: PopupMenu, focus: &FocusHandle, cx: &App) -> PopupMenu {
        let words = field_words(cx);
        let row = |word: FieldWord, can: bool, act: fn(&Self, &mut Window, &mut App)| {
            let editing = self.clone();
            let item = PopupMenuItem::new(word.label)
                .disabled(!can)
                .on_click(move |_, window, cx| act(&editing, window, cx));
            match word.key {
                Some(key) => item.shortcut(key),
                None => item,
            }
        };
        let some = !self.value.is_empty();
        menu.returns_focus_to(focus.clone())
            .item(row(words.cut, some, |editing, window, cx| {
                editing.copy(cx);
                editing.becomes(String::new(), window, cx);
            }))
            .item(row(words.copy, some, |editing, _, cx| editing.copy(cx)))
            .item(row(words.paste, true, Self::paste))
    }

    fn copy(&self, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.value.to_string()));
    }

    fn paste(&self, window: &mut Window, cx: &mut App) {
        let pasted = cx.read_from_clipboard().and_then(|item| item.text());
        self.add(&pasted.unwrap_or_default(), window, cx);
    }

    fn add(&self, more: &str, window: &mut Window, cx: &mut App) {
        let next = typed(&self.value, more, self.length, &*self.allowed);
        self.becomes(next, window, cx);
    }

    fn becomes(&self, next: String, window: &mut Window, cx: &mut App) {
        if next == *self.value {
            return;
        }
        let next = SharedString::from(next);
        if let Some(kept) = &self.kept {
            kept.update(cx, |kept, cx| {
                kept.value = next.clone();
                cx.notify();
            });
        }
        if let Some(tell) = &self.on_change {
            tell(&next, window, cx);
        }
        if next.chars().count() == self.length
            && let Some(tell) = &self.on_complete
        {
            tell(&next, window, cx);
        }
    }
}

/// Boxes that stand against each other as one.
///
/// shadcn: `InputOTPGroup`.
pub struct InputOtpGroup {
    base: Div,
    slots: Vec<InputOtpSlot>,
}
part!(InputOtpGroup, styled);

impl InputOtpGroup {
    /// Without boxes.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            slots: Vec::new(),
        }
    }

    /// One more box after the others.
    pub fn child(mut self, slot: InputOtpSlot) -> Self {
        self.slots.push(slot);
        self
    }

    /// More boxes after the others.
    pub fn children(mut self, slots: impl IntoIterator<Item = InputOtpSlot>) -> Self {
        self.slots.extend(slots);
        self
    }

    fn draw(self, shown: &Shown, cx: &App) -> AnyElement {
        let corner = tokens::rounded_lg(cx);
        let last = self.slots.len().saturating_sub(1);
        // `flex items-center rounded-lg`
        dressed(self.base, |base| {
            base.relative().flex().items_center().rounded(corner)
        })
        // `has-aria-invalid:ring-3 has-aria-invalid:ring-destructive/20
        // dark:has-aria-invalid:ring-destructive/40`
        .when(shown.invalid, |base| {
            base.child(ring_line(px(3.), refused_ring(cx), Outline::bare(corner)))
        })
        .children(
            self.slots
                .into_iter()
                .enumerate()
                .map(|(ix, slot)| slot.draw(shown, ix == 0, ix == last, cx)),
        )
        .into_any_element()
    }
}

/// `ring-destructive/20 dark:ring-destructive/40`
fn refused_ring(cx: &App) -> gpui_kit::Hsla {
    let much = if tokens::is_dark(cx) { 0.4 } else { 0.2 };
    colors(cx).destructive.opacity(much)
}

/// The box of one character.
///
/// shadcn: `InputOTPSlot`.
pub struct InputOtpSlot {
    base: Div,
    index: usize,
}
part!(InputOtpSlot, styled);

impl InputOtpSlot {
    /// The box of the character number `index`, from 0.
    pub fn new(index: usize) -> Self {
        Self { base: div(), index }
    }

    fn draw(self, shown: &Shown, first: bool, last: bool, cx: &App) -> AnyElement {
        let c = colors(cx);
        let corner = tokens::rounded_lg(cx);
        let active = shown.active == Some(self.index);
        // `first:rounded-l-lg first:border-l last:rounded-r-lg`
        let start = if first { corner } else { px(0.) };
        let end = if last { corner } else { px(0.) };
        let mut outline = Outline::from(px(0.));
        outline.corners.top_left = start;
        outline.corners.bottom_left = start;
        outline.corners.top_right = end;
        outline.corners.bottom_right = end;
        if !first {
            outline.borders.left = px(0.);
        }
        // `border-input`, `data-[active=true]:border-ring`, `aria-invalid:border-destructive`
        let border = match (shown.invalid, active) {
            (true, _) => c.destructive,
            (false, true) => c.ring,
            (false, false) => c.input,
        };
        let ring = if shown.invalid {
            refused_ring(cx)
        } else {
            c.ring.opacity(0.5)
        };
        let (size, line) = TEXT_SM;
        // `relative flex size-8 items-center justify-center border-y border-r text-sm`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .size(rem(2.))
                .items_center()
                .justify_center()
                .border_1()
                .when(!first, |base| base.border_l_0())
                .border_color(border)
                .rounded_l(start)
                .rounded_r(end)
                .text_size(size)
                .line_height(line)
                // `dark:bg-input/30`
                .when(tokens::is_dark(cx), |base| base.bg(c.input.opacity(0.3)))
        })
        // `data-[active=true]:ring-3 data-[active=true]:ring-ring/50`
        .when(active, |base| base.child(ring_line(px(3.), ring, outline)))
        .children(
            shown
                .characters
                .get(self.index)
                .map(|character| SharedString::from(character.to_string())),
        )
        .when(active && shown.caret, |base| {
            base.child(
                // `absolute inset-0 flex items-center justify-center`
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(caret(self.index, cx)),
            )
        })
        .into_any_element()
    }
}

/// How much of the caret is seen at `at`, 0 to 1 of a blink: `0%, 70%, 100% { opacity: 1 }
/// 20%, 50% { opacity: 0 }`, each part of the way by `ease-out`.
fn seen(at: f32) -> f32 {
    let ease = cubic_bezier(0., 0., 0.58, 1.);
    match at {
        at if at < 0.2 => 1. - ease(at / 0.2),
        at if at < 0.5 => 0.,
        at if at < 0.7 => ease((at - 0.5) / 0.2),
        _ => 1.,
    }
}

/// `h-4 w-px animate-caret-blink bg-foreground`
fn caret(index: usize, cx: &App) -> AnyElement {
    let caret = div()
        .w(px(1.))
        .h(rem(1.))
        .bg(colors(cx).foreground)
        .debug_selector(|| "otp-caret".into());
    if !tokens::animates(cx) {
        return caret.into_any_element();
    }
    caret
        .with_animation(
            // It begins anew in the next box: what is typed shows the caret at once.
            ("caret", index),
            Animation::new(CARET_BLINK).repeat(),
            |caret, at| caret.opacity(seen(at)),
        )
        .into_any_element()
}

/// What stands between two groups.
///
/// shadcn: `InputOTPSeparator`.
#[derive(IntoElement)]
pub struct InputOtpSeparator {
    base: Div,
}
part!(InputOtpSeparator, styled);

impl InputOtpSeparator {
    /// A dash.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for InputOtpSeparator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex items-center [&_svg:not([class*='size-'])]:size-4`
        dressed(self.base, |base| base.flex().flex_none().items_center())
            .child(Icon::new(IconName::Minus))
    }
}
