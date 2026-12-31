//! The open task's plan steps and its activity: what the Overview shows while the task is built,
//! and what happened to it, newest first.
//!
//! The steps are `## Steps` of `task.md` (`glint_tasks::roles::steps`): the planner lists
//! them, the builder ticks them. The events are the machine's ([`glint_tasks::activity`]),
//! written by the workspace as it sees the task change.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_l10n::{Locale, tr, trn};
use glint_tasks::Stage;
use glint_tasks::activity::{Event, Kind};
use glint_tasks::roles::Step;

use super::TaskEntry;
use glint_agent::Agent;

/// Where one step of the plan stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    /// Ticked.
    Done,
    /// The first one not ticked: the one the builder is on.
    Now,
    /// After it.
    Next,
}

/// The plan's steps as the Overview shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepsPart {
    /// How many are ticked.
    pub done: usize,
    /// Each step, in order, with where it stands.
    pub steps: Vec<(StepState, String)>,
}

impl StepsPart {
    /// The step the builder is on and its place: (1-based place, how many, its text). `None`
    /// once every step is ticked.
    pub fn current(&self) -> Option<(usize, usize, &str)> {
        self.steps
            .iter()
            .position(|(state, _)| *state == StepState::Now)
            .map(|at| (at + 1, self.steps.len(), self.steps[at].1.as_str()))
    }
}

/// The plan's steps of `entry`, when it lists any.
pub fn steps_part(entry: &TaskEntry) -> Option<StepsPart> {
    let steps: Vec<Step> = glint_tasks::roles::steps(&entry.task.file);
    if steps.is_empty() {
        return None;
    }
    let mut now_given = false;
    let steps: Vec<(StepState, String)> = steps
        .into_iter()
        .map(|step| {
            let state = if step.done {
                StepState::Done
            } else if now_given {
                StepState::Next
            } else {
                now_given = true;
                StepState::Now
            };
            (state, step.text)
        })
        .collect();
    let done = steps
        .iter()
        .filter(|(state, _)| *state == StepState::Done)
        .count();
    Some(StepsPart { done, steps })
}

/// Whether the Overview shows the steps: while the task is built, and while its plan waits
/// for the owner (they are what the owner approves).
pub fn shows_steps(entry: &TaskEntry) -> bool {
    let fields = &entry.task.file.fields;
    fields.stage == Stage::InProgress || (fields.stage == Stage::Plan && fields.ready)
}

/// What `event` says, in `locale`: "Moved to Review", "Codex started building".
pub fn event_text(event: &Event, locale: Locale) -> String {
    match &event.kind {
        Kind::Stage { stage } => match Stage::parse(stage) {
            Some(stage) => tr!(
                locale,
                "Moved to {stage}",
                stage = super::stage_name(stage, locale)
            ),
            None => tr!(locale, "Moved to {stage}", stage = stage),
        },
        Kind::Started { role, agent } => {
            let name = Agent::from_name(agent).map_or_else(|| agent.clone(), |a| a.label().into());
            match role.as_str() {
                "manual" => tr!(locale, "{agent} started a chat", agent = name),
                "planner" => tr!(locale, "{agent} started planning", agent = name),
                "reviewer" => tr!(locale, "{agent} started reviewing", agent = name),
                "fixer" => tr!(locale, "{agent} started fixing a failed step", agent = name),
                _ => tr!(locale, "{agent} started building", agent = name),
            }
        }
        Kind::PlanReady => tr!(locale, "The plan is ready for you").to_string(),
        Kind::SentBack { round } => tr!(
            locale,
            "The reviewer sent it back · round {round}",
            round = round
        ),
        Kind::Reviewed => tr!(locale, "The reviewer found nothing open").to_string(),
        // Any step can fail, not only the start.
        Kind::Failed { why } => tr!(locale, "Failed: {why}", why = why),
        Kind::Updated => tr!(locale, "Task updated").to_string(),
        Kind::Stopped => tr!(locale, "Stopped").to_string(),
        Kind::LoopStarted => tr!(locale, "The loop started").to_string(),
        Kind::LoopStopped { why } => tr!(
            locale,
            "The loop stopped: {why}",
            why = super::rounds::why_text(why, locale)
        ),
        Kind::LoopPassed { rounds } => trn!(
            locale,
            *rounds as usize,
            "The check passed after {n} round",
            "The check passed after {n} rounds"
        ),
        Kind::Retry => tr!(locale, "Asked to run the failed step again").to_string(),
        Kind::Retried => tr!(locale, "Ran the failed step again").to_string(),
        Kind::Late {
            machine,
            set,
            when,
            stage,
        } => tr!(
            locale,
            "{machine}: set {set} at {time}, after the task had moved to {stage}",
            machine = machine,
            set = asked_name(set, locale),
            time = super::age::clock(UNIX_EPOCH + Duration::from_secs(*when)),
            stage = asked_name(stage, locale)
        ),
        Kind::StepGone { machine, step } => tr!(
            locale,
            "{machine}: marked a step that is not in the task any more: {step}",
            machine = machine,
            step = step
        ),
        Kind::Skipped {
            machine,
            entry,
            why,
        } => tr!(
            locale,
            "{machine}: command {n} was not made here: {why}",
            machine = machine,
            n = entry,
            why = why
        ),
        Kind::KeptBoth {
            machine,
            file,
            beside,
        } => tr!(
            locale,
            "{file} changed here and on {machine}: the other version is in {beside}",
            file = file,
            machine = machine,
            beside = beside
        ),
        Kind::StartedFrom { base, commits } => trn!(
            locale,
            *commits as usize,
            "Started from {base}: {n} commit here is not pushed",
            "Started from {base}: {n} commits here are not pushed",
            base = base
        ),
    }
}

/// What an agent asked for, as the interface names it: a stage, or a word of the task's own.
fn asked_name(set: &str, locale: Locale) -> String {
    match set {
        "ready" => tr!(locale, "the plan ready", in "activity").to_string(),
        "reviewed" => tr!(locale, "the review done", in "activity").to_string(),
        _ => Stage::parse(set).map_or_else(
            || set.to_owned(),
            |stage| super::stage_name(stage, locale).to_string(),
        ),
    }
}

fn actor_name(actor: &str, locale: Locale) -> String {
    if actor == "you" {
        return tr!(locale,"You",in "activity").into();
    }
    let Some((agent, role)) = actor.rsplit_once(' ') else {
        return actor.to_owned();
    };
    let agent = Agent::from_name(agent).map_or(agent, |a| a.label());
    let role = match role {
        "planner" => tr!(locale,"Planner",in "activity"),
        "builder" => tr!(locale,"Builder",in "activity"),
        "reviewer" => tr!(locale,"Reviewer",in "activity"),
        "fixer" => tr!(locale,"Fixer",in "activity"),
        _ => return actor.to_owned(),
    };
    format!("{agent} ({role})")
}

/// The Activity lines of `events`, newest first: (when, what).
pub fn activity_lines(events: &[Event], now: SystemTime, locale: Locale) -> Vec<(String, String)> {
    events
        .iter()
        .rev()
        .map(|event| {
            (
                super::age::when(event.time(), now, locale),
                match &event.actor {
                    Some(actor) => format!(
                        "{} · {}",
                        actor_name(actor, locale),
                        event_text(event, locale)
                    ),
                    None => event_text(event, locale),
                },
            )
        })
        .collect()
}

/// How many Activity lines show before "Show all".
pub const ACTIVITY_SHOWN: usize = 6;
