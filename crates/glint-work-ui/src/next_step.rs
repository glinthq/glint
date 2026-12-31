//! The open task's Next step card: the first thing under the task's tabs, saying whose turn it is,
//! why, and the moves that change it.
//!
//! [`next_step`] works out what the card says from the task's [`Turn`] and its review, so it
//! is tested without a window; the task panel draws it ([`StepMove`] names each button).
//! Every `Turn` has a card: the person's turn says why in words and what the agent cannot
//! do; an agent's says what it does and since when; a queued or failed task says why, with
//! the one move that changes it.

use std::time::SystemTime;

use glint_agent::Agent;
use glint_l10n::{Locale, tr, trn};
use glint_tasks::Stage;

use glint_tasks::rounds::Why;

use super::TaskEntry;
use super::gates::{MergeProgress, ReviewLineState, ReviewPart};
use super::rounds::LoopNote;
use super::turn::{Doing, Look, Turn, Waits, You};

/// A move on the Next step card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepMove {
    /// Answer the chat that waits: open it.
    OpenChat,
    /// Approve the plan (gate 1).
    ApprovePlan,
    /// Open the spec.
    OpenSpec,
    /// Back to Research…: a field for what to change in the plan.
    BackToResearch,
    /// Merge into the base.
    Merge,
    /// The merge goes on (`true`: merging now; `false`: once the checks pass). Drawn where
    /// Merge is, and disabled.
    Merging(bool),
    /// Send back…: a field for what the builder should do.
    SendBack,
    /// Move this open finding, which only the owner can close, to a task of its own.
    MoveFinding(String),
    /// Stop the agent's chat.
    Stop,
    /// The branch's changes.
    Diff,
    /// Start the task now.
    StartNow,
    /// Go on with a loop that stands.
    Continue,
    /// Start a failed task again.
    Retry,
    /// Try a failed move to another machine again.
    RetryMove,
    /// Leave the task where it is after a failed move.
    KeepHere,
    /// Fix…: open a fixer chat for the failed step.
    Fix,
    /// Open the fixer's chat.
    OpenFixer,
    /// Run the failed step again, whichever it was: take, merge, move or gate.
    RetryStep,
}

impl StepMove {
    /// The button's label in `locale`. `base` names the branch a merge goes into.
    pub fn label(&self, base: &str, locale: Locale) -> String {
        match self {
            StepMove::OpenChat => tr!(locale, "Open Chat").to_string(),
            StepMove::ApprovePlan => tr!(locale, "Approve").to_string(),
            StepMove::OpenSpec => tr!(locale, "Open Spec").to_string(),
            StepMove::BackToResearch => tr!(locale, "Back to Research").to_string(),
            StepMove::Merge => tr!(locale, "Merge into {base}", base = base),
            StepMove::Merging(true) => tr!(locale, "Merging").to_string(),
            StepMove::Merging(false) => tr!(locale, "Merges when checks pass").to_string(),
            StepMove::SendBack => tr!(locale, "Send Back…").to_string(),
            StepMove::MoveFinding(_) => tr!(locale, "Move to a QA Task").to_string(),
            StepMove::Stop => tr!(locale, "Stop", in "task").to_string(),
            StepMove::Diff => tr!(locale, "Diff").to_string(),
            StepMove::StartNow => tr!(locale, "Start Now").to_string(),
            StepMove::Continue => tr!(locale, "Continue", in "loop").to_string(),
            StepMove::Retry | StepMove::RetryMove | StepMove::RetryStep => {
                tr!(locale, "Retry").to_string()
            }
            StepMove::KeepHere => tr!(locale, "Keep Here").to_string(),
            StepMove::Fix => tr!(locale, "Fix…").to_string(),
            StepMove::OpenFixer => tr!(locale, "Open Fixer Chat").to_string(),
        }
    }

    /// The button's id, which tests also find it by.
    pub fn id(&self) -> &'static str {
        match self {
            StepMove::OpenChat => "task-step-open-chat",
            StepMove::ApprovePlan => "task-approve-plan",
            StepMove::OpenSpec => "task-open-spec",
            StepMove::BackToResearch => "task-back-to-research",
            StepMove::Merge | StepMove::Merging(_) => "task-merge",
            StepMove::SendBack => "task-send-back",
            StepMove::MoveFinding(_) => "task-move-finding",
            StepMove::Stop => "task-step-stop",
            StepMove::Diff => "task-step-diff",
            StepMove::Continue => "task-step-continue",
            StepMove::StartNow => "task-step-start",
            StepMove::Retry => "task-step-retry",
            StepMove::RetryMove => "task-step-retry-move",
            StepMove::KeepHere => "task-step-keep-here",
            StepMove::Fix => "task-step-fix",
            StepMove::OpenFixer => "task-step-open-fixer",
            StepMove::RetryStep => "task-step-retry-step",
        }
    }

    /// The main move of a card is drawn filled; the rest outlined.
    pub fn primary(&self) -> bool {
        matches!(
            self,
            StepMove::ApprovePlan
                | StepMove::Merge
                | StepMove::Merging(_)
                | StepMove::OpenChat
                | StepMove::StartNow
                | StepMove::Continue
                | StepMove::Retry
                | StepMove::RetryMove
                | StepMove::Fix
        )
    }
}

/// What the Next step card says. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextStep {
    /// How it looks: amber for the person, plain for an agent, red when it failed.
    pub look: Look,
    /// The agent whose mark comes first, while an agent works.
    pub agent: Option<Agent>,
    /// The title: "Your turn: the reviewer stopped after 3 rounds".
    pub title: String,
    /// Why, in words, and what the agent cannot do.
    pub sentence: String,
    /// The moves, the main one first. None on a task that can't be written.
    pub moves: Vec<StepMove>,
    /// What the person should read before they press a button, under the sentence.
    pub also: Option<String>,
    /// Why the moves are missing, when the task can't be written.
    pub read_only: Option<String>,
}

/// The open findings only the owner can close (`owner:` lines), in file order.
pub fn owner_findings(review: Option<&ReviewPart>) -> Vec<String> {
    review
        .and_then(|r| r.reviewer.as_ref())
        .map(|part| {
            part.lines
                .iter()
                .filter(|l| l.state == ReviewLineState::OwnerOnly)
                .map(|l| l.text.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Where a task runs, for its Next step card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepPlace {
    /// The other machine's name; none on this one.
    pub machine: Option<String>,
    /// Its last turn ended while this machine was away: when the link was lost, as the
    /// clock says it ("03:12"), and the machine.
    pub away: Option<(String, String)>,
    /// A move to another machine failed: to where, the step and why.
    pub failed_move: Option<super::MoveFailed>,
}

/// [`next_step`] of a task on another machine: the agent's card names the machine, a turn that
/// ended while this one was away says so first, and a failed move is the card.
#[allow(clippy::too_many_arguments)]
pub fn next_step_on(
    entry: &TaskEntry,
    turn: &Turn,
    review: Option<&ReviewPart>,
    agent: Option<Agent>,
    now: SystemTime,
    locale: Locale,
    place: &StepPlace,
) -> NextStep {
    if let Some(failed) = &place.failed_move {
        return NextStep {
            look: Look::Failed,
            agent: None,
            title: tr!(
                locale,
                "Could not move it to {machine}",
                machine = failed.to
            ),
            sentence: tr!(
                locale,
                "{step} failed: {why} The task stays where it was; its branch was pushed.",
                step = failed.step,
                why = failed.why
            ),
            moves: vec![StepMove::RetryMove, StepMove::KeepHere],
            also: None,
            read_only: None,
        };
    }
    let mut step = next_step(entry, turn, review, agent, now, locale);
    if let (
        Turn::Agent {
            agent,
            doing,
            since,
        },
        Some(machine),
    ) = (turn, &place.machine)
    {
        let time = since
            .and_then(|s| now.duration_since(s).ok())
            .map(|d| super::age::duration(d, locale));
        let doing = match doing {
            Doing::Research => tr!(locale, "planning", in "agent"),
            Doing::Building => tr!(locale, "building", in "agent"),
            Doing::Reviewing(_) => tr!(locale, "reviewing", in "agent"),
        };
        step.title = match time {
            Some(time) => tr!(
                locale,
                "{agent} is {doing} on {machine} · {time}",
                agent = agent.label(),
                doing = doing,
                machine = machine,
                time = time
            ),
            None => tr!(
                locale,
                "{agent} is {doing} on {machine}",
                agent = agent.label(),
                doing = doing,
                machine = machine
            ),
        };
    }
    if let Some((at, machine)) = &place.away {
        step.title = tr!(
            locale,
            "While you were away ({at}, {machine}): {what}",
            at = at,
            machine = machine,
            what = step.title
        );
    }
    step
}

/// The Next step card of `entry`, whose turn is `turn`, with its review part when it is in
/// review. `agent` is the agent of its chats, which the plan's and a finished builder's
/// card name; `now` counts an agent's time.
pub fn next_step(
    entry: &TaskEntry,
    turn: &Turn,
    review: Option<&ReviewPart>,
    agent: Option<Agent>,
    now: SystemTime,
    locale: Locale,
) -> NextStep {
    // Diff opens the task's worktree, so it is offered only when there is one with changes.
    let changes = entry
        .branch
        .as_ref()
        .is_some_and(|b| b.worktree.is_some() && b.has_changes());
    let mut step = NextStep {
        look: turn.look(),
        agent: None,
        title: String::new(),
        sentence: String::new(),
        moves: Vec::new(),
        also: None,
        read_only: None,
    };
    match turn {
        Turn::You(You::Answer(agent)) => {
            step.title = tr!(locale, "Your turn: {agent} asks you", agent = agent);
            step.sentence = tr!(
                locale,
                "Its chat waits for an answer or a permission, and nothing moves until you give it."
            )
            .to_string();
            step.moves = vec![StepMove::OpenChat];
        }
        Turn::You(You::ApprovePlan) => {
            step.title = tr!(locale, "Your turn: approve the plan").to_string();
            let agent = agent.map_or_else(
                || tr!(locale, "the agent").to_string(),
                |a| a.product().to_owned(),
            );
            step.sentence = super::gates::plan_gate_text(&agent, locale);
            step.moves = vec![
                StepMove::ApprovePlan,
                StepMove::OpenSpec,
                StepMove::BackToResearch,
            ];
        }
        Turn::You(You::Stopped(name)) => {
            step.title = glint_agent_ui::agent::finished::sentence(Some(name), locale);
            if let Some(text) = entry
                .stopped_chat()
                .and_then(|c| c["last_sentence"].as_str())
            {
                step.sentence = text.to_owned();
                return step;
            }
            step.sentence = tr!(
                locale,
                "The task is still in {stage}.",
                stage = super::stage_name(entry.stage(), locale)
            );
        }
        Turn::You(you @ (You::Review | You::Merge | You::Decide(_))) => {
            review_step(&mut step, you, review, locale);
        }
        Turn::Agent {
            agent,
            doing,
            since,
        } => {
            step.agent = Some(*agent);
            let time = since
                .and_then(|s| now.duration_since(s).ok())
                .map(|d| super::age::duration(d, locale));
            let name = agent.label();
            step.title = match (doing, time) {
                (Doing::Research, Some(time)) => tr!(
                    locale,
                    "{agent} is planning · {time}",
                    agent = name,
                    time = time
                ),
                (Doing::Research, None) => tr!(locale, "{agent} is planning", agent = name),
                (Doing::Building, Some(time)) => tr!(
                    locale,
                    "{agent} is building · {time}",
                    agent = name,
                    time = time
                ),
                (Doing::Building, None) => tr!(locale, "{agent} is building", agent = name),
                (Doing::Reviewing(_), Some(time)) => tr!(
                    locale,
                    "{agent} is reviewing · {time}",
                    agent = name,
                    time = time
                ),
                (Doing::Reviewing(_), None) => tr!(locale, "{agent} is reviewing", agent = name),
            };
            let plan = matches!(doing, Doing::Building)
                .then(|| super::activity::steps_part(entry))
                .flatten();
            step.sentence = match doing {
                Doing::Building if plan.is_some() => match plan.as_ref().and_then(|p| p.current()) {
                    Some((at, total, text)) => tr!(
                        locale,
                        "Step {at} of {total}: {step}",
                        at = at,
                        total = total,
                        step = text
                    ),
                    None => tr!(
                        locale,
                        "Every step of the plan is ticked: it runs the checks and hands the task to review."
                    )
                    .to_string(),
                },
                Doing::Reviewing(Some(round)) => tr!(
                    locale,
                    "Round {round}: it checks the work in a chat of its own and writes what it finds into the task.",
                    round = round
                ),
                _ => tr!(
                    locale,
                    "Its chat works on the task: open it to see each step. You get a notification when it needs you."
                )
                .to_string(),
            };
            step.moves = vec![StepMove::OpenChat, StepMove::Stop];
            if changes {
                step.moves.push(StepMove::Diff);
            }
        }
        Turn::Loop(l) => {
            step.title = turn.text(now, locale);
            step.sentence = l.sentence(now, locale);
            step.agent = agent.filter(|_| l.note == LoopNote::Working);
            step.moves = vec![match l.note {
                LoopNote::Paused | LoopNote::Stopped => StepMove::Continue,
                _ => StepMove::Stop,
            }];
        }
        Turn::You(You::Loop(why)) => {
            step.title = match why {
                Why::Blocked { .. } => tr!(locale, "Your turn: the agent is stuck").to_string(),
                _ => tr!(locale, "Your turn: the loop stopped").to_string(),
            };
            // Continue takes the changed command, so the card shows it before.
            if *why == Why::CheckChanged {
                step.also = super::rounds::loop_of(entry)
                    .and_then(Result::ok)
                    .map(|run| {
                        tr!(
                            locale,
                            "It is now “{check}”. Continue accepts it.",
                            check = run.check
                        )
                    });
            }
            let why = super::rounds::why_text(why, locale);
            step.sentence = format!("{}.", why.trim_end_matches('.'));
            step.moves = vec![StepMove::Continue];
        }
        Turn::You(You::LoopUnreadable(reason)) => {
            step.title = tr!(locale, "Your turn: the loop cannot be read").to_string();
            step.sentence = tr!(
                locale,
                "The loop in task.json cannot be read, so nothing starts: {reason}",
                reason = reason
            );
        }
        Turn::Queued(waits) => {
            step.title = turn.text(now, locale);
            let (sentence, moves) = match waits {
                Waits::Slots(limit) => (
                    tr!(
                        locale,
                        "Every agent slot is taken ({limit}). It starts when one frees up, or now if you start it.",
                        limit = limit
                    ),
                    vec![StepMove::StartNow],
                ),
                Waits::After(n) => (
                    tr!(
                        locale,
                        "It starts once task {number} is done.",
                        number = glint_tasks::format_number(*n)
                    ),
                    vec![StepMove::StartNow],
                ),
                Waits::Owns(n, path) => (
                    tr!(
                        locale,
                        "Task {number} works on {path} too. It starts once that task is done.",
                        number = glint_tasks::format_number(*n),
                        path = path
                    ),
                    vec![StepMove::StartNow],
                ),
                Waits::Stopped => (
                    tr!(
                        locale,
                        "You stopped it. Glint leaves it alone until you start it again."
                    )
                    .to_string(),
                    vec![StepMove::StartNow],
                ),
                Waits::Machine(machine) => (
                    tr!(
                        locale,
                        "{machine} does not answer. Glint tries again every minute.",
                        machine = machine
                    ),
                    Vec::new(),
                ),
                Waits::Unread { machine, why } => (
                    tr!(
                        locale,
                        "What happened on {machine} cannot be read: {why}",
                        machine = machine,
                        why = why
                    ),
                    Vec::new(),
                ),
                Waits::Busy(machine) => (
                    tr!(
                        locale,
                        "{machine} is busy or someone is using it, so Auto waits until it has room.",
                        machine = machine
                    ),
                    vec![StepMove::StartNow],
                ),
                Waits::Merging => (
                    tr!(locale, "Glint merges the branch now.").to_string(),
                    vec![StepMove::Merging(true)],
                ),
                Waits::WhenReady => (
                    tr!(
                        locale,
                        "Checks are still running: Merge When Ready merges once they pass."
                    )
                    .to_string(),
                    vec![StepMove::Merging(false)],
                ),
            };
            step.sentence = sentence;
            step.moves = moves;
        }
        Turn::Fixing(failure) => {
            step.title = tr!(
                locale,
                "Fixing: {step}",
                step = super::gates::fix_where(failure, locale)
            );
            step.sentence = failure_sentence(failure, locale);
            step.moves = vec![StepMove::OpenFixer, StepMove::RetryStep];
        }
        Turn::FixFailed(failure, ran) => {
            step.title = if *ran {
                tr!(
                    locale,
                    "Couldn't fix: {step}",
                    step = super::gates::fix_where(failure, locale)
                )
            } else {
                tr!(
                    locale,
                    "It failed: {step}",
                    step = super::gates::fix_where(failure, locale)
                )
            };
            step.sentence = failure_sentence(failure, locale);
            step.moves = if *ran {
                vec![StepMove::RetryStep, StepMove::OpenFixer]
            } else {
                vec![StepMove::Fix, StepMove::RetryStep]
            };
        }
        Turn::Failed(why) => {
            step.title = tr!(locale, "It failed").to_string();
            step.sentence = why.clone();
            // A merge that failed is tried again by merging; anything else by starting.
            step.moves = if entry.stage() == Stage::Review {
                vec![StepMove::Merge, StepMove::SendBack]
            } else {
                vec![StepMove::Retry]
            };
        }
        Turn::Template { .. } => {
            step.title = turn.text(now, locale);
            step.sentence = tr!(
                locale,
                "A schedule: Glint makes a run of it when it is due. Its runs show as tasks of their own."
            )
            .to_string();
        }
        Turn::Done { .. } => {
            step.title = turn.text(now, locale);
            step.sentence = tr!(locale, "Nothing is left to do.").to_string();
        }
        Turn::NotStarted => {
            step.title = tr!(locale, "Not started").to_string();
            step.sentence = if entry.stage() == Stage::Inbox {
                tr!(
                    locale,
                    "It waits in Inbox: no agent takes it from there. Start it to hand it to its planner."
                )
                .to_string()
            } else {
                tr!(
                    locale,
                    "No agent has taken it yet. It starts when there is room, or now if you start it."
                )
                .to_string()
            };
            step.moves = vec![StepMove::StartNow];
        }
        Turn::Idle => {
            step.title = tr!(locale, "Nothing works on it").to_string();
            step.sentence = tr!(
                locale,
                "No agent works on it and nothing waits. Start it to hand it to its agent again."
            )
            .to_string();
            step.moves = vec![StepMove::StartNow];
            if changes {
                step.moves.push(StepMove::Diff);
            }
        }
    }
    if let Some(why) = entry.read_only_reason_in(locale) {
        step.moves.clear();
        step.read_only = Some(why);
    }
    step
}

/// The card of a task in review whose turn it is: why, in words, then Merge, Send back… and,
/// for an open finding only the owner can close, the move to a task of its own.
fn review_step(step: &mut NextStep, you: &You, review: Option<&ReviewPart>, locale: Locale) {
    let owner = owner_findings(review);
    let open = review.and_then(|r| r.reviewer.as_ref()).map_or(0, |part| {
        part.lines
            .iter()
            .filter(|l| l.state == ReviewLineState::Open)
            .count()
    });
    step.title = match you {
        You::Decide(n) => trn!(
            locale,
            *n as usize,
            "Your turn: the reviewer stopped after {n} round",
            "Your turn: the reviewer stopped after {n} rounds"
        ),
        You::Merge => tr!(locale, "Your turn: merge").to_string(),
        _ if review.and_then(|r| r.reviewer.as_ref()).is_some() => {
            tr!(locale, "Your turn: the reviewer stopped without approving").to_string()
        }
        _ => tr!(locale, "Your turn: review").to_string(),
    };
    step.sentence = match owner.first() {
        Some(first) => {
            let first = first.trim_end_matches('.');
            let rest = if open == 0 {
                tr!(locale, "Everything else is fixed.").to_string()
            } else {
                trn!(
                    locale,
                    open,
                    "{n} more finding is open for the builder.",
                    "{n} more findings are open for the builder."
                )
            };
            trn!(
                locale,
                owner.len(),
                "{n} finding is open that the agent can't close, because only you can: {first}. {rest}",
                "{n} findings are open that the agent can't close, because only you can. The first: {first}. {rest}",
                first = first,
                rest = rest
            )
        }
        None => review.map(|r| r.sentence.clone()).unwrap_or_default(),
    };
    let busy = review
        .is_some_and(|r| matches!(r.merge, MergeProgress::Merging | MergeProgress::WhenReady));
    if let Some(review) = review.filter(|_| busy) {
        step.moves = vec![StepMove::Merging(review.merge == MergeProgress::Merging)];
    } else if review.is_some() {
        step.moves = vec![StepMove::Merge, StepMove::SendBack];
        if let Some(first) = owner.first() {
            step.moves.push(StepMove::MoveFinding(first.clone()));
        }
    }
}

/// A lesson as the owner reads it: the line the branch adds without its list marker.
pub fn lesson_text(line: &str) -> String {
    let line = line.trim();
    line.strip_prefix(['-', '*', '+'])
        .map_or(line, str::trim_start)
        .to_owned()
}

/// A failed step for its Next step card: where it ran, the command, and the end of its output.
fn failure_sentence(failure: &glint_tasks::fix::Failure, locale: Locale) -> String {
    let mut lines = Vec::new();
    if !failure.folder.is_empty() {
        lines.push(tr!(locale, "Folder: {folder}", folder = failure.folder));
    }
    if !failure.command.is_empty() {
        lines.push(tr!(locale, "Command: {command}", command = failure.command));
    }
    let (before, shown) = failure.shown_output();
    if before > 0 {
        lines.push(trn!(
            locale,
            before,
            "… {n} line before",
            "… {n} lines before"
        ));
    }
    if !shown.is_empty() {
        lines.push(shown);
    }
    lines.join("\n")
}
