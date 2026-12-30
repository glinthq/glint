//! Shared building blocks of the tool views: section headers, row actions, error
//! banners and empty states with buttons (confirmations: `crate::dialog`).
//!
//! Everything reads colors and sizes from the active `glint_theme::Theme`.

use std::rc::Rc;

use glint_kit::alert::{Alert, AlertAction, AlertTitle, AlertVariant};
use glint_kit::badge::Badge;
use glint_kit::button::Button;
use glint_kit::code_block::{CodeBlock, CodeBlockContent, CodeBlockCopyButton};
use glint_kit::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::tr;
use glint_theme::Theme;
use glint_ui::Says as _;
use glint_ui::{IconButton, IconButtonSize, IconName, icon};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder as _, px,
};
use smallvec::SmallVec;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Height of group headers in lists.
pub const GROUP_ROW: gpui_kit::Pixels = px(28.);

/// A selected list row: the selected fill, one step brighter under the pointer (the
/// hover layer over it), like the island tabs and tree rows.
pub fn selected_row<E: Styled + InteractiveElement>(row: E, t: &Theme) -> E {
    let hovered = glint_ui::style::selected_hover(t, t.surface.selected);
    row.bg(t.surface.selected).hover(move |s| s.bg(hovered))
}

/// The base container of a tool body: fills the island, Glint font, body text.
pub fn tool_root(t: &Theme) -> Div {
    div()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .relative()
        .font_family(t.font.ui_family.clone())
        .text_size(t.font.ui_size)
        .text_color(t.text.secondary)
}

/// A small ghost icon button shown inside rows (usually on hover). Rows and
/// section headers are clickable themselves (open a diff, collapse), so the
/// button keeps its click: the row under it does not act too.
pub fn row_action(
    id: impl Into<ElementId>,
    name: IconName,
    tooltip: impl Into<SharedString>,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> IconButton {
    IconButton::new(id, name)
        .tooltip(tooltip)
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            handler(event, window, cx)
        })
}

/// A group heading inside a tool list (shadcn command group heading: `text-xs`,
/// `muted-foreground`), with an optional chevron, count and trailing actions.
///
/// shadcn: kit `Command`'s group heading, which kit has only inside `Command`. Not kit
/// `Accordion` either: an accordion item holds its own panel, while a tool's section header
/// is one row of a virtual list whose rows follow it, and the item's trigger is one button,
/// so the header's own action buttons cannot sit inside it.
#[derive(IntoElement)]
pub struct SectionHeader {
    id: ElementId,
    label: SharedString,
    /// Shown when the pointer rests on the label (a file history's full path).
    label_tooltip: Option<SharedString>,
    count: Option<usize>,
    collapsed: Option<bool>,
    leading: Option<AnyElement>,
    actions: SmallVec<[AnyElement; 3]>,
    actions_in_sight: bool,
    on_toggle: Option<ClickHandler>,
}

impl SectionHeader {
    /// A header with `label`; clicking it does nothing until [`Self::on_toggle`].
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            label_tooltip: None,
            count: None,
            collapsed: None,
            leading: None,
            actions: SmallVec::new(),
            actions_in_sight: false,
            on_toggle: None,
        }
    }

    /// A tooltip on the label.
    pub fn label_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.label_tooltip = Some(tooltip.into());
        self
    }

    /// How many rows the section has, at the right end.
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// Shows a chevron; `true` = collapsed.
    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = Some(collapsed);
        self
    }

    /// An element before the label.
    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.leading = Some(element.into_any_element());
        self
    }

    /// A button at the right end.
    pub fn action(mut self, element: impl IntoElement) -> Self {
        self.actions.push(element.into_any_element());
        self
    }

    /// Shows the actions all the time, not only under the pointer.
    pub fn actions_in_sight(mut self) -> Self {
        self.actions_in_sight = true;
        self
    }

    /// What a click on the header does.
    pub fn on_toggle(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

/// The shared trigger for tool sections. A list header has a fixed row height,
/// while a task overview adds a divider and a hint beside its title.
pub fn section_heading(
    id: ElementId,
    leading: Option<AnyElement>,
    collapsed: Option<bool>,
    on_toggle: Option<ClickHandler>,
    t: &Theme,
) -> Stateful<Div> {
    let chevron = collapsed.map(|collapsed| {
        icon(
            if collapsed {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            },
            px(12.),
            t.text.faint,
        )
    });
    div()
        .id(id)
        .flex()
        .items_center()
        .children(leading)
        .children(chevron)
        .when_some(on_toggle, |this, handler| {
            this.cursor_pointer()
                .on_click(move |event, window, cx| handler(event, window, cx))
        })
}

/// What a heading's name keeps beside its actions: two characters, as they are cut.
const NAME_LEFT: gpui_kit::Pixels = px(16.);

const SECTION_GROUP: &str = "glint-tools-section";

impl RenderOnce for SectionHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let in_sight = self.actions_in_sight || self.actions.is_empty();
        section_heading(self.id, self.leading, self.collapsed, self.on_toggle, t)
            .group(SECTION_GROUP)
            .flex_none()
            .gap(px(6.))
            .h(GROUP_ROW)
            .w_full()
            .px(px(8.))
            .rounded(t.radius.sm)
            .text_size(t.font.ui_size_sm)
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text.faint)
            .whitespace_nowrap()
            // The label, the actions, and the count at the right end, under the counts of the
            // other sections. The name gives way to what is always in sight; actions shown under
            // the pointer take only what the name and the count leave: never a character of the
            // name (a shrink of a fraction of a pixel would cut it).
            .child({
                let label = self.label.clone();
                div()
                    .id("section-label")
                    .debug_selector(move || format!("section-label-{label}"))
                    .flex()
                    .items_center()
                    .h(GROUP_ROW)
                    .map(|title| {
                        if in_sight {
                            title.flex_1().min_w(NAME_LEFT)
                        } else {
                            title.flex_initial().min_w_0()
                        }
                    })
                    .child(div().min_w_0().truncate().child(self.label.clone()))
                    .when_some(self.label_tooltip.clone(), |label, tooltip| {
                        label.tip(move |_, _| glint_ui::tooltip(tooltip.clone()))
                    })
            })
            .map(|this| {
                let has_actions = !self.actions.is_empty();
                let actions = has_actions.then(|| {
                    let label = self.label.clone();
                    div()
                        .debug_selector(move || format!("section-actions-{label}"))
                        .flex()
                        .items_center()
                        .justify_end()
                        .h(GROUP_ROW)
                        .gap(px(2.))
                        .map(|actions| {
                            if in_sight {
                                actions.flex_none()
                            } else {
                                actions
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .invisible()
                                    .group_hover(SECTION_GROUP, |s| s.visible())
                            }
                        })
                        .children(self.actions)
                });
                let count = self.count.map(|count| {
                    let label = self.label.clone();
                    div()
                        .debug_selector(move || format!("section-count-{label}"))
                        .flex()
                        .items_center()
                        .h(GROUP_ROW)
                        .flex_none()
                        .text_color(t.text.muted)
                        .child(count.to_string())
                });
                if has_actions && in_sight {
                    // The count is whole or not drawn: when the name would be left without room it
                    // wraps onto a second line, which the row's height hides.
                    this.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap_x(px(6.))
                            .h(GROUP_ROW)
                            .min_w_0()
                            .overflow_hidden()
                            .children(actions)
                            .children(count),
                    )
                } else {
                    this.children(actions).children(count)
                }
            })
    }
}

/// A one-line destructive alert at the top of a tool, dismissible.
///
/// shadcn: the kit's `Alert`, `destructive`.
#[derive(IntoElement)]
pub struct ErrorBanner {
    message: SharedString,
    on_dismiss: Option<ClickHandler>,
}

impl ErrorBanner {
    /// A banner that says `message`.
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self {
            message: message.into(),
            on_dismiss: None,
        }
    }

    /// What its close button does; without it there is none.
    pub fn on_dismiss(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ErrorBanner {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // In the tool's margins.
        Alert::new("tool-error")
            .variant(AlertVariant::Destructive)
            .icon(IconName::CircleAlert)
            .title(AlertTitle::new().child(self.message))
            .w_auto()
            .flex_none()
            .mx(px(8.))
            .my(px(4.))
            .when_some(self.on_dismiss, |alert, handler| {
                let close = IconButton::new("tool-error-close", IconName::X)
                    .size(IconButtonSize::Small)
                    .on_click(move |event, window, cx| handler(event, window, cx));
                alert
                    .pr(px(32.))
                    .action(AlertAction::new().top(px(6.)).right(px(6.)).child(close))
            })
    }
}

/// A command the person runs in a terminal, whole, on more lines if need be, after its
/// `prompt`; the button `copy` copies it. The kit's block of code.
pub fn command_box(
    copy: &'static str,
    prompt: &'static str,
    command: impl Into<SharedString>,
    cx: &App,
) -> CodeBlock {
    let t = glint_theme::theme(cx);
    let locale = glint_ui::locale(cx);
    let command = command.into();
    let copies = CodeBlockCopyButton::new(copy, command.clone())
        .words(tr!(locale, "Copy the Command"), tr!(locale, "Copied"));
    CodeBlock::new((copy, 0_usize))
        .ground(t.surface.panel)
        .content(
            CodeBlockContent::new()
                .wrap(true)
                .font(t.font.code_family.clone())
                .child(
                    div()
                        .flex()
                        .gap(px(7.))
                        .child(div().flex_none().text_color(t.text.faint).child(prompt))
                        .child(div().flex_1().min_w_0().child(command))
                        // As high as a line, on its middle, and near the block's end, as in a header.
                        .child(div().flex_none().my(px(-0.5)).mr(px(-5.)).child(copies)),
                ),
        )
}

/// A centered empty state with a title, a help line and up to two buttons
/// (primary first). Used where an [`glint_ui::EmptyState`] needs actions.
///
/// shadcn: built on kit `Empty`, drawn as the kit draws it; the buttons go in its content
/// slot.
#[derive(IntoElement)]
pub struct EmptyActions {
    icon: Option<IconName>,
    title: SharedString,
    description: Option<SharedString>,
    buttons: SmallVec<[AnyElement; 2]>,
}

impl EmptyActions {
    /// An empty state named `title`.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            icon: None,
            title: title.into(),
            description: None,
            buttons: SmallVec::new(),
        }
    }

    /// The icon over the title.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The words under the title.
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// A button under the words, after those before it.
    pub fn button(mut self, button: impl IntoElement) -> Self {
        self.buttons.push(button.into_any_element());
        self
    }
}

impl RenderOnce for EmptyActions {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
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
        Empty::new()
            .size_full()
            .child(header)
            .when(!self.buttons.is_empty(), |this| {
                this.child(EmptyContent::new().children(self.buttons))
            })
    }
}

/// The tag of something offered but not built yet ("Soon"), where a shortcut would
/// be: the kit's outline `Badge`.
pub fn soon_tag(_: &Theme, locale: glint_l10n::Locale) -> Badge {
    Badge::new().outline().child(
        div()
            .debug_selector(|| "soon-tag".into())
            .child(glint_l10n::tr!(locale, "Soon")),
    )
}

/// [`wide_button`] for something not built yet: the label faint, [`soon_tag`]
/// in place of the key hint. A click still says so (the command's notice).
pub fn soon_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    t: &Theme,
    locale: glint_l10n::Locale,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let label: SharedString = label.into();
    Button::new(id)
        .outline()
        .w_full()
        .child(
            div()
                .flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(div().text_color(t.text.faint).child(label))
                .child(soon_tag(t, locale)),
        )
        .says("Not available yet")
        .on_click(handler)
}

/// A full-width button with a label on the left and a key hint on the right.
pub fn wide_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    keystroke: Option<&str>,
    primary: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let label: SharedString = label.into();
    Button::new(id)
        .map(|b| if primary { b.primary() } else { b.outline() })
        .w_full()
        .child(
            div()
                .flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(label)
                .when_some(keystroke, |this, keys| {
                    this.child(
                        div()
                            .text_size(px(11.))
                            .opacity(0.7)
                            .child(glint_ui::KeyText::new(keys)),
                    )
                }),
        )
        .on_click(handler)
}

/// The keys of `command` in GPUI spelling: what the application's keymap binds it to
/// (the person's own changes included) or, for a tool shown without the application
/// (a gallery, a test), the platform's default key.
pub fn command_keys(command: &str, cx: &App) -> Option<String> {
    if glint_ui::has_command_key_lookup() {
        return glint_ui::command_key(command, cx);
    }
    glint_settings::commands::default_key(command, glint_theme::platform(cx))
        .and_then(|key| glint_settings::KeySequence::parse(&key).ok())
        .map(|keys| keys.to_gpui())
}

/// [`command_keys`] as the platform writes them (`⇧⌘P`, `Ctrl+Shift+P`), with
/// `fallback` (GPUI spelling, `secondary` for ⌘ / Ctrl) when the command has no key.
pub fn command_key_text(command: &str, fallback: &str, cx: &App) -> String {
    let keys = command_keys(command, cx).unwrap_or_else(|| fallback.to_string());
    glint_ui::key_text(&keys, cx)
}

/// [`command_keys`], or `fallback` (GPUI spelling, `secondary` for ⌘ / Ctrl) for a
/// command without a key.
pub fn command_keys_or(command: &str, fallback: &str, cx: &App) -> String {
    command_keys(command, cx).unwrap_or_else(|| fallback.to_string())
}
