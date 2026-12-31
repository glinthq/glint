//! How much of the plan's limits is left, and how full the chat's context is: the meter and the
//! ring beside a chat's model menu, the popover with every window, and the card a limit puts in the
//! thread.
//!
//! One [`UsageState`] for the app keeps every agent's windows: each chat hands in what
//! its agent reported, and every chat of that agent shows the same numbers. The words
//! and numbers each part shows are worked out here as plain values ([`meter`],
//! [`ring`], [`popover`], [`limit_card`]), which the tests read; the chat draws them.

use std::time::{Duration, Instant, SystemTime};

use glint_agent::Agent;
use glint_agent::usage::{
    ANTHROPIC_USAGE_URL, Asker, CONTEXT_AMBER_FROM, CONTEXT_NEARLY_FULL, ContextFill, LocalTime,
    Mode, Source, Tone, Usage, Window, WindowKind,
};
use glint_kit::popover::{Popover, PopoverContent};
use glint_kit::tooltip::TooltipTrigger as _;
use glint_kit::trace::{
    TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceLine, TraceTitle,
};
use glint_l10n::{Locale, tr};
use glint_settings::settings::UsageLimits;
use glint_ui::Says as _;
use gpui_kit::{
    App, Bounds, Global, Hsla, IntoElement, ParentElement as _, Pixels, Styled as _, Task, canvas,
    div, px,
};

/// The app's windows of every agent and the mode in effect. Every chat observes it, so
/// it changes only when what the chats draw changes.
#[derive(Default)]
pub struct UsageState {
    usage: Usage,
    mode: Option<Mode>,
}

impl Global for UsageState {}

fn state(cx: &mut App) -> &mut UsageState {
    cx.default_global::<UsageState>()
}

/// When Anthropic was last asked, and the schedule that asks it. A global of its own,
/// which no chat observes: the minute's check must not redraw every chat.
#[derive(Default)]
struct AskState {
    asker: Asker,
    /// Asks Anthropic on schedule while `ask` is on.
    schedule: Option<Task<()>>,
    /// `glint.agent.codexPath` (`""`: the usual places), for asking Codex between turns.
    codex: String,
    /// Tests and scenes: a round asks no one and ends at once ([`set_offline`]).
    offline: bool,
    /// How many rounds began (tests read it).
    rounds: usize,
}

impl Global for AskState {}

fn ask_state(cx: &mut App) -> &mut AskState {
    cx.default_global::<AskState>()
}

/// `glint.agent.usageLimits` as this crate reads it.
pub fn mode_of(setting: UsageLimits) -> Mode {
    match setting {
        UsageLimits::Off => Mode::Off,
        UsageLimits::FromChats => Mode::FromChats,
        UsageLimits::Ask => Mode::Ask,
    }
}

/// Takes `glint.agent.usageLimits` (the app hands it over when it reads the settings).
/// With `ask`, Anthropic is asked at once if a window is in front, and then on schedule.
pub fn set_mode(setting: UsageLimits, cx: &mut App) {
    let mode = mode_of(setting);
    // Read first: changing the global wakes every chat.
    if cx.try_global::<UsageState>().and_then(|state| state.mode) == Some(mode) {
        return;
    }
    state(cx).mode = Some(mode);
    if mode == Mode::Ask {
        let task = cx.spawn(async move |cx| {
            loop {
                cx.update(|cx| {
                    let in_front = cx.active_window().is_some();
                    ask_if_due(in_front, false, cx);
                });
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
            }
        });
        ask_state(cx).schedule = Some(task);
    } else if cx.has_global::<AskState>() {
        ask_state(cx).schedule = None;
    }
}

/// The mode in effect (`fromChats` before the app said).
pub fn mode(cx: &App) -> Mode {
    cx.try_global::<UsageState>()
        .and_then(|state| state.mode)
        .unwrap_or(Mode::FromChats)
}

/// Forgets every number (glint-shot, between scenes).
pub fn clear(cx: &mut App) {
    if cx
        .try_global::<UsageState>()
        .is_some_and(|state| state.usage != Usage::default())
    {
        state(cx).usage = Usage::default();
    }
}

/// Every agent's windows.
pub fn usage(cx: &App) -> Usage {
    cx.try_global::<UsageState>()
        .map(|state| state.usage.clone())
        .unwrap_or_default()
}

/// Takes the windows a chat of `agent`'s profile `profile` reported (`None`: its default profile);
/// `true` when a number changed.
pub fn record_as(agent: Agent, profile: Option<&str>, windows: Vec<Window>, cx: &mut App) -> bool {
    let before = usage(cx);
    let mut after = before.clone();
    for window in windows {
        after.record_as(agent, profile, window);
    }
    // Changing the global wakes every chat: only when a number changed.
    if after == before {
        return false;
    }
    state(cx).usage = after;
    true
}

/// Somebody signed in to `agent`'s profile `profile`, maybe with another account: the numbers of
/// the account of before go.
pub fn signed_in_as(agent: Agent, profile: Option<&str>, cx: &mut App) {
    state(cx)
        .usage
        .signed_in_as(agent, profile, SystemTime::now());
}

/// Tests and scenes (the app's static setup): rounds ask no one, so no token leaves the
/// machine and no agent is started; they are only counted ([`rounds`]).
pub fn set_offline(offline: bool, cx: &mut App) {
    ask_state(cx).offline = offline;
}

/// How many rounds of asking began.
pub fn rounds(cx: &App) -> usize {
    cx.try_global::<AskState>().map_or(0, |state| state.rounds)
}

/// Takes `glint.agent.codexPath`, the Codex a round asks.
pub fn set_codex_program(program: String, cx: &mut App) {
    ask_state(cx).codex = program;
}

/// Takes a whole answer about `agent`'s profile `profile` from a round: a window the answer leaves
/// out goes, as the plan has none.
fn record_answer_as(agent: Agent, profile: Option<&str>, windows: Vec<Window>, cx: &mut App) {
    let before = usage(cx);
    let mut after = before.clone();
    after.record_answer_as(agent, profile, windows);
    if after != before {
        state(cx).usage = after;
    }
}

/// Asks every account for its windows when it is due (`ask` only; see [`Asker`]):
/// `in_front`, a Glint window has the focus; `opening`, the popover opens.
pub fn ask_if_due(in_front: bool, opening: bool, cx: &mut App) {
    let mode = mode(cx);
    if !ask_state(cx)
        .asker
        .begin(mode, Instant::now(), in_front, opening)
    {
        return;
    }
    run_round(cx);
}

/// The popover's Refresh: a round now, unless one runs or the last began less than 30 seconds ago.
pub fn refresh(cx: &mut App) {
    let mode = mode(cx);
    if ask_state(cx).asker.begin_now(mode, Instant::now()) {
        run_round(cx);
        cx.refresh_windows();
    }
}

/// Whether a round of asking runs now (Refresh spins).
pub fn asking(cx: &App) -> bool {
    cx.try_global::<AskState>()
        .is_some_and(|state| state.asker.in_flight())
}

/// One round: every Claude Code profile through Anthropic with its own sign-in, every Codex profile
/// through its own server; each answer goes to its account, and an account that gave none keeps
/// what it had.
fn run_round(cx: &mut App) {
    let state = ask_state(cx);
    state.rounds += 1;
    if state.offline {
        state.asker.finished(Instant::now(), false);
        return;
    }
    let profiles = glint_tools::agents::profiles(cx);
    let of = |agent: Agent| -> Vec<glint_agent::Profile> {
        profiles
            .iter()
            .filter(|profile| profile.agent == agent)
            .cloned()
            .collect()
    };
    let round = glint_agent::accounts::Round {
        anthropic_url: ANTHROPIC_USAGE_URL.to_string(),
        // Where Claude Code keeps its sign-in: the Keychain on a Mac, its file elsewhere.
        keychain: glint_platform::Platform::native().is_mac(),
        codex: Some(ask_state(cx).codex.clone()),
        claude_profiles: of(Agent::Claude),
        codex_profiles: of(Agent::Codex),
        codex_patience: glint_agent::accounts::CODEX_PATIENCE,
    };
    let began = SystemTime::now();
    let asked = cx
        .background_executor()
        .spawn(async move { glint_agent::accounts::ask_round(&round) });
    cx.spawn(async move |cx| {
        let answers = asked.await;
        cx.update(|cx| {
            let mut answered = false;
            for answer in answers {
                let profile = answer.profile.as_deref();
                if usage(cx).changed_hands_after(answer.agent, profile, began) {
                    continue;
                }
                match answer.windows {
                    Ok(windows) => {
                        answered = true;
                        record_answer_as(answer.agent, answer.profile.as_deref(), windows, cx);
                    }
                    // That account's numbers stay.
                    Err(why) => log::info!(
                        "usage: {} {} was not read: {why}",
                        answer.agent.product(),
                        answer.profile.as_deref().unwrap_or("(default)")
                    ),
                }
            }
            ask_state(cx).asker.finished(Instant::now(), answered);
            // Refresh stops spinning.
            cx.refresh_windows();
        });
    })
    .detach();
}

// ----- what each part shows -----

/// A window's name ("5-hour", "Weekly, Opus").
pub fn window_name(window: &Window, locale: Locale) -> String {
    match &window.kind {
        WindowKind::FiveHour => tr!(locale, "5-hour").to_string(),
        WindowKind::Weekly => tr!(locale, "Weekly").to_string(),
        WindowKind::WeeklyOpus => tr!(locale, "Weekly, Opus").to_string(),
        WindowKind::WeeklySonnet => tr!(locale, "Weekly, Sonnet").to_string(),
        WindowKind::Other(name) => name.clone(),
    }
}

/// A window's name where there is little room ("5h", "wk", "Opus").
pub fn short_name(kind: &WindowKind, locale: Locale) -> String {
    match kind {
        WindowKind::FiveHour => tr!(locale, "5h").to_string(),
        WindowKind::Weekly => tr!(locale, "wk").to_string(),
        WindowKind::WeeklyOpus => "Opus".to_string(),
        WindowKind::WeeklySonnet => "Sonnet".to_string(),
        WindowKind::Other(name) => name.clone(),
    }
}

fn weekday(day: u32, locale: Locale) -> &'static str {
    match day {
        0 => tr!(locale, "Mon"),
        1 => tr!(locale, "Tue"),
        2 => tr!(locale, "Wed"),
        3 => tr!(locale, "Thu"),
        4 => tr!(locale, "Fri"),
        5 => tr!(locale, "Sat"),
        _ => tr!(locale, "Sun"),
    }
}

/// `text` with its first letter in lower case, for a window's name inside a sentence
/// ("the weekly limit"); the rest stays as it is ("Opus").
fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// When `at` comes, on this machine's clock: "18:40" within a day, "Mon 09:00" past it.
pub fn when(at: SystemTime, now: SystemTime, locale: Locale) -> String {
    let local = LocalTime::of(at);
    let away = at.duration_since(now).unwrap_or_default();
    if away >= Duration::from_secs(24 * 3600) {
        format!("{} {}", weekday(local.weekday, locale), local.clock())
    } else {
        local.clock()
    }
}

/// How long until `at`, in a column that says what it is of: "in 2h 48m", "in 35m", "now"; the day
/// and time past 24 hours.
pub fn left(at: SystemTime, now: SystemTime, locale: Locale) -> String {
    let away = at.duration_since(now).unwrap_or_default();
    if away >= Duration::from_secs(24 * 3600) {
        return when(at, now, locale);
    }
    let minutes = away.as_secs().div_ceil(60);
    let text = match (minutes / 60, minutes % 60) {
        (0, 0) => return tr!(locale, "now").to_string(),
        (0, m) => tr!(locale, "{m}m", m = m),
        (h, 0) => tr!(locale, "{h}h", h = h),
        (h, m) => tr!(locale, "{h}h {m}m", h = h, m = m),
    };
    tr!(locale, "in {time}", time = text)
}

/// How long ago `then` was: "just now", "12 min ago", "3 h ago".
fn ago(then: SystemTime, now: SystemTime, locale: Locale) -> String {
    let minutes = now.duration_since(then).unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => tr!(locale, "just now").to_string(),
        m if m < 60 => tr!(locale, "{n} min ago", n = m),
        m => tr!(locale, "{n} h ago", n = m / 60),
    }
}

/// The meter beside the model menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    /// How full the ring is, 0–1.
    pub share: f32,
    /// Plain, amber or red.
    pub tone: Tone,
    /// "62%", or "resets 18:40" over the limit.
    pub text: String,
    /// Over the limit, the reset's time at the end of `text` ("18:40"): where the chat is
    /// narrow, the words before it give way and the time stays.
    pub time: Option<String>,
    /// "Claude Code: 62% of the 5-hour limit used, resets at 18:40".
    pub tooltip: String,
}

/// `agent`'s meter: its tightest window with a number. `None` with `off`, for an agent
/// whose plan Glint does not read, and before any number (nothing that looks like a
/// value when there is none).
pub fn meter(
    agent: Agent,
    usage: &Usage,
    mode: Mode,
    now: SystemTime,
    locale: Locale,
) -> Option<Meter> {
    meter_of(agent, None, usage, mode, now, locale)
}

/// The meter of `agent`'s profile `profile` (`None`: its default profile): each account has its own
/// limits.
pub fn meter_of(
    agent: Agent,
    profile: Option<&str>,
    usage: &Usage,
    mode: Mode,
    now: SystemTime,
    locale: Locale,
) -> Option<Meter> {
    meter_labelled(agent, profile, agent.product(), usage, mode, now, locale)
}

/// [`meter_of`], its hover naming the account `label` ("Claude Code · Work").
fn meter_labelled(
    agent: Agent,
    profile: Option<&str>,
    label: &str,
    usage: &Usage,
    mode: Mode,
    now: SystemTime,
    locale: Locale,
) -> Option<Meter> {
    if mode == Mode::Off || !Usage::tracks(agent) {
        return None;
    }
    let window = usage.of_profile(agent, profile)?.tightest(now)?;
    let name = window_name(window, locale);
    let reset = window.resets_at.map(|at| when(at, now, locale));
    let tone = window.tone();
    let share = window.used.unwrap_or(1.0).clamp(0., 1.);
    let percent = window.percent();
    let text = match (tone, &reset, percent) {
        (Tone::Red, Some(reset), _) => tr!(locale, "resets {time}", time = reset),
        (_, _, Some(percent)) => format!("{percent}%"),
        (_, _, None) => tr!(locale, "Limit reached").to_string(),
    };
    let product = label;
    let tooltip = match (percent.filter(|_| !window.over()), &reset) {
        (Some(percent), Some(reset)) => tr!(
            locale,
            "{agent}: {percent}% of the {window} limit used, resets at {time}",
            agent = product,
            percent = percent,
            window = lower_first(&name),
            time = reset
        ),
        (Some(percent), None) => tr!(
            locale,
            "{agent}: {percent}% of the {window} limit used",
            agent = product,
            percent = percent,
            window = lower_first(&name)
        ),
        (None, Some(reset)) => tr!(
            locale,
            "{agent}: the {window} limit is used up, resets at {time}",
            agent = product,
            window = lower_first(&name),
            time = reset
        ),
        (None, None) => tr!(
            locale,
            "{agent}: the {window} limit is used up",
            agent = product,
            window = lower_first(&name)
        ),
    };
    let time = reset.filter(|reset| tone == Tone::Red && text.ends_with(reset.as_str()));
    Some(Meter {
        share,
        tone,
        text,
        time,
        tooltip,
    })
}

/// Where an account stands wherever several are listed: Claude Code's before Codex's, and of an
/// agent the default one, then its `profiles` in their order, then those the settings no longer
/// have, by their ids. An account never moves when its numbers change.
pub fn place(
    agent: Agent,
    profile: Option<&str>,
    profiles: &[glint_agent::Profile],
) -> (bool, usize, String) {
    let (at, id) = match profile {
        None => (0, String::new()),
        Some(id) => match profiles.iter().position(|profile| profile.id == id) {
            Some(at) => (at + 1, String::new()),
            None => (usize::MAX, id.to_owned()),
        },
    };
    (agent != Agent::Claude, at, id)
}

/// An added account's name beside its agent's mark, which says the agent already: "Claude · work"
/// is "work".
fn beside_mark(agent: Agent, name: &str) -> &str {
    [agent.product(), agent.label()]
        .into_iter()
        .find_map(|own| name.strip_prefix(own)?.strip_prefix(" · "))
        .filter(|rest| !rest.trim().is_empty())
        .unwrap_or(name)
}

/// One account's item in the status bar.
#[derive(Clone, Debug, PartialEq)]
pub struct BarItem {
    /// Claude Code or Codex.
    pub agent: Agent,
    /// Its profile's id (`None`: the agent's default profile).
    pub profile: Option<String>,
    /// An added profile's name, without its agent's ("work"). A mark alone means the agent's
    /// default account.
    pub name: Option<String>,
    /// The tightest window in as few words as say it: "38%"; near the limit which one it is,
    /// "84% wk"; used up, until when, "until 18:40".
    pub text: String,
    /// The same window as the chat's meter reads it: its tone, and the hover that says it all.
    pub meter: Meter,
}

/// What an item says of `window`, its account's tightest.
fn bar_text(window: &Window, now: SystemTime, locale: Locale) -> String {
    match (window.tone(), window.percent(), window.resets_at) {
        (Tone::Red, _, Some(at)) => tr!(locale, "until {time}", time = when(at, now, locale)),
        (Tone::Red, _, None) | (_, None, _) => tr!(locale, "Limit reached").to_string(),
        (Tone::Amber, Some(percent), _) => {
            format!("{percent}% {}", short_name(&window.kind, locale))
        }
        (Tone::Normal, Some(percent), _) => format!("{percent}%"),
    }
}

/// The status bar's items: one per account with a number, in the order of [`place`]. None with
/// `off`. `default_names`: the names given to agents' default profiles, for their hovers.
pub fn bar_items(
    usage: &Usage,
    profiles: &[glint_agent::Profile],
    default_names: &[(Agent, String)],
    mode: Mode,
    now: SystemTime,
    locale: Locale,
) -> Vec<BarItem> {
    let mut items = Vec::new();
    for agent in [Agent::Claude, Agent::Codex] {
        let default = default_names
            .iter()
            .find(|(of, _)| *of == agent)
            .map_or(agent.product(), |(_, name)| name);
        let added = profiles
            .iter()
            .filter(|profile| profile.agent == agent)
            .map(|profile| (Some(profile.id.as_str()), profile.name.as_str()));
        for (profile, name) in std::iter::once((None, default)).chain(added) {
            let label = match profile {
                Some(_) => format!("{} · {}", agent.product(), beside_mark(agent, name)),
                None => name.to_string(),
            };
            let meter = meter_labelled(agent, profile, &label, usage, mode, now, locale);
            let window = usage
                .of_profile(agent, profile)
                .and_then(|limits| limits.tightest(now));
            let (Some(meter), Some(window)) = (meter, window) else {
                continue;
            };
            items.push(BarItem {
                agent,
                profile: profile.map(str::to_string),
                name: profile.map(|_| beside_mark(agent, name).to_string()),
                text: bar_text(window, now, locale),
                meter,
            });
        }
    }
    items
}

/// The ring of how full the chat's context is.
#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    /// 0–1.
    pub share: f32,
    /// Amber from 80%.
    pub amber: bool,
    /// "48k of 200k tokens in this chat's context".
    pub tooltip: String,
}

/// The chat's ring: `None` with `off`, before any number, and when the agent has not
/// named its window's size (a share it cannot know is not drawn).
pub fn ring(fill: Option<ContextFill>, mode: Mode, locale: Locale) -> Option<Ring> {
    if mode == Mode::Off {
        return None;
    }
    let fill = fill?;
    let share = fill.share()?;
    let window = fill.window?;
    let amber = share >= CONTEXT_AMBER_FROM;
    let mut tooltip = tr!(
        locale,
        "{used} of {size} tokens in this chat's context",
        used = glint_agent::thread::short_tokens(fill.tokens),
        size = glint_agent::thread::short_tokens(window)
    );
    if amber {
        tooltip.push_str(". ");
        tooltip.push_str(tr!(locale, "The agent will compact soon"));
    }
    Some(Ring {
        share: share.clamp(0., 1.),
        amber,
        tooltip,
    })
}

/// Whether the chat offers to compact: its context is 90% full or more.
pub fn nearly_full(fill: Option<ContextFill>, mode: Mode) -> bool {
    mode != Mode::Off
        && fill
            .and_then(|fill| fill.share())
            .is_some_and(|share| share >= CONTEXT_NEARLY_FULL)
}

/// One limit's row, in the popover and in Agent Profiles.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowRow {
    /// Which of the plan's windows.
    pub kind: WindowKind,
    /// "5-hour", "Weekly".
    pub name: String,
    /// 0–1 for the bar; `None`: the service said no share, and there is no bar.
    pub share: Option<f32>,
    /// "62%", or the status alone ("Near the limit", "Limit reached").
    pub used: String,
    /// Plain, amber or red.
    pub tone: Tone,
    /// "in 2h 48m", "Mon 09:00".
    pub reset: Option<String>,
}

/// One account in the popover.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentRows {
    /// Claude Code or Codex.
    pub agent: Agent,
    /// Its profile's id (`None`: its default profile).
    pub profile: Option<String>,
    /// Its windows: the 5-hour one, the weekly one, a model's weekly one, then any other.
    pub windows: Vec<WindowRow>,
    /// "From the last turn, 12 min ago" or "From Anthropic, 3 min ago".
    pub source: String,
    /// How old its newest number is: "3 min ago".
    pub age: String,
    /// When its newest number was seen.
    pub seen: Option<SystemTime>,
}

impl AgentRows {
    /// Its age, where its numbers are a minute or more older than `newest`, the newest shown: the
    /// popover's foot says only that one.
    pub fn own_age(&self, newest: SystemTime) -> Option<&str> {
        let older = newest.duration_since(self.seen?).unwrap_or_default();
        (older >= Duration::from_secs(60)).then_some(&*self.age)
    }
}

/// The popover's rows: each account with numbers in the order of [`place`], and its windows in
/// theirs, so that a row stays where it was when a number changes. Empty with `off`.
pub fn popover(
    usage: &Usage,
    profiles: &[glint_agent::Profile],
    mode: Mode,
    now: SystemTime,
    locale: Locale,
) -> Vec<AgentRows> {
    if mode == Mode::Off {
        return Vec::new();
    }
    let mut accounts = usage.accounts(now);
    accounts.sort_by_key(|(agent, profile, _)| place(*agent, *profile, profiles));
    accounts
        .into_iter()
        .map(|(agent, profile, limits)| {
            let mut windows = limits.windows(now);
            windows.sort_by_key(|window| &window.kind);
            let newest = limits.freshest();
            let age = newest.map_or_else(String::new, |(_, at)| ago(at, now, locale));
            AgentRows {
                agent,
                profile: profile.map(str::to_string),
                windows: windows
                    .into_iter()
                    .map(|window| WindowRow {
                        kind: window.kind.clone(),
                        name: window_name(window, locale),
                        share: window.used.map(|used| used.clamp(0., 1.)),
                        used: match window.percent() {
                            Some(percent) => format!("{percent}%"),
                            None if window.over() => tr!(locale, "Limit reached").to_string(),
                            None if window.tone() == Tone::Amber => {
                                tr!(locale, "Near the limit").to_string()
                            }
                            None => tr!(locale, "Within the limit").to_string(),
                        },
                        tone: window.tone(),
                        reset: window.resets_at.map(|at| left(at, now, locale)),
                    })
                    .collect(),
                source: match newest {
                    Some((Source::Anthropic, _)) => {
                        tr!(locale, "From Anthropic, {ago}", ago = age)
                    }
                    Some((Source::Codex, _)) => tr!(locale, "From Codex, {ago}", ago = age),
                    Some((Source::Chat, _)) => tr!(locale, "From the last turn, {ago}", ago = age),
                    None => String::new(),
                },
                age,
                seen: newest.map(|(_, at)| at),
            }
        })
        .collect()
}

/// The card a limit puts in the thread in place of the agent's error.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitCard {
    /// "Claude Code's 5-hour limit is used up. It resets at 18:40."
    pub text: String,
    /// When Retry sends the message; `None` when the agent did not say.
    pub resets_at: Option<SystemTime>,
    /// "Retry at 18:40" ("Retry at 18:40 on Claude · work" when every profile is spent).
    pub retry: Option<String>,
    /// The profile Retry goes on, when every one is spent and another frees up first.
    pub retry_on: Option<glint_agent::switch::Account>,
    /// "Continue on Claude · work", with `glint.agent.switchOnLimit` = `ask`.
    pub continue_on: Option<String>,
}

/// The card for a turn the limit stopped: `window` is the one that ran out, when the
/// agent named it.
pub fn limit_card(
    agent: Agent,
    window: Option<&Window>,
    now: SystemTime,
    locale: Locale,
) -> LimitCard {
    let product = agent.product();
    let reset = window.and_then(|window| window.resets_at);
    let reset_text = reset.map(|at| when(at, now, locale));
    let text = match (window, &reset_text) {
        (Some(window), Some(time)) => tr!(
            locale,
            "{agent}'s {window} limit is used up. It resets at {time}.",
            agent = product,
            window = lower_first(&window_name(window, locale)),
            time = time
        ),
        (Some(window), None) => tr!(
            locale,
            "{agent}'s {window} limit is used up.",
            agent = product,
            window = lower_first(&window_name(window, locale))
        ),
        (None, _) => tr!(locale, "{agent}'s plan limit is used up.", agent = product),
    };
    LimitCard {
        text,
        resets_at: reset,
        retry: reset_text.map(|time| tr!(locale, "Retry at {time}", time = time)),
        retry_on: None,
        continue_on: None,
    }
}

/// The color of a tone, from the theme.
pub fn tone_color(tone: Tone, t: &glint_theme::Theme) -> Hsla {
    match tone {
        Tone::Normal => t.text.muted,
        Tone::Amber => t.status.warning,
        Tone::Red => t.status.error,
    }
}

/// A ring `share` full in `color`, 12px across.
pub fn ring_element(
    id: impl Into<gpui_kit::ElementId>,
    share: f32,
    color: Hsla,
) -> impl IntoElement {
    glint_ui::ProgressRing::new(id, share, color, px(12.))
}

/// The room between the columns of a limit's row.
const COLUMN_GAP: Pixels = px(10.);

/// How wide the last column of a limit's row is: the longest time that is left, "in 23h 59m".
fn reset_width(locale: Locale) -> Pixels {
    match locale {
        Locale::Ru => px(118.),
        _ => px(84.),
    }
}

/// The color of a limit's bar and of its number near the limit.
pub fn limit_color(tone: Tone, t: &glint_theme::Theme) -> Hsla {
    match tone {
        Tone::Normal => t.accent.primary,
        tone => tone_color(tone, t),
    }
}

/// A limit's bar: `share` of it, up to 1. The kit's own track is the fill of a selected row and of the
/// details in Agent Profiles, where it would not be seen, so this one has a color of its own.
pub fn limit_bar(
    id: impl Into<SharedString>,
    row: &WindowRow,
    share: f32,
    t: &glint_theme::Theme,
) -> impl IntoElement {
    glint_kit::progress::Progress::new(id.into())
        .accessibility_label(row.name.clone())
        .value(share * 100.)
        .color(limit_color(row.tone, t))
        .track(t.text.faint.opacity(0.35))
}

/// A limit on one line, the same in the popover and in Agent Profiles: its name, the kit's bar, the
/// percent used and when it starts over. The service's words stand in place of a bar and a percent
/// that it did not give.
pub fn limit_row(
    id: impl Into<SharedString>,
    row: &WindowRow,
    locale: Locale,
    t: &glint_theme::Theme,
) -> impl IntoElement {
    let color = limit_color(row.tone, t);
    let used = div()
        .flex()
        .flex_none()
        .justify_end()
        .whitespace_nowrap()
        .text_color(if row.tone == Tone::Normal {
            t.text.primary
        } else {
            color
        })
        .child(row.used.clone());
    let line = div()
        .flex()
        .items_center()
        .gap(COLUMN_GAP)
        .text_size(t.font.ui_size_sm)
        .child(
            div()
                .w(px(100.))
                .flex_none()
                .truncate()
                .text_color(t.text.muted)
                .child(row.name.clone()),
        );
    let line = match row.share {
        Some(share) => line
            .child(div().flex_1().min_w_0().child(limit_bar(id, row, share, t)))
            .child(used.w(px(36.))),
        None => line.child(used.flex_1()),
    };
    line.child(
        div()
            .w(reset_width(locale))
            .flex()
            .flex_none()
            .justify_end()
            .whitespace_nowrap()
            .text_color(if row.tone == Tone::Red {
                color
            } else {
                t.text.faint
            })
            .children(row.reset.clone()),
    )
}

/// What the last two columns of [`limit_row`] are, over the first of them.
pub fn limit_heads(locale: Locale, t: &glint_theme::Theme) -> impl IntoElement {
    let head = |text: &'static str| {
        div()
            .flex()
            .flex_none()
            .justify_end()
            .whitespace_nowrap()
            .child(text)
    };
    div()
        .flex()
        .flex_none()
        .gap(COLUMN_GAP)
        .text_size(t.font.ui_size_xs)
        .text_color(t.text.faint)
        .child(head(tr!(locale, "used", in "limits")))
        .child(head(tr!(locale, "resets", in "limits")).w(reset_width(locale)))
}

/// Below this window width a click on a status bar's item opens every account's limits: the items are
/// squeezed there.
pub const BAR_ITEMS_NARROW_BELOW: f32 = 640.;

/// What the status bar's usage popover shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Every account: `glint.agent.showUsage`, a chat's meter, or a click on an item in a
    /// narrow window, where the items are squeezed.
    All,
    /// One account, under its own item: its agent and profile (`None`: the agent's
    /// default profile).
    Account(Agent, Option<String>),
}

impl Shown {
    /// Whether the popover keeps `rows`' block.
    pub fn keeps(&self, rows: &AgentRows) -> bool {
        match self {
            Shown::All => true,
            Shown::Account(agent, profile) => rows.agent == *agent && rows.profile == *profile,
        }
    }
}

/// The status bar's usage items with the popover they open: one button per account, the agent's
/// mark, an added profile's name, and one number. A click on an item shows that account alone, under the item; in a
/// `narrow` window it shows every account. `open` and `on_open_change` are the host's (`None`:
/// closed); `on_profiles` is Agent Profiles….
pub fn status_bar_usage(
    items: &[BarItem],
    narrow: bool,
    open: Option<&Shown>,
    on_open_change: impl Fn(Option<Shown>, &mut gpui_kit::Window, &mut App) + 'static,
    on_profiles: OpenProfiles,
    cx: &App,
) -> AnyElement {
    let t = glint_theme::theme(cx).clone();
    let on_open_change = Rc::new(on_open_change);
    // The kit's popover opens from one button; here it hangs from an anchor of no size,
    // at the row's left end for every account and before each item for that account
    // alone, so the popover stands over what was clicked.
    let popover = |id: SharedString, shown: Shown| {
        let on_open_change = on_open_change.clone();
        let on_profiles = on_profiles.clone();
        let is_open = open == Some(&shown);
        Popover::new(id.clone())
            .anchor(gpui_kit::Anchor::BottomLeft)
            .open(is_open)
            .on_open_change(move |open, window, cx| {
                // Closing one popover never closes another that has just opened.
                if !*open {
                    on_open_change(None, window, cx);
                }
            })
            .trigger(
                Button::new(SharedString::from(format!("{id}-anchor")))
                    .ghost()
                    .xsmall()
                    .w(px(0.))
                    .p_0(),
            )
            .content(move |_, _, cx| {
                let usage = usage(cx);
                popover_content(None, &usage, false, shown.clone(), on_profiles.clone(), cx)
            })
    };
    let mut row = div()
        .debug_selector(|| "status-usage".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .child(popover("status-usage-popover".into(), Shown::All));
    for item in items {
        let mark = match item.agent {
            Agent::Codex => glint_ui::AgentMark::OpenAi,
            _ => glint_ui::AgentMark::Claude,
        };
        let key = format!(
            "{}-{}",
            item.agent.product(),
            item.profile.as_deref().unwrap_or("default")
        );
        let selector = format!("status-usage-{}", key.replace(' ', "-").to_lowercase());
        let shown = if narrow {
            Shown::All
        } else {
            Shown::Account(item.agent, item.profile.clone())
        };
        let anchor = (!narrow).then(|| {
            popover(
                SharedString::from(format!("status-usage-popover-{key}")),
                shown.clone(),
            )
        });
        let button = Button::new(SharedString::from(format!("status-usage-{key}")))
            .ghost()
            .xsmall()
            .says(item.meter.tooltip.clone())
            .on_click({
                let on_open_change = on_open_change.clone();
                move |_, window, cx| on_open_change(Some(shown.clone()), window, cx)
            })
            .child(
                div()
                    .debug_selector(move || selector)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .size(px(12.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(mark.render(px(12.), t.appearance)),
                    )
                    .text_size(t.font.ui_size_sm)
                    // A long name is cut, not the breadcrumbs beside it; the hover has it whole.
                    .children(item.name.clone().map(|name| {
                        div()
                            .max_w(px(120.))
                            .truncate()
                            .text_color(t.text.secondary)
                            .child(name)
                    }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_color(tone_color(item.meter.tone, &t))
                            .child(item.text.clone()),
                    ),
            );
        row = row.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .children(anchor)
                .child(button),
        );
    }
    row.into_any_element()
}

/// A compaction's notice in the person's language: why it happened and how much the context held.
pub fn compaction_text(compaction: &glint_agent::protocol::Compaction, locale: Locale) -> String {
    match (compaction.trigger.as_deref(), compaction.pre_tokens) {
        (Some("manual"), _) => tr!(locale, "Compacted on request").to_string(),
        (Some("auto"), Some(tokens)) => tr!(
            locale,
            "Context compacted ({tokens} tokens → summary)",
            tokens = glint_agent::thread::short_tokens(tokens)
        ),
        (Some("auto"), None) => tr!(locale, "Context compacted").to_string(),
        _ => tr!(locale, "Conversation compacted").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_agent::usage::{LimitStatus, WindowKind};
    use std::time::UNIX_EPOCH;

    fn window(kind: WindowKind, used: Option<f32>, status: LimitStatus) -> Window {
        Window {
            kind,
            status,
            used,
            resets_at: Some(UNIX_EPOCH + Duration::from_secs(10_000)),
            seen_at: UNIX_EPOCH,
            source: Source::Chat,
        }
    }

    #[test]
    fn what_is_left_in_hours_and_minutes() {
        let now = UNIX_EPOCH;
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(s);
        for (seconds, said) in [
            (2 * 3600 + 48 * 60, "in 2h 48m"),
            (35 * 60, "in 35m"),
            (3600, "in 1h"),
            (10, "in 1m"),
            (0, "now"),
        ] {
            assert_eq!(left(at(seconds), now, Locale::En), said);
        }
        let days = at(3 * 86400);
        assert_eq!(left(days, now, Locale::En), when(days, now, Locale::En));
        assert_eq!(left(at(35 * 60), now, Locale::Ru), "через 35 мин");
    }

    /// An item is a number alone until its limit is near; then it says which limit, and used up,
    /// until when.
    #[test]
    fn the_bars_words() {
        let now = UNIX_EPOCH;
        let reset = LocalTime::of(UNIX_EPOCH + Duration::from_secs(10_000)).clock();
        let until = format!("until {reset}");
        let (allowed, warning, rejected) = (
            LimitStatus::Allowed,
            LimitStatus::Warning,
            LimitStatus::Rejected,
        );
        let other = || WindowKind::Other("30 days".into());
        #[rustfmt::skip]
        let said = [
            (WindowKind::FiveHour, Some(0.79), allowed, "79%"),
            (WindowKind::FiveHour, Some(0.8), allowed, "80% 5h"),
            (WindowKind::Weekly, Some(0.84), allowed, "84% wk"),
            (WindowKind::Weekly, Some(0.6), warning, "60% wk"),
            (WindowKind::WeeklyOpus, Some(0.9), allowed, "90% Opus"),
            (WindowKind::WeeklySonnet, Some(0.9), allowed, "90% Sonnet"),
            (other(), Some(0.9), allowed, "90% 30 days"),
            (WindowKind::Weekly, Some(1.), allowed, &until),
            (WindowKind::Weekly, None, rejected, &until),
        ];
        for (kind, used, status, text) in said {
            let window = window(kind, used, status);
            assert_eq!(bar_text(&window, now, Locale::En), text, "{window:?}");
        }
        let mut no_time = window(WindowKind::Weekly, None, rejected);
        no_time.resets_at = None;
        assert_eq!(bar_text(&no_time, now, Locale::En), "Limit reached");

        for (agent, name, beside) in [
            (Agent::Claude, "Claude · work", "work"),
            (Agent::Claude, "Claude Code · work", "work"),
            (Agent::Claude, "Work", "Work"),
            (Agent::Claude, "Claudette", "Claudette"),
            (Agent::Claude, "Claude · ", "Claude · "),
            (Agent::Codex, "Codex · team", "team"),
            (Agent::Codex, "Claude · team", "Claude · team"),
        ] {
            assert_eq!(beside_mark(agent, name), beside);
        }
    }

    fn profile(id: &str, agent: Agent) -> glint_agent::Profile {
        glint_agent::Profile {
            id: id.into(),
            name: id.into(),
            agent,
            folder: id.into(),
            model: None,
        }
    }

    /// Accounts and their limits stand in one order, whichever is used the most, and the bar's
    /// items in the same.
    #[test]
    fn limits_keep_one_order() {
        let profiles = [
            profile("team", Agent::Codex),
            profile("work", Agent::Claude),
            profile("home", Agent::Claude),
        ];
        let now = UNIX_EPOCH;
        let kinds = [
            WindowKind::FiveHour,
            WindowKind::Weekly,
            WindowKind::WeeklyOpus,
        ];
        let accounts = [
            (Agent::Claude, None),
            (Agent::Claude, Some("work")),
            (Agent::Claude, Some("home")),
            (Agent::Codex, None),
            (Agent::Codex, Some("team")),
        ];
        // The first account the fullest, then the last; the same of an account's limits.
        for last_first in [false, true] {
            let mut usage = Usage::default();
            for (n, (agent, profile)) in (1_u8..).zip(accounts) {
                for (m, kind) in (1_u8..).zip(kinds.clone()) {
                    let rank = f32::from(n * 4 + m) / 40.;
                    let used = if last_first { rank } else { 1. - rank };
                    let window = window(kind, Some(used), LimitStatus::Allowed);
                    usage.record_as(agent, profile, window);
                }
            }
            let rows = popover(&usage, &profiles, Mode::Ask, now, Locale::En);
            let listed = rows
                .iter()
                .map(|rows| (rows.agent, rows.profile.as_deref()));
            assert_eq!(listed.collect::<Vec<_>>(), accounts);
            for rows in &rows {
                let listed = rows.windows.iter().map(|row| row.kind.clone());
                assert_eq!(listed.collect::<Vec<_>>(), kinds);
            }
            let items = bar_items(&usage, &profiles, &[], Mode::Ask, now, Locale::En);
            let items = items
                .iter()
                .map(|item| (item.agent, item.profile.as_deref()));
            assert_eq!(items.collect::<Vec<_>>(), accounts);
        }
        // Accounts the settings no longer have are after the others of their agent, and keep their
        // order too.
        for shares in [[0.2, 0.6], [0.6, 0.2]] {
            let mut usage = Usage::default();
            for (agent, profile, share) in [
                (Agent::Codex, None, 0.5),
                (Agent::Claude, Some("gone"), shares[0]),
                (Agent::Claude, Some("left"), shares[1]),
                (Agent::Claude, Some("home"), 0.5),
            ] {
                let window = window(WindowKind::Weekly, Some(share), LimitStatus::Allowed);
                usage.record_as(agent, profile, window);
            }
            let rows = popover(&usage, &profiles, Mode::Ask, now, Locale::En);
            let listed: Vec<_> = rows.iter().map(|rows| rows.profile.as_deref()).collect();
            assert_eq!(listed, [Some("home"), Some("gone"), Some("left"), None]);
        }
        // A limit without a share has the service's words, and no bar.
        let mut usage = Usage::default();
        let near = window(WindowKind::Weekly, None, LimitStatus::Warning);
        usage.record_as(Agent::Claude, None, near);
        let row = &popover(&usage, &[], Mode::Ask, now, Locale::En)[0].windows[0];
        assert_eq!((row.share, &*row.used), (None, "Near the limit"));
    }

    /// Numbers a minute older than the newest shown say their own age.
    #[test]
    fn an_older_account_says_its_age() {
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(s);
        let mut usage = Usage::default();
        for (profile, seen) in [(None, 7_200), (Some("a"), 7_141), (Some("b"), 3_600)] {
            let mut window = window(WindowKind::Weekly, Some(0.5), LimitStatus::Allowed);
            (window.seen_at, window.source) = (at(seen), Source::Anthropic);
            usage.record_as(Agent::Claude, profile, window);
        }
        let profiles = [profile("a", Agent::Claude), profile("b", Agent::Claude)];
        let rows = popover(&usage, &profiles, Mode::Ask, at(7_380), Locale::En);
        let ages: Vec<_> = rows.iter().map(|rows| rows.own_age(at(7_200))).collect();
        assert_eq!(ages, [None, None, Some("1 h ago")]);
        assert_eq!(rows[0].age, "3 min ago");
        assert_eq!(rows[0].source, "From Anthropic, 3 min ago");
    }

    #[test]
    fn the_meter_and_its_words() {
        let mut usage = Usage::default();
        let now = UNIX_EPOCH + Duration::from_secs(5);
        assert_eq!(
            meter(Agent::Claude, &usage, Mode::FromChats, now, Locale::En),
            None
        );
        usage.record_as(
            Agent::Claude,
            None,
            window(WindowKind::FiveHour, Some(0.62), LimitStatus::Allowed),
        );
        let m = meter(Agent::Claude, &usage, Mode::FromChats, now, Locale::En).unwrap();
        assert_eq!(m.text, "62%");
        assert_eq!(m.tone, Tone::Normal);
        let reset = LocalTime::of(UNIX_EPOCH + Duration::from_secs(10_000)).clock();
        assert_eq!(
            m.tooltip,
            format!("Claude Code: 62% of the 5-hour limit used, resets at {reset}")
        );
        assert_eq!(
            meter(Agent::Claude, &usage, Mode::Off, now, Locale::En),
            None
        );
        assert_eq!(
            meter(Agent::Cursor, &usage, Mode::FromChats, now, Locale::En),
            None
        );
    }
}

// ----- the chat's side -----

use glint_kit::button::Button;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, SharedString, WeakEntity,
    prelude::FluentBuilder as _,
};

use std::rc::Rc;

use super::{AgentEvent, AgentView, EntryId, EntryKind};

/// A message waiting for the limit's reset: Retry sends it then; Stop or a new message cancels it.
pub(super) struct Retry {
    pub at: SystemTime,
    _timer: Task<()>,
}

/// What the chat keeps of its usage parts.
#[derive(Default)]
pub(super) struct ChatUsage {
    /// The popover is open.
    pub open: bool,
    /// Its foot explains `ask` and waits for OK.
    pub confirming: bool,
    pub retry: Option<Retry>,
    /// The person put away the "nearly full" line.
    pub nearly_full_dismissed: bool,
    /// Compaction notices opened to their summary.
    pub open_summaries: Vec<EntryId>,
    /// The redraw at the next reset ([`AgentView::wake_at_reset`]).
    pub wake: Option<(SystemTime, Task<()>)>,
    /// Whether the meter's words fit on the menus' line, as drawn last.
    pub fit: std::rc::Rc<std::cell::Cell<Fit>>,
}

/// The meter's room on the menus' line, measured as drawn: with too little, a red
/// meter shows only the reset's time.
#[derive(Clone, Copy, Default)]
pub(super) struct Fit {
    /// Only the time is shown.
    pub compact: bool,
    /// Where the piece of the model menu and the usage parts starts, and where its room
    /// ends.
    pub left: Pixels,
    pub right: Pixels,
    /// How wide the parts were with the full words.
    pub full: Pixels,
    /// How wide they are at their shortest.
    pub short: Pixels,
}

impl AgentView {
    /// Hands the windows this chat's agent reported to the app's one model.
    pub(super) fn share_usage(&mut self, cx: &mut Context<Self>) {
        // Another machine's agent is signed in there, maybe with another account.
        if self.session.remote().is_some() {
            return;
        }
        let agent = self.session.agent();
        let windows = self.session.thread().limits().all().to_vec();
        if !windows.is_empty() {
            // The account's own limits.
            let profile = self.session.profile().map(|profile| profile.id.clone());
            record_as(agent, profile.as_deref(), windows, cx);
        }
    }

    /// What this chat goes by: the limits of this machine's accounts, or, on another machine,
    /// what its own agent said of the account there.
    pub(super) fn known_usage(&self, cx: &App) -> Usage {
        if self.session.remote().is_none() {
            return usage(cx);
        }
        let profile = self.session.profile().map(|profile| profile.id.as_str());
        let mut there = Usage::default();
        for window in self.session.thread().limits().all() {
            there.record_as(self.session.agent(), profile, window.clone());
        }
        there
    }

    /// Somebody signed in from this chat, maybe with another account.
    pub(super) fn usage_signed_in(&mut self, cx: &mut Context<Self>) {
        self.left_no_more(cx);
        if self.session.remote().is_some() {
            self.session.forget_limits();
            return;
        }
        let profile = self.session.profile().map(|profile| profile.id.clone());
        signed_in_as(self.session.agent(), profile.as_deref(), cx);
    }

    /// The meter beside the model menu, as it reads now.
    pub fn usage_meter(&self, cx: &App) -> Option<Meter> {
        meter_of(
            self.session.agent(),
            self.session.profile().map(|profile| profile.id.as_str()),
            &self.known_usage(cx),
            mode(cx),
            SystemTime::now(),
            glint_ui::locale(cx),
        )
    }

    /// The ring of how full the chat's context is.
    pub fn context_ring(&self, cx: &App) -> Option<Ring> {
        ring(
            self.session.thread().context(),
            mode(cx),
            glint_ui::locale(cx),
        )
    }

    /// The popover's rows, as it would list them now.
    pub fn usage_rows(&self, cx: &App) -> Vec<AgentRows> {
        popover(
            &self.known_usage(cx),
            &glint_tools::agents::profiles(cx),
            mode(cx),
            SystemTime::now(),
            glint_ui::locale(cx),
        )
    }

    /// `glint.agent.showUsage`, a click on the meter: opens the popover, and with `ask`
    /// asks Anthropic when its last answer is old.
    pub fn show_usage(&mut self, cx: &mut Context<Self>) {
        // A terminal chat has no usage of Glint's to show.
        if !self.offers(super::terminal_chat::Feature::Usage) {
            return;
        }
        self.set_usage_open(true, cx);
    }

    fn set_usage_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if open && !self.usage.open {
            ask_if_due(cx.active_window().is_some(), true, cx);
        }
        self.usage.open = open;
        if !open {
            self.usage.confirming = false;
        }
        cx.notify();
    }

    /// The popover's "Show numbers between turns too…": its sentence, then OK.
    pub fn ask_between_turns(&mut self, cx: &mut Context<Self>) {
        self.usage.confirming = true;
        cx.notify();
    }

    /// OK under that sentence: the app writes `glint.agent.usageLimits` = `ask` and, once
    /// it is written, turns the mode on ([`set_mode`]).
    pub fn confirm_ask_between_turns(&mut self, cx: &mut Context<Self>) {
        self.usage.confirming = false;
        cx.emit(AgentEvent::UsageLimitsAsk);
        cx.notify();
    }

    /// The card a limit put at `entry` (a turn's end or its error notice), unless the
    /// setting is `off`.
    pub fn limit_card_at(&self, entry: EntryId, cx: &App) -> Option<LimitCard> {
        if mode(cx) == Mode::Off {
            return None;
        }
        let stop = self.session.thread().limit_stop_at(entry)?;
        // The chat went on with another profile: its line says so.
        if self.limit_moved_on(entry) {
            return None;
        }
        let mut card = limit_card(
            self.session.agent(),
            stop.window.as_ref(),
            SystemTime::now(),
            glint_ui::locale(cx),
        );
        self.add_switch_to_card(&mut card, cx);
        Some(card)
    }

    /// When a message waits for the limit's reset.
    pub fn retry_waiting(&self) -> Option<SystemTime> {
        self.usage.retry.as_ref().map(|retry| retry.at)
    }

    /// Retry at the card of the turn ending at `turn_end`: the turn's message goes again
    /// at the reset.
    pub fn retry_at_reset(&mut self, turn_end: EntryId, cx: &mut Context<Self>) {
        let Some(card) = self.limit_card_at(turn_end, cx) else {
            return;
        };
        let Some(at) = card.resets_at else {
            return;
        };
        let thread = self.session.thread();
        let Some(end) = thread.entries().iter().position(|e| e.id == turn_end) else {
            return;
        };
        let Some((text, attachments)) =
            thread.entries()[..end]
                .iter()
                .rev()
                .find_map(|entry| match &entry.kind {
                    EntryKind::User { text, attachments } => {
                        Some((text.clone(), attachments.clone()))
                    }
                    _ => None,
                })
        else {
            return;
        };
        let retry_on = card.retry_on;
        self.wait_for_reset(at, cx, move |this, cx| {
            // Every profile was spent: Retry goes on the one that freed up first.
            if let Some(account) = retry_on {
                this.retry_on(turn_end, account, text, attachments, cx);
                return;
            }
            // The message goes with its own files; what the person attached to a new draft
            // meanwhile stays in the field.
            let text = this.told_again(&text, cx);
            let draft = std::mem::replace(&mut this.attachments, attachments);
            this.send(&text, cx);
            // Files are left only when the message went back to the field.
            let left = std::mem::take(&mut this.attachments);
            this.attachments = draft;
            this.attachments.extend(left);
        });
    }

    /// Runs `go_on` a moment past the reset at `at`, unless a message or Stop comes first
    /// ([`Self::retry_waiting`] says that it waits).
    pub(super) fn wait_for_reset(
        &mut self,
        at: SystemTime,
        cx: &mut Context<Self>,
        go_on: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let delay = at
            .duration_since(SystemTime::now())
            .unwrap_or_default()
            // A moment past the reset, so the plan has turned over.
            + Duration::from_secs(5);
        let timer = cx.background_executor().timer(delay);
        let task = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                if this.usage.retry.take().is_some() {
                    go_on(this, cx);
                }
            })
            .ok();
        });
        self.usage.retry = Some(Retry { at, _timer: task });
        cx.notify();
    }

    /// Stop, or a new message: a message waiting for the reset no longer goes.
    pub(super) fn cancel_retry(&mut self) {
        self.usage.retry = None;
    }

    /// Whether the "nearly full" line shows above the field.
    fn shows_nearly_full(&self, cx: &App) -> bool {
        !self.usage.nearly_full_dismissed && nearly_full(self.session.thread().context(), mode(cx))
    }

    /// The line's Compact: sends `/compact`.
    fn compact(&mut self, cx: &mut Context<Self>) {
        self.usage.nearly_full_dismissed = true;
        self.send("/compact", cx);
    }

    /// Puts the line away for this chat.
    fn dismiss_nearly_full(&mut self, cx: &mut Context<Self>) {
        self.usage.nearly_full_dismissed = true;
        cx.notify();
    }

    /// Opens or closes a compaction notice's summary.
    pub fn toggle_summary(&mut self, notice: EntryId, cx: &mut Context<Self>) {
        match self
            .usage
            .open_summaries
            .iter()
            .position(|id| *id == notice)
        {
            Some(at) => {
                self.usage.open_summaries.remove(at);
            }
            None => self.usage.open_summaries.push(notice),
        }
        cx.notify();
    }

    // ----- drawing -----

    /// The least width of the piece the model menu and the usage parts make on the
    /// menus' line: both, with the meter at its shortest (as drawn last).
    pub(super) fn usage_least_width(&self) -> Pixels {
        self.usage.fit.get().short
    }

    /// Measures that piece's room as drawn: put it in the piece, absolute, full size.
    pub(super) fn usage_room(&self) -> impl IntoElement {
        let edges = self.usage.fit.clone();
        canvas(
            move |bounds: Bounds<Pixels>, _, _| {
                let mut now = edges.get();
                now.left = bounds.left();
                now.right = bounds.right();
                edges.set(now);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// The meter and the ring beside the model menu; `None` when neither has a number and
    /// the popover is closed. `glint.agent.showUsage` opens the popover with no number
    /// too: it then says so and offers `ask`, anchored where the meter would be.
    pub(super) fn render_usage(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let meter = self.usage_meter(cx);
        let ring = self.context_ring(cx);
        self.wake_at_reset(cx);
        let fit = self.usage.fit.clone();
        let compact = fit.get().compact;
        let can_open = mode(cx) != Mode::Off && Usage::tracks(self.session.agent());
        if !can_open {
            self.usage.open = false;
        }
        if meter.is_none() && ring.is_none() && !self.usage.open {
            return None;
        }
        let ring_body = |ring: &Ring| {
            // The accent, as the popover's bars: a muted ring on its faint track read as
            // a spinner, not a value.
            let color = if ring.amber {
                t.status.warning
            } else {
                t.accent.primary
            };
            div()
                .debug_selector(|| "agent-context-ring".into())
                .flex()
                .items_center()
                .h_full()
                .child(ring_element(
                    "agent-context-ring-progress",
                    ring.share,
                    color,
                ))
        };
        // The popover's trigger: the meter; with no meter, the ring (it is usage too);
        // with neither, an anchor of no size while the command holds it open.
        let trigger = if let Some(meter) = &meter {
            // The ring in the accent at a normal tone (as the popover's bars); the text
            // stays muted.
            let color = match meter.tone {
                Tone::Normal => t.accent.primary,
                tone => tone_color(tone, &t),
            };
            Button::new("agent-usage-meter")
                .ghost()
                .small()
                // With the time alone the line is short: tighter, too.
                .when(compact, |button| button.px(px(3.)))
                .says(meter.tooltip.clone())
                .child(
                    div()
                        .debug_selector(|| "agent-usage-meter".into())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(ring_element(
                            "agent-usage-meter-progress",
                            meter.share,
                            color,
                        ))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(t.font.ui_size_sm)
                                .text_color(if meter.tone == Tone::Normal {
                                    t.text.muted
                                } else {
                                    color
                                })
                                // Where the line is short, "resets " gives way and the
                                // time stays (the hover says the rest).
                                .child(match (&meter.time, compact) {
                                    (Some(time), true) => time.clone(),
                                    _ => meter.text.clone(),
                                }),
                        ),
                )
        } else if let Some(ring) = &ring {
            Button::new("agent-context-ring-button")
                .ghost()
                .small()
                .says(ring.tooltip.clone())
                .child(ring_body(ring))
        } else {
            Button::new("agent-usage-anchor")
                .ghost()
                .xsmall()
                .w(px(0.))
                .p_0()
        };
        // Beside the meter (or where no popover opens), the ring is a part of its own,
        // with its own tooltip.
        let ring_part = ring
            .as_ref()
            .filter(|_| meter.is_some() || !can_open)
            .map(|ring| {
                let tooltip = ring.tooltip.clone();
                div()
                    .id("agent-context-ring")
                    .pr(px(4.))
                    .pl(if compact { px(2.) } else { px(4.) })
                    .h_full()
                    .child(ring_body(ring))
                    .tip(move |_, _| glint_ui::tooltip(tooltip.clone()))
            });
        let popover = can_open.then(|| {
            let this = cx.entity().downgrade();
            let rows_of = cx.entity().downgrade();
            let confirming = self.usage.confirming;
            let profiles_of = cx.entity().downgrade();
            let on_profiles: OpenProfiles = Rc::new(move |_, cx| {
                profiles_of
                    .update(cx, |this, cx| {
                        this.set_usage_open(false, cx);
                        cx.emit(AgentEvent::ShowProfiles);
                    })
                    .ok();
            });
            let known = self.known_usage(cx);
            Popover::new("agent-usage-popover")
                .anchor(gpui_kit::Anchor::BottomLeft)
                .open(self.usage.open)
                .on_open_change(move |open, _, cx| {
                    this.update(cx, |this, cx| this.set_usage_open(*open, cx))
                        .ok();
                })
                .trigger(trigger)
                .content(move |_, _, cx| {
                    popover_content(
                        Some(rows_of.clone()),
                        &known,
                        confirming,
                        Shown::All,
                        on_profiles.clone(),
                        cx,
                    )
                })
                .into_any_element()
        });
        let view = cx.entity_id();
        let has_time = meter.as_ref().is_some_and(|meter| meter.time.is_some());
        Some(
            div()
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .overflow_hidden()
                .children(popover)
                .children(ring_part)
                // Where the parts end: past the room, "resets " gives way; once the full
                // words fit again, they come back.
                .child(
                    canvas(
                        move |bounds: Bounds<Pixels>, window, cx| {
                            let mut now = fit.get();
                            let end = bounds.left();
                            // The least the parts need: with the time alone, or as they
                            // are when there are no words to drop.
                            if now.compact || !has_time {
                                now.short = end - now.left;
                            }
                            let changed = if !now.compact {
                                now.full = end - now.left;
                                end > now.right + px(0.5)
                            } else {
                                now.right - now.left >= now.full
                            };
                            if changed {
                                now.compact = !now.compact;
                                fit.set(now);
                                cx.notify(view);
                                window.refresh();
                            } else {
                                fit.set(now);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .size_0()
                    .flex_none(),
                )
                .into_any_element(),
        )
    }

    /// A redraw at the earliest reset of the windows the meter reads, so a red "resets
    /// 18:40" goes once 18:40 has passed, also in a chat where nothing else happens.
    fn wake_at_reset(&mut self, cx: &mut Context<Self>) {
        let now = SystemTime::now();
        let next = self
            .known_usage(cx)
            .of_profile(
                self.session.agent(),
                self.session.profile().map(|profile| profile.id.as_str()),
            )
            .into_iter()
            .flat_map(|limits| limits.windows(now))
            .filter_map(|window| window.resets_at)
            .filter(|at| *at > now)
            .min();
        if self.usage.wake.as_ref().map(|(at, _)| *at) == next {
            return;
        }
        self.usage.wake = next.map(|at| {
            let delay = at.duration_since(now).unwrap_or_default() + Duration::from_secs(1);
            let timer = cx.background_executor().timer(delay);
            let task = cx.spawn(async move |this: WeakEntity<Self>, cx| {
                timer.await;
                this.update(cx, |this, cx| {
                    this.usage.wake = None;
                    cx.notify();
                })
                .ok();
            });
            (at, task)
        });
    }

    /// The card in place of a limit's error.
    pub(super) fn render_limit_card(
        &mut self,
        turn_end: EntryId,
        card: LimitCard,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let waiting = self.retry_waiting().is_some();
        let id = turn_end.0;
        glint_ui::Card::new(("agent-limit-card", id))
            .tinted(t.status.warning)
            .title(
                glint_ui::icon(glint_ui::IconName::Clock, px(14.), t.status.warning),
                div()
                    .font_weight(gpui_kit::FontWeight::NORMAL)
                    .child(card.text.clone()),
            )
            .when_some(card.continue_on, |this, label| {
                // `ask`: the next profile is a click away.
                this.child(
                    div().flex().items_center().gap(px(6.)).child(
                        Button::new(("agent-limit-continue", id))
                            .outline()
                            .small()
                            .label(SharedString::from(label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.continue_on_next(turn_end, cx)
                            })),
                    ),
                )
            })
            .when_some(card.retry, |this, retry| {
                this.child(div().flex().items_center().gap(px(6.)).map(|row| {
                    if waiting {
                        // What waits, and the button says what it does.
                        row.child(
                            div()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.muted)
                                .child(tr!(locale, "Waiting for the reset…")),
                        )
                        .child(
                            Button::new(("agent-limit-retry", id))
                                .small()
                                .ghost()
                                .label(SharedString::from(tr!(locale, "Cancel Retry")))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_retry();
                                    cx.notify();
                                })),
                        )
                    } else {
                        row.child(
                            Button::new(("agent-limit-retry", id))
                                .outline()
                                .small()
                                .label(SharedString::from(retry))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.retry_at_reset(turn_end, cx)
                                })),
                        )
                    }
                }))
            })
            .into_any_element()
    }

    /// The quiet line above the field when the context is nearly full.
    pub(super) fn render_nearly_full(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_nearly_full(cx) {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        Some(
            div()
                .debug_selector(|| "agent-nearly-full".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .pt(px(6.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(tr!(locale, "This chat's context is nearly full.")),
                )
                .child(
                    Button::new("agent-nearly-full-compact")
                        .ghost()
                        .xsmall()
                        .label(tr!(locale, "Compact"))
                        .on_click(cx.listener(|this, _, _, cx| this.compact(cx))),
                )
                .child(
                    glint_ui::IconButton::new("agent-nearly-full-dismiss", glint_ui::IconName::X)
                        .tooltip(tr!(locale, "Dismiss"))
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_nearly_full(cx))),
                )
                .into_any_element(),
        )
    }

    /// A compaction notice that opens to its summary: the kit's button over the kit's
    /// collapsible.
    pub(super) fn render_compaction(
        &mut self,
        notice: EntryId,
        text: &str,
        summary: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.usage.open_summaries.contains(&notice);
        let id = notice.0;
        let chat = cx.entity().downgrade();
        TraceCollapsible::new(("agent-compaction", id))
            .open(open)
            .on_open_change(move |_, _, cx| {
                chat.update(cx, |chat, cx| chat.toggle_summary(notice, cx))
                    .ok();
            })
            .trigger(
                TraceCollapsibleTrigger::new().line(
                    TraceLine::new()
                        .debug_selector(move || format!("agent-compaction-{id}"))
                        .title(TraceTitle::text(text.to_string())),
                ),
            )
            .content(TraceCollapsibleContent::new().child(SharedString::from(summary.to_string())))
            .into_any_element()
    }
}

/// What the popover's Agent Profiles… does: the chat's event, or the status bar's command.
pub type OpenProfiles = Rc<dyn Fn(&mut gpui_kit::Window, &mut App)>;

/// The usage popover's content: a block per account with a row per limit, and a foot with Agent
/// Profiles…, how old the numbers are, and Refresh or the way to `ask`. `view`: the chat it opened from, whose foot
/// offers `ask`; `None` from the status bar. `usage`: whose limits, the app's or those of a chat on
/// another machine. `shown`: every account, or the one whose status bar item was clicked.
pub fn popover_content(
    view: Option<WeakEntity<AgentView>>,
    usage: &Usage,
    confirming: bool,
    shown: Shown,
    on_profiles: OpenProfiles,
    cx: &mut App,
) -> PopoverContent {
    let t = glint_theme::theme(cx).clone();
    let locale = glint_ui::locale(cx);
    let mode = mode(cx);
    let profiles = glint_tools::agents::profiles(cx);
    let mut rows = popover(usage, &profiles, mode, SystemTime::now(), locale);
    rows.retain(|rows| shown.keeps(rows));
    // Refresh (with `ask`; it spins while a round runs) and Agent Profiles….
    let spinning = asking(cx);
    let refresh = (mode == Mode::Ask).then(|| {
        if spinning {
            div()
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .child(glint_ui::spinner(px(12.), t.text.muted, cx))
                .into_any_element()
        } else {
            glint_ui::IconButton::new("agent-usage-refresh", glint_ui::IconName::RefreshCw)
                .tooltip(tr!(locale, "Refresh"))
                .on_click(|_, _, cx| refresh(cx))
                .into_any_element()
        }
    });
    let mut column = PopoverContent::new()
        .debug_selector(|| "agent-usage-popover".into())
        // Wider than the kit's own (DESIGN.md): a limit's row holds its name, a bar, its share and
        // the time of its reset, which is longer in Russian.
        .w(match locale {
            Locale::Ru => px(404.),
            _ => px(372.),
        })
        .gap(px(14.));
    let newest = rows.iter().filter_map(|rows| rows.seen).max();
    let own_age = |rows: &AgentRows| {
        let age = rows.own_age(newest?)?;
        Some(SharedString::from(age.to_string()))
    };
    for (ix, agent_rows) in rows.iter().enumerate() {
        // A profile's block is named by the profile.
        let title =
            glint_tools::agents::account_name(agent_rows.agent, agent_rows.profile.as_deref(), cx);
        let mark = match agent_rows.agent {
            Agent::Claude => Some(glint_ui::AgentMark::Claude),
            Agent::Codex => Some(glint_ui::AgentMark::OpenAi),
            _ => None,
        };
        let selector = format!(
            "agent-usage-account-{}-{}",
            agent_rows.agent.product(),
            agent_rows.profile.as_deref().unwrap_or("default")
        )
        .replace(' ', "-")
        .to_lowercase();
        let mut block = div()
            .debug_selector(move || selector)
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(t.text.primary)
                    // Each mark in a box of one size, so the names start at one x.
                    .child(
                        div()
                            .size(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .children(mark.map(|mark| mark.render(px(14.), t.appearance))),
                    )
                    .child(div().min_w_0().truncate().child(title.clone()))
                    .children(own_age(agent_rows).map(|age| {
                        div()
                            .id(("agent-usage-own-age", ix))
                            .flex_none()
                            .text_size(t.font.ui_size_xs)
                            .text_color(t.text.faint)
                            .says(agent_rows.source.clone())
                            .child(age)
                    }))
                    .when(ix == 0, |line| {
                        line.child(div().flex_1()).child(limit_heads(locale, &t))
                    }),
            );
        for row in &agent_rows.windows {
            block = block.child(limit_row(
                format!("agent-usage-bar-{title}-{}", row.name),
                row,
                locale,
                &t,
            ));
        }
        column = column.child(block);
    }
    if rows.is_empty() {
        column = column.child(
            div()
                .debug_selector(|| "agent-usage-none".into())
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(tr!(locale, "No numbers yet.")),
        );
    }
    // Asking reads Claude Code's numbers: the foot is there in its chats, or where the
    // popover lists it.
    let claude_in_view = view
        .as_ref()
        .and_then(WeakEntity::upgrade)
        .is_some_and(|view| view.read(cx).session.agent() == Agent::Claude)
        || rows.iter().any(|row| row.agent == Agent::Claude);
    // It needs the chat it opened from; the status bar's popover has none.
    let ask = view.filter(|_| mode == Mode::FromChats && claude_in_view);
    let ask = ask.map(|view| {
        if confirming {
            let ok = view.clone();
            let cancel = view;
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(tr!(
                    locale,
                    "Glint will send Claude Code's sign-in token to Anthropic at most every 15 minutes to read your plan's usage."
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .justify_end()
                        .child(
                            Button::new("agent-usage-ask-cancel")
                                .ghost()
                                .small()
                                .label(tr!(locale, "Cancel"))
                                .on_click(move |_, _, cx| {
                                    cancel
                                        .update(cx, |this, cx| {
                                            this.usage.confirming = false;
                                            cx.notify();
                                        })
                                        .ok();
                                }),
                        )
                        .child(
                            Button::new("agent-usage-ask-ok")
                                .primary()
                                .small()
                                .label(tr!(locale, "OK"))
                                .on_click(move |_, _, cx| {
                                    ok.update(cx, |this, cx| this.confirm_ask_between_turns(cx))
                                        .ok();
                                }),
                        ),
                )
                .into_any_element()
        } else {
            let ask = view;
            Button::new("agent-usage-ask")
                .link()
                // As every link of Glint: the accent is too dark for words on a dark theme.
                .text_color(t.text.secondary)
                .underline()
                .small()
                .child(
                    div()
                        .debug_selector(|| "agent-usage-ask".into())
                        .child(tr!(locale, "Show numbers between turns too…")),
                )
                .on_click(move |_, _, cx| {
                    ask.update(cx, |this, cx| this.ask_between_turns(cx)).ok();
                })
                .into_any_element()
        }
    });
    // How old the newest numbers are; where they are from is in its hover, once for each
    // source and age.
    let mut sources: Vec<&str> = Vec::new();
    for rows in rows.iter().filter(|rows| own_age(rows).is_none()) {
        if !rows.source.is_empty() && !sources.contains(&&*rows.source) {
            sources.push(&rows.source);
        }
    }
    let age = rows
        .iter()
        .find(|rows| rows.seen.is_some() && rows.seen == newest)
        .map(|rows| rows.age.clone());
    column.child(
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(8.))
            .border_t_1()
            .border_color(t.border.subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Button::new("agent-usage-profiles")
                            .ghost()
                            .xsmall()
                            // Its words start where the names of the limits do.
                            .ml(px(-8.))
                            .child(
                                div()
                                    .debug_selector(|| "agent-usage-profiles".into())
                                    .text_color(t.text.secondary)
                                    .child(tr!(locale, "Agent Profiles…")),
                            )
                            .on_click(move |_, window, cx| on_profiles(window, cx)),
                    )
                    .child(div().flex_1())
                    .children(age.map(|age| {
                        div()
                            .id("agent-usage-age")
                            .text_size(t.font.ui_size_xs)
                            .text_color(t.text.faint)
                            .says(sources.join("\n"))
                            .child(age)
                    }))
                    .children(refresh),
            )
            .children(ask),
    )
}
