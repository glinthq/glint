//! What the whole app knows of the tasks that work in rounds, whichever window runs them: whose
//! loops they are, which chats are their rounds, and what they have going outside the UI thread.
//! The rounds themselves are the workspace's (`workspace/work_loop.rs`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use glint_tasks::shell::Stopper;
use gpui_kit::{App, EntityId, Global};

/// How long quitting waits for the checks it ended.
const QUIT_WAIT: Duration = Duration::from_millis(500);

/// The steps that run on threads of their own, setups and checks: quitting waits for them.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// The loops of the app, whichever window runs them.
#[derive(Default)]
struct Loops {
    /// The tasks, by folder, whose loops the person started or continued in this run of
    /// Glint, each with the check they saw.
    owned: HashMap<PathBuf, String>,
    /// The work of every loop, to hold the computer awake and to end at the quit.
    work: Vec<Weak<Work>>,
    /// The rounds' chats, whose turns' ends are nobody's news; `true` for one whose loop let
    /// go of it, which is quiet until its turn has ended.
    chats: HashMap<EntityId, bool>,
    /// The quit is watched, to end the checks then.
    watched: bool,
}

impl Global for Loops {}

/// What a loop has going outside the UI thread.
#[derive(Default)]
pub(crate) struct Work {
    pub(crate) busy: Cell<bool>,
    pub(crate) stopper: RefCell<Stopper>,
}

impl Work {
    /// A stopper for the next step; the one before is stopped.
    pub(crate) fn next(&self) -> Stopper {
        let next = Stopper::default();
        self.stopper.replace(next.clone()).stop();
        next
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.stopper.borrow().stop();
    }
}

pub(crate) fn new_work(busy: bool, cx: &mut App) -> Rc<Work> {
    // Not "the first use of the global": a loop is owned before it has work.
    if !std::mem::replace(&mut cx.default_global::<Loops>().watched, true) {
        // A check leads a process group of its own and would outlive Glint.
        cx.on_app_quit(|cx| {
            for work in cx.global::<Loops>().work.iter().filter_map(Weak::upgrade) {
                work.stopper.borrow().stop();
            }
            let since = Instant::now();
            while RUNNING.load(Ordering::Acquire) > 0 && since.elapsed() < QUIT_WAIT {
                std::thread::sleep(Duration::from_millis(5));
            }
            std::future::ready(())
        })
        .detach();
    }
    let work = Rc::new(Work::default());
    work.busy.set(busy);
    let all = &mut cx.global_mut::<Loops>().work;
    all.retain(|work| work.strong_count() > 0);
    all.push(Rc::downgrade(&work));
    work
}

/// Whether a loop does something no chat shows: a check, a setup, the step between two rounds. The
/// computer stays awake for it.
pub(crate) fn busy(cx: &App) -> bool {
    cx.try_global::<Loops>().is_some_and(|loops| {
        loops
            .work
            .iter()
            .filter_map(Weak::upgrade)
            .any(|work| work.busy.get())
    })
}

/// Whether the end of a turn of `chat` is no news: it is a round of a loop, which says itself
/// when it is done.
pub(crate) fn quiet(chat: EntityId, cx: &mut App) -> bool {
    if !cx.has_global::<Loops>() {
        return false;
    }
    let chats = &mut cx.global_mut::<Loops>().chats;
    match chats.get(&chat) {
        Some(true) => {
            chats.remove(&chat);
            true
        }
        Some(false) => true,
        None => false,
    }
}

/// Glint itself asks `chat` something after the loop: that turn's end is no news either.
pub(crate) fn quiet_once(chat: EntityId, cx: &mut App) {
    cx.default_global::<Loops>().chats.insert(chat, true);
}

/// The person started or continued the loop of the task in `dir`, whose check is `check`.
pub(crate) fn own(dir: &Path, check: &str, cx: &mut App) {
    cx.default_global::<Loops>()
        .owned
        .insert(dir.to_path_buf(), check.to_owned());
}

pub(crate) fn owned(dir: &Path, cx: &App) -> Option<String> {
    cx.try_global::<Loops>()?.owned.get(dir).cloned()
}

/// Runs `work`, which blocks, on a thread of its own: a check may take an hour, and the
/// background executor has few threads.
pub(crate) async fn on_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            RUNNING.fetch_sub(1, Ordering::AcqRel);
        }
    }
    let (sender, answer) = futures_channel::oneshot::channel();
    RUNNING.fetch_add(1, Ordering::AcqRel);
    let running = Running;
    let started = std::thread::Builder::new()
        .name("glint-loop".into())
        .spawn(move || {
            let done = work();
            drop(running);
            sender.send(done).ok();
        });
    if let Err(error) = started {
        log::warn!("a loop's step has no thread: {error}");
    }
    answer.await.ok()
}

/// `chat` begins as a round: the ends of its turns are no news from here on.
pub(crate) fn begins(chat: EntityId, cx: &mut App) {
    cx.default_global::<Loops>().chats.insert(chat, false);
}

/// The loop of `chat` let go of it: it is an ordinary chat, once the turn it may be in
/// (`works`) has ended.
pub(crate) fn let_go(chat: EntityId, works: bool, cx: &mut App) {
    let chats = &mut cx.default_global::<Loops>().chats;
    if works {
        chats.insert(chat, true);
    } else {
        chats.remove(&chat);
    }
}
