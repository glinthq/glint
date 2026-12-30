//! `field`: a control with its label, its help and its error, and a form of them.
//!
//! ```ignore
//! FieldGroup::new().child(
//!     Field::new()
//!         .invalid(self.error.is_some())
//!         .label(FieldLabel::new().child("Name"))
//!         .child(Input::new(&self.name).invalid(self.error.is_some()))
//!         .description(FieldDescription::new().child("As others will see it."))
//!         .error(FieldError::new().messages(self.error.clone())),
//! )
//! ```

use gpui_kit::base::ElementExt as _;
use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, RenderOnce, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled as _, Window, div, px,
};
use smallvec::SmallVec;

use crate::label::Label;
use crate::part::{dressed, own_corner, part};
use crate::separator::Separator;
use crate::tokens::{self, TEXT_BASE, TEXT_SM, colors, rem};

/// `@md`: how wide a [`FieldOrientation::Responsive`] field is before its label stands beside.
const WIDE: Pixels = rem(28.);
/// `leading-snug`
const SNUG: f32 = 1.375;

/// A part of a field or of a set. The help knows where it stands.
enum Piece {
    Help(FieldDescription),
    Other(AnyElement),
}

/// The pieces one under another, the help a little closer to what is over it.
fn placed(pieces: SmallVec<[Piece; 3]>, after_legend: bool) -> Vec<AnyElement> {
    let count = pieces.len();
    pieces
        .into_iter()
        .enumerate()
        .map(|(ix, piece)| match piece {
            Piece::Other(piece) => piece,
            Piece::Help(help) => {
                // `[[data-variant=legend]+&]:-mt-1.5 last:mt-0 nth-last-2:-mt-1`
                let up = if after_legend && ix == 0 {
                    rem(0.375)
                } else if ix + 2 == count {
                    rem(0.25)
                } else {
                    px(0.)
                };
                dressed(help, |help| help.mt(-up)).into_any_element()
            }
        })
        .collect()
}

/// Where the label of a [`Field`] stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldOrientation {
    /// Over the control.
    #[default]
    Vertical,
    /// Beside it.
    Horizontal,
    /// Beside it where the field is wide, over it where it is not: [`Field::responsive`].
    Responsive,
}

/// A control with what is said about it.
///
/// shadcn: `Field`.
#[derive(IntoElement)]
pub struct Field {
    base: Div,
    orientation: FieldOrientation,
    id: Option<ElementId>,
    invalid: bool,
    disabled: bool,
    label: Option<FieldLabel>,
    content: Option<FieldContent>,
    choice: Option<AnyElement>,
    pieces: SmallVec<[Piece; 3]>,
}
part!(Field, styled);

impl gpui_kit::ParentElement for Field {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.pieces.extend(elements.into_iter().map(Piece::Other));
    }
}

impl Field {
    /// An empty one. Its control is its child.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            orientation: FieldOrientation::default(),
            id: None,
            invalid: false,
            disabled: false,
            label: None,
            content: None,
            choice: None,
            pieces: SmallVec::new(),
        }
    }

    /// Where the label stands. One that is to choose by its width needs an id:
    /// [`Self::responsive`].
    pub fn orientation(mut self, orientation: FieldOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// The label beside the control.
    pub fn horizontal(self) -> Self {
        self.orientation(FieldOrientation::Horizontal)
    }

    /// The label beside the control where there is room. `id` is for the width to be remembered.
    pub fn responsive(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self.orientation(FieldOrientation::Responsive)
    }

    /// What it has was refused: its label is red.
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// It cannot be used now: its label is faded.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The name of the control.
    pub fn label(mut self, label: FieldLabel) -> Self {
        self.label = Some(label);
        self
    }

    /// The name and the help in one column, for a control beside them.
    pub fn content(mut self, content: FieldContent) -> Self {
        self.content = Some(content);
        self
    }

    /// The control where it is a box to tick or a dot to pick: beside its [`FieldContent`] it
    /// stands on the first line.
    pub fn choice(mut self, choice: impl IntoElement) -> Self {
        self.choice = Some(choice.into_any_element());
        self
    }

    /// A sentence about it, after what it has so far.
    pub fn description(mut self, description: FieldDescription) -> Self {
        self.pieces.push(Piece::Help(description));
        self
    }

    /// What was refused, after what it has so far. One that says nothing takes no room.
    pub fn error(mut self, error: FieldError) -> Self {
        if !error.is_empty() {
            self.pieces.push(Piece::Other(error.into_any_element()));
        }
        self
    }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let measured = self
            .id
            .map(|id| window.use_keyed_state(id, cx, |_, _| px(0.)));
        let beside = match self.orientation {
            FieldOrientation::Vertical => false,
            FieldOrientation::Horizontal => true,
            FieldOrientation::Responsive => measured
                .as_ref()
                .is_some_and(|width| *width.read(cx) >= WIDE),
        };
        let c = colors(cx).clone();
        let disabled = self.disabled;
        let has_content = self.content.is_some();
        // `group/field flex w-full gap-2 data-[invalid=true]:text-destructive`
        dressed(self.base, |base| {
            base.flex()
                .w_full()
                .gap(rem(0.5))
                .when(self.invalid, |base| base.text_color(c.destructive))
                .map(|base| match (beside, has_content) {
                    // `flex-col *:w-full`
                    (false, _) => base.flex_col(),
                    // `flex-row items-center has-[>[data-slot=field-content]]:items-start`
                    (true, false) => base.flex_row_dir(cx).items_center(),
                    (true, true) => base.flex_row_dir(cx).items_start(),
                })
        })
        .children(self.label.map(|label| {
            let label = label.disabled(disabled);
            // `*:data-[slot=field-label]:flex-auto`
            dressed(label, |label| {
                if beside {
                    label.flex_auto().min_w_0()
                } else {
                    label.w_full()
                }
            })
        }))
        .children(self.content.map(|content| content.disabled(disabled)))
        // `has-[>[data-slot=field-content]]:[&>[role=checkbox],[role=radio]]:mt-px`
        .children(self.choice.map(|choice| {
            div()
                .flex()
                .flex_none()
                .when(beside && has_content, |choice| choice.mt(px(1.)))
                .child(choice)
        }))
        .children(placed(self.pieces, false))
        .when_some(measured, |field, width| {
            field.on_prepaint(move |bounds, window, cx| {
                if *width.read(cx) != bounds.size.width {
                    width.update(cx, |width, cx| {
                        *width = bounds.size.width;
                        cx.notify();
                    });
                    window.request_animation_frame();
                }
            })
        })
    }
}

/// The name of a field's control.
///
/// shadcn: `FieldLabel`; the one with a field in it is [`FieldChoice`].
#[derive(IntoElement)]
pub struct FieldLabel {
    base: Label,
}
part!(FieldLabel);

impl FieldLabel {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: Label::new() }
    }

    /// The control it names: pressing the words gives it the keyboard.
    pub fn names(mut self, control: &FocusHandle) -> Self {
        self.base = self.base.names(control);
        self
    }

    /// Its control cannot be used now. Its [`Field`] says it.
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.base = self.base.disabled(disabled);
        self
    }
}

impl RenderOnce for FieldLabel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex w-fit gap-2 leading-snug`
        dressed(self.base, |label| label.line_height(TEXT_SM.0 * SNUG))
    }
}

/// A field that is picked as a whole: a card around its words and its box or dot.
///
/// shadcn: `FieldLabel` with a `Field` in it.
#[derive(IntoElement)]
pub struct FieldChoice {
    base: Stateful<Div>,
    field: Field,
    checked: bool,
    focus: Option<FocusHandle>,
}
part!(FieldChoice, styled);
impl StatefulInteractiveElement for FieldChoice {}

impl FieldChoice {
    /// The card around `field`.
    pub fn new(id: impl Into<ElementId>, field: Field) -> Self {
        Self {
            base: div().id(id),
            field,
            checked: false,
            focus: None,
        }
    }

    /// Whether it is the picked one.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// The focus of the control in it: the card shows it too.
    pub fn track_focus(mut self, control: &FocusHandle) -> Self {
        self.focus = Some(control.clone());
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
}

impl RenderOnce for FieldChoice {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let corner = own_corner(&mut self.base, tokens::rounded_lg(cx), window);
        let focused = self
            .focus
            .is_some_and(|focus| focus.is_focused(window) && window.last_input_was_keyboard());
        // `has-data-checked:border-primary/30 has-data-checked:bg-primary/5
        // dark:has-data-checked:border-primary/20 dark:has-data-checked:bg-primary/10`
        let (line, fill) = if tokens::is_dark(cx) {
            (0.2, 0.1)
        } else {
            (0.3, 0.05)
        };
        let border = match (focused, self.checked) {
            // `has-[>[data-slot=field]]:has-[:focus-visible]:border-ring`
            (true, _) => c.ring,
            (false, true) => c.primary.opacity(line),
            (false, false) => c.border,
        };
        let hover = c.muted.opacity(0.5);
        let disabled = self.field.disabled;
        // `flex w-full flex-col rounded-lg border`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_col()
                .w_full()
                .rounded(corner)
                .border_1()
                .border_color(border)
                .when(self.checked, |base| base.bg(c.primary.opacity(fill)))
        })
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        // `not-has-[:disabled,[data-disabled]]:hover:bg-muted/50`
        .when(!disabled, |base| base.hover(move |base| base.bg(hover)))
        // `*:data-[slot=field]:p-2.5`
        .child(dressed(self.field, |field| field.p(rem(0.625))))
        // `has-[:focus-visible]:ring-3 has-[:focus-visible]:ring-ring/50`
        .when(focused, |base| {
            base.child(tokens::ring_line(px(3.), c.ring.opacity(0.5), corner))
        })
    }
}

/// The name of a control and its help in one column.
///
/// shadcn: `FieldContent`.
#[derive(IntoElement)]
pub struct FieldContent {
    base: Div,
    title: Option<FieldTitle>,
    label: Option<FieldLabel>,
    disabled: bool,
    pieces: SmallVec<[Piece; 3]>,
}
part!(FieldContent, styled);

impl gpui_kit::ParentElement for FieldContent {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.pieces.extend(elements.into_iter().map(Piece::Other));
    }
}

impl FieldContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            title: None,
            label: None,
            disabled: false,
            pieces: SmallVec::new(),
        }
    }

    /// The name.
    pub fn title(mut self, title: FieldTitle) -> Self {
        self.title = Some(title);
        self
    }

    /// The name, where pressing it gives the control the keyboard.
    pub fn label(mut self, label: FieldLabel) -> Self {
        self.label = Some(label);
        self
    }

    /// A sentence about it, after what it has so far.
    pub fn description(mut self, description: FieldDescription) -> Self {
        self.pieces.push(Piece::Help(description));
        self
    }

    /// What was refused, after what it has so far. One that says nothing takes no room.
    pub fn error(mut self, error: FieldError) -> Self {
        if !error.is_empty() {
            self.pieces.push(Piece::Other(error.into_any_element()));
        }
        self
    }

    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for FieldContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let disabled = self.disabled;
        // `flex flex-1 flex-col gap-0.5 leading-snug`
        dressed(self.base, |base| {
            base.flex()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap(rem(0.125))
                .line_height(TEXT_SM.0 * SNUG)
        })
        .children(self.title.map(|title| title.disabled(disabled)))
        .children(self.label.map(|label| label.disabled(disabled)))
        .children(placed(self.pieces, false))
    }
}

/// The name of a control that is not a label by itself: in a [`FieldChoice`].
///
/// shadcn: `FieldTitle`.
#[derive(IntoElement)]
pub struct FieldTitle {
    base: Div,
    disabled: bool,
}
part!(FieldTitle);

impl FieldTitle {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            disabled: false,
        }
    }

    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for FieldTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `flex w-fit items-center gap-2 text-sm font-medium
        // group-data-[disabled=true]/field:opacity-50`
        dressed(self.base, |base| {
            base.flex()
                .self_start()
                .items_center()
                .gap(rem(0.5))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .when(self.disabled, |base| base.opacity(0.5))
        })
    }
}

/// A sentence about a control or a set of them.
///
/// shadcn: `FieldDescription`.
#[derive(IntoElement)]
pub struct FieldDescription {
    base: Div,
}
part!(FieldDescription);

impl FieldDescription {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for FieldDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `text-left text-sm leading-normal font-normal text-muted-foreground`
        dressed(self.base, |base| {
            base.text_size(TEXT_SM.0)
                .line_height(TEXT_SM.0 * 1.5)
                .font_weight(FontWeight::NORMAL)
                .text_color(colors(cx).muted_foreground)
        })
    }
}

/// What was refused, and why.
///
/// shadcn: `FieldError`.
#[derive(IntoElement)]
pub struct FieldError {
    base: Div,
    messages: Vec<SharedString>,
    children: SmallVec<[AnyElement; 1]>,
}
part!(FieldError, children);

impl FieldError {
    /// Nothing was refused: it takes no room in its field.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            messages: Vec::new(),
            children: SmallVec::new(),
        }
    }

    /// What is wrong. More than one are a list, and the same is said once.
    pub fn messages<S: Into<SharedString>>(
        mut self,
        messages: impl IntoIterator<Item = S>,
    ) -> Self {
        for message in messages {
            let message = message.into();
            if !self.messages.contains(&message) {
                self.messages.push(message);
            }
        }
        self
    }

    fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.children.is_empty()
    }
}

impl RenderOnce for FieldError {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        let many = self.messages.len() > 1;
        // `text-sm font-normal text-destructive`
        dressed(self.base, |base| {
            base.text_size(size)
                .line_height(line)
                .font_weight(FontWeight::NORMAL)
                .text_color(colors(cx).destructive)
        })
        .id("field-error")
        .role(Role::Alert)
        .children(self.children)
        .map(|base| {
            if !many {
                return base.children(self.messages);
            }
            // `ml-4 flex list-disc flex-col gap-1`
            base.child(div().flex().flex_col().gap(rem(0.25)).children(
                self.messages.into_iter().map(|message| {
                    div()
                        .flex()
                        .flex_row_dir(cx)
                        .child(div().flex_none().w(rem(1.)).child("•"))
                        .child(div().flex_1().min_w_0().child(message))
                }),
            ))
        })
    }
}

/// Fields one under another.
///
/// shadcn: `FieldGroup`.
#[derive(IntoElement)]
pub struct FieldGroup {
    base: Div,
}
part!(FieldGroup);

impl FieldGroup {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }

    /// Fields that belong closer together than the rest of the group.
    pub fn group(self, group: FieldGroup) -> Self {
        // `*:data-[slot=field-group]:gap-4`
        self.child(dressed(group, |group| group.gap(rem(1.))))
    }
}

impl RenderOnce for FieldGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex w-full flex-col gap-5`
        dressed(self.base, |base| {
            base.flex().w_full().flex_col().gap(rem(1.25))
        })
    }
}

/// How large a [`FieldLegend`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldLegendVariant {
    /// The heading of a part of a form.
    #[default]
    Legend,
    /// As large as a label: the name of a few answers.
    Label,
}

/// Fields that belong together, under a heading.
///
/// shadcn: `FieldSet`.
#[derive(IntoElement)]
pub struct FieldSet {
    base: Div,
    legend: Option<FieldLegend>,
    pieces: SmallVec<[Piece; 3]>,
    close: bool,
}
part!(FieldSet, styled);

impl gpui_kit::ParentElement for FieldSet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.pieces.extend(elements.into_iter().map(Piece::Other));
    }
}

impl FieldSet {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            legend: None,
            pieces: SmallVec::new(),
            close: false,
        }
    }

    /// Its heading.
    pub fn legend(mut self, legend: FieldLegend) -> Self {
        self.legend = Some(legend);
        self
    }

    /// A sentence about all of them, after what it has so far.
    pub fn description(mut self, description: FieldDescription) -> Self {
        self.pieces.push(Piece::Help(description));
        self
    }

    /// Boxes to tick or answers to pick, after what it has so far: the set is a little closer
    /// together then.
    pub fn choices(mut self, choices: impl IntoElement) -> Self {
        self.close = true;
        self.pieces.push(Piece::Other(choices.into_any_element()));
        self
    }
}

impl RenderOnce for FieldSet {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let after_legend = self
            .legend
            .as_ref()
            .is_some_and(|legend| legend.variant == FieldLegendVariant::Legend);
        // `flex flex-col gap-4 has-[>[data-slot=radio-group]]:gap-3`
        let gap = if self.close { rem(0.75) } else { rem(1.) };
        // The browser keeps a legend out of the gaps.
        dressed(self.base, |base| base.flex().flex_col())
            .children(self.legend)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(gap)
                    .children(placed(self.pieces, after_legend)),
            )
    }
}

/// The heading of a [`FieldSet`].
///
/// shadcn: `FieldLegend`.
#[derive(IntoElement)]
pub struct FieldLegend {
    base: Div,
    variant: FieldLegendVariant,
}
part!(FieldLegend);

impl FieldLegend {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: FieldLegendVariant::default(),
        }
    }

    /// How large it is.
    pub fn variant(mut self, variant: FieldLegendVariant) -> Self {
        self.variant = variant;
        self
    }
}

impl RenderOnce for FieldLegend {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = match self.variant {
            FieldLegendVariant::Legend => TEXT_BASE,
            FieldLegendVariant::Label => TEXT_SM,
        };
        // `mb-1.5 font-medium data-[variant=label]:text-sm data-[variant=legend]:text-base`
        dressed(self.base, |base| {
            base.self_start()
                .mb(rem(0.375))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
        })
    }
}

/// A line between two fields of a group, with a word on it or without.
///
/// shadcn: `FieldSeparator`.
#[derive(IntoElement)]
pub struct FieldSeparator {
    base: Div,
    children: SmallVec<[AnyElement; 1]>,
}
part!(FieldSeparator, children);

impl FieldSeparator {
    /// A line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
        }
    }
}

impl RenderOnce for FieldSeparator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (size, line) = TEXT_SM;
        // `relative -my-2 h-5 text-sm`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .justify_center()
                .my(-rem(0.5))
                .h(rem(1.25))
                .text_size(size)
                .line_height(line)
        })
        // `absolute inset-0 top-1/2`
        .child(Separator::new().absolute().left_0().top(rem(0.625)))
        .when(!self.children.is_empty(), |base| {
            // `relative mx-auto block w-fit bg-background px-2 text-muted-foreground`
            base.child(
                div()
                    .relative()
                    .px(rem(0.5))
                    .bg(c.background)
                    .text_color(c.muted_foreground)
                    .children(self.children),
            )
        })
    }
}
