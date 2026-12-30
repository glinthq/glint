//! `alert`.
//!
//! ```ignore
//! Alert::new("failed")
//!     .variant(AlertVariant::Destructive)
//!     .icon(IconName::CircleAlert)
//!     .title(AlertTitle::new().child("The server did not start"))
//!     .description(AlertDescription::new().child(reason))
//!     .action(AlertAction::new().child(Button::new("retry").xsmall().child("Retry")))
//! ```

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, Role, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::Icon;
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_SM, colors, rem};

/// What an alert is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlertVariant {
    /// Something to know.
    #[default]
    Default,
    /// Something went wrong.
    Destructive,
}

/// A box that says something in the place it is about.
///
/// shadcn: `Alert`.
#[derive(IntoElement)]
pub struct Alert {
    base: Stateful<Div>,
    variant: AlertVariant,
    icon: Option<Icon>,
    title: Option<AlertTitle>,
    description: Option<AlertDescription>,
    action: Option<AlertAction>,
}
part!(Alert, styled);

impl Alert {
    /// Without words.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            variant: AlertVariant::Default,
            icon: None,
            title: None,
            description: None,
            action: None,
        }
    }

    /// What it is about.
    pub fn variant(mut self, variant: AlertVariant) -> Self {
        self.variant = variant;
        self
    }

    /// An icon before its words.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// What happened.
    pub fn title(mut self, title: AlertTitle) -> Self {
        self.title = Some(title);
        self
    }

    /// Why, and what to do.
    pub fn description(mut self, description: AlertDescription) -> Self {
        self.description = Some(description);
        self
    }

    /// A button in its corner.
    pub fn action(mut self, action: AlertAction) -> Self {
        self.action = Some(action);
        self
    }
}

impl RenderOnce for Alert {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let corner = tokens::rounded_lg(cx);
        let (size, line) = TEXT_SM;
        // `bg-card text-card-foreground`, `bg-card text-destructive`
        let text = match self.variant {
            AlertVariant::Default => c.card_foreground,
            AlertVariant::Destructive => c.destructive,
        };
        let variant = self.variant;
        // `relative grid w-full rounded-lg border px-2.5 py-2 text-left text-sm
        // has-data-[slot=alert-action]:pr-18 has-[>svg]:grid-cols-[auto_1fr]
        // has-[>svg]:gap-x-2`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .items_start()
                .w_full()
                .gap(rem(0.5))
                .rounded(corner)
                .border_1()
                .border_color(c.border)
                .bg(c.card)
                .px(rem(0.625))
                .when(self.action.is_some(), |base| base.pr(rem(4.5)))
                .py(rem(0.5))
                .text_size(size)
                .line_height(line)
                .text_color(text)
        })
        .role(Role::Alert)
        // `*:[svg]:translate-y-0.5 *:[svg]:text-current`
        .children(
            self.icon
                .map(|icon| div().flex_none().mt(rem(0.125)).child(icon)),
        )
        .child(
            // `gap-0.5`
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(rem(0.125))
                .children(self.title)
                .children(self.description.map(|it| it.variant(variant))),
        )
        .children(self.action)
    }
}

/// What happened, in a line.
///
/// shadcn: `AlertTitle`.
#[derive(IntoElement)]
pub struct AlertTitle {
    base: Div,
}
part!(AlertTitle);

impl AlertTitle {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for AlertTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `font-medium`
        dressed(self.base, |base| base.font_weight(FontWeight::MEDIUM))
    }
}

/// Why it happened, and what to do.
///
/// shadcn: `AlertDescription`.
#[derive(IntoElement)]
pub struct AlertDescription {
    base: Div,
    variant: AlertVariant,
}
part!(AlertDescription);

impl AlertDescription {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: AlertVariant::Default,
        }
    }

    /// The alert's.
    fn variant(mut self, variant: AlertVariant) -> Self {
        self.variant = variant;
        self
    }
}

impl RenderOnce for AlertDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `text-sm text-muted-foreground`,
        // `*:data-[slot=alert-description]:text-destructive/90`
        let color = match self.variant {
            AlertVariant::Default => colors(cx).muted_foreground,
            AlertVariant::Destructive => colors(cx).destructive.opacity(0.9),
        };
        dressed(self.base, |base| {
            base.text_size(size).line_height(line).text_color(color)
        })
    }
}

/// The place of an alert's button.
///
/// shadcn: `AlertAction`.
#[derive(IntoElement)]
pub struct AlertAction {
    base: Div,
}
part!(AlertAction);

impl AlertAction {
    /// Without a button.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for AlertAction {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `absolute top-2 right-2`
        dressed(self.base, |base| {
            base.absolute().top(rem(0.5)).right(rem(0.5))
        })
    }
}
