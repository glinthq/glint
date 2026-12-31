//! Whose turn a task is: one value per task, worked out in one place, that the board's cards, the
//! List, the Work tool and the task panel all show as the same chip.
//!
//! [`Turn::of`] decides it from what exists already: what a task needs from the person
//! ([`need_of`](super::need_of)), its running chats, what the runner says of it
//! ([`RunNote`]), its review and its schedule. [`Turn::text`] says it, with an agent's time
//! counted from the start of its turn; the views redraw it once a minute while a chat works
//! ([`TICK`]), without working the cards out again.

use std::time::{Duration, SystemTime};

use glint_agent::Agent;
use glint_kit::badge::Badge;
use glint_l10n::{Locale, tr, trn};
use glint_tasks::runner::Wait;
use glint_tasks::{Role, Stage};
use gpui_kit::{
    AnyElement, App, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px,
};

use super::gates::{FixNote, MergeProgress, RunNote};
use super::rounds::{LoopNote, Looping};
use super::{Need, Snapshot, TaskEntry, chat_key, need_of, running_chat};
use glint_agent_ui::agent::chats_list::{Row, State};

/// How often a view redraws an agent's time while a chat of its project works.
pub const TICK: Duration = Duration::from_secs(60);

/// How far back Done's strip and the List's last group count: a week.
pub const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// What the person is needed for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum You {
    /// A chat of the task waits for an answer or a permission: its agent's name.
    Answer(String),
    /// The plan waits for approval (`ready: true`).
    ApprovePlan,
    /// The builder ended its turn and the task is still In Progress.
    Stopped(String),
    /// The task is in review, no reviewer verdict yet and nothing works on it: look at it (the
    /// owner's choice: "merge" only after a verdict).
    Review,
    /// The reviewer found nothing open (`reviewed: true`): merge it, or send it back.
    Merge,
    /// The reviewer sent it back as many times as `glint.work.reviewRounds` allows.
    Decide(u32),
    /// Its loop stopped by itself, and why.
    Loop(glint_tasks::rounds::Why),
    /// Its loop's record cannot be read: the reason.
    LoopUnreadable(String),
}

/// What an agent does for the task, from the role of its chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Doing {
    /// The planner: research and the spec.
    Research,
    /// The builder.
    Building,
    /// The reviewer, in its round when known.
    Reviewing(Option<u32>),
}

/// Why a task waits for its turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waits {
    /// Every slot is taken: the limit.
    Slots(usize),
    /// A task in its `after:` is not done.
    After(u32),
    /// A running task owns a path that overlaps one of its own: that task and the path.
    Owns(u32, String),
    /// Stop Task stopped it.
    Stopped,
    /// Its machine does not answer: the machine's name.
    Machine(String),
    /// Its machine answers, and what happened to the task there cannot be read.
    Unread {
        /// The machine's name.
        machine: String,
        /// Why.
        why: String,
    },
    /// Auto skipped the machine it would go to: busy past `glint.work.busyAt`, or someone uses it.
    /// The machine's name.
    Busy(String),
    /// Merging now.
    Merging,
    /// Merge When Ready: GitHub merges it once its checks pass.
    WhenReady,
}

/// Whose turn a task is. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Turn {
    /// The person's: amber, the only coloured state.
    You(You),
    /// An agent's chat works on it.
    Agent {
        /// The agent.
        agent: Agent,
        /// What it does.
        doing: Doing,
        /// When its turn started; `None` when the chat does not say.
        since: Option<SystemTime>,
    },
    /// It works in rounds until its check passes, or that loop waits.
    Loop(Box<Looping>),
    /// It waits: dashed, muted.
    Queued(Waits),
    /// The runner could not take it, or its merge failed: why, in red.
    Failed(String),
    /// A step failed and its fixer chat works on it: the failure.
    Fixing(Box<glint_tasks::fix::Failure>),
    /// A step failed and its fixer could not fix it, or Fix… waits for the person: the failure, and
    /// whether the fixer has run.
    FixFailed(Box<glint_tasks::fix::Failure>, bool),
    /// A schedule: its `every:`, `paused:` and where it stands.
    Template {
        /// `every:` as written.
        every: String,
        /// `paused:`.
        paused: bool,
        /// Where its schedule stands.
        note: Option<super::ScheduleNote>,
    },
    /// Done: when (its `task.md` last changed), and whether its branch was merged.
    Done {
        /// When it reached Done, as far as is known.
        when: Option<SystemTime>,
        /// Its branch is merged.
        merged: bool,
    },
    /// Nothing happened to it yet: no chat, nothing from the runner.
    NotStarted,
    /// Past Inbox, it has chats or changes on its branch, and nothing works or waits.
    Idle,
}

/// How a turn's chip looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Amber.
    You,
    /// Plain, an agent's mark first.
    Agent,
    /// Dashed and muted.
    Queued,
    /// Red.
    Failed,
    /// Muted.
    Quiet,
}

/// The groups of the List and the Work tool, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TurnGroup {
    /// "Waiting for you".
    Waiting,
    /// "Agents working".
    Working,
    /// "Queued" (and failed).
    Queued,
    /// "Not started" (idle, schedules).
    NotStarted,
    /// "Done this week".
    Done,
}

impl TurnGroup {
    /// Every group, in order.
    pub const ALL: [TurnGroup; 5] = [
        TurnGroup::Waiting,
        TurnGroup::Working,
        TurnGroup::Queued,
        TurnGroup::NotStarted,
        TurnGroup::Done,
    ];

    /// Its heading in `locale`.
    pub fn label(self, locale: Locale) -> &'static str {
        match self {
            TurnGroup::Waiting => tr!(locale, "Waiting for you"),
            TurnGroup::Working => tr!(locale, "Agents working"),
            TurnGroup::Queued => tr!(locale, "Queued"),
            TurnGroup::NotStarted => tr!(locale, "Not started"),
            TurnGroup::Done => tr!(locale, "Done this week"),
        }
    }
}

impl Turn {
    /// Whose turn `entry` is, from its chats (`chats`, as linked to it) and what the host
    /// knows of the project's tasks (`snapshot`: the runner's notes, reviews, roles and
    /// schedules). This is the only place that decides it.
    pub fn of(entry: &TaskEntry, chats: &[&Row], snapshot: &Snapshot) -> Turn {
        let number = entry.number();
        let fields = &entry.task.file.fields;
        // Done is done: what failed on the way there holds nothing any more, though the file still
        // names it.
        if entry.stage() == Stage::Done && !entry.is_template() {
            // `done:` is the day Glint moved it; a task moved by an edit of `task.md` (an
            // agent's, or the person's) has none, and the edit is when it got done, so the
            // folded Done strip counts what the open column shows.
            return Turn::Done {
                when: entry.done_on().or(entry.updated),
                merged: entry.task.merged,
            };
        }
        // A failed step and its fixer say so first, on a template too: the step that failed is what
        // holds the task.
        match snapshot.fixes.get(&number) {
            Some(FixNote::Asks(_, agent)) => return Turn::You(You::Answer(agent.clone())),
            Some(FixNote::Fixing(failure)) => return Turn::Fixing(failure.clone()),
            Some(FixNote::Offered(failure)) => return Turn::FixFailed(failure.clone(), false),
            Some(FixNote::CouldntFix(failure)) => return Turn::FixFailed(failure.clone(), true),
            None => {}
        }
        if let Some(every) = fields.every.clone().filter(|_| entry.is_template()) {
            return Turn::Template {
                every,
                paused: fields.paused,
                note: snapshot.schedules.get(&number).cloned(),
            };
        }
        let known = snapshot.roles.get(&number);
        let run = snapshot.runs.get(&number);
        // The person first: a waiting chat, then a ready plan, then rounds used up, then a
        // finished builder; another chat working does not hide any of them.
        if let Some(row) = chats.iter().find(|row| row.state == Some(State::NeedsYou)) {
            return Turn::You(You::Answer(row.agent.label().to_owned()));
        }
        if let Some(turn) = loop_turn(entry, chats, snapshot) {
            return turn;
        }
        match need_of(entry, chats, known) {
            Some(Need::Approve) => return Turn::You(You::ApprovePlan),
            Some(Need::Finished) if run.is_none() => {
                if let Some(chat) = super::build_chat(chats, known) {
                    return Turn::You(You::Stopped(chat.agent.label().to_owned()));
                }
            }
            _ => {}
        }
        if let Some(RunNote::OutOfRounds(n)) = run {
            return Turn::You(You::Decide(*n));
        }
        // A fixer at work says what it fixes rather than the task's role.
        if let Some(row) = running_chat(entry, chats) {
            return Turn::Agent {
                agent: row.agent,
                doing: doing(entry, row, snapshot),
                since: row.working_since,
            };
        }
        if entry.stage() == Stage::Review {
            match snapshot.reviews.get(&number).map(|r| &r.merge) {
                Some(MergeProgress::Merging) => return Turn::Queued(Waits::Merging),
                Some(MergeProgress::WhenReady) => return Turn::Queued(Waits::WhenReady),
                Some(MergeProgress::Failed(why)) => return Turn::Failed(why.clone()),
                _ => {}
            }
        }
        match run {
            Some(RunNote::Failed(why)) => return Turn::Failed(why.clone()),
            Some(RunNote::Queued(Wait::Limit(limit))) => {
                return Turn::Queued(Waits::Slots(*limit));
            }
            Some(RunNote::Queued(Wait::After(n))) => return Turn::Queued(Waits::After(*n)),
            Some(RunNote::Queued(Wait::Owns(n, path))) => {
                return Turn::Queued(Waits::Owns(*n, path.clone()));
            }
            Some(RunNote::Stopped) => return Turn::Queued(Waits::Stopped),
            Some(RunNote::WaitingFor(machine)) => {
                return Turn::Queued(Waits::Machine(machine.clone()));
            }
            Some(RunNote::Busy(machine)) => {
                return Turn::Queued(Waits::Busy(machine.clone()));
            }
            _ => {}
        }
        // In review with nothing at work on it: merge once the reviewer found nothing open,
        // otherwise the person looks first (no reviewer, or it has not run or stopped).
        if let Some(last) = entry.stopped_chat()
            && match fields.stage {
                Stage::Plan => !fields.ready,
                Stage::InProgress => true,
                Stage::Review => !fields.reviewed,
                Stage::Inbox | Stage::Done => false,
            }
            && let Some(id) = last["agent"].as_str()
        {
            return Turn::You(You::Stopped(
                Agent::from_name(id).map_or_else(|| id.to_owned(), |a| a.label().to_owned()),
            ));
        }
        if entry.stage() == Stage::Review {
            return Turn::You(if entry.task.file.fields.reviewed {
                You::Merge
            } else {
                You::Review
            });
        }
        // Its agent may be at work there: nothing here says it is not.
        if let Some(RunNote::NoAnswer { machine, .. }) = run {
            return Turn::Queued(Waits::Machine(machine.clone()));
        }
        if let Some(RunNote::NotRead { machine, why, .. }) = run {
            return Turn::Queued(Waits::Unread {
                machine: machine.clone(),
                why: why.clone(),
            });
        }
        // Not started: in Inbox, or nothing was done for it (no chat, nothing on its branch).
        let touched = !chats.is_empty() || entry.branch.as_ref().is_some_and(|b| b.has_changes());
        if entry.stage() == Stage::Inbox || !touched {
            Turn::NotStarted
        } else {
            Turn::Idle
        }
    }

    /// Its group in the List and the Work tool.
    pub fn group(&self) -> TurnGroup {
        match self {
            Turn::You(_) => TurnGroup::Waiting,
            Turn::Loop(l) => match l.note {
                LoopNote::Paused | LoopNote::Stopped => TurnGroup::Queued,
                _ => TurnGroup::Working,
            },
            Turn::Agent { .. } => TurnGroup::Working,
            // A failed task moves only when the person acts (the owner's choice).
            Turn::Failed(_) | Turn::FixFailed(..) => TurnGroup::Waiting,
            Turn::Fixing(_) => TurnGroup::Working,
            Turn::Queued(_) => TurnGroup::Queued,
            Turn::Template { .. } | Turn::NotStarted | Turn::Idle => TurnGroup::NotStarted,
            Turn::Done { .. } => TurnGroup::Done,
        }
    }

    /// Whether it waits for the person: theirs, or failed (it moves only when they act).
    pub fn is_you(&self) -> bool {
        matches!(self, Turn::You(_) | Turn::Failed(_) | Turn::FixFailed(..))
    }

    /// How its chip looks.
    pub fn look(&self) -> Look {
        match self {
            Turn::You(_) => Look::You,
            Turn::Loop(l) => match l.note {
                LoopNote::Working | LoopNote::Checking | LoopNote::CheckingNow => Look::Agent,
                _ => Look::Queued,
            },
            Turn::Agent { .. } | Turn::Fixing(_) => Look::Agent,
            Turn::Queued(_) => Look::Queued,
            Turn::Failed(_) | Turn::FixFailed(..) => Look::Failed,
            Turn::Template {
                note,
                every,
                paused,
            } => {
                let error =
                    super::schedule::line_of(Some(every), *paused, note.as_ref(), Locale::En)
                        .is_some_and(|line| line.error);
                if error { Look::Failed } else { Look::Quiet }
            }
            Turn::Done { .. } | Turn::NotStarted | Turn::Idle => Look::Quiet,
        }
    }

    /// What its chip says at `now`, in `locale`: "You: merge", "Codex · building 14m",
    /// "Queued · slots 3/3", "Failed: …", "Done · 2h", "Not started".
    pub fn text(&self, now: SystemTime, locale: Locale) -> String {
        match self {
            Turn::You(You::Answer(agent)) => tr!(locale, "You: answer {agent}", agent = agent),
            Turn::You(You::ApprovePlan) => tr!(locale, "You: approve plan").to_string(),
            Turn::You(You::Stopped(agent)) => tr!(locale, "{agent} stopped", agent = agent),
            Turn::You(You::Merge) => tr!(locale, "You: merge").to_string(),
            Turn::You(You::Review) => tr!(locale, "You: review").to_string(),
            Turn::You(You::Decide(n)) => trn!(
                locale,
                *n as usize,
                "You: decide · {n} round",
                "You: decide · {n} rounds"
            ),
            Turn::You(You::Loop(why)) => super::rounds::why_chip(why, locale),
            Turn::You(You::LoopUnreadable(_)) => {
                tr!(locale, "You: the loop cannot be read").to_string()
            }
            Turn::Loop(l) => l.text(now, locale),
            Turn::Agent {
                agent,
                doing,
                since,
            } => {
                let time = since
                    .and_then(|s| now.duration_since(s).ok())
                    .map(|d| super::age::duration(d, locale));
                let agent = agent.label();
                match (doing, time) {
                    (Doing::Research, Some(time)) => {
                        tr!(
                            locale,
                            "{agent} · research {time}",
                            agent = agent,
                            time = time
                        )
                    }
                    (Doing::Research, None) => tr!(locale, "{agent} · research", agent = agent),
                    (Doing::Building, Some(time)) => {
                        tr!(
                            locale,
                            "{agent} · building {time}",
                            agent = agent,
                            time = time
                        )
                    }
                    (Doing::Building, None) => tr!(locale, "{agent} · building", agent = agent),
                    (Doing::Reviewing(Some(round)), Some(time)) => tr!(
                        locale,
                        "{agent} · reviewing {time} · round {round}",
                        agent = agent,
                        time = time,
                        round = round
                    ),
                    (Doing::Reviewing(Some(round)), None) => tr!(
                        locale,
                        "{agent} · reviewing · round {round}",
                        agent = agent,
                        round = round
                    ),
                    (Doing::Reviewing(None), Some(time)) => {
                        tr!(
                            locale,
                            "{agent} · reviewing {time}",
                            agent = agent,
                            time = time
                        )
                    }
                    (Doing::Reviewing(None), None) => {
                        tr!(locale, "{agent} · reviewing", agent = agent)
                    }
                }
            }
            Turn::Queued(Waits::Slots(limit)) => tr!(
                locale,
                "Queued · slots {used}/{limit}",
                used = limit,
                limit = limit
            ),
            Turn::Queued(Waits::After(n)) | Turn::Queued(Waits::Owns(n, _)) => tr!(
                locale,
                "Waits for {number}",
                number = glint_tasks::format_number(*n)
            ),
            Turn::Queued(Waits::Stopped) => tr!(locale, "Stopped").to_string(),
            Turn::Queued(Waits::Machine(machine) | Waits::Unread { machine, .. }) => {
                tr!(locale, "Waiting for {machine}", machine = machine)
            }
            Turn::Queued(Waits::Busy(machine)) => {
                tr!(locale, "{machine} busy", machine = machine)
            }
            Turn::Queued(Waits::Merging) => tr!(locale, "Merging").to_string(),
            Turn::Queued(Waits::WhenReady) => tr!(locale, "Merges when checks pass").to_string(),
            Turn::Failed(why) => tr!(locale, "Failed: {why}", why = why),
            Turn::Fixing(failure) => tr!(
                locale,
                "Fixing: {step}",
                step = super::gates::fix_where(failure, locale)
            ),
            Turn::FixFailed(failure, true) => {
                tr!(
                    locale,
                    "Couldn't fix: {step}",
                    step = super::gates::fix_where(failure, locale)
                )
            }
            Turn::FixFailed(failure, false) => {
                tr!(
                    locale,
                    "Failed: {why}",
                    why = super::gates::fix_summary(failure, locale)
                )
            }
            Turn::Template {
                every,
                paused,
                note,
            } => super::schedule::line_of(Some(every), *paused, note.as_ref(), locale)
                .map(|line| line.text)
                .unwrap_or_else(|| every.clone()),
            Turn::Done { when, merged } => {
                // `when` is a day: today, or whole days ago.
                let age = when.map(|day| {
                    let days = now.duration_since(day).unwrap_or_default().as_secs() / 86_400;
                    if days == 0 {
                        tr!(locale, "today").to_string()
                    } else {
                        super::age::duration(Duration::from_secs(days * 86_400), locale)
                    }
                });
                match (merged, age) {
                    (true, Some(age)) => tr!(locale, "Merged · {age}", age = age),
                    (true, None) => tr!(locale, "Merged").to_string(),
                    (false, Some(age)) => tr!(locale, "Done · {age}", age = age),
                    (false, None) => tr!(locale, "Done", in "stage").to_string(),
                }
            }
            Turn::NotStarted => tr!(locale, "Not started").to_string(),
            Turn::Idle => tr!(locale, "Idle", in "turn").to_string(),
        }
    }

    /// The agent whose mark the chip starts with.
    pub fn agent(&self) -> Option<Agent> {
        match self {
            Turn::Agent { agent, .. } => Some(*agent),
            _ => None,
        }
    }

    /// Whether a view showing it redraws once a minute: an agent's time moves.
    pub fn moves(&self) -> bool {
        match self {
            Turn::Agent { since, .. } => since.is_some(),
            Turn::Loop(l) => l.moves(),
            _ => false,
        }
    }
}

/// The turn of a task in progress whose loop decides when it is done; `None` for any other, and
/// while something outside the loop holds it: the queue, or a step that failed.
fn loop_turn(entry: &TaskEntry, chats: &[&Row], snapshot: &Snapshot) -> Option<Turn> {
    use glint_tasks::rounds::{State as LoopState, Why};
    if !super::rounds::decides(entry) {
        return None;
    }
    let run = match super::rounds::loop_of(entry)? {
        Ok(run) => run,
        Err(reason) => return Some(Turn::You(You::LoopUnreadable(reason.to_string()))),
    };
    let number = entry.number();
    let note = snapshot.loops.get(&number);
    if note.is_none()
        && matches!(
            snapshot.runs.get(&number),
            Some(RunNote::Queued(_) | RunNote::Failed(_))
        )
    {
        return None;
    }
    let note = match (run.state, note) {
        // Check Now on a loop that stands.
        (_, Some(note @ (LoopNote::Checking | LoopNote::CheckingNow))) => note.clone(),
        (LoopState::Running, Some(note)) => note.clone(),
        (LoopState::Running, None) if !entry.task.file.fields.autostart => LoopNote::Stopped,
        (LoopState::Running, None) => LoopNote::Working,
        // The person goes on in one of its chats by hand.
        _ if running_chat(entry, chats).is_some() => return None,
        _ => match &run.why {
            None | Some(Why::Stopped | Why::Off | Why::Moved) => LoopNote::Stopped,
            Some(why) => return Some(Turn::You(You::Loop(why.clone()))),
        },
    };
    Some(Turn::Loop(Box::new(Looping { run, note })))
}

/// What the running chat `row` does for `entry`: its role's, when the runner knows the task's
/// roles, else the stage's.
fn doing(entry: &TaskEntry, row: &Row, snapshot: &Snapshot) -> Doing {
    let number = entry.number();
    let round = snapshot
        .reviews
        .get(&number)
        .and_then(|r| r.reviewer.as_ref())
        .map(|r| r.round)
        .filter(|round| *round > 0);
    let role = snapshot.roles.get(&number).and_then(|known| {
        let key = chat_key(row)?;
        [Role::Plan, Role::Build, Role::Review]
            .into_iter()
            .find(|role| known.chat(*role) == Some(&key))
    });
    match role {
        Some(Role::Plan) => Doing::Research,
        Some(Role::Build) => Doing::Building,
        Some(Role::Review) => Doing::Reviewing(round),
        None => match entry.stage() {
            Stage::Inbox | Stage::Plan => Doing::Research,
            Stage::Review => Doing::Reviewing(round),
            _ => Doing::Building,
        },
    }
}

/// The muted line under a card's chip: what used to fight for its footer. The other
/// machine, why it waits beyond the chip, the pull request and its checks, the rounds and
/// the branch's changes; "from a chat" when it says nothing else and came from one.
pub fn meta(entry: &TaskEntry, chats: &[&Row], snapshot: &Snapshot, locale: Locale) -> Vec<String> {
    let number = entry.number();
    let mut out = Vec::new();
    // A turn that ended while this machine was away says so first, until its chat is opened.
    if snapshot.away.contains_key(&number) {
        out.push(tr!(locale, "went on while you were away").to_string());
    }
    out.extend(super::rounds::last_line(entry, locale));
    if entry.task.merged {
        out.push(tr!(locale, "Branch merged").to_string());
    }
    if let Some(machine) = entry.machine()
        && !matches!(
            snapshot.runs.get(&number),
            Some(RunNote::NoAnswer { .. } | RunNote::NotRead { .. })
        )
    {
        out.push(tr!(
            locale,
            "on {machine}",
            machine = snapshot.roles_config.machine_name(machine)
        ));
    }
    match snapshot.runs.get(&number) {
        Some(RunNote::Queued(Wait::Owns(_, path))) => out.push(path.clone()),
        Some(RunNote::HereOnly(why)) => out.push(why.clone()),
        Some(note) if let Some(words) = super::gates::no_answer(note, locale) => out.push(words),
        Some(RunNote::SentBack(n)) => out.push(tr!(locale, "sent back · {n}", n = n)),
        _ => {}
    }
    if let Some(pr) = snapshot
        .reviews
        .get(&number)
        .and_then(|r| r.pull_request.as_ref())
    {
        out.push(format!("PR #{} · {}", pr.number, pr.state.label(locale)));
    }
    if let Some(checks) = entry.branch.as_ref().and_then(|b| b.checks) {
        use super::TaskChecks;
        match checks {
            TaskChecks::None => {}
            TaskChecks::Running => out.push(tr!(locale, "CI running").to_string()),
            TaskChecks::Failing(n) => out.push(tr!(locale, "CI {n} failed", n = n)),
            TaskChecks::Done { passed, total } => {
                out.push(format!("CI {passed}/{total}"));
            }
        }
    }
    if let Some(branch) = entry.branch.as_ref().filter(|b| b.has_changes()) {
        let (a, r) = branch.totals();
        out.push(format!("+{a} −{r}"));
    }
    if out.is_empty() && !chats.is_empty() && entry.stage() != Stage::Done {
        out.push(tr!(locale, "from a chat").to_string());
    }
    out
}

/// The chip of `turn` at `now`: a small rounded label, amber for you, an agent's mark
/// first, dashed while it waits, red when it failed. Board, List, Work tool and the task
/// panel all draw it with this.
///
/// shadcn: the kit's `Badge` with the tone's variant, as `glint_ui::Chip` draws it; built here rather than through `Chip` because it carries the agent's mark before its
/// text, and a waiting turn's dashed outline.
pub fn chip(turn: &Turn, now: SystemTime, locale: Locale, cx: &App) -> Badge {
    let text: SharedString = turn.text(now, locale).into();
    let tag = match turn.look() {
        Look::You => Badge::new().tint(glint_theme::theme(cx).status.warning),
        Look::Agent => Badge::new().secondary(),
        Look::Failed => Badge::new().danger(),
        // Waiting and quiet turns are outlined, the waiting one dashed.
        Look::Queued => Badge::new().outline().border_dashed(),
        Look::Quiet => Badge::new().outline(),
    }
    .gap(px(5.))
    .max_w_full()
    .min_w_0()
    .whitespace_nowrap();
    let Some(agent) = turn.agent() else {
        return tag.child(div().min_w_0().truncate().child(text));
    };
    // An agent's chip: its mark, then its name, which gives way first in a narrow card,
    // so what it does and its time (what moves) always show.
    let tag = tag.child(glint_tools::agents::mark(agent, px(12.), cx));
    match text.split_once(" · ") {
        // The name keeps a letter or two; the rest gives way only after it, with an
        // ellipsis, never past the chip's edge.
        Some((name, rest)) => tag
            .child(
                div()
                    .min_w(px(18.))
                    .flex_shrink(100.)
                    .truncate()
                    .child(name.to_owned()),
            )
            .child(div().min_w_0().truncate().child(format!("· {rest}"))),
        None => tag.child(div().min_w_0().truncate().child(text)),
    }
}

/// [`chip`] as an element.
pub fn chip_element(turn: &Turn, now: SystemTime, locale: Locale, cx: &App) -> AnyElement {
    chip(turn, now, locale, cx).into_any_element()
}
