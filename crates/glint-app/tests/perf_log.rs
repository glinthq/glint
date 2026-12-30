//! The performance log: slow frames with the views in them, programs started counted by name,
//! **Record Performance** that stops by itself and says where the log is, and a frame that costs
//! nothing more while nothing records.

extern crate gpui_kit as gpui;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant};

use glint_app::perf_log::{self, Trigger};
use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::item::{ItemEvent, TabIcon, TabItem};
use glint_base::tools::{Dock, ToolDescriptor, ToolId};
use glint_platform::process::Spawn as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, TestAppContext, VisualTestContext,
    Window, div,
};

/// One recording at a time: the log is the app's, and these tests share a process.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

static ENV: Once = Once::new();

/// Points config and data directories at a private temp dir (once per process).
fn isolate() -> PathBuf {
    let dir = glint_platform::temp::run_dir("glint-perf-log-tests");
    ENV.call_once(|| {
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

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Self {
        let root = glint_platform::temp::run_dir(&format!("glint-perf-log-{name}"));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(root.join("src")).expect("dir");
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").expect("write");
        Self { root }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

/// A tab that takes `slow` to render while it is set: a busy loop, as real slow work is.
struct SlowView {
    focus: FocusHandle,
    slow: Duration,
}

impl EventEmitter<ItemEvent> for SlowView {}

impl Focusable for SlowView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SlowView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let start = Instant::now();
        while start.elapsed() < self.slow {
            std::hint::spin_loop();
        }
        div().size_full().child("slow")
    }
}

impl TabItem for SlowView {
    fn tab_title(&self, _: &App) -> SharedString {
        "Slow".into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(glint_ui::IconName::Wrench)
    }
}

/// A workspace whose Terminal tool is a [`SlowView`], not slow yet.
fn setup<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    isolate();
    cx.update(|cx| {
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
        glint_base::tools::register(
            ToolDescriptor::new(ToolId::Terminal, |_, _, cx| {
                Box::new(cx.new(|cx| SlowView {
                    focus: cx.focus_handle(),
                    slow: Duration::ZERO,
                })) as Box<dyn glint_base::item::ItemHandle>
            }),
            cx,
        );
    });
    let options = WorkspaceOptions {
        watch: false,
        persist: false,
        fake_traffic_lights: false,
        chrome: None,
        animate: false,
        first_run: false,
    };
    let root = root.to_path_buf();
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::new(Some(root), options, window, cx));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (workspace, cx)
}

/// Opens the slow tab in the bottom panel and gives it back.
fn open_slow(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<SlowView> {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.new_tool(ToolId::Terminal, Some(Dock::Bottom), window, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .dock(Dock::Bottom)
            .pane
            .read(cx)
            .tabs()
            .iter()
            .find_map(|tab| tab.item.to_any_entity().downcast::<SlowView>().ok())
            .expect("the slow tab is open")
    })
}

fn draw_frames(count: usize, cx: &mut VisualTestContext) {
    for _ in 0..count {
        cx.update(|window, cx| {
            window.refresh();
            window.render_frame(cx)
        });
    }
}

/// The time in `12.3 ms` right after `label` in `line`.
fn ms_after(line: &str, label: &str) -> Option<f64> {
    let rest = &line[line.find(label)? + label.len()..];
    rest.trim_start().split(" ms").next()?.trim().parse().ok()
}

/// A frame made slow on purpose (a view that works 30 ms in its render) is in the log
/// with that view's name and its render time.
#[gpui_kit::test]
fn a_slow_frame_is_logged_with_its_view(cx: &mut TestAppContext) {
    let _serial = serial();
    let project = Project::new("slow-frame");
    let (workspace, cx) = setup(cx, &project.root);
    let slow = open_slow(&workspace, cx);
    let folder = glint_platform::temp::run_dir("glint-perf-log-slow-frame-logs");
    std::fs::remove_dir_all(&folder).ok();

    perf_log::start(&folder, Trigger::Command).expect("nothing else records");
    cx.update(|_, cx| {
        slow.update(cx, |slow, cx| {
            slow.slow = Duration::from_millis(30);
            cx.notify();
        })
    });
    draw_frames(1, cx);
    cx.update(|_, cx| {
        slow.update(cx, |slow, cx| {
            slow.slow = Duration::ZERO;
            cx.notify();
        })
    });
    let path = perf_log::stop()
        .expect("it was recording")
        .expect("written");

    assert!(path.starts_with(&folder), "{}", path.display());
    let log = std::fs::read_to_string(&path).expect("the log");
    let frame = log
        .lines()
        .find(|line| line.contains(" frame "))
        .unwrap_or_else(|| panic!("a slow frame in:\n{log}"));
    assert!(
        ms_after(frame, " frame ").is_some_and(|ms| ms >= 30.),
        "{frame}"
    );
    assert!(ms_after(frame, "render ").is_some(), "{frame}");
    assert!(ms_after(frame, "paint ").is_some(), "{frame}");
    let view = log
        .lines()
        .find(|line| line.trim_start().starts_with("SlowView "))
        .unwrap_or_else(|| panic!("the slow view by its name in:\n{log}"));
    // A tab is a cached view: GPUI runs its render in the frame's prepaint, so the log
    // gives its render and layout as one time.
    assert!(
        ms_after(view, "render and layout ").is_some_and(|ms| ms >= 30.),
        "{view}"
    );
}

/// Programs started through `Spawn` are counted by name, in a line for each minute
/// (and for the part of a minute when the recording stops).
#[test]
fn spawned_programs_are_counted() {
    let _serial = serial();
    let folder = glint_platform::temp::run_dir("glint-perf-log-spawn-logs");
    std::fs::remove_dir_all(&folder).ok();
    let git = glint_platform::find_executable("git").expect("git on the PATH");

    perf_log::start(&folder, Trigger::Command).expect("nothing else records");
    for _ in 0..3 {
        let output = glint_platform::command(&git)
            .arg("--version")
            .output_alone()
            .expect("git runs");
        assert!(output.status.success());
    }
    let path = perf_log::stop()
        .expect("it was recording")
        .expect("written");
    // Not counted once the recording stopped.
    glint_platform::command(&git)
        .arg("--version")
        .output_alone()
        .expect("git runs");
    assert!(glint_platform::process::take_start_counts().is_empty());

    let log = std::fs::read_to_string(&path).expect("the log");
    let minute = log
        .lines()
        .find(|line| line.starts_with("== 00:00–"))
        .unwrap_or_else(|| panic!("the minute's counts in:\n{log}"));
    let started = minute
        .split("programs started: ")
        .nth(1)
        .unwrap_or_else(|| panic!("programs in: {minute}"));
    let git_count: u64 = started
        .split(", ")
        .find_map(|entry| entry.strip_prefix("git "))
        .and_then(|count| count.parse().ok())
        .unwrap_or_else(|| panic!("git counted in: {minute}"));
    assert_eq!(git_count, 3, "{minute}");
}

/// **Record Performance** stops by itself after 60 s and shows where the log is.
#[gpui_kit::test]
fn recording_stops_and_says_where(cx: &mut TestAppContext) {
    let _serial = serial();
    let project = Project::new("record");
    let (workspace, cx) = setup(cx, &project.root);

    cx.dispatch_action(glint_base::actions::RecordPerformance);
    cx.run_until_parked();
    let running = perf_log::running().expect("recording");
    assert_eq!(running.trigger, Trigger::Command);
    let data = isolate().join("data");
    assert!(running.path.starts_with(data.join("perf")), "{running:?}");
    draw_frames(2, cx);

    // Not before the minute is up.
    cx.executor()
        .advance_clock(perf_log::RECORD_FOR - Duration::from_secs(1));
    cx.run_until_parked();
    assert!(perf_log::is_on());

    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(!perf_log::is_on(), "stopped by itself");
    assert!(perf_log::running().is_none());
    assert!(running.path.is_file(), "{}", running.path.display());
    let shown = running.path.display().to_string();
    let said = cx.update(|_, cx| {
        workspace
            .read(cx)
            .notifications()
            .entries()
            .iter()
            .any(|entry| {
                entry.notification.title.as_ref() == "Performance recorded"
                    && entry.notification.message.as_deref() == Some(shown.as_str())
            })
    });
    assert!(said, "a notification gives {shown}");
    std::fs::remove_file(&running.path).ok();
}

/// With the log off, a frame costs no more than before: the wrappers that measure are
/// not built, and a frame reads one flag per pane.
///
/// Budget (`cargo perf-test`): within noise of the same 200 frames without the log, read beside
/// `frames_while_recording` in the table. One iteration a process: the window is the test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn off_costs_nothing(cx: &mut TestAppContext) {
    let _serial = serial();
    let project = Project::new("off");
    let (workspace, cx) = setup(cx, &project.root);
    open_slow(&workspace, cx);
    assert!(!perf_log::is_on());
    draw_frames(if cfg!(perf_enabled) { 200 } else { 3 }, cx);
    assert!(!perf_log::is_on());
}

/// The same 200 frames while the log records: the cost `off_costs_nothing` is read
/// against.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn frames_while_recording(cx: &mut TestAppContext) {
    let _serial = serial();
    let project = Project::new("on");
    let (workspace, cx) = setup(cx, &project.root);
    open_slow(&workspace, cx);
    let folder = glint_platform::temp::run_dir("glint-perf-log-on-logs");
    perf_log::start(&folder, Trigger::Command).expect("nothing else records");
    draw_frames(if cfg!(perf_enabled) { 200 } else { 3 }, cx);
    perf_log::stop()
        .expect("it was recording")
        .expect("written");
    std::fs::remove_dir_all(&folder).ok();
}

/// A log that cannot be written starts no recording and says why, instead of recording
/// into nothing.
#[test]
fn a_log_that_cannot_be_made_starts_nothing() {
    let _serial = serial();
    let dir = glint_platform::temp::run_dir("glint-perf-log-blocked");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("dir");
    // A file where the log's folder would go.
    let folder = dir.join("perf");
    std::fs::write(&folder, "not a folder").expect("write");

    let started = perf_log::start(&folder, Trigger::Command);
    assert!(
        matches!(&started, Err(perf_log::NotStarted::Failed(why)) if why.contains("perf")),
        "{started:?}"
    );
    assert!(!perf_log::is_on());
    assert!(perf_log::running().is_none());
    std::fs::remove_dir_all(&dir).ok();
}
