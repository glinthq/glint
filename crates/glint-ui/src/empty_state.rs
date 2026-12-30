//! Empty states: a centered title, one line of help and key hints as `Kbd`
//! chips (DESIGN.md "Empty states").
//!
//! A hint is plain text ([`EmptyState::hint`]) or a clickable row that runs its
//! command ([`EmptyState::action_hint`]); the keystroke of an action row is
//! optional, so an unbound command still gets a row.
//!
//! ```ignore
//! use glint_ui::{EmptyState, IconName};
//! EmptyState::new("No open editors")
//!     .icon(IconName::Files)
//!     .description("Open a file from the tree or jump anywhere with ⌘K.")
//!     .action_hint("go-to-file", "Go to file", Some("cmd-p".into()), |_, window, cx| {
//!         open_go_to(window, cx)
//!     })
//!     .action_hint("commands", "Show all commands", None, |_, window, cx| {
//!         open_commands(window, cx)
//!     })
//!     .hint("Search everywhere", "cmd-k")
//! ```

use glint_kit::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, TestSupportExt as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use smallvec::SmallVec;

use crate::assets::IconName;
use crate::kbd::{KeyChord, format_keystroke};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// GPUI group of an action row, for its chips' hover style.
const HOVER_GROUP: &str = "glint-empty-hint";

/// One hint row.
struct Hint {
    label: SharedString,
    /// GPUI syntax; `None` (or empty) shows no chips.
    keystroke: Option<String>,
    /// Element id and click handler of an action row.
    action: Option<(ElementId, ClickHandler)>,
}

/// A centered placeholder for an empty island or list.
///
/// shadcn: the kit's `Empty`; this adds the key hint rows (DESIGN.md "Empty states") and the block below that keeps the rest
/// in place.
#[derive(IntoElement)]
pub struct EmptyState {
    title: SharedString,
    description: Option<SharedString>,
    icon: Option<IconName>,
    hints: SmallVec<[Hint; 4]>,
    content: Option<AnyElement>,
    below: Option<AnyElement>,
}

impl EmptyState {
    /// An empty state with a title.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            icon: None,
            hints: SmallVec::new(),
            content: None,
            below: None,
        }
    }

    /// One line of help under the title.
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Something to pick under the description (a row of cards, say), up to
    /// 640px wide and never wider than the island.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Something that comes and goes under the rest (a card that says what is
    /// missing, say), as wide as the content. With it the rest sits a little
    /// above the middle — two parts of the room above it, three below — and
    /// what is below takes the room under it without moving it: the rest only
    /// rises when there is not room enough. Pass an empty element while there
    /// is nothing to show, so the rest keeps its place when something comes.
    pub fn below(mut self, below: impl IntoElement) -> Self {
        self.below = Some(below.into_any_element());
        self
    }

    /// An icon above the title, in a gray square.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A key hint row: label on the left, keystroke chips on the right.
    pub fn hint(mut self, label: impl Into<SharedString>, keystroke: &str) -> Self {
        self.hints.push(Hint {
            label: label.into(),
            keystroke: Some(keystroke.to_string()),
            action: None,
        });
        self
    }

    /// A clickable hint row (a ghost button): `handler` runs on click, the
    /// keystroke (GPUI syntax, `None` when unbound) shows as chips. `id` names the
    /// row's element and must be unique within this empty state.
    pub fn action_hint(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        keystroke: Option<String>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.hints.push(Hint {
            label: label.into(),
            keystroke,
            action: Some((id.into(), Box::new(handler))),
        });
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let key_style = glint_theme::platform(cx);
        let (hover_bg, active_bg, hover_fg) = (t.surface.hover, t.surface.active, t.text.primary);
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(24.))
            .font_family(t.font.ui_family.clone());
        // The kit's `Empty` as it draws itself: its header with the icon,
        // title and description, then what is to pick and the key hints. Only its own
        // padding and growth go, since the root below places it in the island.
        let header = EmptyHeader::new()
            .when_some(self.icon, |this, name| {
                this.child(
                    EmptyMedia::new()
                        .variant(EmptyMediaVariant::Icon)
                        .icon(name),
                )
            })
            .child(EmptyTitle::new().child(self.title))
            .when_some(self.description, |this, text| {
                this.child(EmptyDescription::new().child(text))
            });
        let body = Empty::new()
            .flex_none()
            .p_0()
            .child(header)
            .when_some(self.content, |this, content| {
                this.child(div().w_full().max_w(px(640.)).child(content))
            })
            .when(!self.hints.is_empty(), |this| {
                this.child(
                    // Up to 300px, never wider than the island (narrow panels).
                    EmptyContent::new()
                        .max_w(px(300.))
                        .items_stretch()
                        .gap(px(2.))
                        .text_left()
                        .children(self.hints.into_iter().map(|hint| {
                            let keys = hint.keystroke.filter(|k| !k.trim().is_empty());
                            let clickable = hint.action.is_some();
                            let row = div()
                                .flex()
                                .items_center()
                                .h(px(28.))
                                .px(px(10.))
                                .rounded(t.radius.md)
                                .text_size(t.font.ui_size)
                                .text_color(t.text.muted)
                                .gap(px(12.))
                                .when(clickable, |this| this.group(HOVER_GROUP))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(hint.label.clone()),
                                )
                                .when_some(keys.as_deref(), |this, keys| {
                                    // The hover fill matches the plain chip color.
                                    let chips = KeyChord::new(keys)
                                        .when(clickable, |c| c.raised_on_hover(HOVER_GROUP));
                                    this.child(div().flex_none().child(chips))
                                });
                            let Some((id, handler)) = hint.action else {
                                return row.into_any_element();
                            };
                            // A ghost button: neutral hover and press fills, the
                            // label brightens; the shortcut is its description.
                            row.id(id)
                                .role(Role::Button)
                                .aria_label(hint.label)
                                .when_some(keys, |this, keys| {
                                    this.aria_description(format_keystroke(&keys, key_style))
                                })
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                                .active(move |s| s.bg(active_bg))
                                // The press is not claimed: like any click in it,
                                // it focuses the island around (Go to then opens
                                // the file in that island).
                                .on_click(move |event, window, cx| handler(event, window, cx))
                                .test_support()
                                .into_any_element()
                        })),
                )
            });
        match self.below {
            None => root.justify_center().child(body),
            // The room above and below the rest, two parts to three, places
            // it; what is below sits at the top of its share, and only when it
            // needs more than that share does the share grow (and the rest rise).
            Some(below) => root
                .child(div().flex_1().flex_grow(2.).w_full().min_h(px(0.)))
                .child(body)
                .child(
                    div()
                        .flex_1()
                        .flex_grow(3.)
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        // The gap is the block's, not its share's: padding there
                        // would make that share the larger and lift the rest.
                        .child(div().mt(px(14.)).w_full().max_w(px(640.)).child(below)),
                ),
        }
    }
}
