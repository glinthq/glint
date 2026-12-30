//! What a commit's card shows, wherever it opens: beside a row of History and over a line of the
//! editor (blame). One card for both, so the two cannot drift apart.

use glint_kit::button::Button;
use glint_kit::popover::popover_surface;
use glint_ui::Says as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use glint_l10n::tr;
use glint_ui::{IconName, icon};

type Copy = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Lines of a message's body a card shows.
const BODY_LINES: usize = 12;

/// The part of a message's `body` a card has room for: its first lines, and "…" when there
/// are more.
pub fn lines_shown(body: &str) -> String {
    let mut lines: Vec<&str> = body.lines().take(BODY_LINES + 1).collect();
    if lines.len() > BODY_LINES {
        lines.truncate(BODY_LINES);
        lines.push("…");
    }
    lines.join("\n")
}

/// A commit's author, date and message, what is added under them, and its id with Copy.
///
/// shadcn: Hover Card's look (the kit's popover surface). The kit's `HoverCard` itself does
/// not fit: History has one card for all its rows, which a click and a scroll close, and the
/// kit's closes only when the pointer leaves; the blame's opens from text painted in the
/// editor, which is no element to open from. The status bar's item could be one, but it shows
/// that same blame card, and one card opens and closes one way: by GPUI's hoverable tooltip.
#[derive(IntoElement)]
pub struct CommitCardFrame {
    id: &'static str,
    width: Pixels,
    author: SharedString,
    when: SharedString,
    message: SharedString,
    body: Option<SharedString>,
    sections: Vec<AnyElement>,
    short_id: SharedString,
    copied: bool,
    on_copy: Copy,
    actions: Vec<AnyElement>,
}

impl CommitCardFrame {
    /// The card `id` of the commit `short_id` by `author`; `on_copy` copies its whole id.
    pub fn new(
        id: &'static str,
        width: Pixels,
        author: impl Into<SharedString>,
        when: impl Into<SharedString>,
        message: impl Into<SharedString>,
        short_id: impl Into<SharedString>,
        on_copy: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id,
            width,
            author: author.into(),
            when: when.into(),
            message: message.into(),
            body: None,
            sections: Vec::new(),
            short_id: short_id.into(),
            copied: false,
            on_copy: Box::new(on_copy),
            actions: Vec::new(),
        }
    }

    /// The message's body, quieter than its subject.
    pub fn body(mut self, body: Option<String>) -> Self {
        self.body = body.map(Into::into);
        self
    }

    /// Adds a part of its own between the message and the id, with a line above it.
    pub fn section(mut self, part: impl IntoElement) -> Self {
        self.sections.push(part.into_any_element());
        self
    }

    /// Whether the id was just copied.
    pub fn copied(mut self, copied: bool) -> Self {
        self.copied = copied;
        self
    }

    /// Adds a button at the right of the id.
    pub fn action(mut self, button: impl IntoElement) -> Self {
        self.actions.push(button.into_any_element());
        self
    }
}

impl RenderOnce for CommitCardFrame {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let id = self.id;
        let section = || div().px(px(10.)).py(px(7.));
        let line = |name: IconName| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon(name, px(13.), t.text.muted))
        };
        popover_surface(div(), cx)
            .id(id)
            .debug_selector(move || id.into())
            .flex()
            .flex_col()
            // A set width: the message wraps the same on every frame. The row the card
            // hangs on may not wrap its text; the card does.
            .w(self.width)
            .whitespace_normal()
            .p_0()
            .overflow_hidden()
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.secondary)
            .child(
                section()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        line(IconName::CircleUser).child(
                            div()
                                .min_w_0()
                                .text_color(t.accent.primary)
                                .child(self.author),
                        ),
                    )
                    .child(line(IconName::Clock).child(self.when))
                    .child(div().text_color(t.text.primary).child(self.message))
                    .children(self.body.map(|body| {
                        // Long lines wrap: the height is bounded too.
                        div()
                            .debug_selector(|| "commit-card-body".into())
                            .max_h(px(220.))
                            .overflow_hidden()
                            .child(body)
                    })),
            )
            .children(self.sections.into_iter().flat_map(|part| {
                [
                    glint_ui::separator().into_any_element(),
                    section().child(part).into_any_element(),
                ]
            }))
            .child(glint_ui::separator())
            .child(
                section()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(glint_ui::style::keeps_focus(
                                // The id is the button's words: a click on it copies the
                                // whole one, as a click on the icon does.
                                Button::new(SharedString::from(format!("{id}-copy")))
                                    .ghost()
                                    .xsmall()
                                    .icon(if self.copied {
                                        IconName::Check
                                    } else {
                                        IconName::Copy
                                    })
                                    .label(self.short_id)
                                    .font_family(t.font.code_family.clone())
                                    .says(tr!(locale, "Copy"))
                                    .on_click(self.on_copy),
                            ))
                            .when(self.copied, |row| {
                                row.child(
                                    div().text_color(t.text.faint).child(tr!(locale, "Copied")),
                                )
                            }),
                    )
                    .children(self.actions),
            )
    }
}
