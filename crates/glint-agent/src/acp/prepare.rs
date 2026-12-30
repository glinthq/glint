//! Getting an added agent ready to start: the ACP registry read when it is
//! due, where the agent was added from checked, and how it starts resolved
//! ([`launch::resolve`]). This reads the disk and may ask the network and the
//! login shell, so callers run it off the UI thread.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use glint_platform::error::Shared;

use super::launch::{self, Launch, Missing, Places, ServerEntry};
use crate::process::find_command;
use crate::registry::{self, Notes, Read, Registry};

/// Glint's folders for agents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    /// `<cache>/agents`: the registry's copy, icons and builds, all of which
    /// can be fetched again.
    pub cache: PathBuf,
    /// `<state>/agents`: what Glint notes about the added agents.
    pub state: PathBuf,
}

/// What Glint notes about the added agents is read, changed and written back
/// by one thread at a time: two chats getting their agents ready at once
/// would otherwise each write the file without the other's note.
static NOTES: Mutex<()> = Mutex::new(());

fn notes_lock() -> MutexGuard<'static, ()> {
    NOTES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notes that the agent `id` was added from `origin` (the Agents picker
/// adds it): it is held to that origin from then on.
pub fn note_added(folders: &Folders, id: &str, origin: Option<registry::Origin>) {
    let _lock = notes_lock();
    let mut notes = Notes::load(&folders.state);
    notes.added(id, origin);
    if let Err(error) = notes.save() {
        log::warn!("agents: could not note where {id} comes from: {error}");
    }
}

/// Forgets what Glint noted about the agent `id` (it was removed): added
/// again, it comes from where the registry says then.
pub fn forget(folders: &Folders, id: &str) {
    let _lock = notes_lock();
    let mut notes = Notes::load(&folders.state);
    notes.forget(id);
    if let Err(error) = notes.save() {
        log::warn!("agents: could not forget {id}: {error}");
    }
}

/// What getting an agent ready found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    /// How it starts, or what it lacks.
    pub launch: Result<Launch, Missing>,
    /// Why the registry could not be read now (its kept copy, if any, was
    /// used).
    pub registry_error: Option<Shared<registry::Error>>,
    /// `glint.agent.registry` is `""`.
    pub registry_off: bool,
}

/// Gets the agent `id` ready to start: its `entry` of `glint.agent.servers`,
/// the registry at `address` (`glint.agent.registry`), read when its copy is
/// more than an hour old, and never for an agent with its own `command`.
/// Where an agent with no note first starts from is noted (see
/// [`Notes::check`]).
pub fn prepare(
    id: &str,
    entry: &ServerEntry,
    address: &str,
    folders: &Folders,
    now: SystemTime,
) -> Prepared {
    let off = address.trim().is_empty();
    let (registry, registry_error) = if entry.command.is_some() {
        // Its own program: the kept copy only names its page.
        (
            registry::kept(&folders.cache).map(|copy| copy.registry),
            None,
        )
    } else {
        let loaded = registry::load(&folders.cache, address, Read::Starting, now);
        (loaded.for_start().cloned(), loaded.error)
    };
    let _lock = notes_lock();
    let mut notes = Notes::load(&folders.state);
    let launch = resolve_here(
        id,
        entry,
        registry.as_ref(),
        Some(&mut notes),
        &folders.cache,
    );
    // Saved whatever the start lacks: where an agent with no note comes from
    // is noted as soon as it is checked, before Node.js or uv is looked for,
    // so the registry cannot move it while the person installs them.
    if let Err(error) = notes.save() {
        log::debug!("agents: could not note where {id} comes from: {error}");
    }
    Prepared {
        launch,
        registry_error,
        registry_off: off,
    }
}

/// What the agent `id` lacks as far as the disk says, without asking the
/// network or noting anything: for a blank chat's card ("Needs Node.js",
/// "Not downloaded"). `Ok` when nothing is known to be missing.
pub fn status(
    id: &str,
    entry: &ServerEntry,
    address: &str,
    folders: &Folders,
) -> Result<(), Missing> {
    let registry = kept_registry(address, folders);
    resolve_here(id, entry, registry.as_ref(), None, &folders.cache).map(|_| ())
}

/// How the agent `id` starts for Past Chats, which starts only an agent that
/// is there: its own `command`, a build already downloaded, or an npx or uvx
/// package that started on this machine before (fetched once). The
/// registry's kept copy is read, nothing is asked of the network, and the
/// agent is held to where it was added from (nothing is noted). `None`: not
/// one to start for this.
pub fn launch_for_history(
    id: &str,
    entry: &ServerEntry,
    address: &str,
    folders: &Folders,
) -> Option<Launch> {
    let registry = kept_registry(address, folders);
    let _lock = notes_lock();
    let mut notes = Notes::load(&folders.state);
    let launch = resolve_here(
        id,
        entry,
        registry.as_ref(),
        Some(&mut notes),
        &folders.cache,
    )
    .ok()?;
    let fetches = matches!(launch.via, launch::Via::Npx | launch::Via::Uvx);
    (!fetches || notes.has_started(id)).then_some(launch)
}

/// Notes that the agent `id` started on this machine: Past Chats then asks it
/// for its sessions (it starts without a download or a first fetch).
pub fn note_started(folders: &Folders, id: &str) {
    let _lock = notes_lock();
    let mut notes = Notes::load(&folders.state);
    if notes.has_started(id) {
        return;
    }
    notes.started(id);
    if let Err(error) = notes.save() {
        log::debug!("agents: could not note that {id} started: {error}");
    }
}

/// The registry's kept copy; none while the registry is turned off (`address`, which is
/// `glint.agent.registry`, is empty), as when an agent starts.
fn kept_registry(address: &str, folders: &Folders) -> Option<Registry> {
    if address.trim().is_empty() {
        return None;
    }
    registry::kept(&folders.cache).map(|copy| copy.registry)
}

/// [`launch::resolve`] with this machine's places.
fn resolve_here(
    id: &str,
    entry: &ServerEntry,
    registry: Option<&Registry>,
    notes: Option<&mut Notes>,
    cache: &Path,
) -> Result<Launch, Missing> {
    let home = dirs::home_dir();
    let places = Places {
        system: registry::this_system(),
        home: home.as_deref(),
        cache,
        find: &find_command,
    };
    launch::resolve(id, entry, registry, notes, &places)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::Folder;
    use crate::test_server::{Reply, Server};

    /// A registry of one agent, `x`, which npx runs.
    const LISTED: &str = r#"{"agents":[{"id":"x","name":"X","version":"1.0.0","distribution":{"npx":{"package":"x@1.0.0"}}}]}"#;

    /// Glint's folders in `root`, with an old copy of the registry.
    fn folders(root: &Folder) -> Folders {
        let folders = Folders {
            cache: root.join("cache"),
            state: root.join("state"),
        };
        std::fs::create_dir_all(&folders.cache).unwrap();
        std::fs::write(folders.cache.join("registry.json"), LISTED).unwrap();
        folders
    }

    /// An agent with its own command: this test's program.
    fn own() -> (PathBuf, ServerEntry) {
        let program = std::env::current_exe().unwrap();
        let entry = ServerEntry {
            command: Some(program.display().to_string()),
            args: Some(vec!["--acp".into()]),
            ..ServerEntry::default()
        };
        (program, entry)
    }

    /// The registry is not asked for an agent with its own command, and while it is off its agents
    /// do not start, though their copy is there.
    #[test]
    fn what_starts_without_the_registry() {
        let root = Folder::new("prepare");
        let folders = folders(&root);
        let server = Server::start(|_| Reply::ok(LISTED));
        let later = SystemTime::now() + 2 * registry::REFRESH;
        let (program, entry) = own();
        let ready = prepare("my-agent", &entry, &server.url("/"), &folders, later);
        let launch = ready.launch.unwrap();
        assert_eq!(
            (launch.program, launch.args),
            (program, vec!["--acp".to_string()])
        );
        assert!(!ready.registry_off);
        assert_eq!(server.requests(), 0);
        let on = server.url("/");
        assert_eq!(status("my-agent", &entry, &on, &folders), Ok(()));
        let unlisted = status("y", &ServerEntry::default(), &on, &folders);
        assert_eq!(unlisted, Err(Missing::NotInRegistry));

        let off = prepare("x", &ServerEntry::default(), " ", &folders, later);
        let expected = Prepared {
            launch: Err(Missing::Registry),
            registry_error: None,
            registry_off: true,
        };
        assert_eq!(off, expected);
        // Its card says the same, not what the copy kept from before says.
        let card = status("x", &ServerEntry::default(), "", &folders);
        assert_eq!(card, Err(Missing::Registry));
    }

    /// Past Chats asks an agent that npx runs only once it has started here (its first start
    /// fetches the package), and one with its own command at once.
    #[cfg(unix)]
    #[test]
    fn past_chats_ask_only_an_agent_that_is_there() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = Folder::new("prepare-history");
        let folders = folders(&root);
        let npx = root.join("npx");
        std::fs::write(&npx, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&npx, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = root.to_path_buf().into_os_string();
        crate::program_path::use_source(move |_| Some(path.clone()));
        let asked_with = |id: &str, entry: &ServerEntry, address: &str| {
            launch_for_history(id, entry, address, &folders).map(|launch| launch.all_args())
        };
        let asked = |id: &str, entry: &ServerEntry| asked_with(id, entry, "https://registry");
        assert_eq!(asked("my-agent", &own().1), Some(vec!["--acp".to_string()]));
        let listed = ServerEntry::default();
        assert_eq!(asked("x", &listed), None);
        note_started(&folders, "x");
        assert_eq!(
            asked("x", &listed),
            Some(vec!["-y".to_string(), "x@1.0.0".to_string()])
        );
        // With the registry off it does not start at all, a chat's own agent does.
        assert_eq!(asked_with("x", &listed, ""), None);
        assert!(asked_with("my-agent", &own().1, "").is_some());
    }
}
