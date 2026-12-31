//! How much of a subscription's limits is left, and how full a chat's context is (its amendment).
//!
//! A Claude or Codex plan has windows: five hours, a week, a week of one model. Each
//! agent reports them as it works — Claude Code in `rate_limit_event` lines
//! ([`claude_window`]), Codex in `account/rateLimits/*` messages ([`codex_windows`]) —
//! and, only when the person asked for it (`glint.agent.usageLimits` = `ask`), Anthropic
//! answers for Claude Code between turns ([`anthropic_windows`], [`Asker`]).
//!
//! [`Usage`] keeps one set of windows per agent: every chat of Claude Code reads the
//! same five-hour window, and the newest number for a window wins whichever source gave
//! it. Nothing here draws or formats: the chat's meter and popover do.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glint_platform::num::saturate;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::Agent;

/// Which of a plan's windows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WindowKind {
    /// The 5-hour window (Claude's `five_hour`, Codex's 300-minute one).
    FiveHour,
    /// The weekly window (`seven_day`, Codex's 10 080-minute one).
    Weekly,
    /// The weekly window of Opus alone (`seven_day_opus`).
    WeeklyOpus,
    /// The weekly window of Sonnet alone (`seven_day_sonnet`).
    WeeklySonnet,
    /// Another window, by the name the agent gave it (`overage`, a Codex window of
    /// another length as `"90 minutes"`).
    Other(String),
}

impl WindowKind {
    /// Claude Code's `rateLimitType` (and Anthropic's keys, which are the same words).
    pub fn from_claude(name: &str) -> Self {
        match name {
            "five_hour" => Self::FiveHour,
            "seven_day" => Self::Weekly,
            "seven_day_opus" => Self::WeeklyOpus,
            "seven_day_sonnet" => Self::WeeklySonnet,
            other => Self::Other(other.replace('_', " ")),
        }
    }

    /// A Codex window by its length.
    pub fn from_minutes(minutes: u64) -> Self {
        match minutes {
            300 => Self::FiveHour,
            10_080 => Self::Weekly,
            1_440 => Self::Other("1 day".to_owned()),
            60 => Self::Other("1 hour".to_owned()),
            m if m % 1440 == 0 => Self::Other(format!("{} days", m / 1440)),
            m if m % 60 == 0 => Self::Other(format!("{} hours", m / 60)),
            m => Self::Other(format!("{m} minutes")),
        }
    }

    /// Its name in the popover, in English ("5-hour", "Weekly", "Weekly, Opus"); the
    /// chat translates it.
    pub fn label(&self) -> &str {
        match self {
            Self::FiveHour => "5-hour",
            Self::Weekly => "Weekly",
            Self::WeeklyOpus => "Weekly, Opus",
            Self::WeeklySonnet => "Weekly, Sonnet",
            Self::Other(name) => name,
        }
    }
}

/// What the service said of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LimitStatus {
    /// Within the limit.
    Allowed,
    /// Past a warning threshold (`allowed_warning`).
    Warning,
    /// At or past the limit (`rejected`): the agent is stopped until it resets.
    Rejected,
}

/// Where a window's numbers came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    /// The agent said so during a chat's turn.
    Chat,
    /// Anthropic's usage address answered (`ask` only).
    Anthropic,
    /// Codex's own server answered between turns (`ask` only).
    Codex,
}

/// How a window reads: plain, near the limit, over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tone {
    Normal,
    /// 80% or more, or the service's warning.
    Amber,
    /// Over the limit.
    Red,
}

/// From this share on, a window reads amber.
pub const AMBER_FROM: f32 = 0.8;

/// One window as last seen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub kind: WindowKind,
    pub status: LimitStatus,
    /// The share used, 0–1 (more when usage ran past the cap); `None` when the agent
    /// gave only a status.
    pub used: Option<f32>,
    /// When it resets.
    pub resets_at: Option<SystemTime>,
    /// When this number was seen: the newest wins.
    pub seen_at: SystemTime,
    pub source: Source,
}

impl Window {
    /// Over the limit: the service refused, or all of it is used. The share is read
    /// as the percent the meter shows, so "100%" is never drawn in a calmer colour.
    pub fn over(&self) -> bool {
        self.status == LimitStatus::Rejected || self.percent().is_some_and(|percent| percent >= 100)
    }

    /// The colour of the meter. Thresholds go by the rounded percent the person reads,
    /// so 0.796 ("80%") is amber like 0.8.
    pub fn tone(&self) -> Tone {
        let amber_from = saturate((AMBER_FROM * 100.).round());
        if self.over() {
            Tone::Red
        } else if self.status == LimitStatus::Warning
            || self.percent().is_some_and(|percent| percent >= amber_from)
        {
            Tone::Amber
        } else {
            Tone::Normal
        }
    }

    /// The share used as a whole percent, when there is one.
    pub fn percent(&self) -> Option<u32> {
        self.used
            .map(|used| saturate((used.max(0.) * 100.).round()))
    }

    /// How tight it is, for "tightest first": over the limit before anything, then
    /// the share used; a warning with no share counts as the warning's threshold.
    fn tightness(&self) -> f32 {
        if self.over() {
            return 2.0 + self.used.unwrap_or(1.0);
        }
        match (self.used, self.status) {
            (Some(used), _) => used,
            (None, LimitStatus::Warning) => AMBER_FROM,
            (None, _) => 0.0,
        }
    }

    /// Whether the meter can show it: it has a share, or it is over the limit (the
    /// meter then reads the time to reset). A status alone below the limit is no
    /// value to draw.
    pub fn measurable(&self) -> bool {
        self.used.is_some() || self.over()
    }

    /// The same window, its limit lifted: once the reset time has passed, a refusal no
    /// longer holds and the old share says nothing of the new window.
    fn expired(&self, now: SystemTime) -> bool {
        self.resets_at.is_some_and(|at| at <= now)
    }
}

/// One agent's windows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    windows: Vec<Window>,
}

impl Limits {
    /// Takes a number for a window: it replaces the one kept unless that is newer.
    /// A newer status that comes without a share (or a reset time) keeps the share
    /// and reset time already known for the same window, so a plain "allowed" does not
    /// wipe the meter; once the old window has reset, its share is dropped.
    pub fn record(&mut self, mut window: Window) {
        match self.windows.iter_mut().find(|old| old.kind == window.kind) {
            Some(old) if old.seen_at > window.seen_at => {}
            Some(old) => {
                if !old.expired(window.seen_at) {
                    if window.used.is_none() {
                        window.used = old.used;
                    }
                    if window.resets_at.is_none() {
                        window.resets_at = old.resets_at;
                    }
                }
                *old = window;
            }
            None => self.windows.push(window),
        }
    }

    /// Takes a whole answer about the account (Anthropic's, or Codex's `account/rateLimits/read`
    /// between turns): its windows are recorded, and a kept window of a kind the answer leaves out
    /// is dropped when it is older than the answer: the plan has no such window (an Ultra plan has
    /// no 5-hour one, though Claude Code's events may name it).
    pub fn record_answer(&mut self, windows: Vec<Window>) {
        let Some(answered_at) = windows.iter().map(|w| w.seen_at).max() else {
            return;
        };
        let kinds: Vec<WindowKind> = windows.iter().map(|w| w.kind.clone()).collect();
        self.windows
            .retain(|old| kinds.contains(&old.kind) || old.seen_at > answered_at);
        for window in windows {
            self.record(window);
        }
    }

    /// Its windows, tightest first, leaving out those whose reset has passed and those that
    /// say nothing: no share, and a plain "allowed" (owner, 2026-12-16: a "5-hour: Within
    /// the limit" row on a plan with only a weekly limit is useless).
    pub fn windows(&self, now: SystemTime) -> Vec<&Window> {
        let mut windows: Vec<&Window> = self
            .windows
            .iter()
            .filter(|w| !w.expired(now))
            .filter(|w| w.used.is_some() || w.status != LimitStatus::Allowed)
            .collect();
        windows.sort_by(|a, b| {
            b.tightness()
                .total_cmp(&a.tightness())
                .then_with(|| a.kind.cmp(&b.kind))
        });
        windows
    }

    /// The tightest window the meter can show.
    pub fn tightest(&self, now: SystemTime) -> Option<&Window> {
        self.windows(now).into_iter().find(|w| w.measurable())
    }

    /// The newest number's source and when it was seen, for the popover's faint line.
    pub fn freshest(&self) -> Option<(Source, SystemTime)> {
        self.windows
            .iter()
            .max_by_key(|w| w.seen_at)
            .map(|w| (w.source, w.seen_at))
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// Every window kept, in the order first seen, a reset passed or not.
    pub fn all(&self) -> &[Window] {
        &self.windows
    }
}

/// Every agent's windows: one model for the whole app, which every chat reads. Each profile of an
/// agent is an account of its own with limits of its own: they are kept by the agent and the
/// profile's id (`None`: the agent's default profile).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    agents: Vec<((Agent, Option<String>), Limits)>,
    /// When somebody signed in again: what was seen before is of the account of before.
    signed_in: Vec<((Agent, Option<String>), SystemTime)>,
}

impl Usage {
    /// Whether `agent` has plan limits Glint can read: Claude Code and Codex.
    pub fn tracks(agent: Agent) -> bool {
        matches!(agent, Agent::Claude | Agent::Codex)
    }

    /// Takes a number for one of the windows of `agent`'s profile `profile` (`None`: its default
    /// profile); an agent with no plan Glint reads is left out.
    pub fn record_as(&mut self, agent: Agent, profile: Option<&str>, window: Window) {
        if !Self::tracks(agent) {
            return;
        }
        let key = (agent, profile.map(str::to_string));
        if self.changed_hands_after(agent, profile, window.seen_at) {
            return;
        }
        match self.agents.iter_mut().find(|(k, _)| *k == key) {
            Some((_, limits)) => limits.record(window),
            None => {
                let mut limits = Limits::default();
                limits.record(window);
                self.agents.push((key, limits));
            }
        }
    }

    /// Takes a whole answer about `agent`'s profile `profile` ([`Limits::record_answer`]).
    pub fn record_answer_as(&mut self, agent: Agent, profile: Option<&str>, windows: Vec<Window>) {
        if !Self::tracks(agent) {
            return;
        }
        let key = (agent, profile.map(str::to_string));
        match self.agents.iter_mut().find(|(k, _)| *k == key) {
            Some((_, limits)) => limits.record_answer(windows),
            None => {
                let mut limits = Limits::default();
                limits.record_answer(windows);
                self.agents.push((key, limits));
            }
        }
    }

    /// Whether somebody signed in to `agent`'s profile `profile` after `at`: what was seen, or
    /// asked, then is maybe of another account.
    pub fn changed_hands_after(&self, agent: Agent, profile: Option<&str>, at: SystemTime) -> bool {
        self.signed_in
            .iter()
            .any(|((a, p), since)| *a == agent && p.as_deref() == profile && at < *since)
    }

    /// Somebody signed in to `agent`'s profile `profile` at `at`, maybe with another account:
    /// what was seen until then goes, and a chat that still holds it does not bring it back.
    pub fn signed_in_as(&mut self, agent: Agent, profile: Option<&str>, at: SystemTime) {
        let key = (agent, profile.map(str::to_string));
        self.agents.retain(|(k, _)| *k != key);
        self.signed_in.retain(|(k, _)| *k != key);
        self.signed_in.push((key, at));
    }

    /// The windows of `agent`'s profile `profile` (`None`: its default), `None` when none was seen.
    pub fn of_profile(&self, agent: Agent, profile: Option<&str>) -> Option<&Limits> {
        self.agents
            .iter()
            .find(|((a, p), _)| *a == agent && p.as_deref() == profile)
            .map(|(_, limits)| limits)
    }

    /// Every account with a window, each agent's profiles too, tightest first: the agent,
    /// the profile's id (`None`: the default) and its windows.
    pub fn accounts(&self, now: SystemTime) -> Vec<(Agent, Option<&str>, &Limits)> {
        let mut agents: Vec<(Agent, Option<&str>, &Limits)> = self
            .agents
            .iter()
            .filter(|(_, limits)| !limits.windows(now).is_empty())
            .map(|((agent, profile), limits)| (*agent, profile.as_deref(), limits))
            .collect();
        let tightness = |limits: &Limits| {
            limits
                .windows(now)
                .first()
                .map_or(-1.0, |window| window.tightness())
        };
        agents.sort_by(|a, b| tightness(b.2).total_cmp(&tightness(a.2)));
        agents
    }
}

/// A Unix time in seconds or in milliseconds (a number past the year 33658 in seconds
/// is read as milliseconds): Claude Code's own schema says seconds, and older notes
/// said milliseconds.
fn unix_time(value: &Value) -> Option<SystemTime> {
    let number = value.as_f64().filter(|n| n.is_finite() && *n > 0.)?;
    let seconds = if number >= 1e12 {
        number / 1000.
    } else {
        number
    };
    UNIX_EPOCH.checked_add(Duration::from_secs_f64(seconds))
}

/// A time as RFC 3339 text (Anthropic's `resets_at`).
fn rfc3339(value: &Value) -> Option<SystemTime> {
    let text = value.as_str()?;
    let time = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    let seconds = u64::try_from(time.timestamp()).ok().filter(|s| *s > 0)?;
    Some(UNIX_EPOCH + Duration::new(seconds, time.timestamp_subsec_nanos()))
}

/// A share as the meters keep it.
// An `f32` keeps seven digits of a share, and a meter shows a whole percent.
#[allow(clippy::cast_possible_truncation)]
fn share(used: f64) -> f32 {
    used as f32
}

fn status_of(text: &str) -> LimitStatus {
    match text {
        "rejected" => LimitStatus::Rejected,
        "allowed_warning" => LimitStatus::Warning,
        _ => LimitStatus::Allowed,
    }
}

/// A Claude Code `rate_limit_event` line's window: its fields sit in `rate_limit_info`
/// (or at the top, as early versions wrote them). `None` when it names no window.
pub fn claude_window(line: &Value, seen_at: SystemTime) -> Option<Window> {
    let info = line
        .get("rate_limit_info")
        .filter(|info| info.is_object())
        .unwrap_or(line);
    let kind = info.get("rateLimitType").and_then(Value::as_str)?;
    Some(Window {
        kind: WindowKind::from_claude(kind),
        status: status_of(info.get("status").and_then(Value::as_str).unwrap_or("")),
        used: info
            .get("utilization")
            .and_then(Value::as_f64)
            .filter(|used| used.is_finite() && *used >= 0.)
            .map(share),
        resets_at: info.get("resetsAt").and_then(unix_time),
        seen_at,
        source: Source::Chat,
    })
}

/// Codex's windows from `account/rateLimits/updated`'s parameters or
/// `account/rateLimits/read`'s answer: `rateLimits.primary` and `.secondary`, each
/// `usedPercent` (0–100), `windowDurationMins` and `resetsAt` (seconds).
pub fn codex_windows(message: &Value, seen_at: SystemTime) -> Vec<Window> {
    let limits = message
        .get("rateLimits")
        .filter(|limits| limits.is_object())
        .unwrap_or(message);
    ["primary", "secondary"]
        .iter()
        .filter_map(|key| limits.get(*key).filter(|w| w.is_object()))
        .filter_map(|window| {
            let used = window.get("usedPercent").and_then(Value::as_f64)? / 100.;
            let minutes = window.get("windowDurationMins").and_then(Value::as_u64)?;
            Some(Window {
                kind: WindowKind::from_minutes(minutes),
                status: if used >= 1.0 {
                    LimitStatus::Rejected
                } else {
                    LimitStatus::Allowed
                },
                used: Some(share(used.max(0.))),
                resets_at: window.get("resetsAt").and_then(unix_time),
                seen_at,
                source: Source::Chat,
            })
        })
        .collect()
}

/// A time on this machine's clock, for "resets at 18:40" and "Mon 09:00".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub hour: u32,
    pub minute: u32,
    /// 0 for Monday … 6 for Sunday.
    pub weekday: u32,
    /// Its date, counted in days: two times of one day have the same.
    pub day: i32,
}

impl LocalTime {
    /// `time` in the system's time zone.
    pub fn of(time: SystemTime) -> Self {
        use chrono::{Datelike as _, Timelike as _};
        let local: chrono::DateTime<chrono::Local> = time.into();
        Self {
            hour: local.hour(),
            minute: local.minute(),
            weekday: local.weekday().num_days_from_monday(),
            day: local.num_days_from_ce(),
        }
    }

    /// "2026-12-24".
    pub fn date(&self) -> String {
        chrono::NaiveDate::from_num_days_from_ce_opt(self.day)
            .map(|date| date.to_string())
            .unwrap_or_default()
    }

    /// "18:40".
    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

// ----- Anthropic, between turns (only with `ask`) -----

/// The address Claude Code itself reads its plan's usage from. It is not documented:
/// an answer Glint cannot read leaves the chats' numbers as they are.
pub const ANTHROPIC_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// At most this often while a Glint window is in front.
pub const ASK_EVERY: Duration = Duration::from_secs(15 * 60);

/// Opening the popover asks again when the last answer is older than this.
pub const STALE_AFTER: Duration = Duration::from_secs(5 * 60);

/// The least time between two rounds that Refresh starts.
pub const REFRESH_GAP: Duration = Duration::from_secs(30);

/// `glint.agent.usageLimits`, as this crate reads it (the settings crate owns the key).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Nothing is shown.
    Off,
    /// Only what the chats' agents say.
    FromChats,
    /// Also Anthropic's answer between turns.
    Ask,
}

/// When to ask Anthropic: at most every [`ASK_EVERY`] while a window is in front, and
/// when the popover opens on an answer older than [`STALE_AFTER`]. One request at a
/// time.
#[derive(Clone, Debug, Default)]
pub struct Asker {
    asked_at: Option<Instant>,
    answered_at: Option<Instant>,
    in_flight: bool,
}

impl Asker {
    /// Whether to ask now; `true` marks a request as started, which [`Asker::finished`]
    /// ends. `in_front`: a Glint window has the system's focus. `opening`: the popover
    /// is opening.
    pub fn begin(&mut self, mode: Mode, now: Instant, in_front: bool, opening: bool) -> bool {
        if mode != Mode::Ask || self.in_flight {
            return false;
        }
        let older = |at: Option<Instant>, than: Duration| {
            at.is_none_or(|at| now.saturating_duration_since(at) >= than)
        };
        let due = (in_front && older(self.asked_at, ASK_EVERY))
            || (opening
                && older(self.answered_at, STALE_AFTER)
                && older(self.asked_at, Duration::from_secs(30)));
        if due {
            self.asked_at = Some(now);
            self.in_flight = true;
        }
        due
    }

    /// Whether to ask now because the person pressed Refresh: with `ask`, when no round is running
    /// and the last began [`REFRESH_GAP`] ago or more. `true` marks a round as started, as
    /// [`Asker::begin`] does.
    pub fn begin_now(&mut self, mode: Mode, now: Instant) -> bool {
        let due = mode == Mode::Ask
            && !self.in_flight
            && self
                .asked_at
                .is_none_or(|at| now.saturating_duration_since(at) >= REFRESH_GAP);
        if due {
            self.asked_at = Some(now);
            self.in_flight = true;
        }
        due
    }

    /// Whether a round is running (the popover's Refresh spins).
    pub fn in_flight(&self) -> bool {
        self.in_flight
    }

    /// The request started by [`Asker::begin`] ended; `answered`: it gave numbers.
    pub fn finished(&mut self, now: Instant, answered: bool) {
        self.in_flight = false;
        if answered {
            self.answered_at = Some(now);
        }
    }
}

/// Why an account gave no windows, in words for the log.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The address did not answer with a page.
    #[error(transparent)]
    Http(#[from] crate::http::Error),
    #[error("the answer could not be read ({0})")]
    Body(#[source] ureq::Error),
    #[error("not JSON ({0})")]
    Json(#[from] serde_json::Error),
    #[error("not a JSON object")]
    NotAnObject,
    #[error("no window Glint knows in the answer")]
    NoWindow,
    /// No token to ask with.
    #[error("no Claude Code sign-in")]
    NotSignedIn,
    /// Codex's server did not start or answer.
    #[error("Codex: {0}")]
    Codex(#[source] std::io::Error),
    /// An API key, or no sign-in.
    #[error("Codex gave no plan windows")]
    NoPlan,
    #[error("the request's thread stopped")]
    Stopped,
}

/// Anthropic's answer read as windows: `five_hour`, `seven_day`, `seven_day_opus`, …
/// each `{utilization: 0–100, resets_at: RFC 3339}` or `null`. An answer with no window
/// Glint knows is an error, so the chats' numbers stay.
pub fn anthropic_windows(body: &str, seen_at: SystemTime) -> Result<Vec<Window>, Error> {
    let value: Value = serde_json::from_str(body)?;
    let object = value.as_object().ok_or(Error::NotAnObject)?;
    let windows: Vec<Window> = object
        .iter()
        .filter(|(key, _)| key.starts_with("five_hour") || key.starts_with("seven_day"))
        .filter_map(|(key, window)| {
            let used = window.get("utilization").and_then(Value::as_f64)? / 100.;
            Some(Window {
                kind: WindowKind::from_claude(key),
                status: if used >= 1.0 {
                    LimitStatus::Rejected
                } else {
                    LimitStatus::Allowed
                },
                used: Some(share(used.max(0.))),
                resets_at: window.get("resets_at").and_then(rfc3339),
                seen_at,
                source: Source::Anthropic,
            })
        })
        .collect();
    if windows.is_empty() {
        return Err(Error::NoWindow);
    }
    Ok(windows)
}

/// Asks `url` (Anthropic's usage address; a local one in tests) with Claude Code's
/// sign-in `token`. Errors are in words for the log.
pub fn ask_anthropic(url: &str, token: &str) -> Result<Vec<Window>, Error> {
    let patience = crate::http::Patience {
        total: Some(Duration::from_secs(20)),
        per_read: Duration::from_secs(20),
    };
    let headers = [
        ("Authorization", format!("Bearer {token}")),
        ("anthropic-beta", "oauth-2025-04-20".to_string()),
    ];
    let mut response = crate::http::get_with(url, "Anthropic's usage address", &headers, patience)?;
    let body = response
        .body_mut()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .map_err(Error::Body)?;
    anthropic_windows(&body, SystemTime::now())
}

/// Claude Code's sign-in token, read only for `ask`: from the macOS Keychain item the
/// CLI writes (`security`, when `keychain` is true), else from
/// `<config>/.credentials.json` (`claudeAiOauth.accessToken`), where `config` is
/// `CLAUDE_CONFIG_DIR` or `~/.claude`. `None` when the person signed in another way (an
/// API key has no plan windows).
pub fn claude_token(keychain: bool) -> Option<String> {
    claude_token_of(keychain, None)
}

/// [`claude_token`] of `profile`'s account: its Keychain item names its folder
/// ([`crate::profile::keychain_service`]), and its file is in its folder.
pub fn claude_token_of(keychain: bool, profile: Option<&crate::Profile>) -> Option<String> {
    let service = crate::profile::keychain_service(profile.map(|profile| profile.folder.as_path()));
    if keychain && let Some(token) = keychain_token(&service) {
        return Some(token);
    }
    let config = crate::profile::claude_dir(profile)?;
    token_in_file(&config.join(".credentials.json"))
}

fn token_in_file(path: &Path) -> Option<String> {
    token_in(&std::fs::read_to_string(path).ok()?)
}

/// `claudeAiOauth.accessToken` of the credentials Claude Code keeps.
fn token_in(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text.trim()).ok()?;
    value
        .pointer("/claudeAiOauth/accessToken")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
}

// ----- every account in one round -----

/// The Keychain item Claude Code writes on macOS ("Claude Code-credentials"), through
/// the system's `security` program.
fn keychain_token(service: &str) -> Option<String> {
    use glint_platform::process::Spawn as _;
    let output = glint_platform::command("security")
        .args(["find-generic-password", "-s", service, "-w"])
        .output_alone()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    token_in(&String::from_utf8_lossy(&output.stdout))
}

// ----- how full a chat's context is (the amendment) -----

/// How full a chat's context is: what the last turn's request held, and the model's
/// window when the agent said it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextFill {
    pub tokens: u64,
    /// `None` until the agent names it: no share is drawn then.
    pub window: Option<u64>,
}

impl ContextFill {
    /// The share filled, 0–1, when the window is known.
    pub fn share(&self) -> Option<f32> {
        self.window
            .filter(|window| *window > 0)
            .map(|window| share(self.tokens as f64 / window as f64))
    }
}

/// From this share on, the ring is amber and the agent will compact soon.
pub const CONTEXT_AMBER_FROM: f32 = 0.8;

/// From this share on, the chat offers to compact.
pub const CONTEXT_NEARLY_FULL: f32 = 0.9;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{Reply, Server};

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn window(kind: WindowKind, used: Option<f32>, seen: u64, source: Source) -> Window {
        Window {
            kind,
            status: LimitStatus::Allowed,
            used,
            resets_at: Some(at(1_000_000)),
            seen_at: at(seen),
            source,
        }
    }

    /// With `ask`, Anthropic is asked at most every 15 minutes while a window is in front, and when
    /// the popover opens on an answer older than 5 minutes; without it nothing is sent. Refresh
    /// asks at once, but not twice within 30 seconds. Never while a round runs.
    #[test]
    fn asks_on_schedule() {
        fn asks(asker: &mut Asker, mode: Mode, when: &str, now: Instant) -> bool {
            match when {
                "refresh" => asker.begin_now(mode, now),
                _ => asker.begin(mode, now, when == "in front", when == "opening"),
            }
        }
        const WHEN: [&str; 4] = ["behind", "in front", "opening", "refresh"];
        let start = Instant::now();
        for (mode, when) in [Mode::Off, Mode::FromChats]
            .map(|mode| WHEN.map(|when| (mode, when)))
            .concat()
        {
            assert!(
                !asks(&mut Asker::default(), mode, when, start),
                "{mode:?}, {when}"
            );
        }
        let mut asker = Asker::default();
        // The second, what happens then, and the round it starts: whether that is answered.
        for (second, when, round) in [
            (0, "behind", None),
            (0, "in front", Some(true)),
            (299, "opening", None),
            (300, "opening", Some(true)),
            (329, "refresh", None),
            (330, "refresh", Some(false)),
            (359, "refresh", None),
            // The answer is old, and an address that gives none is not asked over and over.
            (600, "opening", Some(false)),
            (629, "opening", None),
            (630, "opening", Some(true)),
            (1529, "in front", None),
            (1530, "in front", Some(true)),
            (9000, "behind", None),
        ] {
            let now = start + Duration::from_secs(second);
            let asked = asks(&mut asker, Mode::Ask, when, now);
            assert_eq!(asked, round.is_some(), "{when} at {second} s");
            assert_eq!(asker.in_flight(), asked, "Refresh spins");
            if let Some(answered) = round {
                let later = now + Duration::from_secs(9000);
                for when in WHEN {
                    assert!(
                        !asks(&mut asker, Mode::Ask, when, later),
                        "{when} in a round"
                    );
                }
                asker.finished(now, answered);
            }
        }
    }

    /// Anthropic's answer is read as windows. One Glint cannot read is an error, so the chats'
    /// numbers stay.
    #[test]
    fn a_bad_answer_keeps_the_old_numbers() {
        let server = Server::start(|path| match path {
            "/windows" => Reply::ok(
                r#"{"five_hour": {"utilization": 62.0, "resets_at": "2030-01-01T18:40:00+00:00"},
                    "seven_day": {"utilization": 100, "resets_at": "2030-01-05T09:00:00Z"},
                    "seven_day_opus": null, "extra_usage": {"utilization": 5.0}}"#,
            ),
            "/page" => Reply::ok("<html>Not here</html>"),
            "/refusal" => Reply::ok(r#"{"error": {"type": "permission_error"}}"#),
            _ => Reply::status(401),
        });
        let ask = |path: &str| ask_anthropic(&server.url(path), "token");
        let windows = ask("/windows").expect("windows");
        let read = windows.iter().map(|window| {
            (
                &window.kind,
                window.used,
                window.status,
                window.resets_at,
                window.source,
            )
        });
        let (five, week) = (at(1_893_523_200), at(1_893_834_000));
        assert_eq!(
            read.collect::<Vec<_>>(),
            [
                (
                    &WindowKind::FiveHour,
                    Some(0.62),
                    LimitStatus::Allowed,
                    Some(five),
                    Source::Anthropic
                ),
                (
                    &WindowKind::Weekly,
                    Some(1.),
                    LimitStatus::Rejected,
                    Some(week),
                    Source::Anthropic
                ),
            ]
        );
        assert!(matches!(ask("/page"), Err(Error::Json(_))));
        assert!(matches!(ask("/refusal"), Err(Error::NoWindow)));
        assert!(matches!(ask("/signed-out"), Err(Error::Http(_))));
    }

    /// Owner, 2026-12-16: a plan with only a weekly limit shows no "5-hour: Within the
    /// limit". A status alone says nothing and is left out; an answer between turns that
    /// has no 5-hour window drops the one a chat's event named.
    #[test]
    fn a_window_the_plan_lacks_is_not_shown() {
        let mut limits = Limits::default();
        let mut five = window(WindowKind::FiveHour, None, 10, Source::Chat);
        five.resets_at = Some(at(2_000_000));
        limits.record(five.clone());
        assert!(
            limits.windows(at(20)).is_empty(),
            "a plain allowed says nothing"
        );
        let warning = Window {
            status: LimitStatus::Warning,
            ..five
        };
        limits.record(Window {
            seen_at: at(11),
            ..warning
        });
        assert_eq!(limits.windows(at(20)).len(), 1, "a warning is shown");
        let mut weekly = window(WindowKind::Weekly, Some(0.41), 30, Source::Anthropic);
        weekly.resets_at = Some(at(2_000_000));
        limits.record_answer(vec![weekly]);
        let kinds: Vec<&WindowKind> = limits.all().iter().map(|w| &w.kind).collect();
        assert_eq!(kinds, [&WindowKind::Weekly]);
        // A chat's event newer than the answer stays.
        let mut later = window(WindowKind::FiveHour, Some(0.1), 40, Source::Chat);
        later.resets_at = Some(at(2_000_000));
        limits.record(later);
        let mut again = window(WindowKind::Weekly, Some(0.42), 35, Source::Anthropic);
        again.resets_at = Some(at(2_000_000));
        limits.record_answer(vec![again]);
        assert_eq!(limits.all().len(), 2);
    }
}
