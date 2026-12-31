//! `progress`.
//!
//! ```ignore
//! Progress::new("download")
//!     .value(40.)
//!     .label(ProgressLabel::new().child("Downloading"))
//!     .shown(ProgressValue::new().child("40%"))
//! ```

use gpui_kit::base::Progress as BaseProgress;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::{
    App, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, Styled as _, Window, div, relative,
};

use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_SM, colors, rem};

/// `h-1`
const HEIGHT: Pixels = rem(0.25);

/// How far something has come: a thin line, and over it what it is and how far.
///
/// shadcn: `Progress`.
#[derive(IntoElement)]
pub struct Progress {
    id: ElementId,
    base: BaseProgress,
    value: f32,
    color: Option<Hsla>,
    track: Option<Hsla>,
    label: Option<ProgressLabel>,
    shown: Option<ProgressValue>,
}
part!(Progress, styled);

impl Progress {
    /// Something that has not started.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: BaseProgress::new(id.clone()),
            id,
            value: 0.,
            color: None,
            track: None,
            label: None,
            shown: None,
        }
    }

    /// How far it has come, of 100.
    pub fn value(mut self, value: f32) -> Self {
        self.value = value.clamp(0., 100.);
        self.base = self.base.value(self.value);
        self
    }

    /// A color of its own, a state's.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// A color of its own for the part that is not full, on a surface filled like the kit's track,
    /// where that would not be seen.
    pub fn track(mut self, color: Hsla) -> Self {
        self.track = Some(color);
        self
    }

    /// What it is about, over the line at the left.
    pub fn label(mut self, label: ProgressLabel) -> Self {
        self.label = Some(label);
        self
    }

    /// How far it has come in words, over the line at the right.
    pub fn shown(mut self, value: ProgressValue) -> Self {
        self.shown = Some(value);
        self
    }

    /// The name assistive technology reads.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }
}

impl RenderOnce for Progress {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // `transition-all`
        let value = if tokens::animates(cx) {
            let grows = Transition::new(tokens::CHANGE);
            let id = ElementId::from((self.id, "indicator"));
            transition(id, self.value, grows, window, cx)
        } else {
            self.value
        };
        let mut indicator = ProgressIndicator::new(value);
        if let Some(color) = self.color {
            indicator = indicator.bg(color);
        }
        let mut track = ProgressTrack::new().child(indicator);
        if let Some(color) = self.track {
            track = track.bg(color);
        }
        // `flex flex-wrap gap-3`
        dressed(self.base, |base| base.flex().flex_wrap().gap(rem(0.75)))
            .children(self.label)
            .children(self.shown)
            .child(track)
    }
}

/// The line that fills up.
///
/// shadcn: `ProgressTrack`.
#[derive(IntoElement)]
pub struct ProgressTrack {
    base: Div,
}
part!(ProgressTrack);

impl ProgressTrack {
    /// An empty line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ProgressTrack {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fill = colors(cx).muted;
        // `relative flex h-1 w-full items-center overflow-x-hidden rounded-full bg-muted`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .items_center()
                .w_full()
                .h(HEIGHT)
                .overflow_hidden()
                .rounded(HEIGHT / 2.)
                .bg(fill)
        })
    }
}

/// How much of a track is full.
///
/// shadcn: `ProgressIndicator`.
#[derive(IntoElement)]
pub struct ProgressIndicator {
    base: Div,
    value: f32,
}
part!(ProgressIndicator, styled);

impl ProgressIndicator {
    /// `value` of 100.
    pub fn new(value: f32) -> Self {
        Self {
            base: div(),
            value: value.clamp(0., 100.),
        }
    }
}

impl RenderOnce for ProgressIndicator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fill = colors(cx).primary;
        // The track cuts its ends round in the browser. GPUI cuts along straight lines only, so
        // the ends that touch the track's are round by themselves.
        let end = HEIGHT / 2.;
        let full = self.value >= 100.;
        // `h-full bg-primary`
        dressed(self.base, |base| {
            let base = base
                .h_full()
                .w(relative(self.value / 100.))
                .rounded_l(end)
                .bg(fill);
            if full { base.rounded_r(end) } else { base }
        })
    }
}

/// What a progress is about.
///
/// shadcn: `ProgressLabel`.
#[derive(IntoElement)]
pub struct ProgressLabel {
    base: Div,
}
part!(ProgressLabel);

impl ProgressLabel {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ProgressLabel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `text-sm font-medium`
        dressed(self.base, |base| {
            base.text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
        })
    }
}

/// How far a progress has come, in words.
///
/// shadcn: `ProgressValue`.
#[derive(IntoElement)]
pub struct ProgressValue {
    base: Div,
}
part!(ProgressValue);

impl ProgressValue {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ProgressValue {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        let color = colors(cx).muted_foreground;
        // `ml-auto text-sm text-muted-foreground tabular-nums`
        dressed(self.base, |base| {
            base.ml_auto()
                .text_size(size)
                .line_height(line)
                .text_color(color)
                .font_features(gpui_kit::FontFeatures(std::sync::Arc::new(vec![(
                    "tnum".into(),
                    1,
                )])))
        })
    }
}
