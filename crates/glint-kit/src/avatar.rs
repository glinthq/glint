//! `avatar`.
//!
//! ```ignore
//! Avatar::new().fallback(AvatarFallback::new().child("AB"))
//! Avatar::new().small().image(AvatarImage::new(url))
//! ```

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ImageSource, Img, IntoElement, ObjectFit, ParentElement as _, Pixels, RenderOnce,
    Styled as _, StyledImage as _, Window, div, img, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::part::{dressed, part};
use crate::tokens::{self, Outline, TEXT_SM, TEXT_XS, colors, rem};

/// How big an avatar is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarSize {
    /// 28 px.
    #[default]
    Default,
    /// 21 px.
    Sm,
    /// 35 px.
    Lg,
}

impl AvatarSize {
    /// `size-8`, `size-6`, `size-10`
    fn side(self) -> Pixels {
        match self {
            Self::Default => rem(2.),
            Self::Sm => rem(1.5),
            Self::Lg => rem(2.5),
        }
    }
}

/// Who somebody is: a picture in a circle, or letters where there is none.
///
/// shadcn: `Avatar`.
#[derive(IntoElement)]
pub struct Avatar {
    base: Div,
    size: AvatarSize,
    image: Option<AvatarImage>,
    fallback: Option<AvatarFallback>,
    badge: Option<AvatarBadge>,
    /// It is in a group.
    ringed: bool,
}
part!(Avatar, styled);

impl Avatar {
    /// An empty circle.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: AvatarSize::Default,
            image: None,
            fallback: None,
            badge: None,
            ringed: false,
        }
    }

    /// How big it is.
    pub fn size(mut self, size: AvatarSize) -> Self {
        self.size = size;
        self
    }

    /// `sm`.
    pub fn small(self) -> Self {
        self.size(AvatarSize::Sm)
    }

    /// The picture.
    pub fn image(mut self, image: AvatarImage) -> Self {
        self.image = Some(image);
        self
    }

    /// What is there without a picture.
    pub fn fallback(mut self, fallback: AvatarFallback) -> Self {
        self.fallback = Some(fallback);
        self
    }

    /// A mark at its corner.
    pub fn badge(mut self, badge: AvatarBadge) -> Self {
        self.badge = Some(badge);
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let side = self.size.side();
        let corner = side / 2.;
        let border = c.border;
        let ground = c.background;
        let mut fallback = self.fallback.map(|fallback| fallback.size(self.size));
        // The letters stand in while the picture loads, and when it does not.
        let image = self.image.map(|image| match fallback.take() {
            Some(letters) => image.standing_in(letters),
            None => image,
        });
        // `relative flex shrink-0 rounded-full select-none`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .size(side)
                .rounded(corner)
        })
        .children(image)
        .children(fallback)
        // `after:absolute after:inset-0 after:rounded-full after:border after:border-border`
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(corner)
                .border_1()
                .border_color(border),
        )
        .children(self.badge.map(|badge| badge.size(self.size)))
        // `*:data-[slot=avatar]:ring-2 *:data-[slot=avatar]:ring-background`
        .when(self.ringed, |base| {
            base.child(tokens::ring_line(px(2.), ground, Outline::bare(corner)))
        })
    }
}

/// The picture of an avatar.
///
/// shadcn: `AvatarImage`.
#[derive(IntoElement)]
pub struct AvatarImage {
    base: Img,
}
part!(AvatarImage, styled);

impl AvatarImage {
    /// The picture at `source`.
    pub fn new(source: impl Into<ImageSource>) -> Self {
        Self { base: img(source) }
    }

    /// What is shown while there is no picture.
    fn standing_in(mut self, letters: AvatarFallback) -> Self {
        // One of the two is asked for in a frame, and once.
        let letters = Rc::new(Cell::new(Some(letters)));
        let take = move || match letters.take() {
            Some(letters) => letters.into_any_element(),
            None => div().into_any_element(),
        };
        self.base = self.base.with_loading(take.clone()).with_fallback(take);
        self
    }
}

impl RenderOnce for AvatarImage {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `aspect-square size-full rounded-full object-cover`
        dressed(self.base, |base| base.size_full().rounded_full()).object_fit(ObjectFit::Cover)
    }
}

/// What an avatar shows without a picture: a letter or two.
///
/// shadcn: `AvatarFallback`.
#[derive(IntoElement)]
pub struct AvatarFallback {
    base: Div,
    size: AvatarSize,
}
part!(AvatarFallback);

impl AvatarFallback {
    /// Without letters.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: AvatarSize::Default,
        }
    }

    /// The avatar's.
    fn size(mut self, size: AvatarSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for AvatarFallback {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        // `text-sm group-data-[size=sm]/avatar:text-xs`
        let (size, line) = match self.size {
            AvatarSize::Sm => TEXT_XS,
            _ => TEXT_SM,
        };
        let (fill, text) = (c.muted, c.muted_foreground);
        // `flex size-full items-center justify-center rounded-full bg-muted
        // text-muted-foreground`
        dressed(self.base, |base| {
            base.flex()
                .size_full()
                .items_center()
                .justify_center()
                .rounded(self.size.side() / 2.)
                .bg(fill)
                .text_size(size)
                .line_height(line)
                .text_color(text)
        })
    }
}

/// A mark at the corner of an avatar: somebody is there, something waits.
///
/// shadcn: `AvatarBadge`.
#[derive(IntoElement)]
pub struct AvatarBadge {
    base: Div,
    icon: Option<Icon>,
    size: AvatarSize,
}
part!(AvatarBadge, styled);

impl AvatarBadge {
    /// A dot.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            icon: None,
            size: AvatarSize::Default,
        }
    }

    /// What is in it. The mark of a small avatar has no room for it.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The avatar's.
    fn size(mut self, size: AvatarSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for AvatarBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (fill, text, ground) = (c.primary, c.primary_foreground, c.background);
        // `size-2.5`, `size-2`, `size-3`
        let side = match self.size {
            AvatarSize::Default => rem(0.625),
            AvatarSize::Sm => rem(0.5),
            AvatarSize::Lg => rem(0.75),
        };
        let small = self.size == AvatarSize::Sm;
        // `absolute right-0 bottom-0 z-10 inline-flex items-center justify-center rounded-full
        // bg-primary text-primary-foreground`
        dressed(self.base, |base| {
            base.absolute()
                .right_0()
                .bottom_0()
                .flex()
                .items_center()
                .justify_center()
                .size(side)
                .rounded(side / 2.)
                .bg(fill)
                .text_color(text)
        })
        // `[&>svg]:size-2`, `[&>svg]:hidden`
        .children(
            self.icon
                .filter(|_| !small)
                .map(|icon| icon.size_unless_set(rem(0.5))),
        )
        // `ring-2 ring-background`
        .child(tokens::ring_line(px(2.), ground, Outline::bare(side / 2.)))
    }
}

/// Avatars that overlap, and how many more there are.
///
/// shadcn: `AvatarGroup`.
#[derive(IntoElement)]
pub struct AvatarGroup {
    base: Div,
    avatars: SmallVec<[Avatar; 4]>,
    counts: SmallVec<[AvatarGroupCount; 1]>,
}
part!(AvatarGroup, styled);

impl AvatarGroup {
    /// Nobody.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            avatars: SmallVec::new(),
            counts: SmallVec::new(),
        }
    }

    /// One more.
    pub fn child(mut self, avatar: Avatar) -> Self {
        self.avatars.push(avatar);
        self
    }

    /// Those that have no place, after the others.
    pub fn count(mut self, count: AvatarGroupCount) -> Self {
        self.counts.push(count);
        self
    }
}

impl RenderOnce for AvatarGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `-space-x-2`
        let over = -rem(0.5);
        // `group-has-data-[size=lg]/avatar-group:size-10`, and `size-6` of small ones
        let size = |size| self.avatars.iter().any(|avatar| avatar.size == size);
        let size = if size(AvatarSize::Sm) {
            AvatarSize::Sm
        } else if size(AvatarSize::Lg) {
            AvatarSize::Lg
        } else {
            AvatarSize::Default
        };
        let none = self.avatars.is_empty();
        let avatars = self.avatars.into_iter().enumerate().map(|(ix, avatar)| {
            let avatar = Avatar {
                ringed: true,
                ..avatar
            };
            avatar.when(ix > 0, |avatar| avatar.ml(over))
        });
        let counts = self.counts.into_iter().enumerate().map(|(ix, count)| {
            let count = AvatarGroupCount { size, ..count };
            count.when(ix > 0 || !none, |count| count.ml(over))
        });
        dressed(self.base, |base| base.flex())
            .children(avatars)
            .children(counts)
    }
}

/// How many more there are in a group.
///
/// shadcn: `AvatarGroupCount`.
#[derive(IntoElement)]
pub struct AvatarGroupCount {
    base: Div,
    icon: Option<Icon>,
    size: AvatarSize,
}
part!(AvatarGroupCount);

impl AvatarGroupCount {
    /// Without a number.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            icon: None,
            size: AvatarSize::Default,
        }
    }

    /// An icon in place of a number.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

impl RenderOnce for AvatarGroupCount {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (fill, text, ground) = (c.muted, c.muted_foreground, c.background);
        let side = self.size.side();
        // `[&>svg]:size-4`, `size-3`, `size-5`
        let icon = match self.size {
            AvatarSize::Default => rem(1.),
            AvatarSize::Sm => rem(0.75),
            AvatarSize::Lg => rem(1.25),
        };
        let (size, line) = TEXT_SM;
        // `relative flex size-8 shrink-0 items-center justify-center rounded-full bg-muted text-sm
        // text-muted-foreground ring-2 ring-background`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .size(side)
                .items_center()
                .justify_center()
                .rounded(side / 2.)
                .bg(fill)
                .text_size(size)
                .line_height(line)
                .text_color(text)
        })
        .children(self.icon.map(|it| it.size_unless_set(icon)))
        .child(tokens::ring_line(px(2.), ground, Outline::bare(side / 2.)))
    }
}
