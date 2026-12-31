//! How many of this computer's agents run on another machine, tasks' and ordinary chats' together:
//! a machine takes only so many of them (`maxAgents`), whoever started them. The runner of each
//! project says what its tasks take ([`set_task_places`]); what chats take is read from the list of
//! live chats, and from the machine for a chat that runs there and is open in no window.

use std::collections::HashMap;

use gpui_kit::App;

use super::chats_list::{self, State, chats};
use super::paired::{self, Standing};

/// Says how many agents the runner `owner` has at work on each other machine, by its id. Every
/// other window counts anew when that changed.
pub fn set_task_places(owner: u64, places: HashMap<String, usize>, cx: &mut App) {
    let known = chats_list::chats_read(cx).and_then(|chats| chats.task_places.get(&owner));
    if known.map_or(places.is_empty(), |known| *known == places) {
        return;
    }
    chats(cx).update(cx, |chats, cx| {
        if places.is_empty() {
            chats.task_places.remove(&owner);
        } else {
            chats.task_places.insert(owner, places);
        }
        cx.notify();
    });
}

/// What this Glint knows by itself of the agents it runs on one machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Taken {
    /// Tasks' agents at work, and the chats open here that keep an agent there.
    here: usize,
    /// The records of the chats open here, on whatever machine.
    open: Vec<String>,
}

impl Taken {
    /// What is taken on the machine `id`, without the tasks of the runner `but`.
    pub(super) fn on(id: &str, but: Option<u64>, cx: &App) -> Self {
        let Some(chats) = chats_list::chats_read(cx) else {
            return Self::default();
        };
        let others = chats
            .task_places
            .iter()
            .filter(|(own, _)| Some(**own) != but);
        let tasks: usize = others.filter_map(|(_, places)| places.get(id)).sum();
        let live = || chats.shown.values();
        let there = live().filter(|chat| chat.place.as_deref() == Some(id));
        Self {
            here: tasks + there.count(),
            open: live()
                .filter(|chat| chat.machine.is_some())
                .filter_map(|chat| chat.session.clone())
                .collect(),
        }
    }

    /// How many run there, with what the machine says of chats that no window here has open
    /// (`there`, by their records): each of those keeps its agent until it is opened or let go.
    pub(super) fn with(&self, there: &[String]) -> usize {
        let not_open = there.iter().filter(|chat| !self.open.contains(chat));
        self.here + not_open.count()
    }
}

/// How many of this computer's agents run on the machine `id`, without the tasks of the runner
/// `but`: that one counts its own.
pub fn taken_on(id: &str, but: Option<u64>, cx: &App) -> usize {
    let taken = Taken::on(id, but, cx);
    let watch = paired::watch(cx);
    match watch.as_ref().and_then(|watch| watch.read(cx).standing(id)) {
        Some(Standing::Answers { chats }) => taken.with(chats),
        _ => taken.with(&[]),
    }
}

/// The chats whose agent is in the middle of its work on the machine `id`, by their titles.
pub fn chats_working_on(id: &str, cx: &App) -> Vec<String> {
    let Some(chats) = chats_list::chats_read(cx) else {
        return Vec::new();
    };
    let live = chats.live();
    let shown = live.iter().filter_map(|chat| chats.snapshot(chat));
    shown
        .filter(|chat| chat.place.as_deref() == Some(id))
        .filter(|chat| matches!(State::of(chat.activity), State::Working | State::NeedsYou))
        .filter_map(|chat| chat.title.clone())
        .collect()
}
