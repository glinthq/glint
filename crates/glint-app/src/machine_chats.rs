//! Ordinary chats on machines paired by code, as the app has them: it gives the chats their way to
//! the machines, keeps every such chat as it stands when Glint quits, and now and then ends what
//! nothing needs any more on a machine.

use std::collections::HashSet;
use std::time::Duration;

use glint_agent::remote_chat;
use glint_agent_ui::agent::chats_list;
use glint_agent_ui::agent::paired;
use glint_pickers::machines::chats::{self, Paired};
use glint_settings::settings::{MachineKind, MachineSettings};
use gpui_kit::{App, AppContext as _, Global, Task};

/// How long after the start the machines are looked at first: the windows bring their chats back
/// before that.
const FIRST_SWEEP: Duration = Duration::from_secs(60);

/// How often they are looked at while Glint runs. A machine that was away is met by one of these.
const SWEEP_EVERY: Duration = Duration::from_secs(30 * 60);

/// The clearing up that goes on while Glint runs.
struct Sweeping {
    _every: Task<()>,
}

impl Global for Sweeping {}

/// Gives the chats the app's way to the machines, and keeps them when Glint quits.
pub fn init(cx: &mut App) {
    paired::set_machines(Paired::shared(), cx);
    cx.on_app_quit(|cx| {
        keep_all(cx);
        std::future::ready(())
    })
    .detach();
}

/// Clears up on the machines from now on (the real app).
pub fn use_system(cx: &mut App) {
    let every = cx.spawn(async move |cx| {
        let mut wait = FIRST_SWEEP;
        loop {
            cx.background_executor().timer(wait).await;
            wait = SWEEP_EVERY;
            cx.update(sweep).await;
        }
    });
    cx.set_global(Sweeping { _every: every });
}

/// Every open chat on another machine is written down as it stands. Its agent there goes on.
pub fn keep_all(cx: &mut App) {
    for chat in chats_list::chats(cx).read(cx).live() {
        chat.update(cx, |chat, _| chat.keep_there());
    }
    remote_chat::flush();
}

/// Ends what nothing needs on the machines paired by code: sessions of chats that are gone, or that
/// had nothing to do when Glint closed. A Glint that never had a chat there asks nobody.
pub fn sweep(cx: &mut App) -> Task<()> {
    let machines: Vec<MachineSettings> = glint_base::config::settings(cx)
        .glint
        .machines
        .iter()
        .filter(|machine| machine.kind == MachineKind::Link)
        .cloned()
        .collect();
    let live = chats_list::chats(cx).read(cx).live();
    let open: HashSet<String> = live
        .iter()
        .filter_map(|chat| Some(chat.read(cx).session().record()?.id().to_owned()))
        .collect();
    cx.background_spawn(async move {
        if !chats::records().is_some_and(|folder| folder.is_dir()) {
            return;
        }
        for machine in machines {
            if let Err(why) = chats::sweep(&machine, &open) {
                log::info!("machines: {} was not looked at: {why}", machine.id);
            }
        }
    })
}
