//! `questionnaire`: questions that are asked one at a time.
//!
//! ```ignore
//! let questions = cx.new(|cx| QuestionnaireState::new(items, cx)…);
//! Questionnaire::new(&questions)
//!     .child(QuestionnaireProgress::new().child("Question 1 of 2"))
//!     .child(
//!         QuestionnaireItem::new(&questions, "place")
//!             .title(QuestionnaireTitle::new().child("Where should it go?"))
//!             .child(
//!                 QuestionnaireChoices::new()
//!                     .child(QuestionnaireChoice::new(&questions, "place", "here").child("Here")),
//!             ),
//!     )
//!     .child(
//!         QuestionnaireActions::new(&questions)
//!             .previous(questionnaire_previous(&questions).label("Previous"))
//!             .next(questionnaire_next(&questions).label("Next")),
//!     )
//! ```
//!
//! What was answered, what may go on and which question is in sight is gpui-base's
//! [`QuestionnaireState`], which the caller keeps and listens to. A choice goes on by itself
//! there, a moment after the press; here, as in shadcn's, a person does that.

use gpui_kit::assets::IconName;
pub use gpui_kit::base::questionnaire::{
    QuestionnaireChoiceDefinition, QuestionnaireEvent, QuestionnaireInputDefinition,
    QuestionnaireItemDefinition, QuestionnaireItemStatus, QuestionnaireShortcutMode,
    QuestionnaireState,
};
use gpui_kit::base::{Checkbox as BaseCheckbox, Radio as BaseRadio};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, Entity, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, relative, transparent_black,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::Button;
use crate::input::Input;
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_BASE, TEXT_SM, TEXT_XS, colors, rem};

/// Questions that are asked one at a time.
///
/// While something in it has the keyboard, a number picks the answer that shows it, the arrows go
/// from one answer to the next, and ↵ on an answer that is picked goes on.
///
/// shadcn: `Questionnaire`.
#[derive(IntoElement)]
pub struct Questionnaire {
    base: Div,
    state: Entity<QuestionnaireState>,
}
part!(Questionnaire);

impl Questionnaire {
    /// The questions of `state`.
    pub fn new(state: &Entity<QuestionnaireState>) -> Self {
        Self {
            base: div(),
            state: state.clone(),
        }
    }
}

impl RenderOnce for Questionnaire {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.state.read(cx).focus_handle().clone();
        let state = self.state;
        // `flex w-full min-w-0 flex-col gap-4`
        dressed(self.base, |base| {
            base.flex().flex_col().w_full().min_w_0().gap(rem(1.))
        })
        .track_focus(&focus)
        .on_key_down(move |event, window, cx| {
            if key_down(&state, event, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
        })
    }
}

/// What a key does while something in the questions has the keyboard. It says whether it did
/// anything.
fn key_down(
    state: &Entity<QuestionnaireState>,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let key = &event.keystroke;
    if window.default_prevented()
        || event.is_held
        || event.prefer_character_input
        || key.is_ime_in_progress()
        || key.modifiers.number_of_modifiers() != 0
    {
        return false;
    }
    state.update(cx, |state, cx| {
        let Some(item) = state.current_item().cloned() else {
            return false;
        };
        let typing = state.is_current_input_focused(window);
        let single = state
            .item_state(&item)
            .is_some_and(|item| !item.is_multiple());
        match key.key.as_str() {
            "enter" => answered_here(state, &item, window) && state.confirm_current(window, cx),
            // In a field with words they are the field's.
            "up" | "down" if typing && state.current_input_has_text(cx) => false,
            "up" => {
                state.focus_previous_answer(window, cx)
                    || (single && state.move_current_radio(-1, window, cx))
            }
            "down" => {
                state.focus_next_answer(window, cx)
                    || (single && state.move_current_radio(1, window, cx))
            }
            _ if typing => false,
            "left" if single && state.focused_current_choice(window).is_some() => {
                state.move_current_radio(-1, window, cx)
            }
            "right" if single && state.focused_current_choice(window).is_some() => {
                state.move_current_radio(1, window, cx)
            }
            key => match state.choice_for_shortcut(&item, key).cloned() {
                Some(choice) => pick(state, &item, &choice, window, cx),
                None => false,
            },
        }
    })
}

/// Whether what has the keyboard is an answer that is given.
fn answered_here(state: &QuestionnaireState, item: &str, window: &Window) -> bool {
    if state.is_current_input_focused(window) {
        return state
            .answer(item)
            .is_some_and(|answer| answer.freeform().is_some());
    }
    state
        .focused_current_choice(window)
        .and_then(|value| state.choice_state(item, value))
        .is_some_and(|choice| choice.is_selected())
}

/// Picks an answer, or takes it back where more than one may be picked, and gives it the keyboard.
/// It does not go on.
fn pick(
    state: &mut QuestionnaireState,
    item: &str,
    value: &str,
    window: &mut Window,
    cx: &mut gpui_kit::Context<QuestionnaireState>,
) -> bool {
    // Refused only for a question or an answer it does not have.
    state.activate_choice(item, value, cx).is_ok() && state.focus_choice(item, value, window, cx)
}

/// Which question it is, and of how many.
///
/// shadcn: `QuestionnaireProgress`.
#[derive(IntoElement)]
pub struct QuestionnaireProgress {
    base: Div,
}
part!(QuestionnaireProgress);

impl QuestionnaireProgress {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for QuestionnaireProgress {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).muted_foreground;
        // `min-w-[14ch]`: its words may change, and what is beside it stays.
        let mut style = window.text_style();
        style.font_weight = FontWeight::MEDIUM;
        let font = cx.text_system().resolve_font(&style.font());
        let letter = cx.text_system().ch_advance(font, TEXT_XS.0);
        // `min-h-[1lh] w-fit text-xs font-medium text-muted-foreground`
        dressed(self.base, |base| {
            base.self_start()
                .min_h(TEXT_XS.1)
                .min_w(letter.unwrap_or(px(0.)) * 14.)
                .text_size(TEXT_XS.0)
                .line_height(TEXT_XS.1)
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
        })
    }
}

/// A question and its answers. Only the one that is asked now is there.
///
/// shadcn: `QuestionnaireItem`.
#[derive(IntoElement)]
pub struct QuestionnaireItem {
    base: Div,
    state: Entity<QuestionnaireState>,
    name: SharedString,
    title: Option<QuestionnaireTitle>,
    description: Option<QuestionnaireDescription>,
    children: SmallVec<[AnyElement; 2]>,
}
part!(QuestionnaireItem, children);

impl QuestionnaireItem {
    /// The question `name` of `state`.
    pub fn new(state: &Entity<QuestionnaireState>, name: impl Into<SharedString>) -> Self {
        Self {
            base: div(),
            state: state.clone(),
            name: name.into(),
            title: None,
            description: None,
            children: SmallVec::new(),
        }
    }

    /// The question.
    pub fn title(mut self, title: QuestionnaireTitle) -> Self {
        self.title = Some(title);
        self
    }

    /// More about it.
    pub fn description(mut self, description: QuestionnaireDescription) -> Self {
        self.description = Some(description);
        self
    }
}

impl RenderOnce for QuestionnaireItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state.read(cx);
        if state.current_item() != Some(&self.name) {
            return gpui_kit::Empty.into_any_element();
        }
        let focus = state.item_focus_handle(&self.name).cloned();
        let label = state
            .item_definition(&self.name)
            .map(|item| item.accessibility_label().clone());
        let titled = self.title.is_some() || self.description.is_some();
        // `flex min-w-0 flex-col gap-4`. The title is a `<legend>`, which has no gap after it but
        // its own `mb-4`, and none before a description.
        dressed(self.base, |base| {
            base.flex().flex_col().min_w_0().gap(rem(1.))
        })
        .id(SharedString::from(format!("questionnaire-{}", self.name)))
        .role(Role::Group)
        .when_some(label, |base, label| base.aria_label(label))
        .when_some(focus, |base, focus| base.track_focus(&focus))
        .when(titled, |base| {
            base.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .children(self.title)
                    .children(self.description),
            )
        })
        .children(self.children)
        .into_any_element()
    }
}

/// What is asked.
///
/// shadcn: `QuestionnaireTitle`.
#[derive(IntoElement)]
pub struct QuestionnaireTitle {
    base: Div,
}
part!(QuestionnaireTitle);

impl QuestionnaireTitle {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for QuestionnaireTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `text-base leading-snug font-medium`
        dressed(self.base, |base| {
            base.self_start()
                .max_w_full()
                .text_size(TEXT_BASE.0)
                .line_height(TEXT_BASE.0 * SNUG)
                .font_weight(FontWeight::MEDIUM)
        })
    }
}

/// `leading-snug`
const SNUG: f32 = 1.375;

/// More about a question.
///
/// shadcn: `QuestionnaireDescription`.
#[derive(IntoElement)]
pub struct QuestionnaireDescription {
    base: Div,
}
part!(QuestionnaireDescription);

impl QuestionnaireDescription {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for QuestionnaireDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).muted_foreground;
        // `text-sm text-muted-foreground`
        dressed(self.base, |base| {
            base.text_size(TEXT_SM.0)
                .line_height(TEXT_SM.1)
                .text_color(color)
        })
    }
}

/// The answers of a question, under one another.
///
/// shadcn: `QuestionnaireChoices`.
#[derive(IntoElement)]
pub struct QuestionnaireChoices {
    base: Div,
}
part!(QuestionnaireChoices);

impl QuestionnaireChoices {
    /// Without answers.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for QuestionnaireChoices {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `grid min-w-0 gap-2`
        dressed(self.base, |base| {
            base.flex().flex_col().min_w_0().gap(rem(0.5))
        })
    }
}

/// An answer: a round mark where one may be picked, a box where more may.
///
/// shadcn: `QuestionnaireChoice`.
#[derive(IntoElement)]
pub struct QuestionnaireChoice {
    base: Div,
    state: Entity<QuestionnaireState>,
    item: SharedString,
    value: SharedString,
    children: SmallVec<[AnyElement; 1]>,
    description: Option<QuestionnaireChoiceDescription>,
}
part!(QuestionnaireChoice, children);

impl QuestionnaireChoice {
    /// The answer `value` to the question `item` of `state`.
    pub fn new(
        state: &Entity<QuestionnaireState>,
        item: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) -> Self {
        Self {
            base: div(),
            state: state.clone(),
            item: item.into(),
            value: value.into(),
            children: SmallVec::new(),
            description: None,
        }
    }

    /// What it means.
    pub fn description(mut self, description: QuestionnaireChoiceDescription) -> Self {
        self.description = Some(description);
        self
    }
}

/// `size-4`
const MARK: Pixels = rem(1.);
/// `size-5`
const KEY: Pixels = rem(1.25);

/// The round mark or the box of an answer.
fn mark(multiple: bool, picked: bool, down: Pixels, cx: &App) -> Div {
    let c = colors(cx);
    // `rounded-[4px] group-data-[type=radio]/questionnaire-choice:rounded-full`
    let corner = if multiple { px(4.) } else { MARK / 2. };
    // `border-input dark:bg-input/30 group-data-checked/questionnaire-choice:border-primary
    // group-data-checked/questionnaire-choice:bg-primary`
    let (fill, border) = if picked {
        (c.primary, c.primary)
    } else {
        (tokens::field_fill(false, cx), c.input)
    };
    // `pointer-events-none relative flex size-4 shrink-0 items-center justify-center border`
    div()
        .relative()
        .top(down)
        .flex()
        .flex_none()
        .size(MARK)
        .items_center()
        .justify_center()
        .rounded(corner)
        .border_1()
        .border_color(border)
        .bg(fill)
        .when(picked, |mark| {
            if multiple {
                // `size-3.5`
                let tick = Icon::new(IconName::Check).size(rem(0.875));
                mark.child(tick.color(c.primary_foreground))
            } else {
                // `size-2 rounded-full bg-primary-foreground`
                mark.child(
                    div()
                        .flex_none()
                        .size(rem(0.5))
                        .rounded(rem(0.25))
                        .bg(c.primary_foreground),
                )
            }
        })
}

/// The key that picks an answer.
fn key(shortcut: SharedString, down: Pixels, cx: &App) -> Div {
    let c = colors(cx);
    // `pointer-events-none ms-auto inline-flex size-5 shrink-0 items-center justify-center
    // rounded-md border border-input bg-background font-mono text-[0.625rem] leading-none
    // font-medium text-muted-foreground`
    div()
        .relative()
        .top(down)
        .flex()
        .flex_none()
        .ml_auto()
        .size(KEY)
        .items_center()
        .justify_center()
        .rounded(tokens::rounded_md(cx))
        .border_1()
        .border_color(c.input)
        .bg(c.background)
        .font_family(tokens::mono_font(cx))
        .text_size(rem(0.625))
        .line_height(relative(1.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c.muted_foreground)
        .child(shortcut)
}

impl RenderOnce for QuestionnaireChoice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (item, value) = (self.item, self.value);
        let state = self.state.read(cx);
        let (Some(choice), Some(question)) =
            (state.choice_state(&item, &value), state.item_state(&item))
        else {
            return gpui_kit::Empty.into_any_element();
        };
        let multiple = question.is_multiple();
        let (picked, disabled) = (choice.is_selected(), choice.is_disabled());
        let definition = state.choice_definition(&item, &value);
        let name = definition.map(|choice| choice.accessibility_label().clone());
        let about = definition.and_then(|choice| choice.description().cloned());
        let position = state.choice_position(&item, &value);
        let focus = state.choice_focus_handle(&item, &value).cloned();

        let c = colors(cx).clone();
        let dark = tokens::is_dark(cx);
        // `bg-transparent dark:bg-input/20 data-checked:bg-muted`
        let fill = match (picked, dark) {
            (true, _) => c.muted,
            (false, true) => c.input.opacity(0.2),
            (false, false) => transparent_black(),
        };
        // `border-input data-checked:border-primary/40 data-invalid:border-destructive`
        let border = if choice.is_invalid() {
            c.destructive
        } else if picked {
            c.primary.opacity(0.4)
        } else {
            c.input
        };
        let corner = tokens::rounded_lg(cx);
        // `translate-y-[--spacing(0.45)]`, and with a description `translate-y-0.5`
        let down = rem(if self.description.is_some() {
            0.125
        } else {
            0.1125
        });
        // `relative flex min-h-11 cursor-pointer items-start gap-2.5 rounded-lg border px-3 py-2.5
        // text-start text-sm`
        let row = dressed(self.base, |base| {
            base.relative()
                .flex()
                .w_full()
                .min_w_0()
                .min_h(rem(2.75))
                .items_start()
                .gap(rem(0.625))
                .rounded(corner)
                .border_1()
                .bg(fill)
                .px(rem(0.75))
                .py(rem(0.625))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.0 * SNUG)
                // `data-disabled:opacity-50`
                .when(disabled, |base| base.opacity(0.5))
        })
        // What has no id learns nothing of the pointer.
        .id("row")
        // `hover:bg-muted/50`; `data-checked:bg-muted` and `dark:bg-input/20` hold against it.
        .when(!disabled && !picked && !dark, |row| {
            row.hover(move |row| row.bg(c.muted.opacity(0.5)))
        })
        .child(mark(multiple, picked, down, cx))
        .child(
            // `flex min-w-0 flex-1 flex-col gap-0.5 leading-snug`
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(rem(0.125))
                .children(self.children)
                .children(self.description),
        )
        .children(
            choice
                .shortcut()
                .map(|shortcut| key(shortcut.clone(), down, cx)),
        )
        // `has-[>input:focus-visible]:border-ring has-[>input:focus-visible]:ring-3
        // has-[>input:focus-visible]:ring-ring/50`
        .child(tokens::focus_lines(
            corner,
            vec![(px(3.), c.ring.opacity(0.5))],
            Some((border, c.ring)),
            cx,
        ));

        // ↵ on an answer that is picked goes on, and does not take it back.
        let state = self.state.clone();
        let goes_on = move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            if picked
                && !window.default_prevented()
                && !event.is_held
                && event.keystroke.key == "enter"
                && event.keystroke.modifiers.number_of_modifiers() == 0
                && state.update(cx, |state, cx| state.confirm_current(window, cx))
            {
                window.prevent_default();
                cx.stop_propagation();
            }
        };
        let id = SharedString::from(format!("questionnaire-{item}-{value}"));
        let state = self.state;
        let picks = move |window: &mut Window, cx: &mut App| {
            state.update(cx, |state, cx| pick(state, &item, &value, window, cx));
        };
        let name = name.unwrap_or_default();
        if multiple {
            let control = BaseCheckbox::new(id)
                .checked(picked)
                .disabled(disabled)
                .accessibility_label(name)
                .when_some(about, |it, about| it.aria_description(about))
                .when_some(position, |it, (at, of)| {
                    it.aria_position_in_set(at).aria_size_of_set(of)
                })
                .when_some(focus, |it, focus| it.track_focus(&focus))
                .capture_key_down(goes_on)
                .on_change(move |_, _, window, cx| picks(window, cx))
                .flex()
                .w_full()
                .child(row);
            tokens::focus_mark(control, cx, |style| style).into_any_element()
        } else {
            let control = BaseRadio::new(id)
                .checked(picked)
                .disabled(disabled)
                .accessibility_label(name)
                .when_some(about, |it, about| it.aria_description(about))
                .when_some(position, |it, (at, of)| it.set_position(at, of))
                .when_some(focus, |it, focus| it.track_focus(&focus))
                .capture_key_down(goes_on)
                // One that is picked already takes the keyboard again.
                .when(!disabled, |it| {
                    it.on_click(move |_, window, cx| picks(window, cx))
                })
                .flex()
                .w_full()
                .child(row);
            tokens::focus_mark(control, cx, |style| style).into_any_element()
        }
    }
}

/// What an answer means.
///
/// shadcn: `QuestionnaireChoiceDescription`.
#[derive(IntoElement)]
pub struct QuestionnaireChoiceDescription {
    base: Div,
}
part!(QuestionnaireChoiceDescription);

impl QuestionnaireChoiceDescription {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for QuestionnaireChoiceDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).muted_foreground;
        // `text-muted-foreground`
        dressed(self.base, |base| base.text_color(color))
    }
}

/// A line for an answer in one's own words.
///
/// shadcn: `QuestionnaireInput`.
#[derive(IntoElement)]
pub struct QuestionnaireInput {
    base: Div,
    state: Entity<QuestionnaireState>,
    item: SharedString,
}
part!(QuestionnaireInput, styled);

impl QuestionnaireInput {
    /// The field of the question `item` of `state`.
    pub fn new(state: &Entity<QuestionnaireState>, item: impl Into<SharedString>) -> Self {
        Self {
            base: div(),
            state: state.clone(),
            item: item.into(),
        }
    }
}

impl RenderOnce for QuestionnaireInput {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state.read(cx);
        let field = state.item_definition(&self.item).and_then(|item| {
            let invalid = state
                .item_state(&self.item)
                .is_some_and(|item| item.is_invalid());
            Some((item.input()?.clone(), item.is_disabled(), invalid))
        });
        // `relative w-full min-w-0`
        dressed(self.base, |base| base.relative().w_full().min_w_0()).children(field.map(
            |(input, disabled, invalid)| {
                // `h-8 rounded-lg border border-input bg-transparent px-2.5 py-1`: an `Input`.
                Input::new(input.state())
                    .accessibility_label(input.accessibility_label().clone())
                    .disabled(disabled || input.is_disabled())
                    .invalid(invalid)
            },
        ))
    }
}

/// Why an answer does not do.
///
/// shadcn: `QuestionnaireError`.
#[derive(IntoElement)]
pub struct QuestionnaireError {
    base: Div,
}
part!(QuestionnaireError);

impl QuestionnaireError {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for QuestionnaireError {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).destructive;
        // `mt-2 text-sm text-destructive`
        dressed(self.base, |base| {
            base.mt(rem(0.5))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.1)
                .text_color(color)
        })
    }
}

/// The buttons under a question: back at the start, over it and on at the end. Each is there when
/// it leads somewhere.
///
/// shadcn: `QuestionnaireActions`.
#[derive(IntoElement)]
pub struct QuestionnaireActions {
    base: Div,
    state: Entity<QuestionnaireState>,
    previous: Option<Button>,
    skip: Option<Button>,
    next: Option<Button>,
    submit: Option<Button>,
}
part!(QuestionnaireActions, styled);

impl QuestionnaireActions {
    /// Without buttons.
    pub fn new(state: &Entity<QuestionnaireState>) -> Self {
        Self {
            base: div(),
            state: state.clone(),
            previous: None,
            skip: None,
            next: None,
            submit: None,
        }
    }

    /// Back to the question before ([`questionnaire_previous`]).
    pub fn previous(mut self, button: Button) -> Self {
        self.previous = Some(button);
        self
    }

    /// On without an answer ([`questionnaire_skip`]).
    pub fn skip(mut self, button: Button) -> Self {
        self.skip = Some(button);
        self
    }

    /// On to the next question ([`questionnaire_next`]), once there is an answer.
    pub fn next(mut self, button: Button) -> Self {
        self.next = Some(button);
        self
    }

    /// The end, on the last question ([`questionnaire_submit`]), once there is an answer.
    pub fn submit(mut self, button: Button) -> Self {
        self.submit = Some(button);
        self
    }
}

impl RenderOnce for QuestionnaireActions {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let may = self.state.read(cx).navigation_state();
        let on = |button: Option<Button>, visible: bool| {
            button
                .filter(|_| visible)
                .map(|button| button.disabled(!may.is_confirmable()))
        };
        // `grid min-h-8 w-full grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-2`
        dressed(self.base, |base| {
            base.flex()
                .w_full()
                .min_h(rem(2.))
                .items_center()
                .gap(rem(0.5))
        })
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .children(self.previous.filter(|_| may.is_previous_visible())),
        )
        .children(self.skip.filter(|_| may.is_skip_visible()))
        .children(on(self.next, may.is_next_visible()))
        .children(on(self.submit, may.is_submit_visible()))
    }
}

/// The button that goes back to the question before.
///
/// shadcn: `QuestionnairePrevious`.
pub fn questionnaire_previous(state: &Entity<QuestionnaireState>) -> Button {
    let state = state.clone();
    Button::new("questionnaire-previous")
        .outline()
        .on_click(move |_, window, cx| {
            state.update(cx, |state, cx| state.go_previous(window, cx));
        })
}

/// The button that goes on without an answer.
///
/// shadcn: `QuestionnaireSkip`.
pub fn questionnaire_skip(state: &Entity<QuestionnaireState>) -> Button {
    let state = state.clone();
    Button::new("questionnaire-skip")
        .outline()
        .on_click(move |_, window, cx| {
            state.update(cx, |state, cx| state.skip_current(window, cx));
        })
}

/// The button that goes on to the next question.
///
/// shadcn: `QuestionnaireNext`.
pub fn questionnaire_next(state: &Entity<QuestionnaireState>) -> Button {
    let state = state.clone();
    Button::new("questionnaire-next")
        .primary()
        .on_click(move |_, window, cx| {
            state.update(cx, |state, cx| state.go_next(window, cx));
        })
}

/// The button that ends the questions.
///
/// shadcn: `QuestionnaireSubmit`.
pub fn questionnaire_submit(state: &Entity<QuestionnaireState>) -> Button {
    let state = state.clone();
    Button::new("questionnaire-submit")
        .primary()
        .on_click(move |_, window, cx| {
            state.update(cx, |state, cx| state.submit(window, cx));
        })
}
