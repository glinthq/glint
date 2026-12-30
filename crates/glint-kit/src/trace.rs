//! `trace`: what an agent does, a line for each step.
//!
//! ```ignore
//! Trace::new()
//!     .child(TraceLine::new().icon(TraceIcon::new(IconName::File)).title(TraceTitle::text("Read")))
//!     .child(
//!         TraceCollapsible::new("steps")
//!             .trigger(TraceCollapsibleTrigger::new().line(line))
//!             .content(TraceCollapsibleContent::new().child(steps)),
//!     )
//! ```

use gpui_kit::assets::IconName;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::collapsible::{Openness, opens};
use crate::part::{Press, dressed, folds, part};
use crate::shimmer::ShimmerText;
use crate::tokens::{self, CHANGE, Outline, TEXT_SM, colors, rem};

/// The group of a step that can be pressed: its words follow the pointer.
const GROUP: &str = "trace-row";

/// What an agent does, a line for each step.
///
/// shadcn: `Trace`.
#[derive(IntoElement)]
pub struct Trace {
    base: Div,
}
part!(Trace);

impl Trace {
    /// Without steps.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for Trace {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex w-full min-w-0 flex-col gap-2`
        dressed(self.base, |base| {
            base.flex().flex_col().w_full().min_w_0().gap(rem(0.5))
        })
    }
}

/// How a step goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceStatus {
    /// It goes on: a light passes over its words.
    Running,
    /// It went wrong.
    Error,
    /// It has not started.
    Pending,
}

/// A step: an icon, what it does and a few words about it.
///
/// shadcn: `TraceLine`.
#[derive(IntoElement)]
pub struct TraceLine {
    base: Div,
    status: Option<TraceStatus>,
    icon: Option<TraceIcon>,
    title: Option<TraceTitle>,
    children: SmallVec<[AnyElement; 1]>,
    /// It is in something that can be pressed.
    pressed: bool,
}
part!(TraceLine, children);

impl TraceLine {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            status: None,
            icon: None,
            title: None,
            children: SmallVec::new(),
            pressed: false,
        }
    }

    /// How it goes. A step that is done has no status.
    pub fn status(mut self, status: impl Into<Option<TraceStatus>>) -> Self {
        self.status = status.into();
        self
    }

    /// Its icon.
    pub fn icon(mut self, icon: TraceIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// What it does.
    pub fn title(mut self, title: TraceTitle) -> Self {
        self.title = Some(title);
        self
    }

    /// A few words about it, or more than one time.
    pub fn description(mut self, description: TraceDescription) -> Self {
        self.children.push(description.into_any_element());
        self
    }
}

impl RenderOnce for TraceLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        // `text-muted-foreground data-[status=error]:text-destructive`
        let color = match self.status {
            Some(TraceStatus::Error) => c.destructive,
            _ => c.muted_foreground,
        };
        // `in-[a:hover,button:hover]:text-foreground
        // data-[status=error]:in-[a:hover,button:hover]:text-destructive`
        let hover = match self.status {
            Some(TraceStatus::Error) => c.destructive,
            _ => c.foreground,
        };
        let running = self.status == Some(TraceStatus::Running);
        // `flex w-fit max-w-full min-w-0 items-center gap-2 text-sm`
        dressed(self.base, |base| {
            base.flex()
                .max_w_full()
                .min_w_0()
                .self_start()
                .items_center()
                .gap(rem(0.5))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.1)
                .text_color(color)
                // `data-[status=pending]:opacity-60`
                .when(self.status == Some(TraceStatus::Pending), |base| {
                    base.opacity(0.6)
                })
        })
        // GPUI hands a color that comes with the pointer on to an icon only from what has an id.
        .id("trace-line")
        .when(self.pressed, |line| {
            line.group_hover(GROUP, move |line| line.text_color(hover))
        })
        .children(self.icon)
        .children(self.title.map(|title| TraceTitle { running, ..title }))
        .children(self.children)
    }
}

/// The icon of a step.
///
/// shadcn: `TraceIcon`.
#[derive(IntoElement)]
pub struct TraceIcon {
    base: Div,
}
part!(TraceIcon);

impl TraceIcon {
    /// The icon `icon`.
    pub fn new(icon: impl Into<Icon>) -> Self {
        Self {
            base: div().child(icon.into().size_unless_set(rem(1.))),
        }
    }
}

impl RenderOnce for TraceIcon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex size-4 shrink-0 items-center justify-center`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .size(rem(1.))
                .items_center()
                .justify_center()
        })
    }
}

/// What a step does.
///
/// shadcn: `TraceTitle`.
#[derive(IntoElement)]
pub struct TraceTitle {
    base: Div,
    text: Option<SharedString>,
    id: Option<ElementId>,
    running: bool,
}
part!(TraceTitle);

impl TraceTitle {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            text: None,
            id: None,
            running: false,
        }
    }

    /// The words `text`, which a light passes over while the step goes on.
    pub fn text(text: impl Into<SharedString>) -> Self {
        Self {
            text: Some(text.into()),
            ..Self::new()
        }
    }

    /// Tells the light over the same words of two steps apart.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
}

impl RenderOnce for TraceTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (running, id) = (self.running, self.id);
        // `min-w-0 truncate motion-reduce:shimmer-none`, and of a line that is running `shimmer`
        dressed(self.base, |base| base.min_w_0().truncate()).children(self.text.map(|text| {
            if running {
                let words = ShimmerText::new(text);
                match id {
                    Some(id) => words.id(id),
                    None => words,
                }
                .into_any_element()
            } else {
                text.into_any_element()
            }
        }))
    }
}

/// A few words about a step: a number, a time.
///
/// shadcn: `TraceDescription`.
#[derive(IntoElement)]
pub struct TraceDescription {
    base: Div,
}
part!(TraceDescription);

impl TraceDescription {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for TraceDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).muted_foreground.opacity(0.7);
        // `shrink-0 text-muted-foreground/70`
        dressed(self.base, |base| base.flex_none().text_color(color))
    }
}

/// A step that leads somewhere, without anything to open under it: a file.
///
/// shadcn: `Trace`'s `*:has-[>[data-slot=trace-line]]`, a `<button>` or an `<a>` around a line.
#[derive(IntoElement)]
pub struct TraceButton {
    base: Div,
    line: TraceLine,
    press: Press,
}
part!(TraceButton, styled);

impl TraceButton {
    /// The step `line`, and what pressing it does.
    pub fn new(
        id: impl Into<ElementId>,
        line: TraceLine,
        act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            base: div(),
            line,
            press: Press::new(id, act),
        }
    }
}

impl RenderOnce for TraceButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = TraceLine {
            pressed: true,
            ..self.line
        };
        let row = dressed(self.base, |base| row(base, cx).child(line));
        ringed(self.press.on(row).group(GROUP), cx)
    }
}

/// `flex w-fit max-w-full min-w-0 rounded-md text-left outline-none`: around a line that can be
/// pressed.
fn row(base: Div, cx: &App) -> Div {
    base.relative()
        .flex()
        .self_start()
        .max_w_full()
        .min_w_0()
        .rounded(tokens::rounded_md(cx))
}

/// `focus-visible:ring-3 focus-visible:ring-ring/50`
fn ringed(row: gpui_kit::Stateful<Div>, cx: &App) -> gpui_kit::Stateful<Div> {
    let ring = vec![(px(3.), colors(cx).ring.opacity(0.5))];
    let corner = Outline::bare(tokens::rounded_md(cx));
    tokens::focus_ring_of(row, corner, ring, cx, |style| style)
}

/// A step that opens: the steps it is made of, or what came of it.
///
/// shadcn: `TraceCollapsible`.
#[derive(IntoElement)]
pub struct TraceCollapsible {
    base: Div,
    id: ElementId,
    opens: Openness,
    trigger: Option<TraceCollapsibleTrigger>,
    content: Option<TraceCollapsibleContent>,
}
part!(TraceCollapsible, styled);
opens!(TraceCollapsible);

impl TraceCollapsible {
    /// Nothing to press, and nothing to open.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            opens: Openness::default(),
            trigger: None,
            content: None,
        }
    }

    /// The step.
    pub fn trigger(mut self, trigger: TraceCollapsibleTrigger) -> Self {
        self.trigger = Some(trigger);
        self
    }

    /// What opens under it.
    pub fn content(mut self, content: TraceCollapsibleContent) -> Self {
        self.content = Some(content);
        self
    }
}

impl RenderOnce for TraceCollapsible {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (open, toggle) = self.opens.resolve(&self.id, window, cx);
        let moves = tokens::animates(cx);
        let trigger = self.trigger.map(|trigger| {
            let press = Press::new((self.id.clone(), "trigger"), move |_, window, cx| {
                toggle(window, cx);
            });
            let turn = turned(&self.id, open, moves, window, cx);
            trigger.draw(press, open, turn, cx)
        });
        // `h-(--collapsible-panel-height) overflow-hidden transition-[height] duration-200`
        let content = self.content.map(IntoElement::into_any_element);
        let content = content.and_then(|content| folds(&self.id, open, content, window, cx));
        // `flex w-full min-w-0 flex-col`
        dressed(self.base, |base| base.flex().flex_col().w_full().min_w_0())
            .children(trigger)
            .children(content)
    }
}

/// How far the arrow of a step is turned, of a quarter: `transition-transform`.
fn turned(id: &ElementId, open: bool, moves: bool, window: &mut Window, cx: &mut App) -> f32 {
    let to = if open { 1. } else { 0. };
    if !moves {
        return to;
    }
    transition(
        (id.clone(), "arrow"),
        to,
        Transition::new(CHANGE),
        window,
        cx,
    )
}

/// The step one presses, with an arrow after it.
///
/// shadcn: `TraceCollapsibleTrigger`.
pub struct TraceCollapsibleTrigger {
    base: Div,
    line: Option<TraceLine>,
    title: Option<TraceTitle>,
}
part!(TraceCollapsibleTrigger, styled);

impl TraceCollapsibleTrigger {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            line: None,
            title: None,
        }
    }

    /// The step.
    pub fn line(mut self, line: TraceLine) -> Self {
        self.line = Some(line);
        self
    }

    /// Words alone, in place of a step.
    pub fn title(mut self, title: TraceTitle) -> Self {
        self.title = Some(title);
        self
    }

    fn draw(self, press: Press, open: bool, turn: f32, cx: &App) -> impl IntoElement + use<> {
        let c = colors(cx);
        let error = self
            .line
            .as_ref()
            .is_some_and(|line| line.status == Some(TraceStatus::Error));
        // `text-muted-foreground hover:text-foreground has-[[data-status=error]]:text-destructive`
        let (color, hover) = if error {
            (c.destructive, c.destructive)
        } else {
            (c.muted_foreground, c.foreground)
        };
        let titled = self.title.is_some();
        // `flex w-fit max-w-full min-w-0 cursor-pointer items-center gap-1 rounded-md text-left`
        let trigger = dressed(self.base, |base| {
            row(base, cx)
                .items_center()
                .gap(rem(0.25))
                .text_color(color)
        })
        .children(self.line.map(|line| TraceLine {
            pressed: true,
            ..line
        }))
        .children(self.title);
        ringed(press.on(trigger).group(GROUP).aria_expanded(open), cx)
            .hover(move |trigger| trigger.text_color(hover))
            // `group-aria-expanded/trace-collapsible-trigger:rotate-90`
            .child(
                TraceIcon::new(Icon::new(IconName::ChevronRight).turned(turn / 4.))
                    // `[[data-slot=trace-title]~&]:-ml-1`
                    .when(titled, |icon| icon.ml(-rem(0.25))),
            )
    }
}

/// What a step opens to.
///
/// shadcn: `TraceCollapsibleContent`.
#[derive(IntoElement)]
pub struct TraceCollapsibleContent {
    base: Div,
}
part!(TraceCollapsibleContent);

impl TraceCollapsibleContent {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for TraceCollapsibleContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (line, text) = (c.border, c.muted_foreground);
        // `mt-2 mb-1 ml-[calc(--spacing(2)-1px)] min-w-0 border-l pr-1 pl-4 leading-relaxed
        // wrap-break-word text-muted-foreground`. The margins are inside of what is measured, so
        // that they open with it.
        div()
            .w_full()
            .flex()
            .flex_col()
            .pt(rem(0.5))
            .pb(rem(0.25))
            .child(dressed(self.base, |base| {
                base.ml(rem(0.5) - px(1.))
                    .min_w_0()
                    .border_l_1()
                    .border_color(line)
                    .pr(rem(0.25))
                    .pl(rem(1.))
                    .line_height(gpui_kit::relative(1.625))
                    .text_color(text)
            }))
    }
}
