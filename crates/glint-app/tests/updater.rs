//! Updates in a window, against a feed that this machine serves: the scheduled look installs a
//! published version and offers the restart, "Check for Updates…" always answers, and the Release
//! Notes tab opens after an update and on demand.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_base::persistence::{self, AppFlags};
use glint_base::updater::{self, CHECK_COMMAND, NOTES_COMMAND, RESTART_COMMAND, Setup, Status};
use glint_tabs::items::release_notes::{NotesPage, ReleaseNotesItem};
use glint_update::{Installation, Platform, ReleaseInfo, SecretKey, Source, Version, publish};
use gpui_kit::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowOptions, point, px, size,
};

use crate::common::{self, Project, frame, notification, options, run, said, settings, settle};

/// How a system's releases lie on the disk.
#[derive(Clone, Copy)]
struct Layout {
    system: Platform,
    folder: &'static str,
    executable: &'static str,
}

const MAC: Layout = Layout {
    system: Platform::Mac,
    folder: "Glint.app",
    executable: "Contents/MacOS/Glint",
};
const LINUX: Layout = Layout {
    system: Platform::Linux,
    folder: "glint.app",
    executable: "bin/glint",
};
const WINDOWS: Layout = Layout {
    system: Platform::Windows,
    folder: "Glint",
    executable: "Glint.exe",
};

/// Release notes that know a version more than the one they come with.
const NOTES: &str = "\
# Release notes

## 0.3.0 — 2026-11-25

- **Later:** not yet.

## 0.2.0 — 2026-11-24

- **Area:** two.

## 0.1.0 — 2026-11-20

- **Area:** one.
";

/// The page about a version whose package has no notes.
const PAGE: &str = "https://example.com/glint/0.3.0";

const HOUR: Duration = Duration::from_secs(60 * 60);

/// A copy of Glint 0.1.0 on this disk, and the site that it updates itself from.
struct Installed {
    files: Project,
    layout: Layout,
    app: PathBuf,
    key: SecretKey,
    url: String,
}

impl Installed {
    fn new(layout: Layout) -> Self {
        Self::in_folder("Applications", layout)
    }

    fn in_folder(folder: &str, layout: Layout) -> Self {
        let files = Project::new(&[]);
        let app = files.path(folder).join(layout.folder);
        lay(&app, layout, "0.1.0");
        let site = files.path("site");
        std::fs::create_dir(&site).expect("the site's folder");
        Self {
            url: serve(site),
            key: SecretKey::generate().expect("a key"),
            files,
            layout,
            app,
        }
    }

    /// Puts a version on the site as `glint-release` does: with the address of a page about it,
    /// and with notes in its package.
    fn publish(&self, version: &str, page: Option<&str>, notes: Option<&str>) {
        self.publish_signed(&self.key, version, page, notes);
    }

    fn publish_signed(
        &self,
        key: &SecretKey,
        version: &str,
        page: Option<&str>,
        notes: Option<&str>,
    ) {
        let package = format!("build/{version}/{}", self.layout.folder);
        lay(&self.files.path(&package), self.layout, version);
        if let Some(notes) = notes {
            let file = format!("{package}/Contents/Resources/CHANGELOG.md");
            self.files.write(&file, notes);
        }
        let (version, platform) = (parsed(version), glint_update::platform());
        let name = glint_update::archive_name(&version, &platform);
        let archive = self.files.path("site").join(&name);
        publish::pack(&self.files.path(&package), &archive).expect("an archive");
        let asset = publish::asset(key, &version, &platform, &archive, &name, page);
        let feed = self.files.path("site/latest.json");
        publish::write_manifest(&feed, &version, page, &platform, asset.expect("signed"))
            .expect("the feed");
    }

    fn setup(&self) -> Setup {
        let executable = self.app.join(self.layout.executable);
        Setup {
            installation: Installation::of_executable(&executable, self.layout.system)
                .expect("an installed copy"),
            source: Source {
                feed_url: format!("{}/latest.json", self.url),
                public_key: self.key.public_key(),
                user_agent: "Glint-test/0.1.0".into(),
            },
            work_dir: self.files.path("updates"),
        }
    }

    /// Which Glint its executable is.
    fn runs(&self) -> String {
        std::fs::read_to_string(self.app.join(self.layout.executable)).expect("the executable")
    }
}

/// Puts an app of this version on the disk. Its executable says which one it is.
fn lay(app: &Path, layout: Layout, version: &str) {
    let executable = app.join(layout.executable);
    std::fs::create_dir_all(executable.parent().expect("a folder")).expect("the app's folders");
    std::fs::write(executable, format!("glint {version}")).expect("the executable");
    if layout.system == Platform::Mac {
        let plist = format!("<key>CFBundleShortVersionString</key>\n<string>{version}</string>\n");
        std::fs::write(app.join("Contents/Info.plist"), plist).expect("Info.plist");
    } else {
        publish::stamp(app, &parsed(version), &glint_update::platform()).expect("release.json");
    }
}

/// Serves the files of a folder over http on this machine; returns the address.
fn serve(folder: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            answer(stream, &folder).ok();
        }
    });
    url
}

fn answer(mut stream: TcpStream, folder: &Path) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        line.clear();
    }
    let path = request.split_whitespace().nth(1).unwrap_or("/");
    let (status, body) = match std::fs::read(folder.join(path.trim_start_matches('/'))) {
        Ok(body) => ("200 OK", body),
        Err(_) => ("404 Not Found", Vec::new()),
    };
    let length = body.len();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
    )?;
    stream.write_all(&body)
}

fn parsed(version: &str) -> Version {
    Version::parse(version).expect(version)
}

/// A window on the project.
fn window<'a>(
    project: &Project,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    common::window(Some(project.root()), options(), cx)
}

/// What a start of this version does about updates. A build from source has no setup.
fn start(setup: Option<Setup>, running: &Version, cx: &mut VisualTestContext) {
    cx.update(|_, cx| updater::init_with(setup, running.clone(), cx));
    cx.run_until_parked();
}

fn pass(time: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

fn status(cx: &mut VisualTestContext) -> Status {
    cx.update(|_, cx| updater::status(cx))
}

fn ready(version: &str) -> Status {
    Status::Ready {
        version: parsed(version),
    }
}

/// What the one Release Notes tab shows, which is in front.
fn notes(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> NotesPage {
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.release_notes_active(cx), "the notes are in front");
        let tabs = workspace.items_of::<ReleaseNotesItem>(cx);
        assert_eq!(tabs.len(), 1);
        tabs[0].read(cx).page().clone()
    })
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    frame(cx);
    cx.debug_bounds(selector).expect(selector)
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = drawn(selector, cx).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_published_version_installs_itself_and_offers_the_restart(cx: &mut TestAppContext) {
    let glint = Installed::new(MAC);
    glint.publish("0.2.0", None, Some(NOTES));
    // What a crash in the middle of an earlier install leaves behind.
    let leftover = glint.files.path("Applications/.Glint.app.old-1");
    std::fs::create_dir(&leftover).expect("a leftover");
    let project = Project::rust();
    let (workspace, cx) = window(&project, cx);
    start(Some(glint.setup()), &parsed("0.1.0"), cx);
    assert!(!leftover.exists());
    pass(Duration::from_secs(29), cx);
    assert_eq!(status(cx), Status::Quiet);
    assert!(said(&workspace, cx).is_empty());

    // Half a minute after the start Glint looks by itself.
    pass(Duration::from_secs(1), cx);
    assert_eq!(status(cx), ready("0.2.0"));
    assert_eq!(glint.runs(), "glint 0.2.0");
    let kept = std::fs::read_dir(glint.files.path("updates")).expect("the downloads' folder");
    assert_eq!(kept.count(), 0, "neither the archive nor its pieces");
    assert_eq!(said(&workspace, cx), ["Glint 0.2.0 is ready"]);
    let offered = notification("Glint 0.2.0 is ready", &workspace, cx).action;
    assert_eq!(offered.expect("a button").command, RESTART_COMMAND);
    // Release Notes, its other button, once the toast has come in.
    settle(cx);
    click("toast-secondary", cx);
    let page = notes(&workspace, cx);
    let listed = page.notes.versions.iter();
    let listed: Vec<_> = listed.map(|notes| notes.version.to_string()).collect();
    assert_eq!(listed, ["0.2.0", "0.1.0"], "none is newer than the update");
    assert_eq!(page.selected, parsed("0.2.0"));
    assert_eq!(page.kicker(&page.selected), "New version");
    assert!(page.offers_restart(&page.selected));

    run(CHECK_COMMAND, &workspace, cx);
    assert_eq!(said(&workspace, cx)[0], "Glint 0.2.0 is the latest version");
    assert_eq!(status(cx), ready("0.2.0"), "it still waits for the restart");

    // The next look, an hour later, finds a newer one. Its package has no notes, so they are the
    // page that the feed names, which is kept for after the restart.
    glint.publish("0.3.0", Some(PAGE), None);
    pass(HOUR, cx);
    assert_eq!(status(cx), ready("0.3.0"));
    assert_eq!(glint.runs(), "glint 0.3.0");
    assert_eq!(said(&workspace, cx)[0], "Glint 0.3.0 is ready");
    run(NOTES_COMMAND, &workspace, cx);
    assert_eq!(cx.opened_url().as_deref(), Some(PAGE));
    let kept = persistence::load_flags().release_notes;
    assert_eq!(kept, Some(("0.3.0".into(), PAGE.into())));
}

#[gpui_kit::test]
fn the_notes_open_only_after_an_update(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(&project, cx);
    let running = updater::running_version();
    let this = running.to_string();
    let this = this.as_str();
    let (on, off) = ("{}", r#"{ "update.showReleaseNotes": false }"#);
    // The version that ran last and what that one came from; then whether the notes open, and
    // what this version came from.
    #[rustfmt::skip]
    let starts = [
        ("the first start ever", None, None, on, false, None),
        ("a new version", Some("0.0.1"), None, on, true, Some("0.0.1")),
        ("the next start of it", Some(this), Some("0.0.1"), on, false, Some("0.0.1")),
        ("a version put over a newer one", Some("99.0.0"), Some("0.0.1"), on, false, None),
        ("a new version, the setting off", Some("0.0.1"), None, off, false, Some("0.0.1")),
    ];
    for (what, last, from, setting, opens, came_from) in starts {
        let flags = AppFlags {
            last_version: last.map(Into::into),
            updated_from: from.map(Into::into),
            ..Default::default()
        };
        persistence::save_flags(&flags).expect("state.json");
        settings(setting, cx);
        start(None, &running, cx);
        let tabs = cx.update(|_, cx| workspace.read(cx).items_of::<ReleaseNotesItem>(cx).len());
        assert_eq!(tabs, usize::from(opens), "{what}");
        let flags = persistence::load_flags();
        assert_eq!(flags.updated_from.as_deref(), came_from, "{what}");
        assert_eq!(flags.last_version.as_deref(), Some(this), "{what}");
        if opens {
            let page = notes(&workspace, cx);
            assert_eq!(page.selected, running);
            assert_eq!(page.kicker(&running), "Updated from 0.0.1");
            assert!(page.is_new(&running));
            common::keys("cmd-w", cx);
        }
    }
    assert!(
        said(&workspace, cx).is_empty(),
        "the tab says it, no notice"
    );
}

#[gpui_kit::test]
fn the_command_opens_one_tab(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(&project, cx);
    let running = updater::running_version();
    start(None, &running, cx);
    // The version at the end of the status bar runs it.
    click("info-version", cx);
    let page = notes(&workspace, cx);
    assert_eq!(page.selected, running);
    assert_eq!(page.kicker(&running), "Current version");
    assert_eq!(page.pending, None);

    common::open(
        &project.path("README.md"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    run(NOTES_COMMAND, &workspace, cx);
    assert_eq!(notes(&workspace, cx), page);

    settings(r#"{ "workbench.statusBar.version": false }"#, cx);
    frame(cx);
    assert!(cx.debug_bounds("info-version").is_none());
}

/// Asked for, a look says what came of it, whatever that is. One of Glint's own keeps to itself
/// that it failed, and says once that a version cannot be installed where Glint is.
#[gpui_kit::test]
fn a_check_always_answers(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(&project, cx);
    let old = parsed("0.1.0");
    let ask = |cx: &mut VisualTestContext| {
        run(CHECK_COMMAND, &workspace, cx);
        assert_eq!(status(cx), Status::Quiet);
        said(&workspace, cx)[0].clone()
    };

    start(None, &old, cx);
    pass(HOUR, cx);
    assert!(said(&workspace, cx).is_empty());
    assert_eq!(ask(cx), "This build does not update itself");

    let glint = Installed::new(MAC);
    let another = SecretKey::generate().expect("a key");
    start(Some(glint.setup()), &old, cx);
    let sites: [(&dyn Fn(), &str); 3] = [
        (&|| (), "Could not check for updates"),
        (
            &|| glint.publish("0.1.0", None, None),
            "Glint is up to date",
        ),
        (
            &|| glint.publish_signed(&another, "0.9.0", None, None),
            "Could not check for updates",
        ),
    ];
    for (publish, words) in sites {
        publish();
        let before = said(&workspace, cx);
        pass(HOUR, cx);
        assert_eq!(said(&workspace, cx), before);
        assert_eq!(ask(cx), words);
        assert_eq!(glint.runs(), "glint 0.1.0");
    }

    glint.publish("1.0.0", None, None);
    settings(r#"{ "update.mode": "none" }"#, cx);
    pass(HOUR, cx);
    assert_eq!(ask(cx), "Updates are turned off");
    settings("{}", cx);

    // A downloaded app that nobody moved runs from a copy that macOS makes in such a folder.
    let glint = Installed::in_folder("AppTranslocation", MAC);
    glint.publish("1.0.0", None, None);
    start(Some(glint.setup()), &old, cx);
    let before = said(&workspace, cx).len();
    for look in ["the first look", "the next one"] {
        pass(HOUR, cx);
        assert_eq!(said(&workspace, cx).len(), before + 1, "{look}");
    }
    assert_eq!(ask(cx), "Glint 1.0.0 is available");
    let why = notification("Glint 1.0.0 is available", &workspace, cx).message;
    let why = why.expect("what to do");
    assert!(why.contains("Move it to the Applications folder"), "{why}");
    assert_eq!(glint.runs(), "glint 0.1.0");
}

/// Restart starts what is now where Glint was: the bundle on macOS, the executable elsewhere. It
/// has the same folders open.
#[gpui_kit::test]
fn restart_runs_the_installed_version_with_the_same_folder(cx: &mut TestAppContext) {
    for (layout, starts) in [
        (MAC, "Applications/Glint.app"),
        (LINUX, "Applications/glint.app/bin/glint"),
        (WINDOWS, "Applications/Glint/Glint.exe"),
    ] {
        let mut app = cx.new_app();
        let mut restart = app.expect_restart();
        let glint = Installed::new(layout);
        glint.publish("0.2.0", None, None);
        // As the uninstaller is: in the folder, and in no release.
        let beside = glint.app.join("beside.txt");
        std::fs::write(&beside, "").expect("a file of no release");
        let project = Project::rust();
        let (workspace, cx) = window(&project, &mut app);
        start(Some(glint.setup()), &parsed("0.1.0"), cx);

        run(RESTART_COMMAND, &workspace, cx);
        assert_eq!(said(&workspace, cx), ["No update is waiting for a restart"]);
        assert_eq!(restart.try_recv(), Ok(None));

        run(CHECK_COMMAND, &workspace, cx);
        assert_eq!(status(cx), ready("0.2.0"));
        assert_eq!(glint.runs(), "glint 0.2.0");
        assert_eq!(beside.exists(), layout.system == Platform::Windows);
        if layout.system != Platform::Mac {
            let stamp = ReleaseInfo::read(&glint.app).expect("release.json");
            assert_eq!(stamp.version().expect("a version"), parsed("0.2.0"));
        }

        run(RESTART_COMMAND, &workspace, cx);
        let asked = restart.try_recv().expect("the app is there");
        assert_eq!(asked, Some((Some(glint.files.path(starts)), Vec::new())));
        assert_eq!(persistence::load_flags().reopen, [project.root()]);
    }
}

/// In a narrow tab a select takes the place of the list of versions, and what a card says stays
/// inside it. In the select's menu the mark of a version not seen yet makes its row no higher.
#[gpui_kit::test]
fn release_notes_fit_a_narrow_tab(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let notes = updater::embedded_notes();
    let newest = notes.versions[0].version.clone();
    let oldest = notes.versions.last().expect("a version").version.clone();
    let page = NotesPage::new(
        notes,
        newest.clone(),
        None,
        Some(oldest.clone()),
        newest.clone(),
    );
    let (window, tab) = glint_ui::testing::open_window(cx, WindowOptions::default(), |_, cx| {
        cx.new(|cx| ReleaseNotesItem::new(page, cx))
    });
    let mut cx = VisualTestContext::from_window(window, cx);
    let cx = &mut cx;
    // A tab knows its width from the frame before.
    let draw = |cx: &mut VisualTestContext| (0..3).for_each(|_| frame(cx));
    for width in [900., 700., 640., 639., 600., 360.] {
        cx.simulate_resize(size(px(width), px(800.)));
        draw(cx);
        let wide = width >= 640.;
        let list = cx.debug_bounds("release-notes-versions");
        let select = cx.debug_bounds("release-notes-version-select");
        assert_eq!((list.is_some(), select.is_some()), (wide, !wide), "{width}");
        let card = drawn("release-notes-card", cx);
        let date = drawn("release-notes-date", cx);
        let row = drawn("release-notes-area-0", cx);
        let items = drawn("release-notes-area-items-0", cx);
        assert!(card.right() <= px(width), "{width}: {card:?}");
        assert!(
            date.right() <= card.right(),
            "{width}: {date:?} in {card:?}"
        );
        assert!(row.right() < card.right(), "{width}: {row:?} in {card:?}");
        assert!(
            items.size.width >= px(240.) && items.right() <= row.right(),
            "{width}: {items:?} in {row:?}"
        );
    }
    let select = drawn("release-notes-version-select", cx);
    // The button is at its left.
    let button = point(select.left() + px(24.), select.center().y);
    cx.simulate_click(button, Modifiers::default());
    draw(cx);
    let rows = [newest, oldest.clone()];
    let [new, seen] = rows.map(|version| &*format!("release-notes-version-row-{version}").leak());
    for row in [new, seen] {
        let words = drawn(row, cx).size.height;
        assert!((words - px(17.5)).abs() <= px(0.5), "{row}: {words:?}");
    }
    // Every release adds a row, and the menu has more of them than the window has room for. End goes
    // to the oldest one, which brings it into view.
    common::keys("end", cx);
    draw(cx);
    click(seen, cx);
    let shown = cx.update(|_, cx| tab.read(cx).page().selected.clone());
    assert_eq!(shown, oldest);
}
