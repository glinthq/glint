//! Keeping the computer awake while an agent works.
//!
//! - **When.** While at least one chat, in any window, runs a turn that does not wait for the
//!   person ([`Activity::Working`]): a chat that waits for a permission or a question keeps
//!   nothing awake, since nothing moves until the person answers. The hold is let go
//!   [`LINGER`] after the last such turn stops, so a follow-up that starts at once keeps the
//!   one hold rather than dropping and taking it again.
//! - **One hold** for the app, however many chats work.
//! - **How.** Each system its own way (`glint_platform::awake::holder`): `caffeinate` on
//!   macOS, `systemd-inhibit` on Linux, both ended with Glint if it crashes; a thread that
//!   asks Windows for it. Only idle sleep: the display still turns off and the screen locks.
//! - **The setting** `glint.agent.preventSleep` (on unless set): off lets go at once and
//!   holds nothing.
//! - **Calm.** Nothing on screen says so. A hold that cannot be taken is logged once a
//!   session, and the chat goes on.
//!
//! The app holds through a holder: the system's in the real app ([`use_system`]); none in
//! tests and screenshots, unless a test [`record`]s it.

use std::cell::RefCell;
use std::process::{Child, Stdio};
use std::rc::Rc;
use std::time::Duration;

use anyhow::Context as _;
use glint_agent_ui::agent::{Activity, chats_list};
use glint_platform::Platform;
use glint_platform::awake::Holder;
use glint_tools::errors::saying;
use gpui_kit::{App, Global, Subscription, Task};

/// How long the hold stays after the last working turn stops.
pub const LINGER: Duration = Duration::from_secs(5);

/// Takes and lets go of the computer's idle-sleep hold.
trait Hold {
    /// Holds idle sleep back; why not, when it cannot.
    fn hold(&mut self) -> anyhow::Result<()>;
    /// Lets go of the hold taken.
    fn release(&mut self);
    /// Whether the hold taken still holds: a holding program can end by itself (a
    /// `systemd-inhibit` that logind or polkit refuses ends at once); why not, when it does
    /// not.
    fn lost(&mut self) -> Option<String> {
        None
    }
    /// Says why a hold could not be taken (the log; a test's recording too).
    fn failed(&mut self, why: &str) {
        log::warn!("keep awake: {why}; the computer may sleep while an agent works");
    }
}

/// The app's hold: who takes it, whether it is taken, and the release that waits.
struct Awake {
    holder: Box<dyn Hold>,
    /// The hold is taken.
    held: bool,
    /// A chat was working when the app last looked (with the setting on).
    working: bool,
    /// The release that comes [`LINGER`] after the work stopped; dropping it cancels it.
    release: Option<Task<()>>,
    /// A failed hold was logged this session.
    logged: bool,
    _registry: Option<Subscription>,
}

impl Global for Awake {}

/// Holds nothing: tests and screenshots, unless they record.
struct Nothing;

impl Hold for Nothing {
    fn hold(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
    fn release(&mut self) {}
}

/// Starts watching the app's chats, holding nothing until [`use_system`] (or a test's
/// [`record`]) says how.
pub fn init(cx: &mut App) {
    if cx.has_global::<Awake>() {
        return;
    }
    let registry = chats_list::chats(cx);
    let subscription = cx.observe(&registry, |_, cx| look(cx));
    cx.set_global(Awake {
        holder: Box::new(Nothing),
        held: false,
        working: false,
        release: None,
        logged: false,
        _registry: Some(subscription),
    });
}

/// Holds sleep back the system's way (the real app). Quitting lets go.
pub fn use_system(cx: &mut App) {
    replace(Box::new(System::default()), cx);
    cx.on_app_quit(|cx| {
        if cx.has_global::<Awake>() {
            let awake = cx.global_mut::<Awake>();
            awake.release = None;
            if awake.held {
                awake.held = false;
                awake.holder.release();
            }
        }
        std::future::ready(())
    })
    .detach();
}

/// The settings changed: `glint.agent.preventSleep` off lets go at once; on, a chat that
/// works holds again.
pub fn sync(cx: &mut App) {
    look(cx);
}

/// Holds through `holder` from now on, letting go of what the one before held.
fn replace(holder: Box<dyn Hold>, cx: &mut App) {
    init(cx);
    let awake = cx.global_mut::<Awake>();
    awake.release = None;
    if awake.held {
        awake.holder.release();
    }
    awake.held = false;
    awake.working = false;
    awake.logged = false;
    awake.holder = holder;
    look(cx);
}

/// Whether a chat of the app works now: runs a turn and waits for nothing of the person's.
fn working(cx: &App) -> bool {
    // Between a loop's rounds and while its check runs no chat works, and the work goes on.
    if glint_work::loops::busy(cx) {
        return true;
    }
    let Some(chats) = chats_list::chats_read(cx) else {
        return false;
    };
    chats
        .live()
        .iter()
        .any(|chat| chat.read(cx).activity() == Activity::Working)
}

/// Looks at the chats and the setting: takes the hold when work starts, lets it go
/// [`LINGER`] after it stops, and at once when the setting is turned off.
fn look(cx: &mut App) {
    let Some(enabled) = cx
        .has_global::<Awake>()
        .then(|| glint_base::config::settings(cx).glint.agent_prevent_sleep)
    else {
        return;
    };
    let now = enabled && working(cx);
    let awake = cx.global_mut::<Awake>();
    // A hold that ended by itself holds nothing: said once, like one that never started.
    if awake.held
        && let Some(why) = awake.holder.lost()
    {
        awake.held = false;
        awake.release = None;
        if !awake.logged {
            awake.logged = true;
            awake.holder.failed(&why);
        }
    }
    let started = now && !awake.working;
    awake.working = now;
    if now {
        // Work goes on, or starts again before the hold was let go: the one hold stays.
        awake.release = None;
        // Only when work starts: a holder that failed is not asked again for every change
        // of a turn that runs.
        if started && !awake.held {
            match awake.holder.hold() {
                Ok(()) => awake.held = true,
                Err(why) => {
                    if !awake.logged {
                        awake.logged = true;
                        awake.holder.failed(&why.to_string());
                    }
                }
            }
        }
    } else if awake.held {
        if !enabled {
            awake.release = None;
            awake.held = false;
            awake.holder.release();
        } else if awake.release.is_none() {
            let timer = cx.background_executor().timer(LINGER);
            let task = cx.spawn(async move |cx| {
                timer.await;
                cx.update(settle);
            });
            cx.global_mut::<Awake>().release = Some(task);
        }
    }
}

/// [`LINGER`] has passed since work stopped: the hold goes, unless work started again.
fn settle(cx: &mut App) {
    if !cx.has_global::<Awake>() {
        return;
    }
    let awake = cx.global_mut::<Awake>();
    awake.release = None;
    if awake.held && !awake.working {
        awake.held = false;
        awake.holder.release();
    }
}

// ----- the system's holder -----

/// The system's hold: a program that holds sleep back while it runs (macOS, Linux), or a
/// thread that asks Windows to.
#[derive(Default)]
struct System {
    held: Option<Held>,
}

/// What holds sleep back now.
enum Held {
    /// The holding program, which leads a process group of its own.
    Program(Child),
    /// Windows' thread: told to let go when this is dropped.
    Thread {
        /// Never sent on: its drop is the word to let go.
        _let_go: std::sync::mpsc::Sender<()>,
    },
}

impl Hold for System {
    fn hold(&mut self) -> anyhow::Result<()> {
        if self.held.is_some() {
            return Ok(());
        }
        let held = match glint_platform::awake::holder(Platform::native(), std::process::id()) {
            Holder::Program { program, args } => {
                use glint_platform::process::Spawn as _;
                let path = glint_platform::find_executable(program)
                    .with_context(|| format!("`{program}` is not on PATH"))?;
                let mut command = glint_platform::command(path);
                command
                    .args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                // A group of its own, so letting go ends what it runs too (Linux's `tail`).
                #[cfg(unix)]
                std::os::unix::process::CommandExt::process_group(&mut command, 0);
                let child = command.spawn_alone().map_err(|error| {
                    saying(error, |e| format!("`{program}` did not start: {e}"))
                })?;
                Held::Program(child)
            }
            Holder::ExecutionState => Held::Thread {
                _let_go: execution_state()?,
            },
        };
        self.held = Some(held);
        Ok(())
    }

    fn lost(&mut self) -> Option<String> {
        let Some(Held::Program(child)) = &mut self.held else {
            return None;
        };
        let ended = match child.try_wait() {
            Ok(None) => return None,
            Ok(Some(status)) => format!("the holding program ended ({status})"),
            Err(error) => format!("the holding program cannot be watched: {error}"),
        };
        self.held = None;
        Some(ended)
    }

    fn release(&mut self) {
        match self.held.take() {
            Some(Held::Program(mut child)) => {
                // Ending a group runs `kill` and waits for it: not on the UI thread.
                let started = std::thread::Builder::new()
                    .name("glint-awake-release".into())
                    .spawn(move || {
                        glint_platform::process::end_group(child.id(), false);
                        child.kill().ok();
                        if let Err(error) = child.wait() {
                            log::warn!("could not wait for a process: {error}");
                        }
                    });
                if let Err(error) = started {
                    log::warn!("keep awake: could not let go: {error}");
                }
            }
            // Dropping the sender lets the thread go on, clear the state and end.
            Some(Held::Thread { .. }) | None => {}
        }
    }
}

/// Starts a thread that asks Windows to keep the system awake until the returned sender is
/// dropped, then clears what it asked. A state set by a thread lasts while it runs, so the
/// thread waits rather than ending.
#[cfg(windows)]
fn execution_state() -> anyhow::Result<std::sync::mpsc::Sender<()>> {
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    let (let_go, until) = std::sync::mpsc::channel::<()>();
    let (said, answer) = std::sync::mpsc::channel::<bool>();
    std::thread::Builder::new()
        .name("glint-awake".into())
        .spawn(move || {
            let asked = ES_CONTINUOUS | ES_SYSTEM_REQUIRED;
            // SAFETY: a plain call with flags; it changes only this thread's state.
            unsafe { SetThreadExecutionState(asked) };
            // The call answers with the state before it, and 0 when it failed; but a
            // thread's state before may be 0 too. Asked again, it answers with what the
            // first call set: the state asked for, if Windows took it.
            // SAFETY: as above.
            let now = unsafe { SetThreadExecutionState(asked) };
            said.send(now == asked).ok();
            // Nothing is ever sent: the sender's drop ends the wait.
            until.recv().ok();
            // SAFETY: as above; clears what this thread asked.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        })
        .map_err(|error| saying(error, |e| format!("the thread did not start: {e}")))?;
    match answer.recv() {
        Ok(true) => Ok(let_go),
        _ => anyhow::bail!("Windows refused SetThreadExecutionState"),
    }
}

/// Windows only: elsewhere a program holds sleep back.
#[cfg(not(windows))]
fn execution_state() -> anyhow::Result<std::sync::mpsc::Sender<()>> {
    anyhow::bail!("SetThreadExecutionState is Windows'")
}

// ----- tests -----

/// What the app held and let go of (tests): a stand-in for the system's holder.
#[derive(Clone, Default)]
pub struct Recording(Rc<RefCell<Recorded>>);

#[derive(Default)]
struct Recorded {
    held: bool,
    holds: usize,
    releases: usize,
    refuse: Option<String>,
    lose: Option<String>,
    logged: Vec<String>,
}

impl Recording {
    /// Whether the hold is taken now.
    pub fn held(&self) -> bool {
        self.0.borrow().held
    }

    /// How many times the app asked for the hold (refused ones included).
    pub fn holds(&self) -> usize {
        self.0.borrow().holds
    }

    /// How many times the app let go.
    pub fn releases(&self) -> usize {
        self.0.borrow().releases
    }

    /// Every hold asked from now on is refused with `why`, as a holder that cannot start.
    pub fn refuse(&self, why: &str) {
        self.0.borrow_mut().refuse = Some(why.to_string());
    }

    /// The hold taken ends by itself with `why`, as a holding program that dies; the app
    /// hears of it the next time it looks.
    pub fn lose(&self, why: &str) {
        self.0.borrow_mut().lose = Some(why.to_string());
    }

    /// What the app logged of refused holds, in order.
    pub fn logged(&self) -> Vec<String> {
        self.0.borrow().logged.clone()
    }
}

impl Hold for Recording {
    fn hold(&mut self) -> anyhow::Result<()> {
        let mut recorded = self.0.borrow_mut();
        recorded.holds += 1;
        if let Some(why) = recorded.refuse.clone() {
            return Err(anyhow::Error::msg(why));
        }
        recorded.held = true;
        Ok(())
    }

    fn release(&mut self) {
        let mut recorded = self.0.borrow_mut();
        recorded.releases += 1;
        recorded.held = false;
    }

    fn lost(&mut self) -> Option<String> {
        let mut recorded = self.0.borrow_mut();
        if !recorded.held {
            return None;
        }
        let why = recorded.lose.take()?;
        recorded.held = false;
        Some(why)
    }

    fn failed(&mut self, why: &str) {
        self.0.borrow_mut().logged.push(why.to_string());
    }
}

/// Holds into a recording instead of the system, from now on (tests).
pub fn record(cx: &mut App) -> Recording {
    let recording = Recording::default();
    replace(Box::new(recording.clone()), cx);
    recording
}

#[cfg(target_os = "macos")]
#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::process::Spawn as _;

    /// The program that holds is among the Mac's power assertions, and it is gone once Glint lets
    /// go.
    #[test]
    fn the_system_holds_on_this_mac() {
        let mut system = System::default();
        system.hold().expect("caffeinate");
        let Some(Held::Program(program)) = &system.held else {
            panic!("a Mac holds with a program");
        };
        let name = format!("pid {}(caffeinate)", program.id());
        let until = |holds: bool| {
            let started = std::time::Instant::now();
            loop {
                let mut pmset = glint_platform::command("pmset");
                let said = pmset.args(["-g", "assertions"]).output_alone();
                let said = said.expect("pmset").stdout;
                if String::from_utf8_lossy(&said).contains(&name) == holds {
                    return;
                }
                let waited = started.elapsed();
                assert!(waited < glint_platform::timing::HANG_GUARD, "{name}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        until(true);
        assert_eq!(system.lost(), None);
        system.release();
        until(false);
    }
}
