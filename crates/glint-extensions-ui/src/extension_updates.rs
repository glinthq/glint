//! Updates of the extensions installed from Glint's store: the daily check, auto-update, the
//! updates that wait for the person, and withdrawn versions.
//!
//! - While at least one extension from the store is installed and
//!   `extensions.autoCheckUpdates` is on, the store is asked once a day; the
//!   first time a minute after start when the last look is more than a day
//!   old. Language discovery on file open is independent of this check.
//! - A newer version with no new permission identity installs without a word
//!   (`extensions.autoUpdate`); off, it waits for Update.
//! - One that asks for more waits, with one notification per version and a
//!   Review button.
//! - A withdrawn version is left at the next check even with auto-update off:
//!   Glint moves to a newer version that asks for nothing new, else
//!   uninstalls it, and says why. A folder extension of the same id is the
//!   author's own and stays.
//!
//! The check runs in no window: what it says waits in
//! [`crate::extensions_store::StoreState::notices`] for a window to show.

use std::time::Duration;

use glint_extensions::glint::System;
use glint_extensions::glint::installed::{self, Origin};
use glint_extensions::glint::permissions::Sentence;
use glint_extensions::store::updates::{self, Step};
use glint_extensions::store::{self, Time};
use glint_l10n::{Locale, tr};
use gpui_kit::{App, AppContext as _};

use crate::extensions_store::{self as shop, Waiting};
use crate::store_install::{
    RETRY_STORE_COMMAND, SHOW_STORE_COMMAND, Why, install_from_store, remove_withdrawn,
};
use glint_base::config;
use glint_base::extensions;
use glint_base::notifications::Notification;

/// How often the store is asked while a store extension is installed.
pub const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long after start the first look comes, when the last is a day old.
pub const AFTER_START: Duration = Duration::from_secs(60);

/// Whether an extension from the store is installed now.
pub fn store_extension_installed(cx: &App) -> bool {
    extensions::glint_extensions(cx)
        .iter()
        .any(|listed| listed.record.origin == Origin::Store)
        || extensions::glint_extensions_dir(cx).is_some_and(|root| {
            installed::records(&root)
                .iter()
                .any(|record| record.origin == Origin::Store)
        })
}

/// Starts the daily check, once for the app: the first look a minute after
/// start when the last one is more than a day old (else when it is a day
/// old), then one a day. Each look happens only while a store extension is
/// installed and `extensions.autoCheckUpdates` is on.
pub fn schedule(cx: &mut App) {
    if shop::state(cx).scheduled {
        return;
    }
    let Some(root) = extensions::glint_extensions_dir(cx) else {
        return;
    };
    if !store_extension_installed(cx) {
        return;
    }
    shop::state(cx).scheduled = true;
    let age = store::last_fetched(&root)
        .map(|fetched| Time::now().0.saturating_sub(fetched.0))
        .map(Duration::from_secs);
    let first = match age {
        Some(age) if age < DAY => (DAY - age).max(AFTER_START),
        _ => AFTER_START,
    };
    cx.spawn(async move |cx| {
        let mut wait = first;
        loop {
            cx.background_executor().timer(wait).await;
            wait = DAY;
            cx.update(|cx| check(false, cx));
        }
    })
    .detach();
}

/// Looks at the store for updates and withdrawn versions now. `asked`:
/// "Extensions: Check for Extension Updates" (it says what it found, and runs
/// with no store extension installed too); otherwise the daily check, which
/// runs only while a store extension is installed and
/// `extensions.autoCheckUpdates` is on.
pub fn check(asked: bool, cx: &mut App) {
    check_then(asked, |_, _| {}, cx);
}

/// [`check`], then `then` with how many updates the look found (the command shows them).
pub fn check_then(asked: bool, then: impl FnOnce(usize, &mut App) + 'static, cx: &mut App) {
    let Some(root) = extensions::glint_extensions_dir(cx) else {
        return;
    };
    if !asked
        && (!config::settings(cx).extensions.auto_check_updates || !store_extension_installed(cx))
    {
        return;
    }
    let state = shop::state(cx);
    if state.loading {
        return;
    }
    state.loading = true;
    let store_source = state.store.clone();
    shop::changed(cx);
    let task =
        cx.background_spawn(async move { store::refresh(&store_source, &root, Time::now()) });
    cx.spawn(async move |cx| {
        let lookup = task.await;
        cx.update(|cx| {
            let now = cx.background_executor().now();
            let state = shop::state(cx);
            state.loading = false;
            if lookup.index.is_some() {
                state.looked_at = Some(now);
            }
            let reached = lookup.can_install();
            let why = match &lookup.state {
                store::State::Offline(why) | store::State::Unreachable(why) => Some(why.clone()),
                _ => None,
            };
            let no_key = lookup.state == store::State::NoKey;
            state.lookup = Some(lookup);
            shop::changed(cx);
            let steps = index_changed(cx);
            if asked {
                let notice = match (reached, why) {
                    (true, _) if steps == 0 => {
                        Notification::info("Your extensions are up to date.")
                    }
                    (true, _) => Notification::info(format!(
                        "{steps} extension update{} found.",
                        if steps == 1 { "" } else { "s" }
                    )),
                    (false, Some(why)) => Notification::warning(shop::unreachable(&why))
                        .action("Try Again", RETRY_STORE_COMMAND),
                    (false, None) if no_key => Notification::info(shop::NO_KEY),
                    (false, None) => Notification::warning(
                        "The store's list is out of date, so Glint cannot install or update now.",
                    ),
                };
                shop::state(cx).notices.push(notice);
                shop::changed(cx);
            }
            then(steps, cx);
        });
    })
    .detach();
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

/// The index changed (the Glint tab looked, or the daily check): what it
/// asks of the extensions installed from the store is done. Returns how many
/// updates it found.
pub fn index_changed(cx: &mut App) -> usize {
    let Some(root) = extensions::glint_extensions_dir(cx) else {
        return 0;
    };
    let Some(system) = System::native() else {
        return 0;
    };
    let Some(index) = shop::peek(cx)
        .and_then(|state| state.lookup.as_ref())
        .filter(|lookup| lookup.can_install())
        .and_then(|lookup| lookup.index.clone())
    else {
        return 0;
    };
    let records = installed::records(&root);
    let auto_update = config::settings(cx).extensions.auto_update;
    let steps = updates::plan(&index, &records, &extensions::host(), system, auto_update);
    let found = steps
        .iter()
        .filter(|step| {
            matches!(
                step,
                Step::Update { .. } | Step::Waits { .. } | Step::AsksForMore { .. }
            )
        })
        .count();
    let accepted_of = |id: &str| -> Vec<String> {
        records
            .iter()
            .find(|record| record.id == id && record.origin == Origin::Store)
            .map(|record| record.accepted.clone())
            .unwrap_or_default()
    };
    let state = shop::state(cx);
    state
        .waiting
        .retain(|id, _| steps.iter().any(|step| step.id() == id));
    for step in steps {
        match step {
            Step::Update { id, .. } => {
                shop::state(cx).waiting.remove(&id);
                install_from_store(&id, Why::AutoUpdate, root.clone(), system, None, cx);
            }
            Step::Waits { id, to, .. } => {
                let accepted = accepted_of(&id);
                shop::state(cx).waiting.insert(
                    id,
                    Waiting {
                        to,
                        new: Vec::new(),
                        accepted,
                    },
                );
            }
            Step::AsksForMore {
                id, name, to, new, ..
            } => {
                let key = format!("asks {id} {to}");
                let text = wants_text(&name, &to, &new, glint_ui::locale(cx));
                let accepted = accepted_of(&id);
                let state = shop::state(cx);
                state
                    .waiting
                    .insert(id.clone(), Waiting { to, new, accepted });
                if state.told.insert(key) {
                    state.notices.push(Notification::info(text).action_with(
                        "Review",
                        SHOW_STORE_COMMAND,
                        id,
                    ));
                }
            }
            Step::LeaveWithdrawn {
                id,
                name,
                from,
                reason,
                ..
            } => {
                // Said when the move is done; failed, the withdrawn version
                // is removed all the same (`store_install::finish`).
                install_from_store(
                    &id,
                    Why::LeaveWithdrawn { name, from, reason },
                    root.clone(),
                    system,
                    None,
                    cx,
                );
            }
            Step::RemoveThenReview {
                id,
                name,
                reason,
                to,
                new,
            } => {
                // The withdrawn version's accepted identities stay with the
                // newer one, which Review shows marked against them.
                let accepted = accepted_of(&id);
                let state = shop::state(cx);
                state
                    .waiting
                    .insert(id.clone(), Waiting { to, new, accepted });
                if state.told.insert(format!("withdrawn {id}")) {
                    state.notices.push(
                        Notification::warning(format!("Glint removed {name}: {reason}"))
                            .action_with("Review", SHOW_STORE_COMMAND, id.clone()),
                    );
                }
                remove_withdrawn(&id, cx);
            }
            Step::Remove { id, name, reason } => {
                let state = shop::state(cx);
                if state.told.insert(format!("withdrawn {id}")) {
                    state.notices.push(Notification::warning(format!(
                        "Glint removed {name}: {reason}"
                    )));
                }
                remove_withdrawn(&id, cx);
            }
        }
    }
    // A version a running server was kept on may be withdrawn now.
    if !index.withdrawn.is_empty() {
        extensions::follow_withdrawn(cx);
    }
    shop::changed(cx);
    found
}

/// "Extensions: Update All Extensions": installs every update that waits
/// for Update alone (one that asks for more waits for its own Update).
pub fn update_all(cx: &mut App) -> usize {
    let Some(root) = extensions::glint_extensions_dir(cx) else {
        return 0;
    };
    let Some(system) = System::native() else {
        return 0;
    };
    let ids: Vec<String> = shop::peek(cx)
        .map(|state| {
            state
                .waiting
                .iter()
                .filter(|(_, waiting)| waiting.new.is_empty())
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default();
    for id in &ids {
        install_from_store(id, Why::Asked, root.clone(), system, None, cx);
    }
    ids.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_extensions::glint::permissions::{Registry, Said};

    /// In the interface's language.
    #[test]
    fn an_update_says_what_it_also_wants() {
        let new = vec![
            Sentence {
                identity: "download github.com a/ls".into(),
                said: Said::Downloads {
                    file: "ls-darwin-arm64".into(),
                    version: "2.0.0".into(),
                    size: Some(1_200_000),
                    from: Registry::GitHub,
                },
            },
            Sentence {
                identity: "snippets".into(),
                said: Said::Snippets(Some(vec!["Markdown".into()])),
            },
        ];
        assert_eq!(
            wants_text("Notes", "1.2.0", &new, Locale::En),
            "Notes 1.2.0 also wants to: Download ls-darwin-arm64 2.0.0 (1.2 MB) from github.com, \
             SHA-256 checked; Give snippets for Markdown."
        );
        assert_eq!(
            wants_text("Notes", "1.2.0", &new, Locale::Ru),
            "Notes 1.2.0 также хочет: скачивать ls-darwin-arm64 2.0.0 (1,2 МБ) с github.com и \
             проверять по SHA-256; добавить фрагменты кода для Markdown."
        );
    }
}
