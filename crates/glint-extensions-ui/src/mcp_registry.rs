//! The MCP Registry in the Extensions view: what is asked of it, what it answered, and which of its
//! servers are installed.
//!
//! The registry is read through a copy (`glint.mcp.registryUrl`), never directly. Its
//! answers are kept for the app as Open VSX's are (`crate::open_vsx`): shown at once
//! when the list opens again, asked again in the background when over an hour old, a
//! failed refresh keeping the rows; but in memory only. With `glint.mcp.registry` off it
//! is never asked.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_agent::mcp::registry::{self, Page};
use gpui_kit::{App, Global};

/// How long an answer is shown without asking again.
pub const FRESH_FOR: Duration = Duration::from_secs(60 * 60);

/// Asks a copy of the registry: its address, the words, the cursor of the page.
pub type RegistrySearch =
    Arc<dyn Fn(&str, &str, Option<&str>) -> anyhow::Result<Page> + Send + Sync>;

/// Replaces the registry's search (a GPUI global: tests and screenshots, which never
/// ask the network).
pub struct RegistrySearchOverride(pub RegistrySearch);

impl Global for RegistrySearchOverride {}

/// The search the app uses: the override when there is one, else the copy over HTTPS.
pub fn search(cx: &App) -> RegistrySearch {
    cx.try_global::<RegistrySearchOverride>()
        .map(|search| search.0.clone())
        .unwrap_or_else(|| {
            Arc::new(|base, words, cursor| Ok(registry::search(base, words, cursor)?))
        })
}

/// What the Extensions view needs of the settings and of the person's servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistrySettings {
    /// `glint.mcp.registry`.
    pub on: bool,
    /// `glint.mcp.registryUrl`.
    pub url: String,
    /// The registry's servers installed: its name → the name in Glint and the version.
    pub installed: BTreeMap<String, (String, String)>,
    /// Every name of `glint.mcp.servers`: a new server takes another.
    pub taken: Vec<String>,
}

impl Default for RegistrySettings {
    fn default() -> Self {
        RegistrySettings {
            on: true,
            url: registry::DEFAULT_URL.to_owned(),
            installed: BTreeMap::new(),
            taken: Vec::new(),
        }
    }
}

/// The settings as they are now.
pub fn settings(cx: &App) -> RegistrySettings {
    let glint = &glint_base::config::settings(cx).glint;
    let installed = glint
        .mcp_servers
        .iter()
        .filter_map(|(name, entry)| {
            let (server, version) = registry::from_parts(entry.from.as_deref()?)?;
            Some((server.to_owned(), (name.clone(), version.to_owned())))
        })
        .collect();
    RegistrySettings {
        on: glint.mcp_registry,
        url: glint.mcp_registry_url.trim().to_owned(),
        installed,
        taken: glint.mcp_servers.keys().cloned().collect(),
    }
}

/// An answer kept: every page asked so far, joined, and when the first was asked.
#[derive(Clone, Debug)]
pub struct Kept {
    /// The servers, the next cursor and what the copy says of itself.
    pub page: Page,
    /// When it was asked.
    pub asked: Instant,
}

impl Kept {
    /// Whether it is under an hour old.
    pub fn is_fresh(&self) -> bool {
        self.asked.elapsed() < FRESH_FOR
    }
}

/// The answers kept, by the copy's address and the words.
#[derive(Default)]
struct Answers(HashMap<(String, String), Kept>);

impl Global for Answers {}

/// The answer kept for `words` from `url`, fresh or not.
pub fn cached(url: &str, words: &str, cx: &App) -> Option<Kept> {
    cx.try_global::<Answers>()?
        .0
        .get(&(url.to_owned(), words.trim().to_owned()))
        .cloned()
}

/// Forgets every answer kept (screenshots, each of which starts from nothing).
pub fn forget(cx: &mut App) {
    cx.default_global::<Answers>().0.clear();
}

/// Keeps `page` for `words` from `url`: a first page (no `cursor`) replaces what was
/// kept, a later one is added only when it is the page that was kept's next, so the
/// same page asked twice is kept once.
pub fn keep(url: &str, words: &str, page: Page, cursor: Option<&str>, cx: &mut App) {
    let key = (url.to_owned(), words.trim().to_owned());
    let answers = &mut cx.default_global::<Answers>().0;
    match (answers.get_mut(&key), cursor) {
        (Some(kept), Some(cursor)) => {
            if kept.page.next.as_deref() == Some(cursor) {
                kept.page.servers.extend(page.servers);
                kept.page.next = page.next;
                kept.page.synced_at = page.synced_at;
                kept.page.complete = page.complete;
            }
        }
        (None, Some(_)) => {}
        (_, None) => {
            answers.insert(
                key,
                Kept {
                    page,
                    asked: Instant::now(),
                },
            );
        }
    }
}
