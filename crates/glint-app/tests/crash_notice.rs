//! The crash notice: a start after a panic left a report offers it once, and Report on GitHub opens
//! a filled issue that stays under the length a browser takes.

extern crate gpui_kit as gpui;

use std::path::PathBuf;
use std::sync::{Mutex, Once};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_app::crash_notice;
use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_platform::crash::{Report, Reporter};
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

static ENV: Once = Once::new();
/// The tests share one data folder (one per process): one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Points config and data directories at a private temp dir (once per process).
fn isolate() -> PathBuf {
    let dir = glint_platform::temp::run_dir("glint-crash-notice-tests");
    ENV.call_once(|| {
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("config")).ok();
        std::fs::create_dir_all(dir.join("data")).ok();
        // SAFETY: set once before any test reads them.
        unsafe {
            std::env::set_var("GLINT_CONFIG_DIR", dir.join("config"));
            std::env::set_var("GLINT_DATA_DIR", dir.join("data"));
        }
    });
    dir
}

fn open_workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(|cx| {
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
    });
    let options = WorkspaceOptions {
        watch: false,
        persist: false,
        fake_traffic_lights: false,
        chrome: None,
        animate: false,
        first_run: false,
    };
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::new(None, options, window, cx));
    cx.update(|window, cx| {
        window.activate_window();
        glint_app::app::track_workspace(&workspace, window, cx);
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn titles(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .notifications()
            .entries()
            .iter()
            .map(|entry| entry.notification.title.to_string())
            .collect()
    })
}

fn report(message: &str, when: SystemTime, backtrace_lines: usize) -> Report {
    Report {
        thread: "main".into(),
        message: message.into(),
        location: "crates/glint-app/src/workspace.rs:42:7".into(),
        backtrace: (0..backtrace_lines)
            .map(|i| format!("  {i:3}: glint_app::frame_{i}\n             at ./src/f.rs:{i}"))
            .collect::<Vec<_>>()
            .join("\n"),
        log: (0..200)
            .map(|i| format!("[WARN glint] log line {i}"))
            .collect(),
        when,
        closed: true,
    }
}

/// A `%XX`-encoded query value, decoded (`+` is not used for spaces).
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).expect("ascii");
            out.push(u8::from_str_radix(hex, 16).expect("hex"));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).expect("utf-8")
}

fn query(url: &str, key: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
        .map(decode)
}

/// A start after a new report shows the notice once; the next start does not. Its buttons open the
/// report in a tab and a filled issue in the browser.
#[gpui_kit::test]
fn the_notice_shows_once(cx: &mut TestAppContext) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let data = isolate().join("data");
    let folder = crash_notice::folder(&data);
    assert_eq!(folder, data.join("crash-reports"));
    std::fs::remove_dir_all(&folder).ok();
    let reporter = Reporter::new(&folder, "1.2.3", "abc1234");
    let start = UNIX_EPOCH + Duration::from_secs(1_797_500_000);
    let path = reporter
        .write(&report("index out of bounds", start, 3))
        .expect("written")
        .expect("on");

    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| crash_notice::offer_on_start(cx));
    cx.run_until_parked();
    let title = "Glint closed unexpectedly last time.";
    let shown = titles(&workspace, cx);
    assert_eq!(
        shown.iter().filter(|t| t.as_str() == title).count(),
        1,
        "{shown:?}"
    );
    let notice = cx.update(|_, cx| {
        workspace
            .read(cx)
            .notifications()
            .entries()
            .iter()
            .find(|entry| entry.notification.title.as_ref() == title)
            .map(|entry| entry.notification.clone())
            .expect("the notice")
    });
    let open = notice.action.clone().expect("Open Report");
    let github = notice.secondary.clone().expect("Report on GitHub");
    let dismiss = notice.tertiary.expect("Dismiss");
    assert_eq!(open.label.as_ref(), "Open Report");
    assert_eq!(github.label.as_ref(), "Report on GitHub");
    assert_eq!(dismiss.label.as_ref(), "Dismiss");
    let argument = path.to_string_lossy().to_string();
    assert_eq!(open.argument.as_deref(), Some(argument.as_str()));
    assert_eq!(github.argument.as_deref(), Some(argument.as_str()));

    // The next start does not offer it again.
    cx.update(|_, cx| crash_notice::offer_on_start(cx));
    cx.run_until_parked();
    let shown = titles(&workspace, cx);
    assert_eq!(
        shown.iter().filter(|t| t.as_str() == title).count(),
        1,
        "{shown:?}"
    );

    // Report on GitHub opens the browser on a filled issue; Glint sends nothing itself.
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.run_notification_action(&github.command, github.argument.as_deref(), window, cx)
        })
    });
    cx.run_until_parked();
    let url = cx.opened_url().expect("the browser opened");
    assert!(
        url.starts_with("https://github.com/glinthq/glint/issues/new?"),
        "{url}"
    );
    assert!(
        query(&url, "title").is_some_and(|t| t.contains("index out of bounds")),
        "{url}"
    );

    // Open Report opens the report's text in a tab.
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.run_notification_action(&open.command, open.argument.as_deref(), window, cx)
        })
    });
    cx.run_until_parked();
    let active = cx.update(|_, cx| {
        let item = workspace.read(cx).active_editor(cx)?;
        let document = item.read(cx).document(cx);
        document.read(cx).path().map(std::path::Path::to_path_buf)
    });
    assert_eq!(active.as_deref(), Some(path.as_path()));

    // A newer crash is offered on the start after it.
    reporter
        .write(&report("another", start + Duration::from_secs(60), 3))
        .expect("written");
    cx.update(|_, cx| crash_notice::offer_on_start(cx));
    cx.run_until_parked();
    let shown = titles(&workspace, cx);
    assert_eq!(
        shown.iter().filter(|t| t.as_str() == title).count(),
        2,
        "{shown:?}"
    );
    std::fs::remove_dir_all(&folder).ok();
}

/// Report on GitHub's URL has the title and the report's first lines, URL-encoded, under 8 KB,
/// however long the report is.
#[test]
fn the_issue_url_is_filled_and_short() {
    let dir = glint_platform::temp::run_dir("glint-crash-notice-url");
    std::fs::remove_dir_all(&dir).ok();
    let reporter = Reporter::new(&dir, "1.2.3", "abc1234");
    let when = UNIX_EPOCH + Duration::from_secs(1_797_500_000);
    let message = "called `Option::unwrap()` on a `None` value & 100% \"sure\" #1 — ошибка";
    let path = reporter
        .write(&report(message, when, 2_000))
        .expect("written")
        .expect("on");
    let text = std::fs::read_to_string(&path).expect("read");
    assert!(text.len() > 16 * 1024, "a long report: {}", text.len());

    let url = crash_notice::issue_url(&text, &path);
    assert!(url.len() < 8 * 1024, "{} bytes", url.len());
    assert!(
        url.starts_with("https://github.com/glinthq/glint/issues/new?"),
        "{url}"
    );
    // Encoded: nothing a URL cannot carry as it is.
    assert!(
        url.bytes().all(|b| b.is_ascii_graphic()),
        "only plain ASCII: {url}"
    );
    let title = query(&url, "title").expect("a title");
    assert!(title.contains(message), "{title}");
    let body = query(&url, "body").expect("a body");
    // The report's first lines, as they are in the file.
    let first: Vec<&str> = text.lines().take(9).collect();
    for line in &first {
        assert!(body.contains(line), "{line:?} in {body}");
    }
    assert!(body.contains("Glint: 1.2.3 (abc1234)"), "{body}");
    assert!(body.contains(&format!("Message: {message}")), "{body}");
    assert!(body.contains("Backtrace:"), "{body}");
    // It says where the rest is.
    let name = path.file_name().and_then(|n| n.to_str()).expect("name");
    assert!(body.contains(name), "{body}");

    // A message as long as a URL may be is cut in the title.
    let long = text.replace(message, &"x".repeat(8 * 1024));
    let url = crash_notice::issue_url(&long, &path);
    assert!(url.len() < 8 * 1024, "{} bytes", url.len());
    let title = query(&url, "title").expect("a title");
    assert!(
        title.starts_with("Crash: xxx") && title.ends_with("x…"),
        "{title}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// As the user sets it: `glint.crashReports.write = false` in the settings file turns the hook's
/// writing off from the first line of `main`, for every kind of start.
#[test]
fn the_settings_file_turns_writing_off() {
    let dir = glint_platform::temp::run_dir("glint-crash-notice-off");
    std::fs::remove_dir_all(&dir).ok();
    let when = UNIX_EPOCH + Duration::from_secs(1_797_500_000);
    let off = crash_notice::reporter(dir.clone(), r#"{ "glint.crashReports.write": false }"#);
    assert!(!off.writing());
    assert_eq!(off.write(&report("x", when, 1)).expect("ok"), None);
    assert!(!dir.exists(), "nothing written");
    let on = crash_notice::reporter(dir.clone(), "{}");
    assert!(on.writing(), "on by default");
    std::fs::remove_dir_all(&dir).ok();
}
