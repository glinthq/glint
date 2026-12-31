//! This computer as a host for another Glint, the app's side: the host follows `glint.host.*` as
//! they change, its state is looked at once a second for the host page and the status bar, and
//! quitting hands the host over to `glint --host` when it is to keep running.
//!
//! The real app turns this on ([`use_system`]); tests and screenshots do not, and a scene
//! shows a host through [`stand_in`].

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use glint_link::{Host, HostEvent};
use gpui_kit::{App, AppContext as _, Global, Task};

use glint_base::config;
use glint_base::link::{self, Hosting};

/// How many times the third wrong try may bring a new code before Pair is pressed again:
/// each code takes 3 tries, so one press allows 9 guesses of a million (SPAKE2 is only as
/// strong as the number of guesses online).
const RENEWALS: u32 = 2;

/// How often the host's state is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// A Glint paired with this host, as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    /// Its key, as hex: what Disconnect names.
    pub key: String,
    /// Its name ("Anna's MacBook Pro").
    pub name: String,
    /// When it last connected, in seconds since 1970; 0 for never.
    pub last_seen: u64,
    /// The programs it runs here now.
    pub agents: usize,
}

/// What the host is doing, as the page and the status bar show it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostState {
    /// It listens.
    pub listening: bool,
    /// Why it does not, when it should.
    pub error: Option<String>,
    /// The pairing code shown now, and its seconds left.
    pub code: Option<(String, u64)>,
    /// A code was asked for and ran out (expired or used up by wrong tries).
    pub code_ran_out: bool,
    /// The Glints paired with it.
    pub paired: Vec<Paired>,
    /// A paired Glint of another version tried to connect: its version.
    pub other_version: Option<String>,
}

impl HostState {
    /// The status bar's words while a paired Glint runs agents here: "Agents from Anna's
    /// MacBook Pro: 2"; `None` while none does.
    pub fn status_item(&self, locale: glint_l10n::Locale) -> Option<String> {
        let busy: Vec<&Paired> = self.paired.iter().filter(|p| p.agents > 0).collect();
        let first = busy.first()?;
        let agents: usize = busy.iter().map(|p| p.agents).sum();
        let name = if busy.len() == 1 {
            first.name.clone()
        } else {
            glint_l10n::trn!(locale, busy.len(), "{n} computer", "{n} computers")
        };
        Some(glint_l10n::tr!(
            locale,
            "Agents from {name}: {n}",
            name = name,
            n = agents
        ))
    }
}

/// The app's host.
struct Hosted {
    /// The state is a scene's (glint-shot), not a host's.
    stood_in: bool,
    /// This process hosts for real (the app, not a test).
    system: bool,
    /// Only this computer reaches its host, and the sign-in item, which is this account's, is not
    /// written (a test).
    alone: bool,
    /// What the host was last set to.
    applied: Option<Option<Hosting>>,
    state: HostState,
    /// The host's events since it started.
    events: Option<(Arc<Host>, Receiver<HostEvent>)>,
    /// A code was asked for and not used yet.
    code_wanted: bool,
    /// A code is to be shown as soon as the host listens: the switch was just turned on.
    code_when_up: bool,
    /// New codes since Pair was pressed (see [`RENEWALS`]).
    renewals: u32,
    _look: Option<Task<()>>,
}

impl Global for Hosted {}

fn ensure(cx: &mut App) {
    if !cx.has_global::<Hosted>() {
        cx.set_global(Hosted {
            stood_in: false,
            system: false,
            alone: false,
            applied: None,
            state: HostState::default(),
            events: None,
            code_wanted: false,
            code_when_up: false,
            renewals: 0,
            _look: None,
        });
    }
}

/// Hosts for real from now on: as the settings say, looked at once a second, handed over
/// at quit (the real app).
pub fn use_system(cx: &mut App) {
    ensure(cx);
    cx.global_mut::<Hosted>().system = true;
    sync(cx);
    let look = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOK_EVERY).await;
            cx.update(look);
        }
    });
    cx.global_mut::<Hosted>()._look = Some(look);
    cx.on_app_quit(|_| {
        link::hand_over_at_quit();
        std::future::ready(())
    })
    .detach();
}

/// Hosts for real, as [`use_system`] does, but only this computer reaches the host, and the sign-in
/// item, which is this account's, is not written (tests).
pub fn use_alone(cx: &mut App) {
    ensure(cx);
    cx.global_mut::<Hosted>().alone = true;
    use_system(cx);
}

/// A scene's host: `state` shown as is.
pub fn stand_in(state: HostState, cx: &mut App) {
    ensure(cx);
    let hosted = cx.global_mut::<Hosted>();
    hosted.stood_in = true;
    hosted.state = state;
    cx.refresh_windows();
}

/// What the host is doing now.
pub fn state(cx: &App) -> HostState {
    cx.try_global::<Hosted>()
        .map(|hosted| hosted.state.clone())
        .unwrap_or_default()
}

/// The settings changed: the host starts, stops or moves, in the background.
pub fn sync(cx: &mut App) {
    let Some(hosted) = cx.try_global::<Hosted>() else {
        return;
    };
    if !hosted.system || hosted.stood_in {
        return;
    }
    let wanted = Hosting::from_settings(&config::settings(cx).glint);
    if hosted.applied.as_ref() == Some(&wanted) {
        return;
    }
    let hosted = cx.global_mut::<Hosted>();
    hosted.applied = Some(wanted.clone());
    if wanted.is_none() {
        // Turned off: the code goes with the host, and did not run out.
        hosted.code_wanted = false;
        hosted.code_when_up = false;
        hosted.state.code_ran_out = false;
    }
    let alone = hosted.alone;
    let Some(data) = glint_base::persistence::data_dir() else {
        return;
    };
    let synced = cx.background_spawn(async move {
        if alone {
            link::sync_host_alone(wanted, &data)
        } else {
            link::sync_host(wanted, &data)
        }
    });
    cx.spawn(async move |cx| {
        let synced = synced.await;
        cx.update(|cx| {
            let hosted = cx.global_mut::<Hosted>();
            hosted.state.error = synced.err().map(|error| error.to_string());
            hosted.events = None;
            show_code_when_up(cx);
            look(cx);
        });
    })
    .detach();
}

/// The switch was just turned on: a code is shown as soon as the host listens.
pub fn code_when_up(cx: &mut App) {
    ensure(cx);
    cx.global_mut::<Hosted>().code_when_up = true;
    show_code_when_up(cx);
}

fn show_code_when_up(cx: &mut App) {
    if !cx.global::<Hosted>().code_when_up || link::host().is_none() {
        return;
    }
    cx.global_mut::<Hosted>().code_when_up = false;
    if let Err(error) = new_code(cx) {
        log::warn!("link: a code: {error:#}");
    }
}

/// Shows a new pairing code (Pair a Mac).
pub fn new_code(cx: &mut App) -> anyhow::Result<()> {
    ensure(cx);
    if cx.global::<Hosted>().stood_in {
        return Ok(());
    }
    let host = link::host().with_context(|| {
        glint_l10n::tr!(
            glint_ui::locale(cx),
            "Turn on \"Let agents use this PC\" first."
        )
    })?;
    host.new_code()?;
    let hosted = cx.global_mut::<Hosted>();
    hosted.code_wanted = true;
    hosted.renewals = 0;
    hosted.state.code_ran_out = false;
    look(cx);
    Ok(())
}

/// Disconnect: the Glint with key `key` is forgotten and its programs here end.
pub fn disconnect(key: &str, cx: &mut App) {
    if let (Some(host), Some(key)) = (link::host(), glint_link::PublicKey::from_hex(key)) {
        host.disconnect(key);
    }
    look(cx);
}

/// Looks at the host, and redraws the windows when what they show changed.
fn look(cx: &mut App) {
    let Some(hosted) = cx.try_global::<Hosted>() else {
        return;
    };
    if hosted.stood_in {
        return;
    }
    let host = link::host();
    let mut code_wanted = hosted.code_wanted;
    let mut renewals = hosted.renewals;
    let mut events = match (&hosted.events, &host) {
        (Some((had, _)), Some(host)) if Arc::ptr_eq(had, host) => None,
        (_, Some(host)) => Some((Arc::clone(host), host.subscribe())),
        (_, None) => None,
    };
    let hosted = cx.global_mut::<Hosted>();
    if let Some(new) = events.take() {
        hosted.events = Some(new);
    }
    if host.is_none() {
        hosted.events = None;
    }
    let mut ran_out = hosted.state.code_ran_out;
    let mut other_version = hosted.state.other_version.clone();
    if let (Some(host), Some((_, events))) = (&host, &hosted.events) {
        while let Ok(event) = events.try_recv() {
            match event {
                HostEvent::Paired(_) => {
                    code_wanted = false;
                    ran_out = false;
                }
                // The third wrong try threw the code away: a new one takes its place.
                HostEvent::WrongCode { left: 0 } if code_wanted => {
                    if renewals < RENEWALS {
                        renewals += 1;
                        if let Err(error) = host.new_code() {
                            log::warn!("link: a new code: {error}");
                        }
                    } else {
                        // Too many wrong codes: Pair must be pressed again.
                        host.clear_code();
                    }
                }
                HostEvent::VersionsDiffer { theirs, .. } => other_version = Some(theirs),
                HostEvent::Connected(_) => other_version = None,
                _ => {}
            }
        }
    }
    let now = Instant::now();
    let code = host
        .as_ref()
        .and_then(|host| host.code())
        .and_then(|(code, until)| {
            let left = until.saturating_duration_since(now).as_secs();
            (left > 0).then_some((code, left))
        });
    if code.is_none() && code_wanted {
        code_wanted = false;
        ran_out = true;
    }
    let paired = host
        .as_ref()
        .map(|host| {
            let mut running: HashMap<String, usize> = HashMap::new();
            // Only agents count: git and the checks of a machine are not agents.
            for (key, program) in host.running() {
                if is_agent(&program) {
                    *running.entry(key.to_hex()).or_default() += 1;
                }
            }
            host.clients()
                .into_iter()
                .map(|client| {
                    let key = client.key.to_hex();
                    Paired {
                        agents: running.get(&key).copied().unwrap_or(0),
                        key,
                        name: client.name,
                        last_seen: client.last_seen,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let state = HostState {
        listening: host.is_some(),
        error: hosted.state.error.clone(),
        code,
        code_ran_out: ran_out,
        paired,
        other_version,
    };
    hosted.code_wanted = code_wanted;
    hosted.renewals = renewals;
    if state != hosted.state {
        hosted.state = state;
        cx.refresh_windows();
    }
}

/// Whether `program` (as the host ran it) is an agent's CLI: Claude Code or Codex.
fn is_agent(program: &str) -> bool {
    // The program may be a Windows path read on any system: both separators count.
    let file = program
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let name = file
        .split_once('.')
        .map_or(file, |(stem, _)| stem)
        .to_ascii_lowercase();
    matches!(name.as_str(), "claude" | "codex")
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_agents_count() {
        assert!(super::is_agent("claude"));
        assert!(super::is_agent(r"C:\Users\t\AppData\Roaming\npm\codex.cmd"));
        assert!(!super::is_agent("git"));
        assert!(!super::is_agent("hostname"));
    }

    use super::*;

    #[test]
    fn the_status_item_names_who_runs_agents_here() {
        let mut state = HostState::default();
        assert_eq!(state.status_item(glint_l10n::Locale::En), None);
        state.paired = vec![
            Paired {
                key: "a".into(),
                name: "Anna's MacBook Pro".into(),
                last_seen: 1,
                agents: 2,
            },
            Paired {
                key: "b".into(),
                name: "Old Mac".into(),
                last_seen: 1,
                agents: 0,
            },
        ];
        assert_eq!(
            state.status_item(glint_l10n::Locale::En).as_deref(),
            Some("Agents from Anna's MacBook Pro: 2")
        );
    }
}
