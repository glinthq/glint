//! Open VSX's answers, kept for the app, so that opening the list again does not
//! show "Searching…" while Open VSX answers.
//!
//! The Extensions view and window show the answer kept for their query at
//! once, and ask Open VSX again in the background only when that answer is
//! over an hour old (`glint_extensions::openvsx::FRESH_FOR`). The answers live
//! here, outside the list, which is built anew with the window, so the next
//! opening finds them.
//!
//! The empty query's answer, the most downloaded themes, is also kept in
//! Glint's cache folder (`<cache>/extensions/open-vsx-themes.json`), so a
//! fresh start shows it at once too. Searches are kept in memory only.

use std::path::PathBuf;

use glint_extensions::openvsx::{self, Answer, Answers};
use gpui_kit::{App, AppContext as _, Global};

/// The answers kept, and the folder that keeps the most downloaded themes.
#[derive(Default)]
struct Kept {
    answers: Answers,
    /// Glint's cache folder for extensions: none in tests and screenshots
    /// unless they give one.
    dir: Option<PathBuf>,
}

impl Global for Kept {}

/// The folder the app keeps the most downloaded themes in:
/// `<cache>/extensions`.
pub fn cache_dir() -> Option<PathBuf> {
    glint_settings::paths::cache_dir().map(|cache| cache.join("extensions"))
}

/// Keeps the most downloaded themes in `dir` from now on, and reads the ones
/// kept there in the background. The app calls it at start with
/// [`cache_dir`]; tests give a folder of their own.
pub fn load(dir: Option<PathBuf>, cx: &mut App) {
    cx.default_global::<Kept>().dir = dir.clone();
    let Some(dir) = dir else {
        return;
    };
    let read = cx.background_spawn(async move { openvsx::read_kept_themes(&dir) });
    cx.spawn(async move |cx| {
        let Some(answer) = read.await.filter(|answer| !answer.listings.is_empty()) else {
            return;
        };
        cx.update(|cx| {
            let kept = cx.default_global::<Kept>();
            // An answer Open VSX gave meanwhile is newer than the file.
            if kept.answers.get("").is_none() {
                kept.answers.put("", answer);
            }
        });
    })
    .detach();
}

/// The answer kept for `query` (trimmed), fresh or not.
pub fn cached(query: &str, cx: &App) -> Option<Answer> {
    cx.try_global::<Kept>()?.answers.get(query).cloned()
}

/// Keeps `answer` for `query`. The most downloaded themes are written to the
/// cache folder too, off the UI thread. They are never really none, so an
/// empty list of them is a fault of the moment and is not kept at all: it
/// replaces no good answer, and the next opening asks again.
pub fn keep(query: &str, answer: Answer, cx: &mut App) {
    let themes = query.trim().is_empty();
    if themes && answer.listings.is_empty() {
        return;
    }
    let kept = cx.default_global::<Kept>();
    let to_disk = themes
        .then(|| kept.dir.clone())
        .flatten()
        .map(|dir| (dir, answer.clone()));
    kept.answers.put(query, answer);
    if let Some((dir, answer)) = to_disk {
        cx.background_spawn(async move {
            if let Err(error) = openvsx::keep_themes(&dir, &answer) {
                log::warn!("Open VSX's most downloaded themes were not kept: {error}");
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_extensions::openvsx::Listing;
    use glint_extensions::store::Time;
    use gpui_kit::TestAppContext;

    /// They alone are kept on disk, and what Open VSX answers while they are read is newer.
    #[gpui_kit::test]
    fn the_most_downloaded_themes_outlive_a_restart(cx: &mut TestAppContext) {
        let dir = glint_platform::temp::run_dir("glint-open-vsx-themes");
        let answer = |name: &str| Answer {
            listings: vec![Listing {
                namespace: "acme".into(),
                name: name.into(),
                version: "1.0.0".into(),
                display_name: name.into(),
                description: String::new(),
                downloads: 1,
            }],
            asked: Time(1_796_256_000),
        };
        let shown = |query: &str, cx: &App| Some(cached(query, cx)?.listings[0].name.clone());
        cx.update(|cx| {
            load(Some(dir.clone()), cx);
            keep("", answer("nord"), cx);
            keep("dracula", answer("dracula"), cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            cx.set_global(Kept::default());
            load(Some(dir.clone()), cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(shown("", cx).as_deref(), Some("nord"));
            assert_eq!(shown("dracula", cx), None);
            cx.set_global(Kept::default());
            load(Some(dir.clone()), cx);
            keep("", answer("gruvbox"), cx);
        });
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(shown("", cx).as_deref(), Some("gruvbox")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
