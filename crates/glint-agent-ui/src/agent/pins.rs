//! The chats the person pinned: the Pinned part of the list of chats, as in Claude (the
//! owner, 2026-12-29).
//!
//! - **By hand only.** A pinned chat stands where the person put it: a new pin goes to the
//!   end, and after that only dragging moves it. Nothing the chat does changes its place.
//! - **One for the app.** Every window shows the same pins in the same order. They are kept in
//!   `pinned-chats.json` in Glint's data folder, with which parts of the list are folded.
//! - **Known by its session.** A pin holds what reopening the chat needs, so a pinned chat is
//!   listed however old it is, also when its project's list no longer reaches it.

use std::path::{Path, PathBuf};

use glint_agent::Agent;
use glint_agent::history::SessionSummary;
use gpui_kit::{App, AppContext as _, Context, Task};
use serde::{Deserialize, Serialize};

use super::chats_list::Chats;
use super::rewind::KeptSession;

/// The file's name in Glint's data folder.
const FILE: &str = "pinned-chats.json";

/// A pinned chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pin {
    #[serde(flatten)]
    session: KeptSession,
    /// The project its row names.
    project: PathBuf,
    /// Its conversation was not on the disk as Glint started (moved to the Trash elsewhere):
    /// it is not listed, and comes back with its conversation.
    #[serde(skip)]
    gone: bool,
}

impl Pin {
    fn is(&self, agent: Agent, id: &str) -> bool {
        self.session.is(agent, id)
    }
}

/// A part of the list of chats under a heading, which folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The pinned chats.
    Pinned,
    /// The others.
    Recents,
    /// The chats found by what they say.
    Found,
}

/// Which parts are folded. The names in the file are the fields'.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Folded {
    /// The Pinned part, under the name it had while no other part folded.
    #[serde(default, rename = "folded")]
    pinned: bool,
    #[serde(default, rename = "recentsFolded")]
    recents: bool,
    #[serde(default, rename = "foundFolded")]
    found: bool,
}

impl Folded {
    fn part(&mut self, part: Part) -> &mut bool {
        match part {
            Part::Pinned => &mut self.pinned,
            Part::Recents => &mut self.recents,
            Part::Found => &mut self.found,
        }
    }
}

/// What the file holds.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    #[serde(flatten)]
    folded: Folded,
    #[serde(default)]
    pinned: Vec<Pin>,
}

/// The pinned chats, in the person's order. See the [module docs](self).
#[derive(Default)]
pub struct Pins {
    pins: Vec<Pin>,
    folded: Folded,
    /// Where they are kept; `None` where the account's folders are not known.
    file: Option<PathBuf>,
    /// The last write: the next one waits for it, so the newest is the one that stays.
    saving: Option<Task<()>>,
}

impl Pins {
    /// The pins kept in Glint's data folder.
    pub(super) fn load() -> Self {
        Self::load_from(glint_settings::paths::data_dir().map(|dir| dir.join(FILE)))
    }

    /// The pins kept in `file`; none when it does not read, which the log says. What is there
    /// is never written over: a file with something else in it is put aside, and one that
    /// cannot be read is left alone for this run.
    // One small file, read once as the first chat is made.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    fn load_from(mut file: Option<PathBuf>) -> Self {
        let text = match file.as_deref().map(std::fs::read_to_string) {
            Some(Ok(text)) => text,
            Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
                log::warn!("pinned chats: {error}");
                file = None;
                String::new()
            }
            _ => String::new(),
        };
        let mut kept: Kept = if text.is_empty() {
            Kept::default()
        } else {
            serde_json::from_str(&text).unwrap_or_else(|error| {
                log::warn!("pinned chats: {error}");
                if let Some(path) = &file
                    && let Err(error) = std::fs::rename(path, path.with_extension("json.unread"))
                {
                    log::warn!("pinned chats: {}: {error}", path.display());
                    file = None;
                }
                Kept::default()
            })
        };
        for pin in &mut kept.pinned {
            let path = pin.session.path();
            pin.gone = !path.as_os_str().is_empty() && !path.exists();
        }
        Self {
            pins: kept.pinned,
            folded: kept.folded,
            file,
            saving: None,
        }
    }

    /// Where `agent`'s chat `id` is among the pinned ones.
    pub fn place(&self, agent: Agent, id: &str) -> Option<usize> {
        self.pins.iter().position(|pin| pin.is(agent, id))
    }

    /// Whether `part` is folded.
    pub fn folded(&self, part: Part) -> bool {
        let mut folded = self.folded;
        *folded.part(part)
    }

    /// The pinned chats with their projects, in order, as far as Glint knows their agents and
    /// their conversations are there.
    pub fn listed(&self, cx: &App) -> Vec<(SessionSummary, PathBuf)> {
        self.pins
            .iter()
            .filter(|pin| !pin.gone)
            .filter_map(|pin| Some((pin.session.summary(cx)?, pin.project.clone())))
            .collect()
    }

    /// Puts the chat `summary` of `project` before the pinned chat `before`, or at the end.
    /// Says whether anything changed.
    fn put(
        &mut self,
        summary: &SessionSummary,
        project: &Path,
        before: Option<(Agent, &str)>,
    ) -> bool {
        if before == Some((summary.agent, summary.id.as_str())) {
            return false;
        }
        let old = self.place(summary.agent, &summary.id);
        if let Some(old) = old {
            self.pins.remove(old);
        }
        let at = before
            .and_then(|(agent, id)| self.place(agent, id))
            .unwrap_or(self.pins.len());
        let pin = Pin {
            session: KeptSession::of(summary),
            project: project.to_path_buf(),
            gone: false,
        };
        self.pins.insert(at, pin);
        old != Some(at)
    }

    fn take(&mut self, agent: Agent, id: &str) -> bool {
        let before = self.pins.len();
        self.pins.retain(|pin| !pin.is(agent, id));
        self.pins.len() != before
    }

    /// The chat `from` goes on in the session `to` (it went back in its conversation): its pin
    /// goes with it.
    pub(super) fn went_on(&mut self, agent: Agent, from: &str, to: &str) -> bool {
        if from == to || self.place(agent, to).is_some() {
            return false;
        }
        match self.pins.iter_mut().find(|pin| pin.is(agent, from)) {
            Some(pin) => {
                pin.session.went_on(to);
                true
            }
            None => false,
        }
    }

    /// The past chats `read` just now: a pin of one takes its name and its time.
    pub(super) fn read(&mut self, read: &[SessionSummary]) -> bool {
        let mut changed = false;
        for pin in &mut self.pins {
            let Some(summary) = read.iter().find(|s| pin.is(s.agent, &s.id)) else {
                continue;
            };
            let now = KeptSession::of(summary);
            if pin.gone || pin.session != now {
                pin.session = now;
                pin.gone = false;
                changed = true;
            }
        }
        changed
    }

    /// Writes them, after the write before.
    pub(super) fn save(&mut self, cx: &mut Context<Chats>) {
        let Some(file) = self.file.clone() else {
            return;
        };
        let kept = Kept {
            folded: self.folded,
            pinned: self.pins.clone(),
        };
        let before = self.saving.take();
        self.saving = Some(cx.background_spawn(async move {
            if let Some(before) = before {
                before.await;
            }
            let written = serde_json::to_string_pretty(&kept)
                .map_err(std::io::Error::from)
                .and_then(|text| glint_settings::edit::write_atomic(&file, &text));
            if let Err(error) = written {
                log::warn!("pinned chats: {}: {error}", file.display());
            }
        }));
    }
}

/// Changes the app's pins; whoever shows the list hears of it, and the file is written, when
/// `change` says something changed.
fn change(cx: &mut App, change: impl FnOnce(&mut Pins) -> bool) {
    super::chats_list::chats(cx).update(cx, |chats, cx| {
        if change(&mut chats.pins) {
            chats.pins.save(cx);
            cx.notify();
        }
    });
}

/// Pins the chat `summary` of `project` before the pinned chat `before`, or at the end; one
/// pinned already moves there.
pub fn pin(summary: &SessionSummary, project: &Path, before: Option<(Agent, &str)>, cx: &mut App) {
    change(cx, |pins| pins.put(summary, project, before));
}

/// `agent`'s chat `id` is not pinned any more: it stands among the others again.
pub fn unpin(agent: Agent, id: &str, cx: &mut App) {
    change(cx, |pins| pins.take(agent, id));
}

/// Folds `part`, or opens it.
pub fn set_folded(part: Part, folded: bool, cx: &mut App) {
    change(cx, |pins| {
        std::mem::replace(pins.folded.part(part), folded) != folded
    });
}

#[cfg(test)]
impl Pins {
    /// Claude Code's chats `ids`, pinned in this order and kept nowhere.
    pub(super) fn of(ids: &[&str]) -> Self {
        let mut pins = Self::default();
        for id in ids {
            pins.put(&tests::summary(id), Path::new("/p"), None);
        }
        pins
    }

    /// Folds `part`.
    pub(super) fn fold(&mut self, part: Part) {
        *self.folded.part(part) = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    pub(super) fn summary(id: &str) -> SessionSummary {
        SessionSummary {
            id: id.to_string(),
            title: id.to_string(),
            modified: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
            path: PathBuf::new(),
            agent: Agent::Claude,
            folder: PathBuf::from("/p"),
            branch: None,
            profile: None,
            machine: None,
        }
    }

    fn ids(pins: &Pins) -> Vec<&str> {
        pins.pins.iter().map(|pin| pin.session.id()).collect()
    }

    /// A new pin goes to the end; dragged before another, it stands there; dropped where it
    /// is, nothing changed.
    #[test]
    fn only_the_hand_moves_a_pin() {
        let mut pins = Pins::default();
        for id in ["a", "b", "c"] {
            assert!(pins.put(&summary(id), Path::new("/p"), None));
        }
        assert_eq!(ids(&pins), ["a", "b", "c"]);
        assert!(pins.put(&summary("c"), Path::new("/p"), Some((Agent::Claude, "a"))));
        assert_eq!(ids(&pins), ["c", "a", "b"]);
        assert!(!pins.put(&summary("a"), Path::new("/p"), Some((Agent::Claude, "b"))));
        assert!(!pins.put(&summary("a"), Path::new("/p"), Some((Agent::Claude, "a"))));
        assert!(!pins.put(&summary("b"), Path::new("/p"), None));
        assert_eq!(ids(&pins), ["c", "a", "b"]);
        assert!(pins.put(&summary("c"), Path::new("/p"), None));
        assert_eq!(ids(&pins), ["a", "b", "c"]);
        // Going back in a conversation starts a new session: the pin stays where it is.
        assert!(pins.went_on(Agent::Claude, "b", "b2"));
        assert_eq!(ids(&pins), ["a", "b2", "c"]);
        assert!(pins.take(Agent::Claude, "a"));
        assert!(!pins.take(Agent::Claude, "a"));
        assert_eq!(ids(&pins), ["b2", "c"]);
    }

    /// A pin whose conversation is not on the disk is not listed; its place is kept, and it is
    /// back once its conversation is read again. A file that does not read gives no pins.
    #[test]
    fn a_pin_waits_for_its_conversation() {
        let dir = glint_platform::temp::run_dir("glint-agent-ui-pins");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        let gone = SessionSummary {
            path: dir.join("gone.jsonl"),
            ..summary("gone")
        };
        let kept = Kept {
            folded: Folded {
                pinned: true,
                ..Folded::default()
            },
            pinned: [&gone, &summary("here")]
                .map(|summary| Pin {
                    session: KeptSession::of(summary),
                    project: PathBuf::from("/p"),
                    gone: false,
                })
                .to_vec(),
        };
        std::fs::write(&file, serde_json::to_string(&kept).unwrap()).unwrap();
        let mut pins = Pins::load_from(Some(file.clone()));
        let folds = [Part::Pinned, Part::Recents, Part::Found].map(|part| pins.folded(part));
        assert_eq!(folds, [true, false, false]);
        let gone_now = |pins: &Pins| pins.pins.iter().map(|pin| pin.gone).collect::<Vec<_>>();
        assert_eq!(gone_now(&pins), [true, false]);
        assert!(pins.read(std::slice::from_ref(&gone)));
        assert_eq!(gone_now(&pins), [false, false]);
        assert!(!pins.read(&[gone]), "nothing new");
        assert_eq!(ids(&pins), ["gone", "here"]);
        std::fs::write(&file, "{ not json").unwrap();
        assert!(ids(&Pins::load_from(Some(file.clone()))).is_empty());
        let aside = file.with_extension("json.unread");
        assert_eq!(std::fs::read_to_string(aside).unwrap(), "{ not json");
        std::fs::remove_dir_all(&dir).ok();
    }
}
