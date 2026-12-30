//! Updates of Glint and the release notes.

use glint_tabs::items::release_notes::NotesPage;

use crate::demo::Demo;
use crate::scene::{Scene, files, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "update-ready",
    "release-notes",
    "release-notes-ready",
    "release-notes-earlier",
    "release-notes-detail",
    "status-version",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    vec![
        // An update on its way: the title bar says how far it is.
        scene(
            "update-downloading",
            vec![
                files(open_files),
                step(|_, _, cx| {
                    glint_base::updater::preview(
                        glint_base::updater::Status::Downloading {
                            version: glint_update::Version::new(0, 2, 0),
                            percent: 42,
                        },
                        cx,
                    )
                }),
            ],
        ),
        // The Release Notes tab after an update: this build's notes, the newest
        // version selected, the versions it brought marked New.
        scene(
            "release-notes",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    let (notes, newest, older) = shot_notes();
                    let page = NotesPage::new(notes, newest.clone(), None, older, newest);
                    ws.open_release_notes(page, window, cx);
                }),
            ],
        ),
        // Before the restart: the installed update's card offers Restart, and the
        // status bar's version has its dot.
        scene(
            "release-notes-ready",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    let (notes, newest, older) = shot_notes();
                    let running = older.unwrap_or_else(|| newest.clone());
                    glint_base::updater::preview_with(
                        running.clone(),
                        glint_base::updater::Status::Ready {
                            version: newest.clone(),
                        },
                        cx,
                    );
                    let page = NotesPage::new(notes, running, Some(newest.clone()), None, newest);
                    ws.open_release_notes(page, window, cx);
                }),
            ],
        ),
        // An earlier version selected: a plain card, no detail.
        scene(
            "release-notes-earlier",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    let (notes, newest, older) = shot_notes();
                    let oldest = notes.versions.last().map(|n| n.version.clone());
                    let selected = oldest.unwrap_or_else(|| newest.clone());
                    let page = NotesPage::new(notes, newest, None, older, selected);
                    ws.open_release_notes(page, window, cx);
                }),
            ],
        ),
        // A version with a short summary, so its detail is in view.
        scene(
            "release-notes-detail",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    let (notes, newest, older) = shot_notes();
                    let selected = older.clone().unwrap_or_else(|| newest.clone());
                    let page = NotesPage::new(notes, newest, None, older, selected);
                    ws.open_release_notes(page, window, cx);
                }),
            ],
        ),
        // The status bar's version with an update waiting for a restart.
        scene(
            "status-version",
            vec![
                files(open_files),
                step(|_, _, cx| {
                    let running = glint_base::updater::running_version();
                    let next =
                        glint_update::Version::new(running.major, running.minor, running.patch + 1);
                    glint_base::updater::preview(
                        glint_base::updater::Status::Ready { version: next },
                        cx,
                    );
                }),
            ],
        ),
        // An installed update: "Update" in the title bar and the toast.
        scene(
            "update-ready",
            vec![
                files(open_files),
                step(|ws, _, cx| {
                    // The version after this build's own: tryglint.dev shows this notice beside the
                    // release it offers, so it must never name an older one.
                    let running = glint_base::updater::running_version();
                    let version =
                        glint_update::Version::new(running.major, running.minor, running.patch + 1);
                    glint_base::updater::preview_with(
                        running,
                        glint_base::updater::Status::Ready {
                            version: version.clone(),
                        },
                        cx,
                    );
                    ws.notify(
                        glint_base::updater::ready_notification(
                            &glint_base::updater::ReadyUpdate {
                                version,
                                notes_url: Some("https://example.com/notes".into()),
                                notes: None,
                            },
                        ),
                        cx,
                    );
                }),
            ],
        ),
    ]
}

/// This build's release notes for the Release Notes scenes: the notes, the
/// newest version and the one before it.
pub(crate) fn shot_notes() -> (
    glint_update::notes::Notes,
    glint_update::Version,
    Option<glint_update::Version>,
) {
    let notes = glint_base::updater::embedded_notes();
    let newest = notes
        .versions
        .first()
        .map(|n| n.version.clone())
        .unwrap_or_else(glint_base::updater::running_version);
    let older = notes.versions.get(1).map(|n| n.version.clone());
    (notes, newest, older)
}
