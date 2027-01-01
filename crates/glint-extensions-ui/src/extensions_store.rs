//! Glint's extension store in the app: the store's state, shared by every window ([`StoreState`]),
//! the extensions each language's files are offered ([`OFFERS`]), and the Glint tab's rows and
//! detail, built from the index as plain values ([`store_rows`], [`store_detail`]) so they are
//! tested without a window. The tools Glint's code drives are extensions here too: their rows say
//! "Needs Node.js" where a program needs it, and which Glint installed them.
//!
//! Glint looks up language packs on opening a file in a trusted folder when enabled.
//! It also goes online for extensions when the Extensions view or window
//! opens (at most once an hour), when they show Open VSX's rows and no list of
//! the store was ever kept ([`read_for_pointers`]), on Install or Update, on
//! an offer's Install, and for the daily check while an extension from the
//! store is installed (`extension_updates.rs`).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glint_extensions::glint::Manifest;
use glint_extensions::glint::download::{Cancel, System};
use glint_extensions::glint::installed::{Listed, Origin};
use glint_extensions::glint::permissions::{Sentence, sentences, size};
use glint_extensions::store::index::{Choice, Date, Entry, Index};
use glint_extensions::store::permissions::{Marked, mark};
use glint_extensions::store::reviews::{self, MIN_RATINGS, Rating, Stats};
use glint_extensions::store::{self, Lookup, State, Store, Time, search};
use glint_l10n::{Locale, tr, trn};
use gpui_kit::{App, AppContext as _, Global};

use glint_base::notifications::Notification;
use glint_base::{config, extensions};

/// How long a look at the store stays fresh for the Glint tab.
pub const LOOK_EVERY: Duration = Duration::from_secs(60 * 60);

/// The extension each language's files are offered, by LSP language id: a
/// table of Glint's own, so the offer needs no network (as VS Code keeps its
/// file-type recommendations in its product).
pub const OFFERS: &[(&str, &str)] = &[
    ("typescript", "typescript"),
    ("typescriptreact", "typescript"),
    ("javascript", "typescript"),
    ("javascriptreact", "typescript"),
];

/// The extension that shows files of a kind as something else than text, by the ending of their
/// names. A table of Glint's own, as [`OFFERS`].
pub const FILE_OFFERS: &[(&str, &str)] = &[
    (".excalidraw", "excalidraw"),
    (".excalidraw.json", "excalidraw"),
];

/// What the offer of the extension `id` says.
pub fn offer_text(id: &str) -> Option<&'static str> {
    match id {
        "typescript" => Some(
            "The TypeScript extension gives TypeScript and JavaScript files completions, \
             problems, go to definition and rename.",
        ),
        "excalidraw" => Some("The Excalidraw extension shows this file as a drawing."),
        _ => None,
    }
}

/// The extension that shows `path` as something else than text, if Glint knows one.
pub fn offered_for_file(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    FILE_OFFERS
        .iter()
        .find(|(ending, _)| name.ends_with(ending))
        .map(|(_, id)| *id)
}

/// The extension files of `language` are offered, if any.
pub fn offered_for(language: &str) -> Option<&'static str> {
    OFFERS
        .iter()
        .find(|(known, _)| *known == language)
        .map(|(_, id)| *id)
}

/// An install from the store under way.
#[derive(Clone, Debug)]
pub struct Installing {
    /// The extension's name: "TypeScript and JavaScript".
    pub name: String,
    /// What the title bar names it by: its first language server's name
    /// ("TypeScript"), else its name.
    pub title: String,
    /// Bytes received, as the windows show it now.
    pub received: u64,
    /// What it fetches in all.
    pub total: u64,
    /// The install's own progress, written off the UI thread.
    pub progress: Arc<Mutex<(u64, u64)>>,
    /// Stops it.
    pub cancel: Cancel,
    /// Which install this is (a stopped one's result is not said).
    pub serial: u64,
    /// Whether the person asked for it (an auto-update is silent).
    pub asked: bool,
}

/// An update that waits for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// The version waiting.
    pub to: String,
    /// Its sentences with a new identity (empty: `extensions.autoUpdate` is
    /// off, and it asks for nothing new).
    pub new: Vec<Sentence>,
    /// The identities the person accepted (the installed version's, or the
    /// withdrawn one's that was removed): the detail marks what is new
    /// against them.
    pub accepted: Vec<String>,
}

/// The store's state in the app (a GPUI global).
pub struct StoreState {
    /// The store: Glint's own, or a test's stand-in.
    pub store: Store,
    /// What the last look at the store found.
    pub lookup: Option<Lookup>,
    /// When the store was last asked (the executor's clock).
    pub looked_at: Option<Instant>,
    /// A look is under way.
    pub loading: bool,
    /// Each extension's installs and rating, as the store last said them; `None`: it never did, and
    /// nothing is shown of them.
    pub stats: Option<Arc<BTreeMap<String, Stats>>>,
    /// When the store was last asked for them (the executor's clock).
    pub stats_at: Option<Instant>,
    /// Installs and updates under way, by extension id.
    pub installing: BTreeMap<String, Installing>,
    /// Updates that wait for the person, by extension id.
    pub waiting: BTreeMap<String, Waiting>,
    /// Notices said already: once per extension and version.
    pub told: HashSet<String>,
    /// Notices for a window to show (the daily check runs in none).
    pub notices: Vec<Notification>,
    /// The extension the Glint tab selects when it opens (a Review button).
    pub select: Option<String>,
    /// The daily check is scheduled.
    pub scheduled: bool,
    /// Grows with every change the windows show.
    pub generation: u64,
    /// Numbers installs.
    pub next_serial: u64,
}

impl Global for StoreState {}

impl Default for StoreState {
    fn default() -> Self {
        Self {
            store: Store::glint(),
            lookup: None,
            looked_at: None,
            loading: false,
            stats: None,
            stats_at: None,
            installing: BTreeMap::new(),
            waiting: BTreeMap::new(),
            told: HashSet::new(),
            notices: Vec::new(),
            select: None,
            scheduled: false,
            generation: 0,
            next_serial: 0,
        }
    }
}

/// The store's state, made when first asked for.
pub fn state(cx: &mut App) -> &mut StoreState {
    if !cx.has_global::<StoreState>() {
        cx.set_global(StoreState::default());
    }
    cx.global_mut::<StoreState>()
}

/// Whether a language lookup can use the store's latest answer. Coalesce file opens
/// across windows. Only the index is requested, never a file name or its contents.
pub fn language_index_ready(root: &Path, cx: &mut App) -> bool {
    let now = cx.background_executor().now();
    if let Some(state) = peek(cx) {
        if state.loading {
            return false;
        }
        if state.lookup.is_some()
            && state
                .looked_at
                .is_some_and(|at| now.saturating_duration_since(at) < LOOK_EVERY)
        {
            return true;
        }
    }
    let state = self::state(cx);
    state.loading = true;
    let source = state.store.clone();
    let folder = root.to_path_buf();
    let task = cx.background_spawn(async move { store::refresh(&source, &folder, Time::now()) });
    cx.spawn(async move |cx| {
        let lookup = task.await;
        cx.update(|cx| {
            let now = cx.background_executor().now();
            let state = self::state(cx);
            state.loading = false;
            state.looked_at = Some(now);
            state.lookup = Some(lookup);
            changed(cx);
            glint_base::followers::tell(|follow| follow.store_index, cx);
        });
    })
    .detach();
    false
}

/// The store's state, if there is any yet.
pub fn peek(cx: &App) -> Option<&StoreState> {
    cx.try_global::<StoreState>()
}

/// Uses `store` (a test's or a screenshot's stand-in) in place of Glint's.
pub fn use_store(store: Store, cx: &mut App) {
    let state = state(cx);
    state.store = store;
    state.lookup = None;
    state.looked_at = None;
    state.stats = None;
    state.stats_at = None;
}

/// What a look at the store asks beside its index: every extension's installs and rating. Only of a
/// store that answered just now; `None`: nothing new to show. Blocks.
pub fn stats_after(store: &Store, lookup: &Lookup) -> Option<BTreeMap<String, Stats>> {
    if lookup.state != State::Fresh {
        return None;
    }
    match reviews::stats(store) {
        Ok(stats) => Some(stats),
        Err(why) => {
            log::debug!("the store gave no install counts: {why}");
            None
        }
    }
}

/// Keeps what [`stats_after`] gave; the ones kept before stay when it gave none.
pub fn keep_stats(stats: Option<BTreeMap<String, Stats>>, cx: &mut App) {
    let now = cx.background_executor().now();
    let state = state(cx);
    state.stats_at = Some(now);
    if let Some(stats) = stats {
        state.stats = Some(Arc::new(stats));
    }
}

/// Asks the store for the installs and ratings alone, at most once an hour: its index is
/// fresh, from an install that asked for no counts.
pub fn read_stats(cx: &mut App) {
    let now = cx.background_executor().now();
    let state = state(cx);
    let fresh = state
        .stats_at
        .is_some_and(|at| now.saturating_duration_since(at) < LOOK_EVERY);
    let Some(lookup) = state.lookup.clone().filter(|_| !fresh) else {
        return;
    };
    state.stats_at = Some(now);
    let store = state.store.clone();
    let read = cx.background_spawn(async move { stats_after(&store, &lookup) });
    cx.spawn(async move |cx| {
        let stats = read.await;
        cx.update(|cx| {
            keep_stats(stats, cx);
            changed(cx);
        });
    })
    .detach();
}

/// The rating of `extension` as its reviews just said it: newer than the hourly counts.
pub fn rated(extension: &str, rating: Option<Rating>, cx: &mut App) {
    let state = state(cx);
    let mut stats = state.stats.as_deref().cloned().unwrap_or_default();
    let known = stats.get(extension).copied().unwrap_or_default();
    if known.rating == rating {
        return;
    }
    stats.insert(extension.to_string(), Stats { rating, ..known });
    state.stats = Some(Arc::new(stats));
    changed(cx);
}

/// "12.3k installs", as the store counted them; `None` for none: a count that was never
/// made is not told from it.
pub fn installs_text(installs: u64, locale: Locale) -> Option<String> {
    let short = |unit| in_units(installs, unit);
    match installs {
        0 => None,
        1..1_000 => Some(trn!(locale, installs, "{n} install", "{n} installs")),
        1_000..1_000_000 => Some(tr!(locale, "{count}k installs", count = short(1_000))),
        _ => Some(tr!(locale, "{count}M installs", count = short(1_000_000))),
    }
}

/// `count` in `unit`s with one decimal: cut, not rounded, so never more than there are.
fn in_units(count: u64, unit: u64) -> String {
    let tenths = count / (unit / 10);
    match tenths % 10 {
        0 => (tenths / 10).to_string(),
        tenth => format!("{}.{tenth}", tenths / 10),
    }
}

/// "★ 4.6 · ↓ 12.3k", what a row of a list has room for: the arrow is what Open VSX's rows
/// show their downloads with. `None`: nothing is known.
pub fn row_counts(stats: Stats) -> Option<String> {
    let installs = match stats.installs {
        0 => None,
        few @ 1..1_000 => Some(format!("↓ {few}")),
        some @ 1_000..1_000_000 => Some(format!("↓ {}k", in_units(some, 1_000))),
        many => Some(format!("↓ {}M", in_units(many, 1_000_000))),
    };
    let said: Vec<String> = [stars_text(stats.rating), installs]
        .into_iter()
        .flatten()
        .collect();
    (!said.is_empty()).then(|| said.join(" · "))
}

/// "★ 4.6", for a list: only from three ratings on, since one is not an average.
pub fn stars_text(rating: Option<Rating>) -> Option<String> {
    rating
        .filter(|rating| rating.count >= MIN_RATINGS)
        .map(|rating| format!("★ {:.1}", rating.average))
}

/// "★ 4.6 · 128 ratings", where there is room to say of how many it is.
pub fn rating_text(rating: Rating, locale: Locale) -> String {
    let count = trn!(locale, rating.count, "{n} rating", "{n} ratings");
    format!("★ {:.1} · {count}", rating.average)
}

/// The windows redraw what they show of the store.
pub fn changed(cx: &mut App) {
    state(cx).generation += 1;
}

/// Open VSX's rows are shown: they point to Glint's extensions by the store's list. The one kept
/// from an earlier look serves; with none ever kept, the store is asked for it, off the UI thread.
/// A store that does not answer is not counted as a look: the rows say their downloads, and the
/// next opening asks again.
pub fn read_for_pointers(cx: &mut App) {
    let Some(root) = glint_base::extensions::glint_extensions_dir(cx) else {
        return;
    };
    let state = state(cx);
    if state.loading || state.lookup.as_ref().is_some_and(|l| l.index.is_some()) {
        return;
    }
    let source = state.store.clone();
    cx.spawn(async move |cx| {
        let (kept_source, kept_root) = (source.clone(), root.clone());
        let kept = cx
            .background_spawn(async move { store::kept(&kept_source, &kept_root, Time::now()) })
            .await;
        if let Some(kept) = kept.filter(|kept| kept.index.is_some()) {
            cx.update(|cx| {
                let state = self::state(cx);
                if state.lookup.as_ref().is_none_or(|l| l.index.is_none()) {
                    state.lookup = Some(kept);
                    changed(cx);
                }
            });
            return;
        }
        // One look at a time: the Glint tab may be asking already.
        let ask = cx.update(|cx| {
            let state = self::state(cx);
            if state.loading {
                return false;
            }
            state.loading = true;
            changed(cx);
            true
        });
        if !ask {
            return;
        }
        let (lookup, stats) = cx
            .background_spawn(async move {
                let lookup = store::refresh(&source, &root, Time::now());
                let stats = stats_after(&source, &lookup);
                (lookup, stats)
            })
            .await;
        cx.update(|cx| {
            let now = cx.background_executor().now();
            let state = self::state(cx);
            state.loading = false;
            if lookup.index.is_some() {
                state.looked_at = Some(now);
            }
            state.lookup = Some(lookup);
            keep_stats(stats, cx);
            changed(cx);
            glint_base::followers::tell(|follow| follow.store_index, cx);
        });
    })
    .detach();
}

/// What an install under way of `id` shows: "3.2 of 9.3 MB".
pub fn progress_text(received: u64, total: u64) -> String {
    if total == 0 {
        return format!("{:.1} MB", received as f64 / 1_000_000.0);
    }
    format!(
        "{:.1} of {:.1} MB",
        received.min(total) as f64 / 1_000_000.0,
        total as f64 / 1_000_000.0
    )
}

/// A day as the store's lines write it: "1 December".
pub fn day(date: Date) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let month = MONTHS
        .get(date.month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("");
    format!("{} {month}", date.day)
}

/// The line above the Glint tab's rows: loading, offline, out of date, or
/// the store could not be reached; `None` for a fresh index.
pub fn status_line(lookup: Option<&Lookup>, loading: bool) -> Option<String> {
    if loading && lookup.is_none_or(|lookup| lookup.index.is_none()) {
        return Some("Loading the extension store…".into());
    }
    let lookup = lookup?;
    let date = lookup
        .index
        .as_ref()
        .map(|index| day(index.published.date()))
        .unwrap_or_default();
    match &lookup.state {
        State::Fresh => None,
        State::Offline(_) => Some(format!("Offline: the store as of {date}")),
        State::Expired => Some(format!(
            "The store's list is out of date ({date}), so Glint cannot install or update now. \
             Glint will try again."
        )),
        State::Unreachable(why) => Some(unreachable(why)),
        State::NoKey => Some(NO_KEY.into()),
    }
}

/// What a Glint without the store's key says (a build made before the
/// store had a key): it asks no store, so there is nothing to try again.
pub const NO_KEY: &str =
    "This build of Glint has no key for the extension store, so it cannot install from it.";

/// Whether this Glint can use its store: it has the store's key.
pub fn has_key(cx: &App) -> bool {
    peek(cx).map_or_else(
        || Store::glint().key.is_ok(),
        |state| state.store.key.is_ok(),
    )
}

/// "Glint could not reach the extension store: <why>."
pub fn unreachable(why: &str) -> String {
    let why = why.trim_end_matches('.');
    format!("Glint could not reach the extension store: {why}.")
}

/// What a Glint tab row says on its right, and what ↵ does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    /// Not installed: what it fetches on this system; ↵ installs it.
    Install {
        /// Bytes: its archive and its downloads for this system.
        size: u64,
    },
    /// Not installed, from an index that cannot install now (out of date,
    /// or kept from before): its size only.
    Listed {
        /// Bytes.
        size: u64,
    },
    /// Installing: how far; ↵ stops it.
    Installing {
        /// Bytes received.
        received: u64,
        /// In all.
        total: u64,
    },
    /// Installed at `version`.
    Installed {
        /// The version installed.
        version: String,
        /// The version waiting, and whether it asks for more.
        update: Option<(String, bool)>,
        /// Its folder extension takes its place (the author's own).
        from_folder: bool,
        /// A tool Glint 0.5 or 0.6 installed, at the program's own version.
        earlier: bool,
    },
    /// A program of it runs with Node.js, and there is none: no Install, the
    /// Install Guide in its place.
    NeedsNode {
        /// It is installed all the same (⌘↵ uninstalls it).
        installed: bool,
    },
    /// Its newest version needs a newer Glint ("0.8.0").
    NeedsGlint(String),
    /// No build for this system.
    NoBuild,
}

impl RowState {
    /// The row's right side: "9.3 MB", "3.2 of 9.3 MB", "✓ 1.0.0", "✓ 0.17.6
    /// (installed by an earlier Glint)", "Needs Glint 0.8.0", "Needs
    /// Node.js", "No build for this system".
    pub fn note(&self) -> String {
        match self {
            RowState::Install { size: bytes } | RowState::Listed { size: bytes } => size(*bytes),
            RowState::Installing { received, total } => progress_text(*received, *total),
            RowState::Installed {
                version,
                earlier: true,
                ..
            } => format!("✓ {version} (installed by an earlier Glint)"),
            RowState::Installed { version, .. } => format!("✓ {version}"),
            RowState::NeedsNode { .. } => "Needs Node.js".into(),
            RowState::NeedsGlint(minimum) if minimum.is_empty() => "Needs a newer Glint".into(),
            RowState::NeedsGlint(minimum) => format!("Needs Glint {minimum}"),
            RowState::NoBuild => "No build for this system".into(),
        }
    }

    /// What ↵ does, as its label: "Install", "Stop", "Update to 1.1.0",
    /// "Update to 1.2.0 · asks for more"; `None` when ↵ does nothing.
    pub fn action(&self) -> Option<String> {
        match self {
            RowState::Install { .. } => Some("Install".into()),
            RowState::Installing { .. } => Some("Stop".into()),
            RowState::NeedsNode { .. } => Some("Install Guide".into()),
            RowState::Installed {
                update: Some((to, false)),
                ..
            } => Some(format!("Update to {to}")),
            RowState::Installed {
                update: Some((to, true)),
                ..
            } => Some(format!("Update to {to} · asks for more")),
            _ => None,
        }
    }

    /// Whether ⌘↵ uninstalls it (installed from the store).
    pub fn can_uninstall(&self) -> bool {
        matches!(
            self,
            RowState::Installed {
                from_folder: false,
                ..
            } | RowState::NeedsNode { installed: true }
        )
    }
}

/// A row of the Glint tab.
#[derive(Clone, Debug, PartialEq)]
pub struct StoreRow {
    /// The extension's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// "by Glint", or its publisher.
    pub by: String,
    /// Its newest version.
    pub version: Option<String>,
    /// Glint's own (the registry's `glint/` folder).
    pub by_glint: bool,
    /// One line about it.
    pub description: String,
    /// The initial its mark shows (it has no icon of its own yet).
    pub initial: String,
    /// Its state.
    pub state: RowState,
    /// A connector's (first) server, for how it works: "Remote · OAuth or an API key".
    pub connector: Option<glint_extensions::glint::manifest::McpServerContribution>,
    /// Its installs and rating, as the store counts them.
    pub stats: Stats,
}

/// What the Glint tab needs to build its rows.
#[derive(Clone, Copy)]
pub struct RowsOf<'a> {
    /// The index shown.
    pub index: &'a Index,
    /// Whether it can install now (fresh).
    pub can_install: bool,
    /// What is typed.
    pub query: &'a str,
    /// Glint's own extensions installed now.
    pub listed: &'a [Listed],
    /// Installs under way.
    pub installing: &'a BTreeMap<String, Installing>,
    /// Updates waiting.
    pub waiting: &'a BTreeMap<String, Waiting>,
    /// This Glint.
    pub host: &'a glint_extensions::glint::Host,
    /// This system.
    pub system: System,
    /// Whether Node.js is there (`None`: not looked for yet).
    pub node: Option<bool>,
    /// Installs and ratings, if the store said any.
    pub stats: Option<&'a BTreeMap<String, Stats>>,
}

/// Whether any of `manifest`'s downloads runs with Node.js.
fn needs_node(manifest: &Manifest) -> bool {
    manifest
        .downloads
        .iter()
        .any(|download| download.runs_with_node)
}

/// The rows of the Glint tab: the index's extensions that match the query
/// (with nothing typed: Glint's own first, then the most installed, then by name), each
/// with its state.
pub fn store_rows(of: RowsOf<'_>) -> Vec<StoreRow> {
    let stats = |id: &str| {
        of.stats
            .and_then(|stats| stats.get(id))
            .copied()
            .unwrap_or_default()
    };
    let mut rows: Vec<StoreRow> = search::search(of.index, of.query, of.host)
        .into_iter()
        .filter_map(|entry| {
            let state = row_state(entry, &of)?;
            let name = entry.name().to_string();
            Some(StoreRow {
                id: entry.id.clone(),
                initial: name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default(),
                by: if entry.by_glint {
                    "by Glint".into()
                } else {
                    entry.publisher.name.clone()
                },
                version: entry.newest().map(|version| version.version.to_string()),
                by_glint: entry.by_glint,
                description: entry.field("description").to_string(),
                connector: entry
                    .newest()
                    .filter(|_| entry.is_connector())
                    .and_then(|version| version.read(of.host).ok())
                    .and_then(|manifest| manifest.mcp_servers.into_iter().next()),
                stats: stats(&entry.id),
                name,
                state,
            })
        })
        .collect();
    if of.query.trim().is_empty() {
        // The search's order is by name, which a stable sort keeps among equals.
        rows.sort_by_key(|row| (!row.by_glint, std::cmp::Reverse(row.stats.installs)));
    }
    rows
}

fn row_state(entry: &Entry, of: &RowsOf<'_>) -> Option<RowState> {
    if let Some(installing) = of.installing.get(&entry.id) {
        return Some(RowState::Installing {
            received: installing.received,
            total: installing.total,
        });
    }
    let installed = of.listed.iter().find(|listed| listed.record.id == entry.id);
    let without_node = of.node == Some(false);
    if let Some(listed) = installed {
        if without_node
            && listed
                .extension
                .as_ref()
                .is_ok_and(|installed| needs_node(&installed.manifest))
        {
            return Some(RowState::NeedsNode { installed: true });
        }
        return Some(RowState::Installed {
            version: listed.record.version.clone(),
            update: of
                .waiting
                .get(&entry.id)
                .filter(|_| of.can_install)
                .map(|waiting| (waiting.to.clone(), !waiting.new.is_empty())),
            from_folder: matches!(listed.record.origin, Origin::Folder(_)),
            earlier: listed.record.earlier,
        });
    }
    Some(match of.index.choose(&entry.id, of.host, of.system) {
        Choice::Install { manifest, .. } if without_node && needs_node(&manifest) => {
            RowState::NeedsNode { installed: false }
        }
        Choice::Install { version, .. } if of.can_install => RowState::Install {
            size: version.size_on(of.system),
        },
        Choice::Install { version, .. } => RowState::Listed {
            size: version.size_on(of.system),
        },
        Choice::NeedsGlint(minimum) => RowState::NeedsGlint(minimum),
        Choice::NoBuild(_) => RowState::NoBuild,
        // Every version withdrawn: not offered.
        Choice::Unavailable => return None,
    })
}

/// The detail under the Glint tab's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreDetail {
    /// Its description.
    pub description: String,
    /// "glinthq on GitHub · Apache-2.0 · 1.0.0 · 1 December 2026".
    pub facts: String,
    /// Its repository's address.
    pub repository: String,
    /// What it gives: "1 language server: TypeScript".
    pub gives: String,
    /// Each tool's program, its licence and maker: "Ruff: MIT, Astral".
    pub programs: Vec<String>,
    /// When Glint uses each tool, in one sentence.
    pub used: Vec<&'static str>,
    /// Its permission sentences; an update's new ones marked.
    pub permissions: Vec<Marked>,
    /// Where it goes: its folder as the system writes it.
    pub folder: String,
    /// A connector's (first) server, for its tools.
    pub connector: Option<glint_extensions::glint::manifest::McpServerContribution>,
}

/// The detail of `id` in `index`: the version this Glint would install (or
/// the newest one), its permission sentences against what the person
/// accepted (`accepted`, when installed: an update's new sentences are
/// marked), its folder (`folder`).
pub fn store_detail(
    index: &Index,
    id: &str,
    accepted: Option<&[String]>,
    host: &glint_extensions::glint::Host,
    system: System,
    folder: String,
) -> Option<StoreDetail> {
    store_detail_in(index, id, accepted, host, system, folder, Locale::En)
}

pub(crate) fn store_detail_in(
    index: &Index,
    id: &str,
    accepted: Option<&[String]>,
    host: &glint_extensions::glint::Host,
    system: System,
    folder: String,
    locale: Locale,
) -> Option<StoreDetail> {
    let entry = index.entry(id)?;
    let (version, manifest) = match index.choose(id, host, system) {
        Choice::Install { version, manifest } => (version, Some(*manifest)),
        _ => (entry.newest()?, None),
    };
    let date = version.published.date();
    let licence = version
        .value
        .get("license")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let repository = version
        .value
        .get("repository")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut facts = vec![format!("{} on GitHub", entry.publisher.github)];
    if !licence.is_empty() {
        facts.push(licence);
    }
    facts.push(version.version.clone());
    facts.push(format!("{} {}", day(date), date.year));
    let tools: Vec<_> = manifest
        .as_ref()
        .map(|manifest| manifest.tools.iter().map(|tool| tool.tool).collect())
        .unwrap_or_default();
    let (gives, permissions) = match &manifest {
        Some(manifest) => {
            let size_of = |name: &str| version.download_size(name, system);
            let said = sentences(manifest, system, host, &size_of);
            let permissions = match accepted {
                Some(accepted) => mark(accepted, &said),
                None => said
                    .into_iter()
                    .map(|sentence| Marked {
                        sentence,
                        new: false,
                    })
                    .collect(),
            };
            (gives_in(manifest, locale), permissions)
        }
        None => (String::new(), Vec::new()),
    };
    Some(StoreDetail {
        description: entry.field("description").to_string(),
        facts: facts.join(" · "),
        repository,
        gives,
        programs: tools
            .iter()
            .map(|tool| format!("{}: {}, {}", tool.name(), tool.license(), tool.maker()))
            .collect(),
        used: tools.iter().map(|tool| tool.when_used()).collect(),
        permissions,
        folder,
        connector: manifest.and_then(|manifest| manifest.mcp_servers.into_iter().next()),
    })
}

/// "1 language server: TypeScript · 2 color themes · snippets"; for a connector, how it works:
/// "Remote · OAuth or an API key".
pub fn gives(manifest: &glint_extensions::glint::Manifest) -> String {
    gives_in(manifest, Locale::En)
}

pub(crate) fn gives_in(manifest: &Manifest, locale: Locale) -> String {
    if let Some(how) = crate::connector_words::how_it_works(manifest, locale) {
        return how;
    }
    let count = |n: usize, one: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {one}s")),
    };
    let servers = (!manifest.language_servers.is_empty()).then(|| {
        let names: Vec<&str> = manifest
            .language_servers
            .iter()
            .map(|server| server.name.as_str())
            .collect();
        format!(
            "{}: {}",
            count(names.len(), "language server").unwrap_or_default(),
            names.join(", ")
        )
    });
    let tools = (!manifest.tools.is_empty()).then(|| {
        let names: Vec<&str> = manifest.tools.iter().map(|tool| tool.tool.name()).collect();
        format!(
            "{} {}: {}",
            names.len(),
            if names.len() == 1 { "tool" } else { "tools" },
            names.join(", ")
        )
    });
    let formatters = (!manifest.formatters.is_empty()).then(|| {
        let names: Vec<&str> = manifest
            .formatters
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        format!(
            "{} {}: {}",
            names.len(),
            if names.len() == 1 {
                "formatter"
            } else {
                "formatters"
            },
            names.join(", ")
        )
    });
    let parts: Vec<String> = [
        servers,
        tools,
        formatters,
        glint_extensions::glint::permissions::highlighting(manifest)
            .map(|sentence| sentence.text(locale)),
        count(manifest.themes.len(), "color theme"),
        count(manifest.icon_themes.len(), "file icon theme"),
        (!manifest.snippets.is_empty()).then(|| "snippets".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        "nothing Glint uses yet".into()
    } else {
        parts.join(" · ")
    }
}

/// Whether the extension `id` may be offered at all: the person has not answered Don't
/// Show Again, offers are on, and it is not installed. A folder's host offers it once
/// (`glint_project_host::project_host::ProjectHost::may_offer`).
pub fn offer_allowed(id: &str, cx: &App) -> bool {
    let settings = config::settings(cx);
    // Without the store's key an Install could never work: the server's own words stay.
    has_key(cx)
        && !settings.extensions.ignore_recommendations
        && !settings
            .glint
            .extensions_ignored_recommendations
            .iter()
            .any(|ignored| ignored == id)
        && !extensions::glint_extensions(cx)
            .iter()
            .any(|listed| listed.record.id == id)
}

/// Has the Extensions view select `id` once the store lists it: Review.
pub fn select_in_store(id: Option<&str>, cx: &mut App) {
    state(cx).select = id.map(str::to_string);
}

#[cfg(test)]
mod language_tests {
    use super::*;
    use glint_base::followers::Followers;
    use glint_extensions::store::stand_in::StoreStandIn;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn automatic_language_refresh_runs_the_stores_update_handler(cx: &mut TestAppContext) {
        struct Followed;
        impl Global for Followed {}
        let root = glint_platform::temp::run_dir("language-index");
        std::fs::create_dir_all(&root).unwrap();
        let store = StoreStandIn::start().unwrap();
        cx.update(|cx| {
            cx.set_global(Followers {
                language: |_| {},
                extensions: |_| {},
                extension_code: |_| {},
                extensions_read: |_| {},
                store_index: |cx| cx.set_global(Followed),
                sign_ins: |_| {},
            });
            use_store(store.store(), cx);
            assert!(!language_index_ready(&root, cx));
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(peek(cx).unwrap().lookup.as_ref().unwrap().can_install());
            assert!(cx.has_global::<Followed>());
        });
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_extensions::glint::installed::Record;
    use glint_extensions::store::index::{Time, signed_file, verify};
    use glint_extensions::store::publish;
    use glint_extensions::store::stand_in::StoreStandIn;
    use glint_extensions::tools::Arch;
    use glint_platform::Platform;

    fn mac() -> System {
        System::new(Platform::Mac, Arch::Aarch64)
    }

    const SHA512: &str = "sha512-gowzar9MwS/aRWp6f3a4KUqzRjAZjOsmGNCM6LcTgXum+dBfgsBVMN+AgvOCCbguXyick6LJhpBszxMebJ8syA==";

    fn manifest(id: &str, name: &str, version: &str, glint: &str, extra: &str) -> String {
        format!(
            r#"{{ "id": "{id}", "name": "{name}", "version": "{version}", "publisher": "glint",
               "description": "{name} for the tests.", "license": "Apache-2.0",
               "repository": "https://github.com/glinthq/extensions", "glint": "{glint}"{extra} }}"#
        )
    }

    /// What a manifest contributes with a program that is built for `system` only.
    fn program(contributes: &str, runs: &str, system: &str) -> String {
        format!(
            r#", "contributes": {{ {contributes} }}, "downloads": {{ "ls": {{ "npm": "ls-{{npm-os}}-{{npm-cpu}}",
               "version": "1.0.0", "program": "bin/ls"{runs}, "integrity": {{ "{system}": "{SHA512}" }} }} }}"#
        )
    }

    /// A language server built for `system` only.
    fn server(system: &str) -> String {
        program(
            r#""languageServers": [{ "id": "x-ls", "name": "X", "languages": ["markdown"],
               "download": { "from": "ls", "args": [] } }]"#,
            "",
            system,
        )
    }

    /// The tool `id`, for Apple silicon.
    fn tool(id: &str, runs: &str) -> String {
        program(
            &format!(r#""tools": [{{ "id": "{id}", "download": "ls" }}]"#),
            runs,
            "macos-aarch64",
        )
    }

    fn index_of(manifests: &[String]) -> Index {
        let store = StoreStandIn::start().expect("store");
        for manifest in manifests {
            store
                .publish_sized(
                    &[("glint-extension.json", manifest.as_bytes())],
                    &[("ls", "macos-aarch64", 9_300_000)],
                )
                .expect("published");
        }
        store.fresh_index()
    }

    fn listed(id: &str, version: &str, origin: Origin) -> Listed {
        Listed {
            record: Record {
                id: id.into(),
                version: version.into(),
                origin,
                accepted: Vec::new(),
                earlier: false,
            },
            extension: Err(glint_extensions::glint::ReadError::Unreadable(
                "not read".into(),
            )),
        }
    }

    /// An update to `to` that waits.
    fn waiting(to: &str, new: Vec<Sentence>) -> Waiting {
        Waiting {
            to: to.into(),
            new,
            accepted: Vec::new(),
        }
    }

    /// Installs and stars (stars only from three ratings); with nothing typed Glint's own first,
    /// then by installs; missing stats show nothing.
    #[test]
    fn counts_and_stars() {
        let host = glint_base::extensions::host();
        let index = index_of(&[
            manifest("aaa", "Alone", "1.0.0", ">=0.5.0", ""),
            manifest("bbb", "Busy", "1.0.0", ">=0.5.0", ""),
            manifest("ccc", "Counted", "1.0.0", ">=0.5.0", ""),
        ]);
        let mut index = index;
        for entry in &mut index.extensions {
            entry.by_glint = entry.id == "aaa";
        }
        let said = |installs, average, count| Stats {
            installs,
            rating: Some(Rating { average, count }),
        };
        let stats = BTreeMap::from([
            ("aaa".to_string(), said(1, 5.0, 2)),
            ("ccc".to_string(), said(12_345, 4.58, 3)),
        ]);
        let (none, no_installs) = (BTreeMap::new(), BTreeMap::new());
        let of = RowsOf {
            index: &index,
            can_install: true,
            query: "",
            listed: &[],
            installing: &no_installs,
            waiting: &none,
            host: &host,
            system: mac(),
            node: None,
            stats: Some(&stats),
        };
        let shown = |of: RowsOf<'_>| -> Vec<(String, Option<String>, Option<String>)> {
            store_rows(of)
                .iter()
                .map(|row| {
                    (
                        row.id.clone(),
                        installs_text(row.stats.installs, Locale::En),
                        stars_text(row.stats.rating),
                    )
                })
                .collect()
        };
        let row = |id: &str, installs: Option<&str>, stars: Option<&str>| {
            (
                id.to_string(),
                installs.map(str::to_string),
                stars.map(str::to_string),
            )
        };
        assert_eq!(
            shown(of),
            [
                row("aaa", Some("1 install"), None),
                row("ccc", Some("12.3k installs"), Some("★ 4.6")),
                row("bbb", None, None),
            ]
        );
        assert_eq!(
            shown(RowsOf { stats: None, ..of }),
            [
                row("aaa", None, None),
                row("bbb", None, None),
                row("ccc", None, None),
            ]
        );
        // What is typed orders by how well it matches, not by installs.
        let typed = shown(RowsOf {
            query: "busy",
            ..of
        });
        assert_eq!(typed, [row("bbb", None, None)]);

        let counts = |installs, average, count| {
            let rating = Some(Rating { average, count });
            row_counts(Stats { installs, rating })
        };
        assert_eq!(counts(1_299_999, 4.6, 3).as_deref(), Some("★ 4.6 · ↓ 1.2M"));
        assert_eq!(counts(12_345, 4.6, 2).as_deref(), Some("↓ 12.3k"));
        assert_eq!(counts(999, 4.6, 0).as_deref(), Some("↓ 999"));
        assert_eq!(counts(0, 4.6, 2), None);
        let installs = |count| installs_text(count, Locale::En).unwrap_or_default();
        assert_eq!(installs(999), "999 installs");
        assert_eq!(installs(1_000), "1k installs");
        assert_eq!(installs(999_999), "999.9k installs");
        assert_eq!(installs(1_250_000), "1.2M installs");
        assert_eq!(
            installs_text(12_345, Locale::Ru).as_deref(),
            Some("12.3k установок")
        );
        let rating = |count| Rating {
            average: 4.58,
            count,
        };
        assert_eq!(rating_text(rating(128), Locale::En), "★ 4.6 · 128 ratings");
        assert_eq!(rating_text(rating(1), Locale::En), "★ 4.6 · 1 rating");
    }

    /// What each row says on its right, what ↵ does, and whether ⌘↵ uninstalls it.
    #[test]
    fn each_row_says_its_state_and_what_it_offers() {
        const NODE: &str = r#", "runsWith": "node""#;
        let host = glint_base::extensions::host();
        let index = index_of(&[
            manifest("asking", "Asking", "1.2.0", ">=0.5.0", ""),
            manifest("busy", "Busy", "1.0.0", ">=0.5.0", ""),
            manifest("current", "Current", "1.0.0", ">=0.5.0", ""),
            manifest(
                "fresh",
                "Fresh",
                "1.0.0",
                ">=0.5.0",
                &server("macos-aarch64"),
            ),
            manifest("future", "Future", "2.0.0", ">=99.0.0", ""),
            manifest(
                "linux",
                "Linux Only",
                "1.0.0",
                ">=0.5.0",
                &server("linux-x86_64"),
            ),
            manifest("mine", "Mine", "1.0.0", ">=0.5.0", ""),
            manifest(
                "prettier",
                "Prettier",
                "1.0.0",
                ">=0.7.0",
                &tool("prettier", NODE),
            ),
            manifest("ruff", "Ruff", "1.0.0", ">=0.7.0", &tool("ruff", "")),
            manifest("updating", "Updating", "1.1.0", ">=0.5.0", ""),
        ]);
        let installing = BTreeMap::from([(
            "busy".to_string(),
            Installing {
                name: "Busy".into(),
                title: "Busy".into(),
                received: 3_200_000,
                total: 9_300_000,
                progress: Arc::new(Mutex::new((0, 0))),
                cancel: Cancel::default(),
                serial: 1,
                asked: true,
            },
        )]);
        let snippets = Sentence {
            identity: "snippets".into(),
            said: glint_extensions::glint::permissions::Said::Snippets(None),
        };
        let waiting = BTreeMap::from([
            ("asking".to_string(), waiting("1.2.0", vec![snippets])),
            ("ruff".to_string(), waiting("1.0.0", Vec::new())),
            ("updating".to_string(), waiting("1.1.0", Vec::new())),
        ]);
        let mut installed = vec![
            listed("asking", "1.0.0", Origin::Store),
            listed("current", "1.0.0", Origin::Store),
            listed("mine", "1.0.0", Origin::Folder("mine".into())),
            listed("ruff", "0.17.6", Origin::Store),
            listed("updating", "1.0.0", Origin::Store),
        ];
        // A tool Glint 0.5 or 0.6 installed, now its extension.
        installed[3].record.earlier = true;
        let of = RowsOf {
            index: &index,
            can_install: true,
            query: "",
            listed: &installed,
            installing: &installing,
            waiting: &waiting,
            host: &host,
            system: mac(),
            node: Some(true),
            stats: None,
        };
        let said = |of: RowsOf<'_>| -> Vec<String> {
            store_rows(of)
                .iter()
                .map(|row| {
                    let action = row.state.action().unwrap_or_default();
                    let uninstall = if row.state.can_uninstall() {
                        "⌘↵"
                    } else {
                        ""
                    };
                    let row = [&row.name, &row.state.note(), &action, uninstall].join(" | ");
                    row.trim_end_matches([' ', '|']).to_string()
                })
                .collect()
        };
        assert_eq!(
            said(of),
            [
                "Asking | ✓ 1.0.0 | Update to 1.2.0 · asks for more | ⌘↵",
                "Busy | 3.2 of 9.3 MB | Stop",
                "Current | ✓ 1.0.0 |  | ⌘↵",
                "Fresh | 9.3 MB | Install",
                "Future | Needs Glint 99.0.0",
                "Linux Only | No build for this system",
                "Mine | ✓ 1.0.0",
                "Prettier | 9.3 MB | Install",
                "Ruff | ✓ 0.17.6 (installed by an earlier Glint) | Update to 1.0.0 | ⌘↵",
                "Updating | ✓ 1.0.0 | Update to 1.1.0 | ⌘↵",
            ]
        );
        assert!(store_rows(of).iter().all(|row| row.by == "by Glint"));

        // An index that cannot install (out of date, kept from before): no Install, no Update.
        assert_eq!(
            said(RowsOf {
                can_install: false,
                ..of
            }),
            [
                "Asking | ✓ 1.0.0 |  | ⌘↵",
                "Busy | 3.2 of 9.3 MB | Stop",
                "Current | ✓ 1.0.0 |  | ⌘↵",
                "Fresh | 9.3 MB",
                "Future | Needs Glint 99.0.0",
                "Linux Only | No build for this system",
                "Mine | ✓ 1.0.0",
                "Prettier | 9.3 MB",
                "Ruff | ✓ 0.17.6 (installed by an earlier Glint) |  | ⌘↵",
                "Updating | ✓ 1.0.0 |  | ⌘↵",
            ]
        );

        // Without Node.js, what runs with it offers the guide; until it was looked for, Install.
        let named = |query, node, listed| {
            said(RowsOf {
                query,
                node,
                listed,
                ..of
            })
        };
        assert_eq!(
            named("prettier", Some(false), &installed),
            ["Prettier | Needs Node.js | Install Guide"]
        );
        assert_eq!(
            named("prettier", None, &installed),
            ["Prettier | 9.3 MB | Install"]
        );
        assert_eq!(
            named("fresh", Some(false), &installed),
            ["Fresh | 9.3 MB | Install"]
        );
        // Installed, it can still be uninstalled.
        let manifest = manifest(
            "prettier",
            "Prettier",
            "1.0.0",
            ">=0.7.0",
            &tool("prettier", NODE),
        );
        let mut prettier = listed("prettier", "1.0.0", Origin::Store);
        prettier.extension = Ok(glint_extensions::glint::Installed {
            manifest: Manifest::parse(std::path::Path::new(""), &manifest, &host)
                .expect("manifest"),
            origin: Origin::Store,
            dir: "prettier".into(),
            downloads: "prettier/downloads".into(),
            earlier: false,
        });
        assert_eq!(
            named("prettier", Some(false), &[prettier]),
            ["Prettier | Needs Node.js | Install Guide | ⌘↵"]
        );
    }

    /// The detail's facts, what it gives, its permission sentences with an update's new ones
    /// marked, and of a tool its program's licence and maker, and when Glint uses it.
    #[test]
    fn the_detail_marks_new_sentences() {
        let host = glint_base::extensions::host();
        let themes = r#", "contributes": { "themes": [{ "label": "Dark", "uiTheme": "vs-dark", "path": "dark.json" }],
            "snippets": [{ "language": "markdown", "path": "notes.json" }] }"#;
        let index = index_of(&[
            manifest("notes", "Notes", "1.2.0", ">=0.5.0", themes),
            manifest("ruff", "Ruff", "1.0.0", ">=0.7.0", &tool("ruff", "")),
        ]);
        let accepted = ["color themes".to_string()];
        let detail = |id, accepted| {
            store_detail(&index, id, accepted, &host, mac(), "~/extensions".into()).expect(id)
        };
        let notes = detail("notes", Some(&accepted[..]));
        assert_eq!(notes.description, "Notes for the tests.");
        assert!(
            notes
                .facts
                .starts_with("glinthq on GitHub · Apache-2.0 · 1.2.0 · "),
            "{}",
            notes.facts
        );
        assert_eq!(notes.gives, "1 color theme · snippets");
        let marked: Vec<(String, bool)> = notes
            .permissions
            .iter()
            .map(|m| (m.sentence.text(Locale::En), m.new))
            .collect();
        assert_eq!(
            marked,
            [
                ("Color themes: Dark".to_string(), false),
                ("Snippets for Markdown".to_string(), true)
            ]
        );
        assert!(notes.programs.is_empty() && notes.used.is_empty());

        let ruff = detail("ruff", None);
        assert_eq!(ruff.gives, "1 tool: Ruff");
        assert_eq!(ruff.programs, ["Ruff: MIT, Astral"]);
        assert_eq!(
            ruff.used,
            [
                "Glint lints with it where a project has a ruff.toml or [tool.ruff] and no Ruff of its own, and formats with it where \"editor.defaultFormatter\" is \"ruff\"."
            ]
        );
        assert!(ruff.permissions.iter().all(|sentence| !sentence.new));
    }

    /// `glint-store` checks a server's languages against the list it keeps
    /// (its crate does not depend on `glint-syntax`): it is Glint's own.
    #[test]
    fn the_store_tool_knows_glints_languages() {
        let glint: Vec<(String, String)> = glint_syntax::LanguageId::ALL
            .iter()
            .map(|language| (language.as_str().to_string(), language.name().to_string()))
            .collect();
        let tool: Vec<(String, String)> = publish::LANGUAGES
            .iter()
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .collect();
        assert_eq!(
            tool, glint,
            "crates/glint-extensions/src/store/publish.rs LANGUAGES must list glint_syntax's languages"
        );
    }

    #[test]
    fn lines_say_where_the_store_is() {
        let key = glint_extensions::store::SecretKey::generate().expect("key");
        let published = Time::parse("2026-12-01T10:00:00Z").expect("time");
        let payload = publish::payload(
            None,
            &[],
            &[],
            1,
            published,
            "https://extensions.tryglint.dev",
        );
        let index = verify(&signed_file(&payload, &key), &key.public_key()).expect("index");
        let lookup = |state: State| Lookup {
            index: Some(index.clone()),
            state,
        };
        assert_eq!(
            status_line(None, true).as_deref(),
            Some("Loading the extension store…")
        );
        assert_eq!(status_line(Some(&lookup(State::Fresh)), false), None);
        assert_eq!(
            status_line(Some(&lookup(State::Offline("x".into()))), false).as_deref(),
            Some("Offline: the store as of 1 December")
        );
        assert_eq!(
            status_line(Some(&lookup(State::Expired)), false).as_deref(),
            Some(
                "The store's list is out of date (1 December), so Glint cannot install or update now. Glint will try again."
            )
        );
        assert_eq!(
            status_line(
                Some(&Lookup {
                    index: None,
                    state: State::Unreachable("extensions.tryglint.dev answered 503".into())
                }),
                false
            )
            .as_deref(),
            Some(
                "Glint could not reach the extension store: extensions.tryglint.dev answered 503."
            )
        );
        // A Glint without the store's key says so, and tries nothing again.
        let no_key = Lookup {
            index: None,
            state: State::NoKey,
        };
        assert_eq!(status_line(Some(&no_key), false).as_deref(), Some(NO_KEY));
    }
}
