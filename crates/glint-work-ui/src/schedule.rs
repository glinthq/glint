//! Templates and their runs in the window: the ⟳ line on a template's card and list row,
//! `⟳ from NNN` on a run's card, and the task panel's **Schedule** part.
//!
//! The host works out when each template is next due and what its last check said
//! ([`ScheduleNote`], in the snapshot); this module only says it. The panel's Repeat field
//! is read as it is typed, so the next three times under it come from here.

use glint_l10n::{Locale, tr};
use glint_tasks::runs::{RunLine, runs_lines};
use glint_tasks::schedule::{Every, EveryError, Zone, days_between, format_clock, format_date};

use super::TaskEntry;

/// How many lines of `## Runs` the panel shows.
pub const RUNS_SHOWN: usize = 5;

/// What the host knows of a template's schedule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleNote {
    /// Where the schedule stands.
    pub state: ScheduleState,
    /// What the last check said, when it made no run.
    pub check: Option<Check>,
}

/// Where a template's schedule stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleState {
    /// Next due at this time.
    Next(When),
    /// `paused: true`.
    Paused,
    /// The gate failed and paused it: what failed.
    Failed(String),
    /// `every:` does not parse.
    Unreadable(EveryError),
    /// `glint.work.schedules` is off.
    Off,
}

/// A local time, as a card says it: "today 09:00", "tomorrow 09:00", "2026-12-21 09:00".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct When {
    /// Whole local days from today.
    pub days: i64,
    /// `09:00`.
    pub clock: String,
    /// `2026-12-21`.
    pub date: String,
}

impl When {
    /// The time `at` as seen at `now` in `zone`.
    pub fn of(at: i64, now: i64, zone: &dyn Zone) -> When {
        When {
            days: days_between(now, at, zone),
            clock: format_clock(at, zone),
            date: format_date(at, zone),
        }
    }

    /// "today 09:00", "tomorrow 09:00", "2026-12-21 09:00".
    pub fn text(&self, locale: Locale) -> String {
        match self.days {
            0 => tr!(locale, "today {time}", time = self.clock),
            1 => tr!(locale, "tomorrow {time}", time = self.clock),
            _ => format!("{} {}", self.date, self.clock),
        }
    }
}

/// What a template's last check said, when it made no run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    /// The gate exited 1 at this time.
    NothingToDo(String),
    /// A run of the template was still open at this time: its number.
    Skipped(String, u32),
}

impl Check {
    /// "09:00: nothing to do", "skipped 09:00: run 112 is still open".
    pub fn text(&self, locale: Locale) -> String {
        match self {
            Check::NothingToDo(clock) => tr!(locale, "{time}: nothing to do", time = clock),
            Check::Skipped(clock, run) => tr!(
                locale,
                "skipped {time}: run {run} is still open",
                time = clock,
                run = glint_tasks::format_number(*run)
            ),
        }
    }
}

/// The one line a template's card and list row carry, after ⟳.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleLine {
    /// The words.
    pub text: String,
    /// An error: drawn in red.
    pub error: bool,
    /// The setting the line is about, when a click on it should open that setting
    /// ("schedules are off" opens `glint.work.schedules`).
    pub setting: Option<&'static str>,
}

/// Why `every:` can't be read, as a card says it: "every: can't read 'dayly 9'".
pub fn every_error_text(err: &EveryError, locale: Locale) -> String {
    match err {
        EveryError::Unreadable(value) => tr!(locale, "every: can't read '{value}'", value = value),
        EveryError::TooShort(value) => tr!(
            locale,
            "every: '{value}' is too often, at least 5m",
            value = value
        ),
    }
}

/// The ⟳ line of `entry` when it is a template: `every day 09:00 · next tomorrow 09:00`,
/// `paused`, the error, or "schedules are off". `None` for a task that is not a template.
pub fn card_line(
    entry: &TaskEntry,
    note: Option<&ScheduleNote>,
    locale: Locale,
) -> Option<ScheduleLine> {
    let fields = &entry.task.file.fields;
    line_of(fields.every.as_deref(), fields.paused, note, locale)
}

/// The ⟳ line of a template with `every:` and `paused:` as given; `None` without `every:`.
pub fn line_of(
    every: Option<&str>,
    paused: bool,
    note: Option<&ScheduleNote>,
    locale: Locale,
) -> Option<ScheduleLine> {
    let parsed = Every::parse(every?);
    let line = |text: String| ScheduleLine {
        text,
        error: false,
        setting: None,
    };
    let error = |text: String| ScheduleLine {
        text,
        error: true,
        setting: None,
    };
    let every = match parsed {
        Ok(every) => every,
        Err(err) => return Some(error(every_error_text(&err, locale))),
    };
    let every_text = tr!(locale, "every {every}", every = every.describe());
    Some(match note.map(|n| &n.state) {
        Some(ScheduleState::Failed(why)) => error(why.clone()),
        Some(ScheduleState::Unreadable(err)) => error(every_error_text(err, locale)),
        Some(ScheduleState::Paused) => line(tr!(locale, "paused", in "schedule").into()),
        _ if paused => line(tr!(locale, "paused", in "schedule").into()),
        Some(ScheduleState::Off) => ScheduleLine {
            setting: Some("glint.work.schedules"),
            ..line(tr!(locale, "schedules are off").into())
        },
        Some(ScheduleState::Next(when)) => line(tr!(
            locale,
            "{every} · next {when}",
            every = every_text,
            when = when.text(locale)
        )),
        None => line(every_text),
    })
}

/// The ⟳ mark on a run's card: `⟳ from 105` (its words, without the glyph).
pub fn from_text(template: u32, locale: Locale) -> String {
    tr!(
        locale,
        "from {number}",
        number = glint_tasks::format_number(template)
    )
}

/// What the Repeat field's value says: the next three times, or why it can't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepeatCheck {
    /// Nothing typed.
    Empty,
    /// Valid: the next three times, as "Thu 2026-12-17 09:00".
    Next(Vec<String>),
    /// Not valid: why.
    Invalid(String),
}

/// Reads the Repeat field's `text` as it is typed: the next three times after `now`.
pub fn check_repeat(text: &str, now: i64, zone: &dyn Zone, locale: Locale) -> RepeatCheck {
    if text.trim().is_empty() {
        return RepeatCheck::Empty;
    }
    match Every::parse(text) {
        Ok(every) => RepeatCheck::Next(
            every
                .next_times(now, 3, zone)
                .into_iter()
                .map(|at| {
                    let day = weekday_name(glint_tasks::schedule::weekday(at, zone), locale);
                    format!("{day} {} {}", format_date(at, zone), format_clock(at, zone))
                })
                .collect(),
        ),
        Err(err) => RepeatCheck::Invalid(every_error_text(&err, locale)),
    }
}

fn weekday_name(day: u32, locale: Locale) -> &'static str {
    match day {
        0 => tr!(locale, "Mon", in "weekday"),
        1 => tr!(locale, "Tue", in "weekday"),
        2 => tr!(locale, "Wed", in "weekday"),
        3 => tr!(locale, "Thu", in "weekday"),
        4 => tr!(locale, "Fri", in "weekday"),
        5 => tr!(locale, "Sat", in "weekday"),
        _ => tr!(locale, "Sun", in "weekday"),
    }
}

/// The Schedule part of a template's panel, as data (tests read it; the view draws it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchedulePart {
    /// The Repeat field's value: `every:` as written, or what is typed.
    pub repeat: String,
    /// What the Repeat field's value says.
    pub repeat_check: RepeatCheck,
    /// The Gate field's value.
    pub gate: String,
    /// The ⟳ line: next time, paused or the error.
    pub line: Option<ScheduleLine>,
    /// What the last check said.
    pub last_check: Option<String>,
    /// Paused: the button says Resume.
    pub paused: bool,
    /// The last five lines of `## Runs`, oldest first.
    pub runs: Vec<RunLine>,
}

/// The Schedule part of `entry`, with the Repeat field holding `repeat` (as typed), at `now`.
pub fn schedule_part(
    entry: &TaskEntry,
    note: Option<&ScheduleNote>,
    repeat: &str,
    now: i64,
    zone: &dyn Zone,
    locale: Locale,
) -> SchedulePart {
    let fields = &entry.task.file.fields;
    let lines = runs_lines(&entry.task.file);
    let skip = lines.len().saturating_sub(RUNS_SHOWN);
    SchedulePart {
        repeat: repeat.to_owned(),
        repeat_check: check_repeat(repeat, now, zone, locale),
        gate: fields.gate.clone().unwrap_or_default(),
        line: card_line(entry, note, locale),
        last_check: note.and_then(|n| n.check.as_ref()).map(|c| c.text(locale)),
        paused: fields.paused || matches!(note.map(|n| &n.state), Some(ScheduleState::Failed(_))),
        runs: lines.into_iter().skip(skip).collect(),
    }
}

/// Why a template's card does not move: it stays in Inbox and its runs move.
pub fn template_stays(locale: Locale) -> String {
    tr!(locale, "a template stays in Inbox; its runs move").to_string()
}
