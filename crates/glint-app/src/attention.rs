//! A sound and the app icon's badge for chats that need the person.
//!
//! - **The sounds.** A chat that starts to wait for the person (a permission, a question)
//!   plays `needs-you`; a turn that ends as it should, or stops with an error, plays `done`.
//!   They play at the moment a notification would be posted: `os_notifications.rs` looks at
//!   the chats and shares what happened ([`heard`]), and a turn the person stopped plays
//!   nothing. `glint.agents.sound` says where: `off`, `whenHidden` (the default: only a chat
//!   that is not on screen) or `always`. Sounds within [`TOGETHER`] of the last one played
//!   make none of their own, unless a chat needs the person after a `done`: [`Chime`].
//! - **The badge.** The number of chats that wait for the person, in any project and any
//!   window: the title bar's count, at the same moment. Each system shows it its own way
//!   ([`Badge`]); none at zero, and none with `glint.agents.badge` off.
//!
//! The app plays and shows through an output: the system's in the real app
//! ([`use_system`]); nothing in tests and screenshots, unless a test [`record`]s it.

mod system;

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glint_agent_ui::agent::{AgentView, chats_list};
use glint_l10n::{Locale, trn};
use glint_platform::Platform;
use glint_settings::settings::AgentSound;
use gpui_kit::{App, BorrowAppContext as _, Entity, Global};

use glint_base::windows::on_screen;

/// One of Glint's two sounds (`assets/sounds/`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sound {
    /// A turn ended: finished, or stopped with an error.
    Done,
    /// A chat started to wait for the person: a permission, a question. It wins over
    /// [`Sound::Done`], which it orders after.
    NeedsYou,
}

impl Sound {
    /// The sound's file: Ogg Vorbis, made for Glint by `assets/sounds/make.py`.
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Sound::Done => include_bytes!("../../../assets/sounds/done.ogg"),
            Sound::NeedsYou => include_bytes!("../../../assets/sounds/needs-you.ogg"),
        }
    }

    /// The sound for what happened to a chat.
    fn of(news: &News) -> Self {
        match news {
            News::NeedsYou => Sound::NeedsYou,
            News::Finished | News::Stopped(_) => Sound::Done,
        }
    }
}

/// Sounds this close to the last one played make none of their own (several chats that end together
/// are heard once).
pub const TOGETHER: Duration = Duration::from_millis(1500);

/// What plays of the sounds that come due: the one that wins among them, and nothing that
/// repeats what played less than [`TOGETHER`] ago.
#[derive(Debug, Default)]
pub struct Chime {
    /// The last sound played, and when.
    last: Option<(Instant, Sound)>,
}

impl Chime {
    /// The sound to play for the sounds `due` at `now`, if any: `needs-you` when one of them
    /// is, else `done`. Nothing within [`TOGETHER`] of the last sound played, unless a chat
    /// needs the person after a `done`: what needs them is never lost to what finished.
    pub fn ring(&mut self, due: &[Sound], now: Instant) -> Option<Sound> {
        let sound = due.iter().copied().max()?;
        if let Some((at, last)) = self.last
            && now.saturating_duration_since(at) < TOGETHER
            && sound <= last
        {
            return None;
        }
        self.last = Some((now, sound));
        Some(sound)
    }
}

/// What the app's icon shows: each system its own way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Badge {
    /// macOS: the Dock icon's badge label ("3"); `None` shows none.
    DockLabel(Option<String>),
    /// Windows: an overlay on the taskbar button; `None` shows none.
    Overlay(Option<Overlay>),
    /// Linux: the launcher entry's count (`com.canonical.Unity.LauncherEntry`, which
    /// Ubuntu's dock, Dash to Dock and KDE's task manager read); zero shows none.
    LauncherCount(usize),
}

/// Windows' overlay on the taskbar button: a red circle with the count in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
    /// What the circle says: the count, "9+" past nine.
    pub text: String,
    /// What a screen reader says of it: "3 chats need you".
    pub description: String,
}

/// The badge for `count` chats that wait for the person, on `platform`, in `locale`.
pub fn badge(platform: Platform, count: usize, locale: Locale) -> Badge {
    match platform {
        Platform::Mac => Badge::DockLabel((count > 0).then(|| count.to_string())),
        Platform::Windows => Badge::Overlay((count > 0).then(|| Overlay {
            text: if count > 9 {
                "9+".to_string()
            } else {
                count.to_string()
            },
            description: trn!(locale, count, "{n} chat needs you", "{n} chats need you"),
        })),
        Platform::Linux => Badge::LauncherCount(count),
    }
}

/// What the app waits for as it quits: the system told to take the badge away.
type Quitting = Pin<Box<dyn Future<Output = ()>>>;

/// Where the app's sounds and badge go: the system, nowhere, or a test's recording.
trait Output {
    /// Plays `sound`, without waiting for it.
    fn play(&mut self, sound: Sound);
    /// Shows `badge` on the app's icon, in place of what it showed.
    fn show(&mut self, badge: &Badge, cx: &mut App);
    /// A window opened: the badge it should show too is `badge` (Windows' overlay is a
    /// window's).
    fn window_opened(&mut self, _badge: &Badge, _cx: &mut App) {}
    /// The app quits: the badge goes away; the app waits for what this returns, as long as
    /// GPUI lets it.
    fn quit(&mut self, _cx: &mut App) -> Quitting {
        Box::pin(std::future::ready(()))
    }
    /// The time sounds are measured by.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// The app's sounds and badge: where they go, what played last and what the icon shows.
struct Attention {
    output: Box<dyn Output>,
    chime: Chime,
    /// What the icon shows: nothing at launch.
    shown: Badge,
}

impl Global for Attention {}

/// Plays nothing and shows nothing: tests and screenshots, unless they record.
struct Silent;

impl Output for Silent {
    fn play(&mut self, _sound: Sound) {}
    fn show(&mut self, _badge: &Badge, _cx: &mut App) {}
}

/// The badge for the platform the app follows and its language: `count` chats.
fn badge_now(count: usize, cx: &App) -> Badge {
    badge(glint_theme::platform(cx), count, glint_ui::locale(cx))
}

/// Starts with no sound and no badge; [`use_system`], or a test's [`record`], says where
/// they go.
fn init(cx: &mut App) {
    if !cx.has_global::<Attention>() {
        let shown = badge_now(0, cx);
        cx.set_global(Attention {
            output: Box::new(Silent),
            chime: Chime::default(),
            shown,
        });
    }
}

/// Plays Glint's sounds on the system's output and shows the badge on the app's icon (the
/// real app; tests and screenshots do neither). Quitting takes the badge away.
pub fn use_system(cx: &mut App) {
    init(cx);
    let output = system::System::new(cx);
    cx.global_mut::<Attention>().output = Box::new(output);
    cx.on_app_quit(|cx| {
        init(cx);
        cx.update_global::<Attention, _>(|attention, cx| attention.output.quit(cx))
    })
    .detach();
    refresh(cx);
}

/// What happened to a chat since the app last looked. The sound and the badge hear of it
/// as the notifications do (`os_notifications.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum News {
    /// It waits for the person: a permission, a question.
    NeedsYou,
    /// A turn ended as it should.
    Finished,
    /// A turn failed, or the agent's process ended: why, in the agent's words.
    Stopped(String),
}

/// What happened to chats since the app last looked (`os_notifications.rs`): the sound
/// that comes due plays, as `glint.agents.sound` says, and the badge shows the chats that
/// wait now.
pub(crate) fn heard(news: &[(Entity<AgentView>, News)], cx: &mut App) {
    init(cx);
    let when = glint_base::config::settings(cx).glint.agents_sound;
    let due: Vec<Sound> = news
        .iter()
        .filter(|(chat, _)| match when {
            AgentSound::Off => false,
            AgentSound::Always => true,
            AgentSound::WhenHidden => !on_screen(chat, cx),
        })
        .map(|(_, news)| Sound::of(news))
        .collect();
    if !due.is_empty() {
        let attention = cx.global_mut::<Attention>();
        let now = attention.output.now();
        if let Some(sound) = attention.chime.ring(&due, now) {
            log::debug!("attention: {sound:?} plays");
            attention.output.play(sound);
        }
    }
    refresh(cx);
}

/// The settings changed: the badge follows `glint.agents.badge` at once (and the language,
/// which Windows' description is in).
pub fn sync(cx: &mut App) {
    refresh(cx);
}

/// A window of the app opened: it shows the badge too, where a system shows it per window.
pub(crate) fn window_opened(cx: &mut App) {
    init(cx);
    cx.update_global::<Attention, _>(|attention, cx| {
        let shown = attention.shown.clone();
        attention.output.window_opened(&shown, cx);
    });
}

/// Shows on the app's icon what it should show now: the chats that wait for the person,
/// the title bar's count, unless `glint.agents.badge` is off. Nothing is asked of the
/// system when that did not change.
fn refresh(cx: &mut App) {
    init(cx);
    let count = if glint_base::config::settings(cx).glint.agents_badge {
        chats_list::chats(cx).read(cx).waiting()
    } else {
        0
    };
    let badge = badge_now(count, cx);
    if cx.global::<Attention>().shown == badge {
        return;
    }
    cx.update_global::<Attention, _>(|attention, cx| {
        attention.output.show(&badge, cx);
        attention.shown = badge;
    });
}

/// What the app played and showed, and the time sounds are measured by (tests): a stand-in
/// for the system's output and the app's icon. Its clock moves only when a test lets time
/// [`pass`](Recording::pass).
#[derive(Clone)]
pub struct Recording(Rc<RefCell<Recorded>>);

struct Recorded {
    played: Vec<Sound>,
    shown: Vec<Badge>,
    badge: Badge,
    now: Instant,
}

impl Recording {
    /// The sounds played, in order.
    pub fn played(&self) -> Vec<Sound> {
        self.0.borrow().played.clone()
    }

    /// What the app's icon shows now: nothing, until a badge is shown.
    pub fn badge(&self) -> Badge {
        self.0.borrow().badge.clone()
    }

    /// Every badge shown, in order: each call the system would have had.
    pub fn badges(&self) -> Vec<Badge> {
        self.0.borrow().shown.clone()
    }

    /// Lets `time` pass on the clock sounds are measured by.
    pub fn pass(&self, time: Duration) {
        self.0.borrow_mut().now += time;
    }
}

impl Output for Recording {
    fn play(&mut self, sound: Sound) {
        self.0.borrow_mut().played.push(sound);
    }

    fn show(&mut self, badge: &Badge, _cx: &mut App) {
        let mut recorded = self.0.borrow_mut();
        recorded.shown.push(badge.clone());
        recorded.badge = badge.clone();
    }

    fn now(&self) -> Instant {
        self.0.borrow().now
    }
}

/// Plays and shows into a recording instead of the system, from now on (tests). Nothing
/// played before counts: the chime starts afresh.
pub fn record(cx: &mut App) -> Recording {
    init(cx);
    let recording = Recording(Rc::new(RefCell::new(Recorded {
        played: Vec::new(),
        shown: Vec::new(),
        badge: cx.global::<Attention>().shown.clone(),
        now: Instant::now(),
    })));
    let attention = cx.global_mut::<Attention>();
    attention.output = Box::new(recording.clone());
    attention.chime = Chime::default();
    recording
}
