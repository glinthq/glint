//! `attachment`: a file or a picture that goes with a message.
//!
//! ```ignore
//! Attachment::new("file")
//!     .size(AttachmentSize::Sm)
//!     .media(AttachmentMedia::new().icon(IconName::File))
//!     .content(AttachmentContent::new().title(AttachmentTitle::text("notes.md")))
//!     .actions(AttachmentActions::new().child(attachment_action("remove").icon(IconName::X)))
//! ```

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Axis, ClickEvent, Div, ElementId, FontWeight, ImageSource, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Pixels, RenderOnce, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, px,
};

use crate::Icon;
use crate::button::{Button, ButtonSize};
use crate::fade::scroll_fade;
use crate::part::{Press, dressed, own_corner, part};
use crate::shimmer::ShimmerText;
use crate::spinner::Spinner;
use crate::tokens::{self, TEXT_SM, TEXT_XS, colors, rem};

/// How a file is getting on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttachmentState {
    /// It is a place for a file.
    Idle,
    /// It is on its way.
    Uploading,
    /// It is being read.
    Processing,
    /// It did not get there.
    Error,
    /// It is there.
    #[default]
    Done,
}

/// How big a file is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttachmentSize {
    /// Its picture is 35 px high.
    #[default]
    Default,
    /// 28 px.
    Sm,
    /// 24.5 px.
    Xs,
}

/// Where the picture of a file stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttachmentOrientation {
    /// Before its name.
    #[default]
    Horizontal,
    /// Over its name.
    Vertical,
}

/// What the parts of a file go by.
#[derive(Clone, Copy, Default)]
struct Of {
    state: AttachmentState,
    size: AttachmentSize,
    orientation: AttachmentOrientation,
}

impl Of {
    fn vertical(self) -> bool {
        self.orientation == AttachmentOrientation::Vertical
    }

    fn failed(self) -> bool {
        self.state == AttachmentState::Error
    }

    /// `text-sm`, `text-xs`
    fn text(self) -> (Pixels, Pixels) {
        match self.size {
            AttachmentSize::Default => TEXT_SM,
            AttachmentSize::Sm | AttachmentSize::Xs => TEXT_XS,
        }
    }
}

/// A file or a picture that goes with a message.
///
/// shadcn: `Attachment`.
#[derive(IntoElement)]
pub struct Attachment {
    base: Div,
    id: ElementId,
    of: Of,
    media: Option<AttachmentMedia>,
    content: Option<AttachmentContent>,
    actions: Option<AttachmentActions>,
    trigger: Option<AttachmentTrigger>,
}
part!(Attachment, styled);

impl Attachment {
    /// A file without a name.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            of: Of::default(),
            media: None,
            content: None,
            actions: None,
            trigger: None,
        }
    }

    /// How it is getting on.
    pub fn state(mut self, state: AttachmentState) -> Self {
        self.of.state = state;
        self
    }

    /// How big it is.
    pub fn size(mut self, size: AttachmentSize) -> Self {
        self.of.size = size;
        self
    }

    /// Where its picture stands.
    pub fn orientation(mut self, orientation: AttachmentOrientation) -> Self {
        self.of.orientation = orientation;
        self
    }

    /// Its icon or its picture.
    pub fn media(mut self, media: AttachmentMedia) -> Self {
        self.media = Some(media);
        self
    }

    /// Its name.
    pub fn content(mut self, content: AttachmentContent) -> Self {
        self.content = Some(content);
        self
    }

    /// What can be done with it.
    pub fn actions(mut self, actions: AttachmentActions) -> Self {
        self.actions = Some(actions);
        self
    }

    /// What pressing it does.
    pub fn trigger(mut self, trigger: AttachmentTrigger) -> Self {
        self.trigger = Some(trigger);
        self
    }
}

impl RenderOnce for Attachment {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let of = self.of;
        let c = colors(cx).clone();
        let corner = match of.size {
            // `rounded-lg`
            AttachmentSize::Xs => tokens::rounded_lg(cx),
            // `rounded-xl`
            _ => tokens::rounded_xl(cx),
        };
        let corner = own_corner(&mut self.base, corner, window);
        // `gap-2`, `gap-2.5`, `gap-1.5`; with a media `p-2`, `p-1.5`, `p-1`, and without one
        // `px-2.5 py-2`, `px-2 py-1.5`, `px-1.5 py-1`
        let (gap, media, beside, above) = match of.size {
            AttachmentSize::Default => (0.5, 0.5, 0.625, 0.5),
            AttachmentSize::Sm => (0.625, 0.375, 0.5, 0.375),
            AttachmentSize::Xs => (0.375, 0.25, 0.375, 0.25),
        };
        let (beside, above) = match (&self.media, &self.content) {
            (Some(_), _) => (media, media),
            (None, Some(_)) => (beside, above),
            (None, None) => (0., 0.),
        };
        let has_content = self.content.is_some();
        let opens = self.trigger.is_some();
        let (text, line) = of.text();
        // `focus-within` is asked of a focus of its own, which nothing gives the keyboard to.
        let focus =
            window.use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle());
        let focus = focus.read(cx).clone();
        let within = focus.contains_focused(window, cx);
        // `data-[state=error]:border-destructive/30`
        let border = if of.failed() {
            c.destructive.opacity(0.3)
        } else {
            c.border
        };
        // `relative flex w-fit max-w-full min-w-0 shrink-0 flex-wrap rounded-xl border bg-card
        // text-card-foreground`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .max_w_full()
                .rounded(corner)
                .border_1()
                .border_color(border)
                // `data-[state=idle]:border-dashed`
                .when(of.state == AttachmentState::Idle, |base| {
                    base.border_dashed()
                })
                .bg(c.card)
                .text_color(c.card_foreground)
                .text_size(text)
                .line_height(line)
                .gap(rem(gap))
                .px(rem(beside))
                .py(rem(above))
                .map(|base| match of.orientation {
                    // `min-w-40 items-center`
                    AttachmentOrientation::Horizontal => base.min_w(rem(10.)).items_center(),
                    // `w-24 flex-col has-data-[slot=attachment-content]:w-30`
                    AttachmentOrientation::Vertical => {
                        base.w(rem(if has_content { 7.5 } else { 6. })).flex_col()
                    }
                })
        })
        .id(self.id)
        .track_focus(&focus)
        // A press on it leaves the keyboard where it is.
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        // `has-[>a,>button]:hover:bg-muted/50`
        .when(opens, |base| {
            base.hover(move |base| base.bg(c.muted.opacity(0.5)))
        })
        .children(self.media.map(|media| AttachmentMedia { of, ..media }))
        .children(
            self.content
                .map(|content| AttachmentContent { of, ..content }),
        )
        .children(self.trigger)
        .children(
            self.actions
                .map(|actions| AttachmentActions { of, ..actions }),
        )
        // `focus-within:ring-1 focus-within:ring-ring/50`
        .when(within, |base| {
            base.child(tokens::ring_line(px(1.), c.ring.opacity(0.5), corner))
        })
    }
}

/// What stands for a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttachmentMediaVariant {
    /// An icon.
    #[default]
    Icon,
    /// The picture itself, or a small one of it.
    Image,
}

/// The icon or the picture of a file.
///
/// shadcn: `AttachmentMedia`.
#[derive(IntoElement)]
pub struct AttachmentMedia {
    base: Div,
    of: Of,
    variant: AttachmentMediaVariant,
    icon: Option<Icon>,
    waits: bool,
}
part!(AttachmentMedia);

impl AttachmentMedia {
    /// An empty square.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            of: Of::default(),
            variant: AttachmentMediaVariant::Icon,
            icon: None,
            waits: false,
        }
    }

    /// Whether an icon stands for the file, or its picture.
    pub fn variant(mut self, variant: AttachmentMediaVariant) -> Self {
        self.variant = variant;
        self
    }

    /// The icon `icon`.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The picture at `source`.
    pub fn image(mut self, source: impl Into<ImageSource>) -> Self {
        // `*:[img]:aspect-square *:[img]:w-full *:[img]:object-cover`
        let picture = img(source).size_full().object_fit(ObjectFit::Cover);
        self.base = self.base.child(picture);
        self.variant(AttachmentMediaVariant::Image)
    }

    /// A wheel in place of the icon, while the file is on its way.
    pub fn spinner(mut self) -> Self {
        self.waits = true;
        self
    }
}

impl RenderOnce for AttachmentMedia {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let of = self.of;
        let c = colors(cx);
        // `bg-muted text-foreground group-data-[state=error]/attachment:bg-destructive/10
        // group-data-[state=error]/attachment:text-destructive`
        let (fill, text) = if of.failed() {
            (c.destructive.opacity(0.1), c.destructive)
        } else {
            (c.muted, c.foreground)
        };
        let xs = of.size == AttachmentSize::Xs;
        // `rounded-lg group-data-[size=xs]/attachment:rounded-md`
        let corner = if xs {
            tokens::rounded_md(cx)
        } else {
            tokens::rounded_lg(cx)
        };
        // `w-10`, `w-8`, `w-7`; the sizes come after `group-data-[orientation=vertical]:w-full` in
        // the browser's sheet, and hold against it.
        let side = match of.size {
            AttachmentSize::Default if of.vertical() => None,
            AttachmentSize::Default => Some(rem(2.5)),
            AttachmentSize::Sm => Some(rem(2.)),
            AttachmentSize::Xs => Some(rem(1.75)),
        };
        // `size-4`, over a name `size-6`, and of the size `xs` always `size-3.5`
        let icon = match (xs, of.vertical()) {
            (true, _) => rem(0.875),
            (false, true) => rem(1.5),
            (false, false) => rem(1.),
        };
        // `size-6!`
        let wheel = if of.vertical() { rem(1.5) } else { icon };
        // `opacity-60 group-data-[state=done]/attachment:opacity-100
        // group-data-[state=idle]/attachment:opacity-100`
        let faded = self.variant == AttachmentMediaVariant::Image
            && !matches!(of.state, AttachmentState::Done | AttachmentState::Idle);
        // `relative flex aspect-square shrink-0 items-center justify-center overflow-hidden`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .rounded(corner)
                .bg(fill)
                .text_color(text)
                .map(|base| match side {
                    Some(side) => base.size(side),
                    None => base.w_full().aspect_square(),
                })
                .when(faded, |base| base.opacity(0.6))
        })
        .map(|base| {
            if self.waits {
                base.child(Spinner::new().size(wheel))
            } else {
                base.children(self.icon.map(|it| it.size_unless_set(icon)))
            }
        })
    }
}

/// The name of a file, and a line about it.
///
/// shadcn: `AttachmentContent`.
#[derive(IntoElement)]
pub struct AttachmentContent {
    base: Div,
    of: Of,
    title: Option<AttachmentTitle>,
    description: Option<AttachmentDescription>,
}
part!(AttachmentContent, styled);

impl AttachmentContent {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            of: Of::default(),
            title: None,
            description: None,
        }
    }

    /// Its name.
    pub fn title(mut self, title: AttachmentTitle) -> Self {
        self.title = Some(title);
        self
    }

    /// A line about it: its size, what went wrong.
    pub fn description(mut self, description: AttachmentDescription) -> Self {
        self.description = Some(description);
        self
    }
}

impl RenderOnce for AttachmentContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let of = self.of;
        // `max-w-full min-w-0 flex-1 leading-tight
        // group-data-[orientation=vertical]/attachment:px-1`
        dressed(self.base, |base| {
            base.max_w_full()
                .min_w_0()
                .line_height(gpui_kit::relative(1.25))
                .map(|base| {
                    if of.vertical() {
                        base.w_full().px(rem(0.25))
                    } else {
                        base.flex_1()
                    }
                })
        })
        .children(self.title.map(|title| AttachmentTitle { of, ..title }))
        .children(
            self.description
                .map(|description| AttachmentDescription { of, ..description }),
        )
    }
}

/// The name of a file.
///
/// shadcn: `AttachmentTitle`.
#[derive(IntoElement)]
pub struct AttachmentTitle {
    base: Div,
    of: Of,
    text: Option<SharedString>,
}
part!(AttachmentTitle);

impl AttachmentTitle {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            of: Of::default(),
            text: None,
        }
    }

    /// The name `text`, which a light passes over while the file is on its way.
    pub fn text(text: impl Into<SharedString>) -> Self {
        Self {
            text: Some(text.into()),
            ..Self::new()
        }
    }
}

impl RenderOnce for AttachmentTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `group-data-[state=processing]/attachment:shimmer
        // group-data-[state=uploading]/attachment:shimmer`
        let lit = matches!(
            self.of.state,
            AttachmentState::Uploading | AttachmentState::Processing
        );
        // `block max-w-full min-w-0 truncate font-medium`
        dressed(self.base, |base| {
            base.max_w_full()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
        })
        .children(self.text.map(|text| {
            if lit {
                ShimmerText::new(text).into_any_element()
            } else {
                text.into_any_element()
            }
        }))
    }
}

/// A line about a file.
///
/// shadcn: `AttachmentDescription`.
#[derive(IntoElement)]
pub struct AttachmentDescription {
    base: Div,
    of: Of,
}
part!(AttachmentDescription);

impl AttachmentDescription {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            of: Of::default(),
        }
    }
}

impl RenderOnce for AttachmentDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        // `text-muted-foreground group-data-[state=error]/attachment:text-destructive/80`
        let color = if self.of.failed() {
            c.destructive.opacity(0.8)
        } else {
            c.muted_foreground
        };
        // `mt-0.5 block min-w-0 truncate text-xs max-w-full`
        dressed(self.base, |base| {
            base.mt(rem(0.125))
                .max_w_full()
                .min_w_0()
                .truncate()
                .text_size(TEXT_XS.0)
                .line_height(TEXT_XS.1)
                .text_color(color)
        })
    }
}

/// What can be done with a file: buttons at its end.
///
/// shadcn: `AttachmentActions`.
#[derive(IntoElement)]
pub struct AttachmentActions {
    base: Div,
    of: Of,
}
part!(AttachmentActions);

impl AttachmentActions {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            of: Of::default(),
        }
    }
}

impl RenderOnce for AttachmentActions {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `relative z-20 flex shrink-0 items-center`, and over a picture `absolute top-3 right-3
        // gap-1`
        dressed(self.base, |base| {
            base.flex().flex_none().items_center().map(|base| {
                if self.of.vertical() {
                    base.absolute()
                        .top(rem(0.75))
                        .right(rem(0.75))
                        .gap(rem(0.25))
                } else {
                    base.relative()
                }
            })
        })
        // A press on a button is not one on the file under it.
        .on_any_mouse_down(|_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
    }
}

/// A button among [`AttachmentActions`], small and without a ground.
///
/// shadcn: `AttachmentAction`.
pub fn attachment_action(id: impl Into<ElementId>) -> Button {
    Button::new(id).ghost().size(ButtonSize::IconXs)
}

/// The whole of a file as a button.
///
/// shadcn: `AttachmentTrigger`.
#[derive(IntoElement)]
pub struct AttachmentTrigger {
    base: Div,
    press: Press,
    label: Option<SharedString>,
}
part!(AttachmentTrigger, styled);

impl AttachmentTrigger {
    /// Pressing the file does `act`.
    pub fn new(
        id: impl Into<ElementId>,
        act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            base: div(),
            press: Press::new(id, act),
            label: None,
        }
    }

    /// The name assistive technology reads.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl RenderOnce for AttachmentTrigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `absolute inset-0 z-10 outline-none`
        self.press
            .on(dressed(self.base, |base| base.absolute().inset_0()))
            .when_some(self.label, |base, label| base.aria_label(label))
    }
}

/// Files side by side, in one row that scrolls.
///
/// shadcn: `AttachmentGroup`.
#[derive(IntoElement)]
pub struct AttachmentGroup {
    base: Div,
    id: ElementId,
    ground: Option<gpui_kit::Hsla>,
    follows: Option<usize>,
}
part!(AttachmentGroup);

impl AttachmentGroup {
    /// Without files.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            ground: None,
            follows: None,
        }
    }

    /// It has `count` files, and goes to the last one when there are more than before.
    pub fn follows(mut self, count: usize) -> Self {
        self.follows = Some(count);
        self
    }

    /// The color it lies on, which its ends go into; the page's, unless it is said.
    pub fn ground(mut self, ground: gpui_kit::Hsla) -> Self {
        self.ground = Some(ground);
        self
    }
}

impl RenderOnce for AttachmentGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ground = self.ground.unwrap_or(colors(cx).background);
        let scroll =
            window.use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| ScrollHandle::new());
        let scroll = scroll.read(cx).clone();
        if let Some(count) = self.follows {
            let had = window.use_keyed_state((self.id.clone(), "had"), cx, |_, _| count);
            let before = had.update(cx, |had, _| std::mem::replace(had, count));
            if count > before {
                scroll.scroll_to_item(count - 1);
            }
        }
        // The room above and below, `py-1`, is for the rings around the files, and so is a pixel
        // before the first one.
        let row = dressed(self.base, |base| {
            // `flex min-w-0 gap-3 overflow-x-auto py-1`
            base.flex().min_w_0().gap(rem(0.75)).py(rem(0.25))
        })
        .id(self.id)
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(&scroll);
        div()
            .relative()
            .w_full()
            .min_w_0()
            .child(row)
            .child(scroll_fade(&scroll, Axis::Horizontal, ground))
    }
}
