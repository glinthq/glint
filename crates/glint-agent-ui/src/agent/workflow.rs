//! Claude Code's workflows in the chat.
//!
//! - **The block** of a `Workflow` call follows its run, which goes on after the turn that
//!   started it: the title says how it stands, and Stop stops this run alone. While it runs the
//!   block is open: the phases in order, each opening to its agents. When it ends it folds.
//! - **The line above the field** says what still runs once the turn is over.
//! - **The permission card** shows what the script says of itself, then the script.
//!
//! How a run stands is [`glint_agent::WorkflowRun`]'s.

use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glint_agent::protocol::PermissionRequest;
use glint_agent::thread::{ToolCall, ToolStatus};
use glint_agent::tools as agent_tools;
use glint_agent::workflow::{self, PhaseView, WorkflowAgent};
use glint_agent::{Agent, EntryId, WorkflowAgentState, WorkflowRun, WorkflowState, model_title};
use glint_kit::trace::TraceCollapsibleContent;
use glint_ui::{IconName, icon};
use gpui_kit::base::SelectableText;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};

use super::{
    ASKED_COMMAND_LINES, ASKED_DETAIL_MIN, ASKED_PLACE, AgentView, BODY_LINES, Line, clamp_lines,
    code_id, code_key, code_line, code_order, highlight_lines, tool_icon,
};

/// What the reader opened inside the Workflow blocks: they start with the phases closed.
#[derive(Default)]
pub(super) struct Opened {
    /// Phases whose agents show, by the block and the phase's number.
    phases: HashSet<(EntryId, u64)>,
    /// Blocks whose script shows.
    scripts: HashSet<EntryId>,
    /// The tallest a script's box may be in the window being drawn.
    pub script_height: Pixels,
}

impl Opened {
    /// Another conversation is shown: nothing of the last one stays opened.
    pub fn forget(&mut self) {
        self.phases.clear();
        self.scripts.clear();
    }

    /// Whether a script shows: its box follows the window's height.
    pub fn any_script(&self) -> bool {
        !self.scripts.is_empty()
    }
}

/// Opens `key` in `set`, or closes it.
fn flip<T: std::hash::Hash + Eq>(set: &mut HashSet<T>, key: T) {
    if let Some(open) = set.take(&key) {
        drop(open);
    } else {
        set.insert(key);
    }
}

/// "1m 12s", once there is a second to speak of.
fn time(elapsed: Option<Duration>) -> Option<String> {
    elapsed
        .filter(|elapsed| elapsed.as_secs() >= 1)
        .map(agent_tools::format_duration)
}

/// How long an agent took, or has run so far.
fn agent_time(agent: &WorkflowAgent) -> Option<String> {
    let so_far = || {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        now.checked_sub(Duration::from_millis(agent.started_at?))
    };
    time(match agent.state {
        WorkflowAgentState::Running => so_far(),
        _ => agent.duration,
    })
}

/// What the line above the field says of the workflows that run ("Workflow greet · 0/1
/// agents", "2 workflows · 5/14 agents"); `None` while none does.
fn line_of<'a>(runs: impl Iterator<Item = (&'a ToolCall, &'a WorkflowRun)>) -> Option<String> {
    let (mut name, mut count, mut ended, mut all) = (String::new(), 0, 0, 0);
    for (tool, run) in runs {
        name = workflow::name(&tool.input, Some(run));
        count += 1;
        let (run_ended, run_all) = run.agents();
        ended += run_ended;
        all += run_all;
    }
    let what = match count {
        0 => return None,
        1 => format!("Workflow {name}"),
        _ => format!("{count} workflows"),
    };
    Some(if all > 0 {
        format!("{what} · {ended}/{all} agents")
    } else {
        what
    })
}

impl AgentView {
    /// Whether the chat still works: a turn runs, or a workflow of it does, after which Claude Code
    /// goes on by itself. Whatever waits for a chat to finish asks this; what only a turn can do
    /// (steer it, stop it with Esc) asks the thread whether one runs.
    pub fn is_working(&self) -> bool {
        self.session.is_working()
    }

    /// What the line above the field says while no turn runs but workflows do.
    pub fn workflow_line(&self) -> Option<String> {
        let thread = self.session.thread();
        if thread.is_running() {
            return None;
        }
        line_of(thread.running_workflows())
    }

    /// The line above the field, drawn.
    pub(super) fn render_workflow_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.workflow_line()?;
        let t = glint_theme::theme(cx).clone();
        Some(
            div()
                .debug_selector(|| "agent-workflow-line".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(4.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(glint_ui::spinner(px(13.), t.text.faint, cx))
                .child(div().min_w_0().truncate().child(SharedString::from(line)))
                .into_any_element(),
        )
    }

    /// Stops the workflow the call `tool_use_id` started, and nothing else of the chat (its
    /// block's Stop).
    pub fn stop_workflow(&mut self, tool_use_id: &str, cx: &mut Context<Self>) {
        if self.session.stop_workflow(tool_use_id) {
            self.sync(cx);
            cx.notify();
        }
    }

    /// Whether a workflow of the chat runs: the palette lists Stop Workflow for it.
    pub fn runs_workflow(&self) -> bool {
        self.session.thread().has_running_workflow()
    }

    /// Stops every workflow of the chat that runs (`glint.agent.stopWorkflow`), and nothing
    /// else of it.
    pub fn stop_workflows(&mut self, cx: &mut Context<Self>) {
        if self.session.stop_workflows() {
            self.sync(cx);
            cx.notify();
        }
    }

    /// Stops all the chat does, its workflows too: whoever gave it the work takes the work
    /// back (its task, the chat that started it). The person's own Stop is [`Self::stop`].
    pub fn stop_work(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.stop_workflows(cx);
    }

    /// Opens or closes the agents of a block's phase; `phase` 0: those outside any phase.
    fn toggle_phase(&mut self, id: EntryId, phase: u64, cx: &mut Context<Self>) {
        flip(&mut self.workflows.phases, (id, phase));
        self.remeasure(cx);
    }

    fn toggle_script(&mut self, id: EntryId, cx: &mut Context<Self>) {
        flip(&mut self.workflows.scripts, id);
        self.remeasure(cx);
    }

    /// The block of a `Workflow` call.
    pub(super) fn render_workflow(
        &mut self,
        id: EntryId,
        tool: &ToolCall,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let view = agent_tools::describe(tool, self.trace_root());
        let run = tool.workflow.as_deref();
        let runs = match run {
            Some(run) => run.is_running(),
            None => matches!(tool.status, ToolStatus::Preparing | ToolStatus::Running),
        };
        let failed = match run {
            Some(run) => run.state == WorkflowState::Failed,
            None => tool.status == ToolStatus::Failed,
        };
        // The time of a run that goes on moves; an ended one's is in the detail already.
        let so_far = run
            .filter(|run| run.is_running())
            .and_then(|run| time(run.elapsed(Instant::now())));
        let detail: Vec<String> = [view.detail.clone(), so_far]
            .into_iter()
            .flatten()
            .collect();
        let detail = (!detail.is_empty()).then(|| detail.join(" · "));
        let default_open = super::opens_by_default(tool, &view);
        let open = self.toggled.get(&id).copied().unwrap_or(default_open);
        let line = self.trace_line(
            id,
            tool_icon(view.kind),
            view.title,
            detail,
            Line {
                running: runs,
                error: failed,
                expandable: true,
                open,
                default_open,
                steps: false,
                keep_detail: true,
            },
            cx,
        );
        let call = tool.tool_use_id.clone();
        let stop = run
            .filter(|run| run.is_running() && !run.task_id.is_empty())
            .map(|run| {
                div()
                    .debug_selector(|| "agent-workflow-stop".into())
                    .flex_none()
                    .child(
                        glint_ui::IconButton::new(("agent-workflow-stop", id.0), IconName::Square)
                            .tooltip("Stop this workflow")
                            .disabled(run.stopping)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.stop_workflow(&call, cx)),
                            ),
                    )
            });
        div()
            .debug_selector(|| format!("agent-workflow-{}", id.0))
            .w_full()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(div().flex_1().min_w_0().child(line))
                    .children(stop),
            )
            .when(open, |block| {
                block.child(self.render_workflow_body(id, tool, &t, cx))
            })
            .into_any_element()
    }

    /// What an open block shows: the description, the phases with their agents, what came of
    /// the run, and the script.
    fn render_workflow_body(
        &mut self,
        id: EntryId,
        tool: &ToolCall,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let run = tool.workflow.as_deref();
        let muted = |text: String| {
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(SharedString::from(text))
        };
        let mut body = div().flex().flex_col().gap(px(4.));
        if let Some(description) = workflow::description(&tool.input, run) {
            body = body.child(muted(description));
        }
        if let Some(run) = run {
            for phase in run.phases() {
                body = body.child(self.render_phase(id, &phase, t, cx));
            }
            if run.progress.omitted > 0 {
                body = body.child(muted(format!("and {} more agents", run.progress.omitted)));
            }
            // Why it failed, or what the script returned where a transcript kept it.
            let failed = run.state == WorkflowState::Failed;
            let came = if failed { &run.summary } else { &run.result };
            if let Some(came) = came.as_deref().filter(|came| !came.trim().is_empty()) {
                let shown = clamp_lines(came.trim(), BODY_LINES);
                let key = code_key(&shown, id.0);
                body = body.child(
                    div()
                        .debug_selector(|| "agent-workflow-result".into())
                        .text_size(t.font.ui_size_sm)
                        .text_color(if failed {
                            t.status.error
                        } else {
                            t.text.secondary
                        })
                        .child(
                            SelectableText::new(code_id(key, 0), SharedString::from(shown))
                                .document_order(code_order(key, 0)),
                        ),
                );
            }
        }
        // A call that failed before anything ran says why in its result.
        if run.is_none()
            && tool.status == ToolStatus::Failed
            && let Some(result) = &tool.result
        {
            body = body.child(
                muted(clamp_lines(result.text.trim(), BODY_LINES)).text_color(t.status.error),
            );
        }
        let script = workflow::script(&tool.input);
        if !script.is_empty() {
            let open = self.workflows.scripts.contains(&id);
            let height = self.workflows.script_height.max(px(ASKED_DETAIL_MIN));
            let selector = format!("agent-workflow-script-{}", id.0);
            body = body.child(
                self.fold_line(selector.clone(), selector, open, t)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_script(id, cx)))
                    .child("Script"),
            );
            if open {
                body = body.child(
                    div()
                        .id(("agent-workflow-script-box", id.0))
                        .debug_selector(|| "agent-workflow-script-box".into())
                        .w_full()
                        .max_h(height)
                        .overflow_y_scroll()
                        .child(self.script_box(script, id.0, t, cx)),
                );
            }
        }
        TraceCollapsibleContent::new()
            .child(body)
            .into_any_element()
    }

    /// A row that opens and closes what is under it: a chevron, then its words.
    fn fold_line(
        &self,
        id: String,
        selector: String,
        open: bool,
        t: &glint_theme::Theme,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let chevron = if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        div()
            .id(SharedString::from(id))
            .debug_selector(move || selector)
            .w_full()
            .min_h(px(24.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(t.radius.sm)
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .cursor_pointer()
            .hover(|style| style.bg(t.surface.hover))
            .active(|style| style.bg(t.surface.active))
            .child(icon(chevron, px(12.), t.text.faint))
    }

    /// A phase: how it stands, its title, how many of its agents ended; under it, once
    /// opened, the agents. The agents outside any phase are listed as they are.
    fn render_phase(
        &self,
        id: EntryId,
        view: &PhaseView<'_>,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let agents = |cx: &mut Context<Self>| {
            let rows: Vec<AnyElement> = view
                .agents
                .iter()
                .map(|agent| self.render_workflow_agent(agent, t, cx))
                .collect();
            div().flex().flex_col().gap(px(4.)).children(rows)
        };
        let Some(phase) = view.phase else {
            return agents(cx).into_any_element();
        };
        let index = phase.index;
        let open = self.workflows.phases.contains(&(id, index));
        let state = state_mark(view.state(), t, cx);
        div()
            .w_full()
            .child(
                // Two blocks in sight can have the same phases: the element is named by its
                // block too.
                self.fold_line(
                    format!("agent-workflow-phase-{}-{index}", id.0),
                    format!("agent-workflow-phase-{index}"),
                    open,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_phase(id, index, cx)))
                .child(state)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text.primary)
                        .child(SharedString::from(phase.title.clone())),
                )
                .when(!view.agents.is_empty(), |line| {
                    line.child(div().flex_none().text_color(t.text.faint).child(format!(
                        "{}/{}",
                        view.ended(),
                        view.agents.len()
                    )))
                }),
            )
            .when(open && !view.agents.is_empty(), |phase| {
                phase.child(div().ml(px(18.)).mt(px(2.)).child(agents(cx)))
            })
            .into_any_element()
    }

    /// An agent of a run: how it stands, its name, its model, its time; under them the start
    /// of what it answered, or why it failed.
    fn render_workflow_agent(
        &self,
        agent: &WorkflowAgent,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let faint = |text: String| {
            div()
                .flex_none()
                .text_color(t.text.faint)
                .child(SharedString::from(text))
        };
        let model = agent
            .model
            .as_deref()
            .map(|model| model_title(Agent::Claude, model));
        let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        div()
            .debug_selector(|| "agent-workflow-agent".into())
            .w_full()
            .text_size(t.font.ui_size_sm)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(state_mark(agent.state, t, cx))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text.secondary)
                            .child(SharedString::from(one_line(&agent.label))),
                    )
                    .children(model.map(faint))
                    .children(agent_time(agent).map(faint)),
            )
            .map(|row| {
                let under = div().w_full().pl(px(19.));
                match (&agent.error, &agent.result) {
                    (Some(error), _) => row.child(
                        under
                            .text_color(t.status.error)
                            .line_clamp(3)
                            .child(SharedString::from(one_line(error))),
                    ),
                    (None, Some(result)) => row.child(
                        under
                            .truncate()
                            .text_color(t.text.muted)
                            .child(SharedString::from(one_line(result))),
                    ),
                    (None, None) => row,
                }
            })
            .into_any_element()
    }

    /// A workflow's script in the box the chat shows commands in, in JavaScript's colors.
    /// Up to [`ASKED_COMMAND_LINES`] lines of it (`place`: see [`code_key`]).
    fn script_box(
        &mut self,
        script: &str,
        place: u64,
        t: &glint_theme::Theme,
        cx: &gpui_kit::App,
    ) -> AnyElement {
        let lines: Vec<&str> = script.lines().take(ASKED_COMMAND_LINES).collect();
        let shown = lines.join("\n");
        let key = code_key(&shown, place);
        let syntax = match self.diff_syntax.get(&key) {
            Some(syntax) => syntax.clone(),
            None => {
                if self.diff_syntax.len() >= 256 {
                    self.diff_syntax.clear();
                }
                let syntax = Rc::new(highlight_lines(&shown, "javascript"));
                self.diff_syntax.insert(key, syntax.clone());
                syntax
            }
        };
        let left_out = script.lines().count() - lines.len();
        let code = div()
            .w_full()
            .min_w_0()
            .text_color(t.syntax.text)
            .children(
                lines
                    .iter()
                    .enumerate()
                    .map(|(at, line)| code_line(key, at, line, syntax.get(at), t)),
            )
            .when(left_out > 0, |code| {
                code.child(
                    div()
                        .text_color(t.text.faint)
                        .child(format!("… {left_out} more lines")),
                )
            });
        super::code_frame(
            ("agent-script", place),
            code,
            script.to_string(),
            glint_l10n::tr!(glint_ui::locale(cx), "Copy"),
            cx,
        )
        .into_any_element()
    }

    /// What the permission card shows of the workflow a request wants to run: the
    /// description, the phases, then the script.
    pub(super) fn render_workflow_request(
        &mut self,
        request: &PermissionRequest,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let asked = workflow::permission_details(&request.input, request.description.as_deref());
        if asked == workflow::PermissionDetails::default() {
            return None;
        }
        let script =
            (!asked.script.is_empty()).then(|| self.script_box(&asked.script, ASKED_PLACE, &t, cx));
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .text_size(t.font.ui_size_sm)
                .children(asked.description.map(|description| {
                    div()
                        .text_color(t.text.secondary)
                        .child(SharedString::from(description))
                }))
                .children(asked.phases.into_iter().enumerate().map(|(at, phase)| {
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_none()
                                .text_color(t.text.faint)
                                .child(format!("{}", at + 1)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .text_color(t.text.muted)
                                .child(SharedString::from(phase)),
                        )
                }))
                .children(script)
                .into_any_element(),
        )
    }
}

/// How a phase or an agent stands: a spinner, a check, a red cross, a muted crossed circle for
/// one that was stopped, or a muted dot for one that waits.
fn state_mark(
    state: WorkflowAgentState,
    t: &glint_theme::Theme,
    cx: &Context<AgentView>,
) -> AnyElement {
    let size = px(13.);
    let mark = match state {
        WorkflowAgentState::Running => glint_ui::spinner(size, t.text.muted, cx),
        WorkflowAgentState::Done => {
            icon(IconName::Check, size, t.status.success).into_any_element()
        }
        WorkflowAgentState::Failed => icon(IconName::X, size, t.status.error).into_any_element(),
        WorkflowAgentState::Stopped => {
            icon(IconName::CircleSlash, size, t.text.faint).into_any_element()
        }
        WorkflowAgentState::Waiting => div()
            .size(px(5.))
            .rounded_full()
            .bg(t.text.faint)
            .into_any_element(),
    };
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_agent::workflow::WorkflowProgress;
    use serde_json::json;

    fn call(name: &str) -> ToolCall {
        ToolCall::new("w1", workflow::WORKFLOW_TOOL, json!({ "name": name }))
    }

    fn run(states: &[&str]) -> WorkflowRun {
        let agents: Vec<_> = states
            .iter()
            .map(|state| json!({"type": "workflow_agent", "label": "a", "state": state}))
            .collect();
        let mut run = WorkflowRun::default();
        run.progress =
            WorkflowProgress::read(&json!({ "workflow_progress": agents })).unwrap_or_default();
        run
    }

    /// One run by its name, several by their number.
    #[test]
    fn the_line_names_one_run_and_counts_several() {
        let (greet, check) = (call("greet"), call("check"));
        let (one, two) = (run(&["done", "start"]), run(&["done"]));
        assert_eq!(line_of(std::iter::empty()), None);
        assert_eq!(
            line_of([(&greet, &run(&[]))].into_iter()).as_deref(),
            Some("Workflow greet")
        );
        assert_eq!(
            line_of([(&greet, &one)].into_iter()).as_deref(),
            Some("Workflow greet · 1/2 agents")
        );
        assert_eq!(
            line_of([(&greet, &one), (&check, &two)].into_iter()).as_deref(),
            Some("2 workflows · 2/3 agents")
        );
    }
}
