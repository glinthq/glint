//! A tool's header row — Files, Git, Changes, the agent chat, Structure, a
//! diff's toolbar — built one way everywhere, so the rows under the tabs line
//! up from tool to tool: one height (the island header's, which follows the
//! theme's density), one padding, one title type, and actions of one size
//! ([`crate::IconButtonSize::Toolbar`]) with one gap between them.
//!
//! Left to right: what the tool shows (an icon, a title, a branch, two sides),
//! then words and text buttons (a status, Sync), then the icon actions.
//!
//! ```ignore
//! ToolHeader::new("git-header")
//!     .child(icon(IconName::GitBranch, px(14.), t.text.muted))
//!     .title("main")
//!     .trailing(Button::new("git-sync").xsmall().outline().label("Sync"))
//!     .action(IconButton::new("git-refresh", IconName::RefreshCw))
//!     .action(IconMenuButton::new("git-more", IconName::Ellipsis))
//! ```

use glint_kit::input::Input;
use glint_kit::tokens::{rem, rounded_md};
use gpui_kit::base::input::InputState;
use gpui_kit::{
    AnyElement, App, Div, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use smallvec::SmallVec;

use crate::style::sizes;

/// One of the left part's items.
enum Leading {
    Element(AnyElement),
    Title(SharedString),
}

/// A tool's header row: what it shows, words, then its icon actions.
///
/// shadcn: kit `Toolbar`. Not used: one header row for every tool, as tall as the island
/// header at every density (DESIGN.md "Tool headers and icon buttons").
#[derive(IntoElement)]
pub struct ToolHeader {
    id: ElementId,
    leading: SmallVec<[Leading; 4]>,
    trailing: SmallVec<[AnyElement; 2]>,
    actions: SmallVec<[AnyElement; 6]>,
    divider: bool,
}

impl ToolHeader {
    /// An empty header.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            leading: SmallVec::new(),
            trailing: SmallVec::new(),
            actions: SmallVec::new(),
            divider: false,
        }
    }

    /// Something on the left (an icon, a menu, a badge), after what is there.
    pub fn child(mut self, element: impl IntoElement) -> Self {
        self.leading
            .push(Leading::Element(element.into_any_element()));
        self
    }

    /// The tool's title on the left, in the header's title type; cut with …
    /// when the row is narrow.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.leading.push(Leading::Title(title.into()));
        self
    }

    /// Words or a text button on the right, before the icon actions (a status,
    /// Sync).
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }

    /// An icon action on the right ([`crate::IconButton`], [`crate::IconMenuButton`]).
    pub fn action(mut self, element: impl IntoElement) -> Self {
        self.actions.push(element.into_any_element());
        self
    }

    /// A line under the row, where what follows is not a list of its own.
    pub fn divider(mut self, divider: bool) -> Self {
        self.divider = divider;
        self
    }
}

/// A tool's filter row (Structure's, Problems'): a field and its icon actions,
/// under the tabs, the same everywhere.
pub fn filter_row() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(sizes::ACTION_GAP)
        .px(sizes::FILTER_ROW_PADDING_X)
        .pt(px(2.))
        .pb(px(6.))
}

/// A field in the place of a row's words, to give the row's subject another name: as high as a
/// small button, so the row keeps its height.
pub fn row_field(state: &Entity<InputState>, cx: &App) -> Input {
    // h-6 rounded-md px-1.5
    Input::new(state)
        .h(rem(1.5))
        .px(rem(0.375))
        .rounded(rounded_md(cx))
}

/// Icon actions side by side, as a header has them: the gap every group of
/// icons in Glint has.
pub fn action_group() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(sizes::ACTION_GAP)
}

impl RenderOnce for ToolHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let leading = self.leading.into_iter().map(|item| match item {
            Leading::Element(element) => element,
            Leading::Title(title) => div()
                .min_w_0()
                .truncate()
                .text_color(t.text.primary)
                .font_weight(FontWeight::MEDIUM)
                .child(title)
                .into_any_element(),
        });
        div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .gap(sizes::HEADER_GAP)
            .h(t.metrics.island_header_height)
            .pl(sizes::HEADER_PADDING_LEFT)
            .pr(sizes::HEADER_PADDING_RIGHT)
            .when(self.divider, |row| {
                row.border_b_1().border_color(t.border.divider)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(sizes::HEADER_GAP)
                    .children(leading),
            )
            .children(self.trailing)
            .when(!self.actions.is_empty(), |row| {
                row.child(action_group().children(self.actions))
            })
    }
}
