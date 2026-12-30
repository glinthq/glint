//! Updates in the app: when Glint looks for a new version, and what it shows.
//!
//! As VS Code: a new version is found in the background (`update.mode`),
//! downloaded, checked against the release key and put in place of the app
//! while it runs (`glint-update`); the title bar then offers "Update" and a
//! notification "Restart", and the next start, asked for or not, is the new
//! version. "Check for Updates…" does the same on demand and always answers.
//!
//! A build updates itself when it was made for it: packaged the way its system
//! installs Glint (`Glint.app` on macOS, the `glint.app` folder of `install.sh`
//! on Linux, the installer's folder on Windows; `glint_update::Installation`),
//! with the feed's URL and the release key's public half compiled in
//! (`GLINT_UPDATE_URL`, `GLINT_UPDATE_PUBLIC_KEY`; see `docs/RELEASING.md`). A
//! `cargo run` build says so when asked and otherwise stays quiet.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glint_platform::num::saturate;
use glint_settings::settings::UpdateMode;
use glint_update::notes::Notes;
use glint_update::{Installation, Progress, Release, Source, Version, install};
use gpui_kit::{App, AppContext as _, Global, SharedString, Task};

use crate::notes_page::NotesPage;
use crate::notifications::Notification;

/// "Check for Updates…".
pub const CHECK_COMMAND: &str = "update.checkForUpdate";
/// "Restart to Update".
pub const RESTART_COMMAND: &str = "update.restartToUpdate";
/// "Show Release Notes".
pub const NOTES_COMMAND: &str = "update.showCurrentReleaseNotes";

/// The first look happens this long after start (startup stays undisturbed).
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(30);
/// Then once in this long.
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
/// How often a download's progress is read for the title bar.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Where this build updates from and what it replaces.
#[derive(Clone, Debug)]
pub struct Setup {
    /// The copy of Glint on disk that an update replaces
    /// (`/Applications/Glint.app`, `~/.local/glint.app`, the installer's folder).
    pub installation: Installation,
    /// The feed and the release key.
    pub source: Source,
    /// Where downloads and unpacked versions go until they are installed.
    pub work_dir: PathBuf,
}

impl Setup {
    /// The setup compiled into this build, when it runs as a packaged app.
    fn of_this_build() -> Option<Self> {
        let feed_url = option_env!("GLINT_UPDATE_URL").filter(|url| !url.is_empty())?;
        let public_key = option_env!("GLINT_UPDATE_PUBLIC_KEY")?.parse().ok()?;
        let installation = install::running_installation()?;
        Some(Self {
            installation,
            source: Source {
                feed_url: feed_url.to_owned(),
                public_key,
                user_agent: format!("Glint/{}", env!("CARGO_PKG_VERSION")),
            },
            work_dir: work_dir()?,
        })
    }
}

/// Where a download waits to be installed: `updates` in Glint's cache folder
/// (`glint_settings::paths::cache_dir`, inside `GLINT_DATA_DIR` when that is set).
fn work_dir() -> Option<PathBuf> {
    glint_settings::paths::cache_dir().map(|dir| dir.join("updates"))
}

/// What is going on right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Activity {
    #[default]
    Idle,
    Checking,
    Downloading {
        version: Version,
        received: u64,
        total: u64,
    },
    Installing {
        version: Version,
    },
}

/// A version that is installed on disk and runs from the next start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyUpdate {
    /// The version.
    pub version: Version,
    /// The page about it.
    pub notes_url: Option<String>,
    /// The release notes its bundle carries, cut to its version (`None` for a
    /// release packed before bundles carried them).
    pub notes: Option<Notes>,
}

/// What the title bar shows about updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Nothing.
    Quiet,
    /// A version is on its way: `percent` of it is here.
    Downloading {
        /// The version.
        version: Version,
        /// 0–100.
        percent: u8,
    },
    /// A downloaded version is being put in place.
    Installing {
        /// The version.
        version: Version,
    },
    /// A new version is installed; a restart runs it.
    Ready {
        /// The version.
        version: Version,
    },
}

/// The app's update state.
pub struct Updater {
    setup: Option<Setup>,
    running: Version,
    activity: Activity,
    ready: Option<ReadyUpdate>,
    /// The version the user was already told cannot be installed here.
    warned: Option<Version>,
    progress: Option<Arc<Progress>>,
    task: Option<Task<()>>,
    poll: Option<Task<()>>,
    schedule: Option<Task<()>>,
}

impl Global for Updater {}

impl Updater {
    fn new(setup: Option<Setup>, running: Version) -> Self {
        Self {
            setup,
            running,
            activity: Activity::Idle,
            ready: None,
            warned: None,
            progress: None,
            task: None,
            poll: None,
            schedule: None,
        }
    }

    /// What the title bar shows.
    pub fn status(&self) -> Status {
        match &self.activity {
            Activity::Downloading {
                version,
                received,
                total,
            } => Status::Downloading {
                version: version.clone(),
                percent: percent(*received, *total),
            },
            Activity::Installing { version } => Status::Installing {
                version: version.clone(),
            },
            Activity::Idle | Activity::Checking => match &self.ready {
                Some(ready) => Status::Ready {
                    version: ready.version.clone(),
                },
                None => Status::Quiet,
            },
        }
    }

    /// The version on disk: the installed update, or the one that runs.
    fn installed(&self) -> Version {
        self.ready
            .as_ref()
            .map_or_else(|| self.running.clone(), |ready| ready.version.clone())
    }

    fn busy(&self) -> bool {
        self.activity != Activity::Idle
    }
}

/// 0–100, and 100 only when everything is here.
fn percent(received: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let percent = saturate::<u8>(received.min(total) as u128 * 100 / total as u128);
    if received < total {
        percent.min(99)
    } else {
        100
    }
}

/// The version of this build.
pub fn running_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// What the title bar shows about updates (quiet before [`init`]).
pub fn status(cx: &App) -> Status {
    cx.try_global::<Updater>()
        .map_or(Status::Quiet, Updater::status)
}

fn mode(cx: &App) -> UpdateMode {
    crate::config::settings(cx).workbench.update_mode
}

/// Starts updates for this run: cleans up after an interrupted install, says
/// when this start is a new version, and looks for the next one on
/// `update.mode`'s schedule. Call once a window is open.
pub fn init(cx: &mut App) {
    init_with(Setup::of_this_build(), running_version(), cx);
}

/// [`init`] with a given setup (tests install one that points at a local feed).
// Removes an unfinished update's work folder at start, before an update check may write there; it
// is usually absent.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
pub fn init_with(setup: Option<Setup>, running: Version, cx: &mut App) {
    if let Some(setup) = &setup {
        install::clean_leftovers(&setup.installation);
        if let Err(error) = std::fs::remove_dir_all(&setup.work_dir)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", setup.work_dir);
        }
    }
    let updatable = setup.is_some();
    match &setup {
        Some(setup) => log::info!(
            "update: {} at {} updates from {}",
            running,
            setup.installation.root.display(),
            setup.source.feed_url
        ),
        None => log::info!("update: this build does not update itself"),
    }
    cx.set_global(Updater::new(setup, running.clone()));
    announce_update(&running, cx);
    if updatable {
        schedule(cx);
    }
}

/// Tells the user, once, that this start runs a newer version than the last.
fn announce_update(running: &Version, cx: &mut App) {
    let current = running.to_string();
    let mut previous = None;
    let flags = crate::persistence::update_flags(|flags| {
        previous = flags.last_version.replace(current.clone());
        // What this version came from, for the notes' "Updated from" and New.
        // A version installed over a newer one did not come as an update, so
        // what an earlier update came from says nothing about it.
        match previous.as_deref().and_then(|v| Version::parse(v).ok()) {
            Some(older) if older < *running => flags.updated_from = Some(older.to_string()),
            Some(newer) if newer > *running => flags.updated_from = None,
            _ => {}
        }
        // Notes of a version that is not this one are of no use any more.
        if flags
            .release_notes
            .as_ref()
            .is_some_and(|(v, _)| *v != current)
        {
            flags.release_notes = None;
        }
    });
    let flags = match flags {
        Ok(flags) => flags,
        Err(error) => {
            log::warn!("state.json: {error}");
            return;
        }
    };
    let updated = previous
        .as_deref()
        .and_then(|v| Version::parse(v).ok())
        .is_some_and(|previous| previous < *running);
    if updated
        && crate::config::settings(cx)
            .workbench
            .update_show_release_notes
    {
        let updated_from = flags
            .updated_from
            .as_deref()
            .and_then(|v| Version::parse(v).ok());
        match notes_page(running, None, updated_from) {
            // Once, in the window the person is in: what this version brought.
            Some(page) => open_notes(page, cx),
            None => notify(
                updated_notification(running, flags.release_notes.is_some()),
                cx,
            ),
        }
    }
}

/// `CHANGELOG.md` as this build was made with it.
const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

/// The release notes compiled into this build, every version in them (a test
/// keeps the file well formed and holding this build's version).
pub fn embedded_notes() -> Notes {
    glint_update::notes::parse(CHANGELOG).unwrap_or_else(|error| {
        log::warn!("CHANGELOG.md: {error:#}");
        Notes::default()
    })
}

/// What the Release Notes tab shows: the waiting update's notes when its bundle
/// had them, this build's otherwise; the update's version, or the running one,
/// selected. `None` when the notes lack the running version.
pub fn notes_page(
    running: &Version,
    ready: Option<&ReadyUpdate>,
    updated_from: Option<Version>,
) -> Option<NotesPage> {
    let updated_from = updated_from.filter(|from| from < running);
    if let Some(ready) = ready
        && let Some(notes) = &ready.notes
        && notes.get(&ready.version).is_some()
    {
        return Some(NotesPage::new(
            notes.clone(),
            running.clone(),
            Some(ready.version.clone()),
            updated_from,
            ready.version.clone(),
        ));
    }
    let notes = embedded_notes().up_to(running);
    notes.get(running)?;
    Some(NotesPage::new(
        notes,
        running.clone(),
        None,
        updated_from,
        running.clone(),
    ))
}

/// The version item at the right end of the status bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionItem {
    /// `v0.3.0`: the version that runs.
    pub label: SharedString,
    /// An installed update that waits for a restart (the item shows a dot).
    pub waiting: Option<Version>,
    /// What the pointer shows over it.
    pub tooltip: SharedString,
}

/// The version item for `running`, with `waiting` installed beside it.
pub fn version_item(running: &Version, waiting: Option<&Version>) -> VersionItem {
    VersionItem {
        label: format!("v{running}").into(),
        waiting: waiting.cloned(),
        tooltip: match waiting {
            Some(new) => format!("Glint {new} is installed. Restart to use it.").into(),
            None => "Release Notes".into(),
        },
    }
}

/// The status bar's version item, or `None` with `workbench.statusBar.version`
/// off.
pub fn status_version(cx: &App) -> Option<VersionItem> {
    if !crate::config::settings(cx).workbench.status_bar_version {
        return None;
    }
    let updater = cx.try_global::<Updater>();
    let running = updater.map_or_else(running_version, |u| u.running.clone());
    let waiting = updater.and_then(|u| u.ready.as_ref()).map(|r| &r.version);
    Some(version_item(&running, waiting))
}

/// The update installed on disk that a restart runs, if any.
pub fn ready(cx: &App) -> Option<ReadyUpdate> {
    cx.try_global::<Updater>().and_then(|u| u.ready.clone())
}

fn schedule(cx: &mut App) {
    let task = cx.spawn(async move |cx| {
        let mut first = true;
        cx.background_executor().timer(FIRST_CHECK_AFTER).await;
        loop {
            cx.update(|cx| {
                if checks_on_its_own(mode(cx), first) {
                    check_now(false, cx);
                }
            });
            first = false;
            cx.background_executor().timer(CHECK_EVERY).await;
        }
    });
    cx.global_mut::<Updater>().schedule = Some(task);
}

/// Whether `mode` looks for updates without being asked: at start, or later.
pub fn checks_on_its_own(mode: UpdateMode, at_start: bool) -> bool {
    match mode {
        UpdateMode::Default => true,
        UpdateMode::Start => at_start,
        UpdateMode::Manual | UpdateMode::None => false,
    }
}

/// Looks for a new version now and, when there is one, downloads and installs
/// it. `manual` is "Check for Updates…": every outcome is told. A scheduled
/// look only speaks when a version is ready (or cannot be installed here).
pub fn check_now(manual: bool, cx: &mut App) {
    let Some(updater) = cx.try_global::<Updater>() else {
        return;
    };
    if manual && mode(cx) == UpdateMode::None {
        notify(
            Notification::info("Updates are turned off")
                .message("Set \"update.mode\" to \"default\" in the settings to get them."),
            cx,
        );
        return;
    }
    let Some(setup) = updater.setup.clone() else {
        if manual {
            notify(
                Notification::info("This build does not update itself")
                    .message("It was built from source. An installed release checks for updates."),
                cx,
            );
        }
        return;
    };
    if updater.busy() {
        if manual {
            notify(Notification::info("Already looking for an update"), cx);
        }
        return;
    }
    let installed = updater.installed();
    set_activity(Activity::Checking, cx);
    let task = cx.spawn(async move |cx| {
        let source = setup.source.clone();
        let current = installed.clone();
        let found = cx
            .background_spawn(async move { glint_update::check(&source, &current) })
            .await;
        let release = match found {
            Ok(Some(release)) => release,
            Ok(None) => {
                cx.update(|cx| {
                    set_activity(Activity::Idle, cx);
                    if manual {
                        let ready = cx.global::<Updater>().ready.clone();
                        notify(up_to_date_notification(&installed, ready.is_some()), cx);
                    }
                });
                return;
            }
            Err(error) => {
                log::warn!("update check: {error:#}");
                cx.update(|cx| {
                    set_activity(Activity::Idle, cx);
                    if manual {
                        notify(
                            Notification::error("Could not check for updates")
                                .message(format!("{error:#}")),
                            cx,
                        );
                    }
                });
                return;
            }
        };
        log::info!(
            "update: {} is available ({} bytes)",
            release.version,
            release.size
        );
        if let Err(blocked) = install::check_installable(&setup.installation) {
            cx.update(|cx| {
                set_activity(Activity::Idle, cx);
                let updater = cx.global_mut::<Updater>();
                // Once per version, however often the schedule finds it.
                let told = updater.warned.as_ref() == Some(&release.version);
                updater.warned = Some(release.version.clone());
                if manual || !told {
                    notify(
                        Notification::warning(format!("Glint {} is available", release.version))
                            .message(blocked.to_string()),
                        cx,
                    );
                }
            });
            return;
        }
        let result = fetch_and_install(&setup, &release, cx).await;
        cx.update(|cx| {
            let updater = cx.global_mut::<Updater>();
            updater.progress = None;
            updater.poll = None;
            match result {
                Ok(notes) => {
                    log::info!(
                        "update: {} is installed; a restart runs it",
                        release.version
                    );
                    let ready = ReadyUpdate {
                        version: release.version.clone(),
                        notes_url: release.notes_url.clone(),
                        notes,
                    };
                    updater.ready = Some(ready.clone());
                    set_activity(Activity::Idle, cx);
                    remember_notes(&ready);
                    notify(ready_notification(&ready), cx);
                }
                Err(error) => {
                    log::warn!("update to {}: {error:#}", release.version);
                    set_activity(Activity::Idle, cx);
                    // A scheduled look tries again in an hour without a word.
                    if manual {
                        notify(
                            Notification::error(format!(
                                "Could not update to Glint {}",
                                release.version
                            ))
                            .message(format!("{error:#}")),
                            cx,
                        );
                    }
                }
            }
        });
    });
    cx.global_mut::<Updater>().task = Some(task);
}

/// Downloads `release`, checks it and swaps it with the app. Returns the release
/// notes the new version's bundle carries, read before the swap.
async fn fetch_and_install(
    setup: &Setup,
    release: &Release,
    cx: &mut gpui_kit::AsyncApp,
) -> anyhow::Result<Option<Notes>> {
    let progress = Arc::new(Progress::default());
    cx.update(|cx| {
        set_activity(
            Activity::Downloading {
                version: release.version.clone(),
                received: 0,
                total: release.size,
            },
            cx,
        );
        watch_progress(progress.clone(), cx);
    });
    let archive = cx
        .background_spawn({
            let (setup, release, progress) = (setup.clone(), release.clone(), progress.clone());
            async move { glint_update::download(&setup.source, &release, &setup.work_dir, &progress) }
        })
        .await?;
    cx.update(|cx| {
        cx.global_mut::<Updater>().poll = None;
        set_activity(
            Activity::Installing {
                version: release.version.clone(),
            },
            cx,
        );
    });
    cx.background_spawn({
        let (setup, release) = (setup.clone(), release.clone());
        async move {
            let staging = setup.work_dir.join("staging");
            let result = install::unpack(&archive, &staging).and_then(|staged| {
                install::check_staged(&staged, &setup.installation, &release.version)?;
                // The archive's digest is signed, so its notes are ours; a
                // release without them still installs.
                let notes =
                    install::staged_notes(&staged, setup.installation.layout, &release.version);
                install::install(&staged, &setup.installation)?;
                Ok(notes)
            });
            // Installed or refused, neither the archive nor its pieces are kept.
            if let Err(error) = std::fs::remove_dir_all(&staging)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", staging);
            }
            if let Err(error) = std::fs::remove_file(&archive)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", archive);
            }
            result
        }
    })
    .await
}

/// Keeps the title bar's percentage current while a download runs.
fn watch_progress(progress: Arc<Progress>, cx: &mut App) {
    let watched = progress.clone();
    let poll = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(PROGRESS_EVERY).await;
            let received = watched.received();
            cx.update(|cx| {
                let updater = cx.global_mut::<Updater>();
                if let Activity::Downloading {
                    received: shown,
                    total,
                    ..
                } = &mut updater.activity
                    && percent(*shown, *total) != percent(received, *total)
                {
                    *shown = received;
                    cx.refresh_windows();
                }
            });
        }
    });
    let updater = cx.global_mut::<Updater>();
    updater.progress = Some(progress);
    updater.poll = Some(poll);
}

fn set_activity(activity: Activity, cx: &mut App) {
    let updater = cx.global_mut::<Updater>();
    if updater.activity != activity {
        updater.activity = activity;
        // Every window's title bar shows it.
        cx.refresh_windows();
    }
}

/// Saves where the installed version's notes are, for after the restart.
fn remember_notes(ready: &ReadyUpdate) {
    let notes = ready
        .notes_url
        .clone()
        .map(|url| (ready.version.to_string(), url));
    if let Err(error) = crate::persistence::update_flags(|flags| flags.release_notes = notes) {
        log::warn!("state.json: {error}");
    }
}

/// "Restart to Update": closes every window as quitting does (unsaved changes
/// are asked about) and starts the installed version with the same folders.
/// Does nothing while no update is installed.
pub fn restart_to_update(cx: &mut App) {
    let Some(updater) = cx.try_global::<Updater>() else {
        return;
    };
    let (Some(_), Some(setup)) = (&updater.ready, &updater.setup) else {
        notify(Notification::info("No update is waiting for a restart"), cx);
        return;
    };
    let app = setup.installation.restart_target().to_path_buf();
    if let Some(windows) = cx.try_global::<Windows>().copied() {
        (windows.restart)(app, cx);
    }
}

/// "Show Release Notes" (the command, the status bar's version item, the
/// buttons of the update notifications): the Release Notes tab on the update
/// that waits for a restart, otherwise on the version that runs. An update whose
/// bundle had no notes opens the page its feed names, as releases before the
/// tab did.
pub fn show_release_notes(cx: &mut App) {
    let running = cx
        .try_global::<Updater>()
        .map_or_else(running_version, |u| u.running.clone());
    let ready = ready(cx);
    if let Some(ready) = &ready
        && ready.notes.is_none()
        && let Some(url) = ready
            .notes_url
            .as_ref()
            .filter(|url| url.starts_with("https://"))
    {
        cx.open_url(url);
        return;
    }
    let updated_from = crate::persistence::load_flags()
        .updated_from
        .and_then(|v| Version::parse(&v).ok());
    match notes_page(&running, ready.as_ref(), updated_from) {
        Some(page) => open_notes(page, cx),
        None => notify(
            Notification::info(format!("Glint {running} has no release notes")),
            cx,
        ),
    }
}

/// What the updater asks of the app's windows.
#[derive(Clone, Copy)]
pub struct Windows {
    /// Opens the Release Notes tab on a page, in the window the person is in.
    pub open_notes: fn(NotesPage, &mut App),
    /// Closes every window as quitting does, then starts the app at a path.
    pub restart: fn(PathBuf, &mut App),
}

impl Global for Windows {}

/// Gives the updater the app's windows.
pub fn use_windows(windows: Windows, cx: &mut App) {
    cx.set_global(windows);
}

fn open_notes(page: NotesPage, cx: &mut App) {
    if let Some(windows) = cx.try_global::<Windows>().copied() {
        (windows.open_notes)(page, cx);
    }
}

/// Puts the title bar in a given update state, with no feed behind it
/// (screenshots).
pub fn preview(status: Status, cx: &mut App) {
    preview_with(running_version(), status, cx);
}

/// [`preview`] as a build of `running` would show it.
pub fn preview_with(running: Version, status: Status, cx: &mut App) {
    let mut updater = Updater::new(None, running);
    match status {
        Status::Quiet => {}
        Status::Downloading { version, percent } => {
            updater.activity = Activity::Downloading {
                version,
                received: u64::from(percent),
                total: 100,
            };
        }
        Status::Installing { version } => updater.activity = Activity::Installing { version },
        Status::Ready { version } => {
            // The screenshots show this build's notes as the new version's.
            let notes = Some(embedded_notes().up_to(&version)).filter(|n| !n.versions.is_empty());
            updater.ready = Some(ReadyUpdate {
                version,
                notes_url: None,
                notes,
            });
        }
    }
    cx.set_global(updater);
    cx.refresh_windows();
}

fn notify(notification: Notification, cx: &mut App) {
    crate::windows::notify_active(notification, cx);
}

/// A new version is installed and waits for a restart.
pub fn ready_notification(ready: &ReadyUpdate) -> Notification {
    let notification = Notification::success(format!("Glint {} is ready", ready.version))
        .message("Restart Glint to finish updating. Your windows open again.")
        .action("Restart", RESTART_COMMAND);
    if ready.notes.is_some() || ready.notes_url.is_some() {
        notification.secondary("Release Notes", NOTES_COMMAND)
    } else {
        notification
    }
}

/// "Check for Updates…" found nothing newer.
pub fn up_to_date_notification(installed: &Version, waits_for_restart: bool) -> Notification {
    if waits_for_restart {
        Notification::info(format!("Glint {installed} is the latest version"))
            .message("It is installed. Restart Glint to use it.")
            .action("Restart", RESTART_COMMAND)
    } else {
        Notification::info("Glint is up to date")
            .message(format!("{installed} is the latest version."))
    }
}

/// This start runs a newer version than the last one.
pub fn updated_notification(running: &Version, has_notes: bool) -> Notification {
    let notification = Notification::success(format!("Glint was updated to {running}"));
    if has_notes {
        notification.action("Release Notes", NOTES_COMMAND)
    } else {
        notification
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_looks_when_it_says() {
        for (mode, at_start, later) in [
            (UpdateMode::Default, true, true),
            (UpdateMode::Start, true, false),
            (UpdateMode::Manual, false, false),
            (UpdateMode::None, false, false),
        ] {
            assert_eq!(checks_on_its_own(mode, true), at_start, "{mode:?} at start");
            assert_eq!(checks_on_its_own(mode, false), later, "{mode:?} later");
        }
    }

    /// Every state an update goes through: what the title bar shows, what the status bar's
    /// version item says, and which version the next look compares with.
    #[test]
    fn each_state_of_an_update_is_shown() {
        let v = |text: &str| Version::parse(text).expect("version");
        let coming = |received, total| Activity::Downloading {
            version: v("0.2.0"),
            received,
            total,
        };
        let here = |percent| Status::Downloading {
            version: v("0.2.0"),
            percent,
        };
        let placing = Activity::Installing {
            version: v("0.2.0"),
        };
        let placed = Status::Installing {
            version: v("0.2.0"),
        };
        let waits = Status::Ready {
            version: v("0.2.0"),
        };
        for (what, activity, installed, shown) in [
            ("nothing goes on", Activity::Idle, false, Status::Quiet),
            ("a look", Activity::Checking, false, Status::Quiet),
            ("a size nobody told", coming(5, 0), false, here(0)),
            ("a quarter", coming(250, 1000), false, here(25)),
            (
                "a byte is missing",
                coming(9_999_999, 10_000_000),
                false,
                here(99),
            ),
            ("all is here", coming(1000, 1000), false, here(100)),
            ("put in place", placing, false, placed),
            ("it waits", Activity::Idle, true, waits.clone()),
            ("a look while it waits", Activity::Checking, true, waits),
        ] {
            let mut updater = Updater::new(None, v("0.1.0"));
            updater.activity = activity;
            updater.ready = installed.then(|| ReadyUpdate {
                version: v("0.2.0"),
                notes_url: None,
                notes: None,
            });
            assert_eq!(updater.status(), shown, "{what}");

            let waiting = updater.ready.as_ref().map(|ready| &ready.version);
            let item = version_item(&updater.running, waiting);
            assert_eq!(item.label.as_ref(), "v0.1.0", "the one that runs: {what}");
            let (on_disk, dot, tooltip) = if installed {
                let tooltip = "Glint 0.2.0 is installed. Restart to use it.";
                (v("0.2.0"), Some(v("0.2.0")), tooltip)
            } else {
                (v("0.1.0"), None, "Release Notes")
            };
            assert_eq!(item.waiting, dot, "{what}");
            assert_eq!(item.tooltip.as_ref(), tooltip, "{what}");
            assert_eq!(updater.installed(), on_disk, "{what}");
        }
    }

    #[test]
    fn the_page_shows_the_waiting_update_or_this_build() {
        let v = |text: &str| Version::parse(text).expect("version");
        let running = running_version();
        // This build's own notes, with the running version selected.
        let page = notes_page(&running, None, None).expect("this build has notes");
        assert_eq!(page.selected, running);
        assert_eq!(page.pending, None);
        // A waiting update with notes: its version, its notes.
        let next = Version::new(running.major, running.minor, running.patch + 1);
        let text = format!(
            "## {next} — 2030-01-01\n\n- **Next:** something.\n\n## {running} — 2026-01-01\n\n- **Now:** this.\n"
        );
        let ready = ReadyUpdate {
            version: next.clone(),
            notes_url: None,
            notes: Some(glint_update::notes::parse(&text).expect("notes")),
        };
        let page = notes_page(&running, Some(&ready), Some(v("0.0.1"))).expect("page");
        assert_eq!(page.selected, next);
        assert_eq!(page.pending, Some(next));
        assert_eq!(page.updated_from, Some(v("0.0.1")));
        // Without notes the waiting update falls back to this build's.
        let bare = ReadyUpdate {
            notes: None,
            ..ready
        };
        let page = notes_page(&running, Some(&bare), None).expect("page");
        assert_eq!(page.selected, running);
        // "Updated from" a version that is not older means nothing.
        let page = notes_page(&running, None, Some(running.clone())).expect("page");
        assert_eq!(page.updated_from, None);
    }

    #[test]
    fn notifications_offer_what_can_be_done() {
        let v = |text: &str| Version::parse(text).expect("version");
        let ready = ReadyUpdate {
            version: v("0.2.0"),
            notes_url: Some("https://example.com/0.2.0".into()),
            notes: None,
        };
        let n = ready_notification(&ready);
        assert_eq!(n.title.as_ref(), "Glint 0.2.0 is ready");
        assert_eq!(
            n.action.as_ref().expect("restart").command.as_ref(),
            RESTART_COMMAND
        );
        assert_eq!(
            n.secondary.as_ref().expect("notes").command.as_ref(),
            NOTES_COMMAND
        );
        let plain = ready_notification(&ReadyUpdate {
            notes_url: None,
            ..ready.clone()
        });
        assert!(plain.secondary.is_none(), "no page, no button");
        // Notes in the bundle are enough for the button, page or not.
        let with_notes = ready_notification(&ReadyUpdate {
            notes_url: None,
            notes: Some(embedded_notes()),
            ..ready
        });
        assert_eq!(
            with_notes
                .secondary
                .as_ref()
                .expect("notes")
                .command
                .as_ref(),
            NOTES_COMMAND
        );

        let n = up_to_date_notification(&v("0.1.0"), false);
        assert_eq!(n.title.as_ref(), "Glint is up to date");
        assert!(n.action.is_none());
        let n = up_to_date_notification(&v("0.2.0"), true);
        assert_eq!(
            n.action.as_ref().expect("restart").command.as_ref(),
            RESTART_COMMAND
        );

        let n = updated_notification(&v("0.2.0"), true);
        assert_eq!(n.title.as_ref(), "Glint was updated to 0.2.0");
        assert_eq!(
            n.action.as_ref().expect("notes").command.as_ref(),
            NOTES_COMMAND
        );
        assert!(updated_notification(&v("0.2.0"), false).action.is_none());
    }
}
