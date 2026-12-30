//! Hot reload: watch configuration files with `notify` and reload them on change.
//!
//! [`ConfigWatcher`] is the low-level piece: it watches the directories that contain the
//! target files (or their nearest existing ancestor, so a file that does not exist yet
//! is picked up once created; and the directory of a symlink's target, so a settings
//! file kept in a dotfiles repository is followed), debounces events and reports a
//! [`FileChange`] only when a file's *contents* actually changed. Detection by content
//! makes it immune to editors that save through rename, to duplicate events and to path
//! canonicalization. Debouncing waits for quiet, but never longer than
//! [`MAX_DEBOUNCE_FACTOR`] windows, so a directory with constant unrelated writes (logs)
//! cannot starve reloads.
//!
//! [`LiveConfig`] wires it to a [`SettingsStore`] and a [`Keymap`]: changes are applied
//! on the watcher thread (keeping the last good values on errors) and reported as
//! [`ConfigEvent`]s with the changed keys.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use notify::{RecursiveMode, Watcher};

use crate::keymap::{Keymap, KeymapReport};
use crate::paths::{ConfigPaths, project_settings_path};
use crate::settings::store::read_optional;
use crate::settings::{LayerKind, ReloadReport, SettingsStore};

/// Default debounce window: editors often write a file in several steps.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(75);

/// A burst of events is coalesced for at most this many debounce windows.
pub const MAX_DEBOUNCE_FACTOR: u32 = 8;

/// How many reads of an unreadable file fail in a row before it is reported: another
/// program may hold it for a moment only.
const READS_BEFORE_REPORT: u32 = 3;

/// The longest wait between two reads of an unreadable file. The wait starts at the debounce
/// window and doubles. Reading again is needed because no event comes when a program lets go
/// of a file it had locked (Windows).
const MAX_RETRY: Duration = Duration::from_secs(5);

/// A watched configuration file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConfigFile {
    /// `~/.config/glint/settings.json`
    UserSettings,
    /// `<project>/.glint/settings.json`
    ProjectSettings,
    /// `~/.config/glint/keymap.json`
    Keymap,
}

/// A file to watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchTarget {
    /// Which file this is.
    pub file: ConfigFile,
    /// Its path (it does not need to exist yet).
    pub path: PathBuf,
}

/// A file whose contents changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// Which file.
    pub file: ConfigFile,
    /// Its path.
    pub path: PathBuf,
    /// New contents; `None` when the file was deleted, or when it cannot be read
    /// ([`FileChange::unreadable`]).
    pub contents: Option<String>,
    /// Why the file, which is there, cannot be read. What it said before still holds: this
    /// is not a deleted file.
    pub unreadable: Option<String>,
}

enum Msg {
    Fs,
    /// New targets; the sender (if any) is notified once they are armed.
    SetTargets(Vec<WatchTarget>, Option<Sender<()>>),
    Stop,
}

struct Tracked {
    target: WatchTarget,
    /// The contents last read; an unreadable file keeps the ones before.
    last: Option<String>,
    /// How many reads failed in a row since the last one that did not.
    failed_reads: u32,
}

impl Tracked {
    /// Whether the last failures were reported, so that the next contents are news even when
    /// they are the ones from before.
    fn reported(&self) -> bool {
        self.failed_reads >= READS_BEFORE_REPORT
    }
}

/// How long to wait before the unreadable files are read again; `None` when every file reads.
fn retry_in(tracked: &[Tracked], debounce: Duration) -> Option<Duration> {
    tracked
        .iter()
        .map(|t| t.failed_reads)
        .filter(|failed| *failed > 0)
        .min()
        .map(|failed| {
            let doubled = 2u32.saturating_pow(failed - 1);
            debounce.saturating_mul(doubled).min(MAX_RETRY)
        })
}

/// Watches configuration files on a background thread. Dropping it stops the thread.
pub struct ConfigWatcher {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

impl ConfigWatcher {
    /// Starts watching `targets`; `on_change` runs on the watcher thread for every
    /// content change, after `debounce` of quiet.
    pub fn spawn(
        targets: Vec<WatchTarget>,
        debounce: Duration,
        on_change: impl FnMut(FileChange) + Send + 'static,
    ) -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let (ready_tx, ready_rx) = mpsc::channel::<anyhow::Result<()>>();
        let fs_tx = tx.clone();
        let thread = std::thread::Builder::new()
            .name("glint-config-watcher".into())
            .spawn(move || {
                let watcher =
                    notify::recommended_watcher(move |_event: notify::Result<notify::Event>| {
                        // Every event triggers a content check; what happened is irrelevant.
                        fs_tx.send(Msg::Fs).ok();
                    });
                let watcher = match watcher {
                    Ok(w) => w,
                    Err(e) => {
                        ready_tx
                            .send(Err(e).context("cannot create a file watcher"))
                            .ok();
                        return;
                    }
                };
                run(watcher, rx, targets, debounce, on_change, ready_tx);
            })
            .context("cannot spawn the config watcher thread")?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(ConfigWatcher {
                tx,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                if thread.join().is_err() {
                    log::warn!("a background thread panicked");
                }
                Err(e)
            }
            Err(_) => {
                if thread.join().is_err() {
                    log::warn!("a background thread panicked");
                }
                Err(anyhow::anyhow!(
                    "config watcher thread exited during startup"
                ))
            }
        }
    }

    /// Replaces the watched files (for example when a project is opened). The current
    /// contents become the baseline; no change is reported for them. Returns once the
    /// new files are watched, so a write made after this call is always reported (and
    /// no change of a file that was dropped is reported after it).
    pub fn set_targets(&self, targets: Vec<WatchTarget>) {
        let (ack_tx, ack_rx) = mpsc::channel();
        if self.tx.send(Msg::SetTargets(targets, Some(ack_tx))).is_ok() {
            // An error means the watcher thread is gone; nothing to wait for.
            ack_rx.recv().ok();
        }
    }
}

impl Drop for ConfigWatcher {
    fn drop(&mut self) {
        self.tx.send(Msg::Stop).ok();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("a background thread panicked");
        }
    }
}

/// The directory to watch for `file`: its parent, or the nearest existing ancestor.
fn watch_dir(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent()?;
    loop {
        if dir.is_dir() {
            return Some(dir.to_path_buf());
        }
        dir = dir.parent()?;
    }
}

/// The directories to watch for `file`: [`watch_dir`] of the path itself and, when it is
/// a symbolic link, of the file it resolves to (edits there do not touch the link's
/// directory).
fn watch_dirs(file: &Path) -> impl Iterator<Item = PathBuf> {
    let is_link = fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink());
    let resolved = is_link
        .then(|| fs::canonicalize(file).ok())
        .flatten()
        .and_then(|target| watch_dir(&target));
    watch_dir(file).into_iter().chain(resolved)
}

/// Watches exactly the directories `tracked` needs. Returns `true` when a directory was
/// added (events inside it before this point were missed, so callers re-check).
fn rearm(
    watcher: &mut notify::RecommendedWatcher,
    tracked: &[Tracked],
    armed: &mut BTreeSet<PathBuf>,
) -> bool {
    let wanted: BTreeSet<PathBuf> = tracked
        .iter()
        .flat_map(|t| watch_dirs(&t.target.path))
        .collect();
    for old in armed.difference(&wanted) {
        if let Err(e) = watcher.unwatch(old) {
            log::debug!("unwatch {}: {e}", old.display());
        }
    }
    let mut added = false;
    for new in wanted.difference(armed) {
        match watcher.watch(new, RecursiveMode::NonRecursive) {
            Ok(()) => added = true,
            Err(e) => log::warn!("cannot watch {}: {e}", new.display()),
        }
    }
    *armed = wanted;
    added
}

fn check(tracked: &mut [Tracked], on_change: &mut impl FnMut(FileChange)) {
    for t in tracked {
        let change = |contents, unreadable| FileChange {
            file: t.target.file,
            path: t.target.path.clone(),
            contents,
            unreadable,
        };
        match read_optional(&t.target.path) {
            Ok(now) => {
                if now != t.last || t.reported() {
                    on_change(change(now.clone(), None));
                }
                t.last = now;
                t.failed_reads = 0;
            }
            Err(error) => {
                t.failed_reads = t.failed_reads.saturating_add(1);
                if t.failed_reads == READS_BEFORE_REPORT {
                    log::warn!("cannot read {}: {error}", t.target.path.display());
                    on_change(change(None, Some(error.to_string())));
                }
            }
        }
    }
}

fn baseline(targets: Vec<WatchTarget>) -> Vec<Tracked> {
    targets
        .into_iter()
        .map(|target| {
            let read = read_optional(&target.path);
            Tracked {
                // Who loads the baseline reports an unreadable file; here it is read again.
                failed_reads: if read.is_err() {
                    READS_BEFORE_REPORT
                } else {
                    0
                },
                last: read.ok().flatten(),
                target,
            }
        })
        .collect()
}

fn run(
    mut watcher: notify::RecommendedWatcher,
    rx: Receiver<Msg>,
    targets: Vec<WatchTarget>,
    debounce: Duration,
    mut on_change: impl FnMut(FileChange),
    ready: Sender<anyhow::Result<()>>,
) {
    let mut tracked = baseline(targets);
    let mut armed = BTreeSet::new();
    rearm(&mut watcher, &tracked, &mut armed);
    // Only now is every later write guaranteed to be noticed.
    ready.send(Ok(())).ok();
    drop(ready);
    let retarget = |targets: Vec<WatchTarget>,
                    ack: Option<Sender<()>>,
                    watcher: &mut notify::RecommendedWatcher,
                    armed: &mut BTreeSet<PathBuf>| {
        let tracked = baseline(targets);
        rearm(watcher, &tracked, armed);
        if let Some(ack) = ack {
            ack.send(()).ok();
        }
        tracked
    };
    let max_wait = debounce.saturating_mul(MAX_DEBOUNCE_FACTOR);
    loop {
        let message = match retry_in(&tracked, debounce) {
            Some(wait) => rx.recv_timeout(wait),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match message {
            Err(RecvTimeoutError::Disconnected) | Ok(Msg::Stop) => return,
            Err(RecvTimeoutError::Timeout) => {
                check(&mut tracked, &mut on_change);
                continue;
            }
            Ok(Msg::SetTargets(targets, ack)) => {
                tracked = retarget(targets, ack, &mut watcher, &mut armed);
                continue;
            }
            Ok(Msg::Fs) => {}
        }
        // Debounce: wait until the file system is quiet, but not forever.
        let deadline = Instant::now() + max_wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(debounce.min(left)) {
                Ok(Msg::Fs) => {}
                Ok(Msg::SetTargets(targets, ack)) => {
                    tracked = retarget(targets, ack, &mut watcher, &mut armed);
                }
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
        check(&mut tracked, &mut on_change);
        // Directories may have appeared (or vanished) since the last arm.
        if rearm(&mut watcher, &tracked, &mut armed) {
            check(&mut tracked, &mut on_change);
        }
    }
}

/// A reload applied by [`LiveConfig`].
#[derive(Clone, Debug, PartialEq)]
pub enum ConfigEvent {
    /// A settings layer was reloaded.
    Settings {
        /// Which layer.
        layer: LayerKind,
        /// Changed keys and diagnostics.
        report: ReloadReport,
    },
    /// The keymap was rebuilt (user file changed or `glint.keymap.preset` changed).
    Keymap {
        /// Diagnostics of `keymap.json`.
        report: KeymapReport,
    },
}

/// Settings + keymap kept in sync with the files on disk.
///
/// ```no_run
/// use glint_settings::paths::ConfigPaths;
/// use glint_settings::watch::LiveConfig;
/// let paths = ConfigPaths::user().expect("home directory");
/// let (live, initial) = LiveConfig::start(&paths, None).expect("watcher");
/// for event in initial { println!("{event:?}"); }
/// // Later, e.g. on a background executor:
/// for event in live.events().try_iter() { println!("reloaded: {event:?}"); }
/// let font_size = live.settings().read().unwrap().settings().editor.font_size;
/// ```
pub struct LiveConfig {
    settings: Arc<RwLock<SettingsStore>>,
    keymap: Arc<RwLock<Keymap>>,
    paths: ConfigPaths,
    events: Receiver<ConfigEvent>,
    watcher: ConfigWatcher,
}

impl LiveConfig {
    /// Loads the user (and project) files, then watches them with
    /// [`DEFAULT_DEBOUNCE`]. Returns the initial load reports (diagnostics to show).
    pub fn start(
        paths: &ConfigPaths,
        project_root: Option<&Path>,
    ) -> anyhow::Result<(Self, Vec<ConfigEvent>)> {
        Self::start_with_debounce(paths, project_root, DEFAULT_DEBOUNCE)
    }

    /// [`LiveConfig::start`] with a custom debounce window.
    pub fn start_with_debounce(
        paths: &ConfigPaths,
        project_root: Option<&Path>,
        debounce: Duration,
    ) -> anyhow::Result<(Self, Vec<ConfigEvent>)> {
        let settings = Arc::new(RwLock::new(SettingsStore::new()));
        let keymap = Arc::new(RwLock::new(Keymap::default()));
        let (tx, events) = mpsc::channel();
        // Watch first, then load: a write racing with startup is either already in the
        // loaded text or reported by the watcher (possibly both, which is harmless).
        let watcher = ConfigWatcher::spawn(
            targets(paths, project_root),
            debounce,
            applier(Arc::clone(&settings), Arc::clone(&keymap), tx),
        )?;
        let mut initial = Vec::new();
        {
            let mut store = settings.write().unwrap_or_else(PoisonError::into_inner);
            initial.push(ConfigEvent::Settings {
                layer: LayerKind::User,
                report: store.load_file(LayerKind::User, paths.settings()),
            });
            if let Some(root) = project_root {
                initial.push(ConfigEvent::Settings {
                    layer: LayerKind::Project,
                    report: store.set_project_root(Some(root)),
                });
            }
            let mut keymap = keymap.write().unwrap_or_else(PoisonError::into_inner);
            keymap.set_preset(store.settings().glint.keymap_preset);
            let path = paths.keymap();
            initial.push(ConfigEvent::Keymap {
                report: match read_optional(&path) {
                    Ok(text) => keymap.set_user_text(&text.unwrap_or_default()),
                    Err(error) => keymap.keep_unreadable(&path, &error.to_string()),
                },
            });
        }
        Ok((
            LiveConfig {
                settings,
                keymap,
                paths: paths.clone(),
                events,
                watcher,
            },
            initial,
        ))
    }

    /// The shared settings store.
    pub fn settings(&self) -> &Arc<RwLock<SettingsStore>> {
        &self.settings
    }

    /// The shared keymap.
    pub fn keymap(&self) -> &Arc<RwLock<Keymap>> {
        &self.keymap
    }

    /// Reload events, in order.
    pub fn events(&self) -> &Receiver<ConfigEvent> {
        &self.events
    }

    /// Opens or closes a project: loads its `.glint/settings.json` and watches it.
    ///
    /// Waits for the watcher thread to switch files, so do not call it while holding
    /// the [`LiveConfig::settings`] or [`LiveConfig::keymap`] lock.
    pub fn set_project_root(&self, root: Option<&Path>) -> ReloadReport {
        // Watch first, then load (as in `start`): a write racing with the switch is
        // either in the loaded text or reported by the watcher, and the old project's
        // file can no longer be applied once `set_targets` returns.
        self.watcher.set_targets(targets(&self.paths, root));
        self.settings
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .set_project_root(root)
    }
}

fn targets(paths: &ConfigPaths, project_root: Option<&Path>) -> Vec<WatchTarget> {
    let mut out = vec![
        WatchTarget {
            file: ConfigFile::UserSettings,
            path: paths.settings(),
        },
        WatchTarget {
            file: ConfigFile::Keymap,
            path: paths.keymap(),
        },
    ];
    if let Some(root) = project_root {
        out.push(WatchTarget {
            file: ConfigFile::ProjectSettings,
            path: project_settings_path(root),
        });
    }
    out
}

fn applier(
    settings: Arc<RwLock<SettingsStore>>,
    keymap: Arc<RwLock<Keymap>>,
    tx: Sender<ConfigEvent>,
) -> impl FnMut(FileChange) + Send + 'static {
    move |change: FileChange| {
        let text = change.contents.as_deref();
        match change.file {
            ConfigFile::UserSettings | ConfigFile::ProjectSettings => {
                let layer = if change.file == ConfigFile::UserSettings {
                    LayerKind::User
                } else {
                    LayerKind::Project
                };
                let (report, preset) = {
                    let mut store = settings.write().unwrap_or_else(PoisonError::into_inner);
                    let report = match (&change.unreadable, text) {
                        (Some(error), _) => store.keep_unreadable(layer, &change.path, error),
                        (None, Some(text)) => store.set_text(layer, text),
                        (None, None) => store.clear(layer),
                    };
                    (report, store.settings().glint.keymap_preset)
                };
                let preset_changed = report
                    .changed_keys
                    .iter()
                    .any(|k| k == "glint.keymap.preset");
                tx.send(ConfigEvent::Settings { layer, report }).ok();
                if preset_changed {
                    let report = {
                        let mut keymap = keymap.write().unwrap_or_else(PoisonError::into_inner);
                        keymap.set_preset(preset);
                        KeymapReport {
                            diagnostics: keymap.diagnostics().to_vec(),
                            kept_last_good: false,
                        }
                    };
                    tx.send(ConfigEvent::Keymap { report }).ok();
                }
            }
            ConfigFile::Keymap => {
                let report = {
                    let mut keymap = keymap.write().unwrap_or_else(PoisonError::into_inner);
                    match &change.unreadable {
                        Some(error) => keymap.keep_unreadable(&change.path, error),
                        None => keymap.set_user_text(text.unwrap_or("")),
                    }
                };
                tx.send(ConfigEvent::Keymap { report }).ok();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeymapPreset;
    use crate::test_support::TempDir;
    use glint_platform::timing::HANG_GUARD;

    fn next_event(rx: &Receiver<ConfigEvent>) -> ConfigEvent {
        rx.recv_timeout(HANG_GUARD)
            .expect("a config event within the timeout")
    }

    /// Saves a file the way Glint's own saves do ([`crate::edit::write_atomic`]): a
    /// check reads either the old contents or the new ones. A truncating `fs::write`
    /// leaves the file empty for a moment. A check that runs in that moment (the
    /// re-check right after a new directory is watched, or any check under load)
    /// rightly reports the empty file as a change of its own, ahead of the change the
    /// test waits for, and the test then looks at the wrong reload. So every write to a
    /// file a running watcher tracks goes through here; `TempDir::write` is for
    /// fixtures written before the watcher starts and for files it does not track.
    #[track_caller]
    fn save(path: &Path, contents: &str) {
        crate::edit::write_atomic(path, contents).expect("save the file");
    }

    /// As [`save`], for bytes that are no UTF-8 text.
    #[track_caller]
    fn save_bytes(path: &Path, bytes: &[u8]) {
        let beside = path.with_extension("new");
        std::fs::write(&beside, bytes).expect("write beside the file");
        std::fs::rename(&beside, path).expect("put it in place");
    }

    #[test]
    fn unreadable_settings_keep_the_last_values() {
        let dir = TempDir::new("watch-unreadable");
        let path = dir.write("cfg/settings.json", "{ \"editor.fontSize\": 21 }");
        let paths = ConfigPaths::new(dir.path().join("cfg"));
        let (live, _) = LiveConfig::start(&paths, None).expect("live");
        let size = || live.settings().read().unwrap().settings().editor.font_size;
        assert_eq!(size(), 21.0);
        save_bytes(&path, &[0xff, 0xfe, b'{', 0, b'}', 0]);
        let ConfigEvent::Settings { report, .. } = next_event(live.events()) else {
            panic!("the settings file is reported");
        };
        assert_eq!(size(), 21.0, "settings went back to their defaults");
        assert!(report.kept_last_good, "{report:?}");
        assert_eq!(report.diagnostics.len(), 1, "{report:?}");
        // The same text as before is news now: it takes the problem away.
        save(&path, "{ \"editor.fontSize\": 21 }");
        let ConfigEvent::Settings { report, .. } = next_event(live.events()) else {
            panic!("the settings file is reported");
        };
        assert!(report.diagnostics.is_empty(), "{report:?}");
        assert_eq!(size(), 21.0);
        // A file that is gone is no unreadable one.
        std::fs::remove_file(&path).expect("delete");
        next_event(live.events());
        assert_ne!(size(), 21.0);
    }

    #[test]
    fn an_unreadable_keymap_keeps_the_last_bindings() {
        let dir = TempDir::new("watch-unreadable-keymap");
        let rules = r#"[{ "key": "ctrl+1", "command": "a.b" }]"#;
        let path = dir.write("cfg/keymap.json", rules);
        let paths = ConfigPaths::new(dir.path().join("cfg"));
        let (live, _) = LiveConfig::start(&paths, None).expect("live");
        let keys = || {
            let keymap = live.keymap().read().expect("lock");
            keymap.primary_keys("a.b").map(|keys| keys.to_vscode())
        };
        assert_eq!(keys().as_deref(), Some("ctrl+1"));
        save_bytes(&path, &[0xff, 0xfe, b'[', 0, b']', 0]);
        let ConfigEvent::Keymap { report } = next_event(live.events()) else {
            panic!("the keymap is reported");
        };
        assert!(report.kept_last_good, "{report:?}");
        assert_eq!(keys().as_deref(), Some("ctrl+1"));
    }

    /// Another program holds the file for a moment: nobody hears of it, and what the file
    /// says then is read although no event comes.
    #[test]
    fn a_short_failure_to_read_is_not_reported() {
        let dir = TempDir::new("watch-short-failure");
        let path = dir.write("settings.json", "{}");
        let mut tracked = baseline(vec![WatchTarget {
            file: ConfigFile::UserSettings,
            path: path.clone(),
        }]);
        let debounce = Duration::from_millis(10);
        let mut seen = Vec::new();
        assert_eq!(retry_in(&tracked, debounce), None);
        std::fs::write(&path, [0xff]).expect("write");
        check(&mut tracked, &mut |change| seen.push(change));
        assert_eq!(retry_in(&tracked, debounce), Some(debounce));
        std::fs::write(&path, "{ }").expect("write");
        check(&mut tracked, &mut |change| seen.push(change));
        assert_eq!(retry_in(&tracked, debounce), None);
        let seen: Vec<_> = seen
            .into_iter()
            .map(|c| (c.contents, c.unreadable))
            .collect();
        assert_eq!(seen, [(Some("{ }".to_owned()), None)]);
    }

    /// A watcher of `files`, and what each next change is: the file's path and text.
    fn watch(
        files: &[(ConfigFile, &Path)],
    ) -> (
        ConfigWatcher,
        impl Fn() -> (PathBuf, Option<String>) + use<>,
    ) {
        let (tx, changes) = mpsc::channel();
        let send = move |change: FileChange| {
            tx.send((change.path, change.contents)).ok();
        };
        let watcher = ConfigWatcher::spawn(targets(files), Duration::from_millis(30), send);
        let next = move || changes.recv_timeout(HANG_GUARD).expect("a change");
        (watcher.expect("watcher"), next)
    }

    fn targets(files: &[(ConfigFile, &Path)]) -> Vec<WatchTarget> {
        let targets = files.iter().map(|&(file, path)| WatchTarget {
            file,
            path: path.to_path_buf(),
        });
        targets.collect()
    }

    /// Their folder need not be there yet. A file saved as it was is no change, and another file
    /// beside it is none.
    #[test]
    fn watcher_reports_content_changes_only() {
        let dir = TempDir::new("watch");
        let settings = dir.path().join("cfg/settings.json");
        let keymap = dir.path().join("cfg/keymap.json");
        let files = [
            (ConfigFile::UserSettings, settings.as_path()),
            (ConfigFile::Keymap, keymap.as_path()),
        ];
        let (_watcher, next) = watch(&files);
        save(&settings, "{ }");
        assert_eq!(next(), (settings.clone(), Some("{ }".into())));
        save(&settings, "{ }");
        dir.write("cfg/other.json", "{}");
        // Settings are looked at before the keymap, so they would be the next change.
        save(&keymap, "[]");
        assert_eq!(next(), (keymap.clone(), Some("[]".into())));
        fs::remove_file(&settings).expect("delete");
        assert_eq!(next(), (settings, None));
        // Many editors empty the file and write it where it is; a look in between reads no text.
        fs::write(&keymap, "[ ]").expect("save in place");
        let saved = (keymap, Some("[ ]".into()));
        while next() != saved {}
    }

    #[test]
    fn constant_unrelated_writes_do_not_starve_reloads() {
        let dir = TempDir::new("watch-noise");
        let path = dir.write("cfg/settings.json", "{}");
        let (_watcher, next) = watch(&[(ConfigFile::UserSettings, &path)]);
        let log = dir.path().join("cfg/noise.log");
        // Let go of when the test ends, passed or failed: the noise ends then.
        let (_noise, over) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            while over.try_recv() == Err(mpsc::TryRecvError::Empty) {
                fs::write(&log, "noise").ok();
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        save(&path, "{ }");
        assert_eq!(next().1.as_deref(), Some("{ }"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_files_are_followed() {
        let dir = TempDir::new("watch-link");
        let real = dir.write("dotfiles/settings.json", "{}");
        let link = dir
            .write("config/other.json", "")
            .with_file_name("settings.json");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        let (_watcher, next) = watch(&[(ConfigFile::UserSettings, &link)]);
        // The file itself, as an editor opened in the dotfiles repository saves it.
        save(&real, "{ }");
        assert_eq!(next(), (link, Some("{ }".into())));
    }

    /// The closed project's file says nothing once another project's is watched.
    #[test]
    fn retargeting_is_synchronous() {
        let dir = TempDir::new("watch-retarget");
        let closed = dir.write("a/settings.json", "{}");
        let opened = dir.write("b/settings.json", "{}");
        let (watcher, next) = watch(&[(ConfigFile::ProjectSettings, &closed)]);
        watcher.set_targets(targets(&[(ConfigFile::ProjectSettings, &opened)]));
        save(&closed, "{ }");
        for text in ["{ }", "{  }"] {
            save(&opened, text);
            assert_eq!(next(), (opened.clone(), Some(text.into())));
        }
    }

    #[test]
    fn live_config_reloads_and_keeps_last_good() {
        let dir = TempDir::new("live");
        let paths = ConfigPaths::new(dir.path().join("glint"));
        dir.write("glint/settings.json", "{ \"editor.fontSize\": 14 }");
        let project = dir.path().join("proj");
        std::fs::create_dir_all(&project).expect("project dir");

        let (live, initial) =
            LiveConfig::start_with_debounce(&paths, Some(&project), Duration::from_millis(30))
                .expect("start");
        assert_eq!(initial.len(), 3);
        let font = |live: &LiveConfig| {
            live.settings()
                .read()
                .map(|s| s.settings().editor.font_size)
                .unwrap_or_default()
        };
        assert_eq!(font(&live), 14.0);

        // Valid change → changed keys.
        save(
            &paths.settings(),
            "{ \"editor.fontSize\": 16, \"editor.tabSize\": 2 }",
        );
        match next_event(live.events()) {
            ConfigEvent::Settings { layer, report } => {
                assert_eq!(layer, LayerKind::User);
                assert_eq!(
                    report.changed_keys,
                    vec!["editor.fontSize", "editor.tabSize"]
                );
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(font(&live), 16.0);

        // Broken file → error with position, last good values kept.
        save(&paths.settings(), "{\n  \"editor.fontSize\": 18,,\n}");
        match next_event(live.events()) {
            ConfigEvent::Settings { report, .. } => {
                assert!(report.kept_last_good);
                assert_eq!(report.diagnostics[0].position.line, 2);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(font(&live), 16.0);

        // Project file appears inside a directory that did not exist.
        save(
            &project_settings_path(&project),
            "{ \"editor.tabSize\": 8 }",
        );
        match next_event(live.events()) {
            ConfigEvent::Settings { layer, report } => {
                assert_eq!(layer, LayerKind::Project);
                assert_eq!(report.changed_keys, vec!["editor.tabSize"]);
            }
            other => panic!("unexpected {other:?}"),
        }

        // Keymap file and preset switch.
        save(
            &paths.keymap(),
            r#"[{ "key": "ctrl+t", "command": "workbench.action.terminal.new" }]"#,
        );
        assert!(matches!(
            next_event(live.events()),
            ConfigEvent::Keymap { .. }
        ));
        let keymap = live.keymap();
        let keys = |command: &str| {
            let keymap = keymap.read().expect("the keymap");
            keymap.primary_keys(command).map(|keys| keys.to_vscode())
        };
        let shown = keys("workbench.action.terminal.new");
        assert_eq!(shown.as_deref(), Some("ctrl+t"));

        save(
            &paths.settings(),
            r#"{ "glint.keymap.preset": "jetbrains" }"#,
        );
        assert!(matches!(
            next_event(live.events()),
            ConfigEvent::Settings { .. }
        ));
        assert!(matches!(
            next_event(live.events()),
            ConfigEvent::Keymap { .. }
        ));
        assert_eq!(
            live.keymap().read().map(|k| k.preset()).ok(),
            Some(KeymapPreset::Jetbrains)
        );

        // Closing the project drops its layer.
        let report = live.set_project_root(None);
        assert_eq!(report.changed_keys, vec!["editor.tabSize"]);
    }
}
