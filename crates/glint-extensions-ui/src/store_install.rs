//! Installs from Glint's extension store, app-wide: an install started in one window shows in every
//! window's title bar and Glint tab, and its servers start in every window. What it ends with is
//! said by the window that asked, else by the next one that follows the store.

use std::sync::{Arc, Mutex};

use glint_extensions::glint::System;
use glint_extensions::glint::download::Cancel;
use glint_extensions::glint::installed::{self, Origin};
use glint_extensions::glint::permissions::{Said, Sentence, sentences};
use glint_extensions::store::install::{self as store_install, Place};
use glint_extensions::store::languages::LanguageNeed;
use glint_extensions::store::{self, Lookup, State, Time};
use glint_l10n::{Locale, tr};
use gpui_kit::{App, AppContext as _};
use serde_json::Value;

use crate::extensions_store::{self as shop, Installing, LOOK_EVERY};
use glint_base::extensions;
use glint_base::notifications::Notification;

/// "Extensions: Show Extension Store".
pub const SHOW_STORE_COMMAND: &str = "glint.extensions.showStore";

/// Try Again, when the store could not be reached (hidden from ⇧⌘P).
pub const RETRY_STORE_COMMAND: &str = "glint.extensions.retryStore";

/// Why an install from the store runs, which decides what it says when it
/// ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The person asked: the window says how it ended.
    Asked,
    /// An open file in a trusted folder. Only a matching, verified extension may be installed.
    Language {
        /// Checked against the signed index used for the actual download.
        need: LanguageNeed,
        /// The file suffix or a registered file name, for the success notice.
        kind: String,
    },
    /// The person chose the update on the row showing its new permissions.
    Reviewed {
        /// The archive checksum shown by the picker.
        archive: String,
    },
    /// An update Glint makes by itself: it says nothing.
    AutoUpdate,
    /// A move away from a withdrawn version: said once it is done. When it
    /// fails, the withdrawn version is removed all the same: it is never
    /// left installed for want of the newer one.
    LeaveWithdrawn {
        /// The extension's name.
        name: String,
        /// The withdrawn version installed.
        from: String,
        /// Why it was withdrawn.
        reason: String,
    },
}

impl Why {
    fn asked(&self) -> bool {
        matches!(self, Why::Asked | Why::Reviewed { .. })
    }
}

/// What an install from the store ended with.
enum Ended {
    /// Installed: what, the extensions as they are now, and the look at the
    /// store it used (when it asked the store).
    Done(
        Box<glint_extensions::glint::Installed>,
        extensions::Reading,
        Option<Lookup>,
    ),
    /// The actual update has an editing permission that was not reviewed.
    Review(shop::Waiting, Option<Lookup>),
    /// The store could not be used: what the look found.
    Store(Lookup),
    /// The install failed.
    Failed(store_install::Error, Option<Lookup>),
}

/// "TypeScript 1.2.0 also wants to: Download typescript-darwin-arm64 7.1.0
/// from github.com, SHA-256 checked.", in `locale`.
pub fn wants_text(name: &str, to: &str, new: &[Sentence], locale: Locale) -> String {
    let things: Vec<String> = new.iter().map(|sentence| sentence.wanted(locale)).collect();
    tr!(
        locale,
        "{name} {version} also wants to: {things}.",
        name = name,
        version = to,
        things = things.join("; ")
    )
}

/// The store can change between choosing an update and installing it.
/// Compare the actual manifest with the grants on disk before downloading.
fn editing_review(
    index: &store::Index,
    id: &str,
    system: System,
    accepted: &[String],
    reviewed: Option<&str>,
) -> Option<shop::Waiting> {
    let host = extensions::host();
    let store::Choice::Install { version, manifest } = index.choose(id, &host, system) else {
        return None;
    };
    if manifest.editable_views.is_empty() || reviewed == Some(version.archive.sha256.as_str()) {
        return None;
    }
    let said = sentences(&manifest, system, &host, &|key| {
        version.download_size(key, system)
    });
    let new = store::permissions::new_sentences(accepted, &said);
    new.iter()
        .any(|s| matches!(s.said, Said::EditsFiles(_)))
        .then(|| shop::Waiting {
            to: version.version.clone(),
            new: new.into_iter().cloned().collect(),
            accepted: accepted.to_vec(),
        })
}

/// What says how an install the person asked for ended: the window that asked. It gives
/// the notice back when that window has closed.
pub type Asker = std::rc::Rc<dyn Fn(Notification, &mut App) -> Option<Notification>>;

/// Installs `id` from the store into `root` for `system`, app-wide: its
/// progress shows in every window, its servers start in every window. `why`
/// decides what it says when it ends: the window `asker` (when the person
/// asked) says how it ended. An install of `id` already under way is left to
/// go on.
pub fn install_from_store(
    id: &str,
    why: Why,
    root: std::path::PathBuf,
    system: System,
    asker: Option<Asker>,
    cx: &mut App,
) {
    let now = cx.background_executor().now();
    let state = shop::state(cx);
    if state.installing.contains_key(id) {
        return;
    }
    // A fresh index (the Glint tab's within the hour) is used as it is;
    // otherwise the store is asked again.
    let fresh = state
        .lookup
        .as_ref()
        .filter(|lookup| lookup.can_install())
        .filter(|_| {
            state
                .looked_at
                .is_some_and(|at| now.saturating_duration_since(at) < LOOK_EVERY)
        })
        .and_then(|lookup| lookup.index.clone())
        // One the index looked at does not list yet: the store is asked.
        .filter(|index| index.entry(id).is_some());
    let (name, title, total) = state
        .lookup
        .as_ref()
        .and_then(|lookup| lookup.index.as_ref())
        .and_then(|index| titles(index, id, system))
        .unwrap_or_else(|| (id.to_string(), id.to_string(), 0));
    let progress = Arc::new(Mutex::new((0u64, total)));
    // The names the index gives, once the install has it.
    let named: Arc<Mutex<Option<(String, String)>>> = Arc::new(Mutex::new(None));
    let namer = named.clone();
    let cancel = Cancel::default();
    state.next_serial += 1;
    let serial = state.next_serial;
    let store_source = state.store.clone();
    state.installing.insert(
        id.to_string(),
        Installing {
            name,
            title,
            received: 0,
            total,
            progress: progress.clone(),
            cancel: cancel.clone(),
            serial,
            asked: why.asked(),
        },
    );
    shop::changed(cx);
    let host = extensions::host();
    let sources = extensions::download_sources(cx);
    let writer = progress;
    let wanted = id.to_string();
    let language = match &why {
        Why::Language { need, .. } => Some(need.clone()),
        _ => None,
    };
    let reviewed = match &why {
        Why::Reviewed { archive } => Some(archive.clone()),
        _ => None,
    };
    // The install runs on a thread of its own, as a server's download does
    // (it may wait on the network for long), and wakes the windows when it
    // gets further and when it ends.
    let signal = glint_lsp::Signal::new();
    let woken = signal.clone();
    let result: Arc<Mutex<Option<Ended>>> = Arc::new(Mutex::new(None));
    let slot = result.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("store-install-{id}"))
        .spawn(move || {
            let _wake_at_end = WakeOnDrop(woken.clone());
            let ended = (|| {
                let (index, looked) = match fresh {
                    Some(index) => (index, None),
                    None => {
                        let lookup = store::refresh(&store_source, &root, Time::now());
                        if !lookup.can_install() {
                            return Ended::Store(lookup);
                        }
                        let Some(index) = lookup.index.clone() else {
                            return Ended::Store(lookup);
                        };
                        (index, Some(lookup))
                    }
                };
                if let Some(record) = installed::records(&root)
                    .into_iter()
                    .find(|record| record.origin == Origin::Store && record.id == wanted)
                    && let Some(waiting) = editing_review(
                        &index,
                        &wanted,
                        system,
                        &record.accepted,
                        reviewed.as_deref(),
                    )
                {
                    return Ended::Review(waiting, looked);
                }
                if let Some((name, title, total)) = titles(&index, &wanted, system) {
                    if let Ok(mut named) = namer.lock() {
                        *named = Some((name, title));
                    }
                    if let Ok(mut shown) = writer.lock() {
                        shown.1 = total;
                    }
                    woken.notify();
                }
                let place = Place {
                    root: &root,
                    host: &host,
                    system,
                    sources: &sources,
                };
                let mut report = |now: store_install::Progress| {
                    if let Ok(mut shown) = writer.lock() {
                        *shown = (now.received, now.total);
                    }
                    woken.notify();
                };
                let result = if let Some(need) = &language {
                    store_install::install_language(
                        &index,
                        &wanted,
                        &place,
                        &mut report,
                        &cancel,
                        need,
                    )
                } else {
                    store_install::install(&index, &wanted, &place, &mut report, &cancel)
                };
                match result {
                    Ok(installed) => {
                        let listed = extensions::read_installed(&root, &host);
                        Ended::Done(Box::new(installed), listed, looked)
                    }
                    Err(error) => Ended::Failed(error, looked),
                }
            })();
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(ended);
            }
        });
    if let Err(error) = spawned {
        if let Ok(mut slot) = result.lock() {
            *slot = Some(Ended::Failed(
                store_install::Error::Install(format!("could not start the install: {error}")),
                None,
            ));
        }
        signal.notify();
    }
    let id = id.to_string();
    cx.spawn(async move |cx| {
        loop {
            signal.wait().await;
            let ended = result.lock().ok().and_then(|mut slot| slot.take());
            // How far it is.
            cx.update(|cx| {
                let state = shop::state(cx);
                let mut moved = false;
                if let Some(installing) = state
                    .installing
                    .get_mut(&id)
                    .filter(|installing| installing.serial == serial)
                {
                    if let Some((name, title)) = named.lock().ok().and_then(|mut n| n.take()) {
                        installing.name = name;
                        installing.title = title;
                        moved = true;
                    }
                    let (received, total) = installing
                        .progress
                        .lock()
                        .map(|progress| *progress)
                        .unwrap_or((installing.received, installing.total));
                    if (received, total) != (installing.received, installing.total) {
                        installing.received = received;
                        installing.total = total;
                        moved = true;
                    }
                }
                if moved {
                    shop::changed(cx);
                }
            });
            if let Some(ended) = ended {
                cx.update(|cx| finish(&id, serial, &why, ended, asker.as_ref(), cx));
                break;
            }
        }
    })
    .detach();
}

/// The names of `id` in `index` and what installing it fetches on `system`:
/// its name ("TypeScript and JavaScript"), what the title bar names it by
/// (its first language server's name, "TypeScript", else its name), and the
/// bytes of its archive and downloads.
fn titles(
    index: &glint_extensions::store::Index,
    id: &str,
    system: System,
) -> Option<(String, String, u64)> {
    let entry = index.entry(id)?;
    let name = entry.name().to_string();
    let version = match index.choose(id, &extensions::host(), system) {
        glint_extensions::store::Choice::Install { version, .. } => version,
        _ => entry.newest()?,
    };
    let title = version
        .value
        .get("contributes")
        .and_then(|c| c.get("languageServers"))
        .and_then(|servers| servers.get(0))
        .and_then(|server| server.get("name"))
        .and_then(Value::as_str)
        .map_or_else(|| name.clone(), str::to_string);
    Some((name, title, version.size_on(system)))
}

/// The end of the install `serial` of `id`: the store's state, the
/// extensions read again in every window, and what the window `asker` says.
fn finish(id: &str, serial: u64, why: &Why, ended: Ended, asker: Option<&Asker>, cx: &mut App) {
    let now = cx.background_executor().now();
    let state = shop::state(cx);
    // A stopped install's end is not said.
    let current = state
        .installing
        .get(id)
        .is_some_and(|installing| installing.serial == serial);
    if current {
        state.installing.remove(id);
    }
    let looked = match &ended {
        Ended::Done(_, _, looked) | Ended::Failed(_, looked) | Ended::Review(_, looked) => {
            looked.clone()
        }
        Ended::Store(lookup) => Some(lookup.clone()),
    };
    if let Some(lookup) = looked
        && lookup.index.is_some()
    {
        state.lookup = Some(lookup);
        state.looked_at = Some(now);
    }
    if let Ended::Done(installed, _, _) = &ended {
        state.waiting.remove(&installed.manifest.id);
    } else if current {
        // A connector's form values wait for an install that will not come.
        crate::connectors::drop_values(id, cx);
    }
    shop::changed(cx);
    let asked = why.asked();
    let notice = match (ended, why) {
        (Ended::Done(installed, listed, _), Why::LeaveWithdrawn { name, from, reason }) => {
            extensions::glint_extensions_read(listed, cx);
            Some(Notification::warning(format!(
                "Glint moved {name} from {from} to {}: {reason}",
                installed.manifest.version
            )))
        }
        (Ended::Review(waiting, _), why) => {
            if !current {
                return;
            }
            if matches!(why, Why::LeaveWithdrawn { .. }) {
                remove_withdrawn(id, cx);
            }
            let name = shop::peek(cx)
                .and_then(|state| state.lookup.as_ref()?.index.as_ref()?.entry(id))
                .map_or(id, |entry| entry.name());
            let message = wants_text(name, &waiting.to, &waiting.new, glint_ui::locale(cx));
            shop::state(cx).waiting.insert(id.to_owned(), waiting);
            shop::changed(cx);
            Some(Notification::info(message).action_with(
                "Review",
                SHOW_STORE_COMMAND,
                id.to_owned(),
            ))
        }
        // The move failed, or was stopped: the withdrawn version goes all
        // the same.
        (ended, Why::LeaveWithdrawn { name, reason, .. }) => {
            let why_not = match &ended {
                Ended::Store(lookup) => match &lookup.state {
                    State::Offline(why) | State::Unreachable(why) => why.clone(),
                    State::NoKey => "this Glint has no key for the extension store".to_string(),
                    _ => "the store's list is out of date".to_string(),
                },
                Ended::Failed(error, _) => error.to_string(),
                Ended::Done(..) | Ended::Review(..) => String::new(),
            };
            log::warn!("moving {id} from a withdrawn version: {why_not}");
            remove_withdrawn(id, cx);
            Some(
                Notification::warning(format!("Glint removed {name}: {reason}")).message(format!(
                    "Its newer version could not be installed: {why_not}."
                )),
            )
        }
        (Ended::Done(installed, listed, _), reason) => {
            extensions::glint_extensions_read(listed, cx);
            glint_base::followers::tell(|follow| follow.extensions_read, cx);
            // A connector says what comes next: who signs in, and how.
            let connector = crate::connectors::installed(&installed, cx);
            if let Why::Language { kind, .. } = reason {
                current
                    .then(|| language_notice(kind, &installed.manifest.name, glint_ui::locale(cx)))
            } else {
                asked.then(|| {
                    connector.unwrap_or_else(|| {
                        Notification::success(format!(
                            "{} {} is installed.",
                            installed.manifest.name, installed.manifest.version
                        ))
                    })
                })
            }
        }
        _ if !current => None,
        (Ended::Store(lookup), _) => asked.then(|| store_notice(id, &lookup)),
        (Ended::Failed(store_install::Error::Stopped, _), _) => None,
        (Ended::Failed(error, _), _) => {
            log::warn!("installing {id} from the store: {error}");
            asked.then(|| failure_notice(id, &error, cx))
        }
    };
    let Some(notice) = notice else {
        return;
    };
    // The window that asked says it; when it has closed, the next window that follows the
    // store does.
    let left = match asker {
        Some(asker) => asker(notice, cx),
        None => Some(notice),
    };
    if let Some(notice) = left {
        shop::state(cx).notices.push(notice);
        shop::changed(cx);
    }
}

/// Wakes the windows' wait on an install when the install ends, however it
/// ends.
struct WakeOnDrop(Arc<glint_lsp::Signal>);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        self.0.notify();
    }
}

/// What a look at the store that cannot install says, with Try Again.
fn store_notice(id: &str, lookup: &Lookup) -> Notification {
    match &lookup.state {
        State::Expired => {
            Notification::warning(shop::status_line(Some(lookup), false).unwrap_or_else(|| {
                "The store's list is out of date, so Glint cannot install or update now.".into()
            }))
        }
        State::Offline(why) | State::Unreachable(why) => Notification::warning(shop::unreachable(
            why,
        ))
        .action_with("Try Again", RETRY_STORE_COMMAND, id.to_string()),
        State::NoKey => Notification::info(shop::NO_KEY),
        State::Fresh => Notification::warning(shop::unreachable("its list is empty")),
    }
}

/// What a failed install says.
fn failure_notice(id: &str, error: &store_install::Error, cx: &App) -> Notification {
    use store_install::Error as E;
    let name = shop::peek(cx)
        .and_then(|state| state.lookup.as_ref()?.index.as_ref()?.entry(id))
        .map_or_else(|| id.to_string(), |entry| entry.name().to_string());
    let retry = |notification: Notification| {
        notification.action_with("Try Again", RETRY_STORE_COMMAND, id.to_string())
    };
    match error {
        E::Store(why) => retry(Notification::warning(shop::unreachable(why))),
        E::Checksum | E::Mismatch => retry(Notification::error(format!(
            "The archive of {name} did not match the store's published checksum and was deleted."
        ))),
        E::Download {
            name: download,
            version,
            error,
        } => {
            use glint_extensions::glint::download::Error as D;
            match error {
                D::Checksum => retry(Notification::error(format!(
                    "The download of {name} ({download} {version}) did not match its published checksum and was deleted."
                ))),
                D::NoBuild(system) => {
                    Notification::info(format!("{name} has no build for this system ({system})."))
                }
                other => retry(Notification::warning(format!(
                    "Could not download {download} {version} for {name}: {other}."
                ))),
            }
        }
        E::NeedsGlint(minimum) if minimum.is_empty() => {
            Notification::info(format!("{name} needs a newer Glint."))
        }
        E::NeedsGlint(minimum) => {
            Notification::info(format!("{name} needs Glint {minimum} or newer."))
        }
        E::NoBuild(system) => {
            Notification::info(format!("{name} has no build for this system ({system})."))
        }
        E::Unavailable(_) => Notification::info(format!("{name} is not in the extension store.")),
        E::Archive(error) => {
            retry(Notification::error(format!("Cannot install {name}")).message(error.to_string()))
        }
        E::Install(why) => {
            retry(Notification::error(format!("Cannot install {name}")).message(why.clone()))
        }
        E::Stopped => Notification::info(format!("Stopped installing {name}")),
    }
}

/// Uninstalls the store's copy of `id` (a withdrawn version): its servers
/// stop in every window first, then its files and downloads go; a folder
/// extension of the same id stays. The person's settings stay as they were.
pub fn remove_withdrawn(id: &str, cx: &mut App) {
    let Some(root) = extensions::glint_extensions_dir(cx) else {
        return;
    };
    extensions::mark_removing(id, cx);
    let host = extensions::host();
    let id = id.to_string();
    let task = cx.background_spawn({
        let id = id.clone();
        async move {
            // In its turn with the installs of `id`; a server takes a moment
            // to leave, and what is still in use goes at the next start.
            if let Err(error) = glint_extensions::store::install::remove_withdrawn(&root, &id) {
                log::warn!("removing the withdrawn {id}: {error}");
            }
            extensions::read_installed(&root, &host)
        }
    });
    cx.spawn(async move |cx| {
        let listed = task.await;
        cx.update(|cx| {
            extensions::unmark_removing(&id, cx);
            extensions::glint_extensions_read(listed, cx);
            shop::changed(cx);
        });
    })
    .detach();
}

/// The file type is all the notification needs. A project path never appears in it.
pub fn language_notice(kind: &str, name: &str, locale: Locale) -> Notification {
    Notification::success(tr!(
        locale,
        "You opened a {kind} file. Glint automatically installed the {name} extension.",
        kind = kind,
        name = name
    ))
}

#[cfg(test)]
mod language_notices {
    use super::*;
    use glint_l10n::Locale;

    #[test]
    fn automatic_language_explains_why_in_both_languages() {
        assert_eq!(
            language_notice(".ts", "TypeScript", Locale::En)
                .title
                .as_ref(),
            "You opened a .ts file. Glint automatically installed the TypeScript extension."
        );
        assert_eq!(
            language_notice(".ts", "TypeScript", Locale::Ru)
                .title
                .as_ref(),
            "Вы открыли файл .ts. Glint автоматически установил расширение «TypeScript»."
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_extensions::glint::download::Error as Download;
    use glint_extensions::store::stand_in::StoreStandIn;
    use gpui_kit::TestAppContext;

    #[test]
    fn editing_requires_the_archive_the_person_reviewed() {
        use crate::extensions_picker::{StoreAction, StoreView};
        use glint_extensions::glint::permissions::Said;

        let store = StoreStandIn::start().expect("store");
        let offer = |version: &str, pattern: &str| {
            let manifest = serde_json::json!({
                "id":"board", "name":"Board", "version":version, "publisher":"glint",
                "description":"A board.", "license":"MIT", "glint":">=0.12.0",
                "repository":"https://example.org/board",
                "code":{"wasm":"extension.wasm","api":"0.3"},
                "contributes":{"views":[{"id":"board.draw","title":"Board",
                    "edits":true,"files":[pattern]}]}
            });
            store
                .publish(&[("glint-extension.json", manifest.to_string().as_bytes())])
                .unwrap();
            store.fresh_index()
        };
        let system = System::native().unwrap();
        let accepted = vec!["runs code".into(), "shows *.board".into()];
        let first = offer("1.1.0", "*.board");
        let review = |index: &store::Index, grant: Option<&str>| {
            editing_review(index, "board", system, &accepted, grant)
        };
        let waiting = review(&first, None).expect("Update All and a command have no review");
        assert!(
            waiting
                .new
                .iter()
                .any(|s| matches!(s.said, Said::EditsFiles(_)))
        );
        let mut picker = StoreView {
            index: Some(Arc::new(first.clone())),
            waiting: [("board".into(), waiting)].into_iter().collect(),
            ..Default::default()
        };
        let StoreAction::ReviewedUpdate { archive, .. } = picker.update_action("board") else {
            panic!("The picker has shown this archive's permission");
        };
        assert!(review(&first, Some(&archive)).is_none());
        let newer = offer("1.2.0", "*.other");
        assert_eq!(review(&newer, Some(&archive)).unwrap().to, "1.2.0");
        picker.index = Some(Arc::new(newer));
        assert_eq!(
            picker.update_action("board"),
            StoreAction::Update("board".into())
        );
        assert!(editing_review(&first, "board", system, &["edits *.board".into()], None).is_none());
    }

    /// Try Again stands where another try can help.
    #[gpui_kit::test]
    fn a_failed_install_says_why(cx: &mut TestAppContext) {
        use store_install::Error;
        let store = StoreStandIn::start().expect("store");
        // 3 December 2026.
        store.set_clock(Time(1_796_256_000));
        let notes = br#"{ "id": "notes", "name": "Notes", "version": "1.0.0", "publisher": "maker",
            "description": "Notes.", "license": "MIT",
            "repository": "https://github.com/maker/notes", "glint": ">=0.5.0" }"#;
        store
            .publish(&[("glint-extension.json", notes)])
            .expect("published");
        let system = || "linux-arm64".to_string();
        let server = |error| Error::Download {
            name: "notes-ls".into(),
            version: "1.2.0".into(),
            error,
        };
        let mismatch = "The archive of Notes did not match the store's published checksum and was \
                        deleted.";
        let unreachable = "Glint could not reach the extension store: no answer.";
        let no_build = "Notes has no build for this system (linux-arm64).";
        cx.update(|cx| {
            shop::state(cx).lookup = Some(Lookup {
                index: Some(store.fresh_index()),
                state: State::Fresh,
            });
            let failed = |error| failure_notice("notes", &error, cx);
            let looked = |state| {
                let index = Some(store.fresh_index());
                store_notice("notes", &Lookup { index, state })
            };
            for (notice, says, again) in [
                (failed(Error::Store("no answer".into())), unreachable, true),
                (failed(Error::Checksum), mismatch, true),
                (failed(Error::Mismatch), mismatch, true),
                (
                    failed(server(Download::Checksum)),
                    "The download of Notes (notes-ls 1.2.0) did not match its published checksum \
                     and was deleted.",
                    true,
                ),
                (
                    failed(server(Download::Source("github.com said 404".into()))),
                    "Could not download notes-ls 1.2.0 for Notes: github.com said 404.",
                    true,
                ),
                (
                    failed(Error::Install("the disk is full".into())),
                    "Cannot install Notes: the disk is full",
                    true,
                ),
                (failed(server(Download::NoBuild(system()))), no_build, false),
                (failed(Error::NoBuild(system())), no_build, false),
                (
                    failed(Error::NeedsGlint("2.0.0".into())),
                    "Notes needs Glint 2.0.0 or newer.",
                    false,
                ),
                (
                    failed(Error::NeedsGlint(String::new())),
                    "Notes needs a newer Glint.",
                    false,
                ),
                (
                    failed(Error::Unavailable("notes".into())),
                    "Notes is not in the extension store.",
                    false,
                ),
                (
                    looked(State::Offline("no answer".into())),
                    unreachable,
                    true,
                ),
                (
                    looked(State::Unreachable("no answer".into())),
                    unreachable,
                    true,
                ),
                (
                    looked(State::Expired),
                    "The store's list is out of date (3 December), so Glint cannot install or \
                     update now. Glint will try again.",
                    false,
                ),
                (looked(State::NoKey), shop::NO_KEY, false),
            ] {
                let message = notice.message.map(|why| format!(": {why}"));
                assert_eq!(
                    format!("{}{}", notice.title, message.unwrap_or_default()),
                    says
                );
                let button = notice.action.map(|action| {
                    let id = action.argument.as_deref().map(str::to_owned);
                    (action.command.to_string(), id)
                });
                let try_again = (RETRY_STORE_COMMAND.to_string(), Some("notes".to_string()));
                assert_eq!(button, again.then_some(try_again), "{says}");
            }
            // One the store's list does not know goes by its id.
            let elsewhere =
                failure_notice("elsewhere", &Error::Unavailable("elsewhere".into()), cx);
            assert_eq!(elsewhere.title, "elsewhere is not in the extension store.");
        });
    }
}
