//! A step of the agent's as a line of the kit's `Trace`: what it did, and what a click on it opens.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glint_agent::EntryId;
use glint_kit::shimmer::ShimmerText;
use glint_kit::tokens;
use glint_kit::trace::{
    TraceButton, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger,
    TraceDescription, TraceIcon, TraceLine, TraceStatus, TraceTitle,
};
use glint_ui::{IconName, Says as _, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};

use super::{AgentEvent, AgentView};

/// For how long what a step opened to is still drawn once it is closed: a little longer than the
/// kit takes to close it.
const CLOSES: Duration = Duration::from_millis(300);

/// The states of a trace line.
#[derive(Clone, Copy)]
pub(super) struct Line {
    pub(super) running: bool,
    pub(super) error: bool,
    pub(super) expandable: bool,
    pub(super) open: bool,
    pub(super) default_open: bool,
    /// The line of a folded run of steps (a click opens the run), not of one
    /// step.
    pub(super) steps: bool,
    /// The detail is what the line is read for (how far a workflow is): in a narrow panel the
    /// sentence gives way, not the detail.
    pub(super) keep_detail: bool,
}

impl AgentView {
    /// Whether what the step `id` opens to is drawn: it is open, or it is closing. `steps`: the
    /// line of a run of steps, which has the id of its first.
    pub(super) fn step_shows(&self, id: EntryId, steps: bool, open: bool) -> bool {
        open || self
            .closing
            .get(&(id, steps))
            .is_some_and(|since| since.elapsed() < CLOSES)
    }

    /// Remembers that the step `id` closes now, or opens.
    pub(super) fn step_moves(&mut self, id: EntryId, steps: bool, open: bool) {
        self.closing.retain(|_, since| since.elapsed() < CLOSES);
        if open {
            self.closing.remove(&(id, steps));
        } else {
            self.closing.insert((id, steps), Instant::now());
        }
    }

    /// The line of a step, for a block that draws by itself what it opens to.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn trace_line(
        &self,
        id: EntryId,
        glyph: IconName,
        title: String,
        detail: Option<String>,
        line: Line,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.trace_step(id, glyph, title, detail, line, None, None, cx)
    }

    /// A step: icon, a sentence, an optional detail, and what it opened to. The words of a running
    /// one shimmer; a failed one is red. A step with a `body` (a diff, an output) opens and closes
    /// it on a click, and has an arrow; one that is only about a file (a read) opens the file.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn trace_step(
        &self,
        id: EntryId,
        glyph: IconName,
        title: String,
        detail: Option<String>,
        line: Line,
        file: Option<String>,
        body: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = SharedString::from(title);
        // A run's line and the line of its first step are both about that step.
        let name = if line.steps {
            "agent-steps"
        } else {
            "agent-line"
        };
        let words = TraceTitle::new()
            .debug_selector(|| "agent-trace-title".into())
            .when(!line.keep_detail, |title| title.flex_none())
            .max_w_full()
            .map(|it| {
                if line.running {
                    it.child(ShimmerText::new(title.clone()).id(("agent-step-runs", id.0)))
                } else {
                    it.child(title.clone())
                }
            });
        // The sentence, then its detail ("5 steps", "+4 −2"), which gives way first in a narrow
        // panel, as a picker row's does.
        let said = div()
            .flex()
            .flex_initial()
            .min_w_0()
            .items_center()
            .gap(tokens::rem(0.5))
            .overflow_hidden()
            .child(words)
            .when_some(detail, |said, detail| {
                said.child(
                    TraceDescription::new()
                        .debug_selector(|| "agent-trace-detail".into())
                        .when(!line.keep_detail, |detail| {
                            detail.flex_initial().min_w_0().truncate()
                        })
                        .child(SharedString::from(detail)),
                )
            });
        let opens_file = file.is_some() && !line.expandable;
        let said = said.when(opens_file, |said| {
            // Under the pointer it says that a click leaves the chat.
            let mark = icon(
                IconName::ExternalLink,
                px(12.),
                glint_theme::theme(cx).text.muted,
            );
            said.child(
                div()
                    .flex_none()
                    .invisible()
                    .group_hover("agent-step-file", |mark| mark.visible())
                    .child(mark),
            )
        });
        let status = match (line.error, line.running) {
            (true, _) => Some(TraceStatus::Error),
            (false, true) => Some(TraceStatus::Running),
            (false, false) => None,
        };
        let row = TraceLine::new()
            .debug_selector(move || format!("{name}-{}", id.0))
            .status(status)
            .icon(TraceIcon::new(glyph))
            .child(said);
        let step = if line.expandable {
            let chat = cx.entity().downgrade();
            let (steps, default_open) = (line.steps, line.default_open);
            TraceCollapsible::new((name, id.0))
                .open(line.open)
                .on_open_change(move |_, _, cx| {
                    chat.update(cx, |chat, cx| {
                        if steps {
                            chat.toggle_steps(id, cx);
                        } else {
                            chat.toggle(id, default_open, cx);
                        }
                    })
                    .ok();
                })
                .trigger(TraceCollapsibleTrigger::new().line(row))
                .when_some(body, |step, body| {
                    step.content(TraceCollapsibleContent::new().child(body))
                })
                .into_any_element()
        } else if let Some(file) = file {
            let act = cx.listener(move |_, _, _, cx| {
                cx.emit(AgentEvent::OpenFile {
                    path: PathBuf::from(&file),
                    line: None,
                });
            });
            div()
                .self_start()
                .max_w_full()
                .group("agent-step-file")
                .child(TraceButton::new((name, id.0), row, act))
                .into_any_element()
        } else {
            row.into_any_element()
        };
        let step = div().w_full().flex().flex_col().child(step);
        if line.keep_detail {
            // Its sentence gives way in a narrow panel: the pointer reads it whole.
            step.id(("agent-step-whole", id.0))
                .says(title)
                .into_any_element()
        } else {
            step.into_any_element()
        }
    }
}
