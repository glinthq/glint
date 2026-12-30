//! QA performance harness for the integrated app (headless, the system's real text shaping and
//! GPUI's offscreen renderer).
//!
//! ```text
//! GLINT_CONFIG_DIR=<sandbox>/config GLINT_DATA_DIR=<sandbox>/data \
//!   cargo run --release -p glint-app --example qa_perf -- <repo> <scratch-dir> [shots-dir]
//! ```
//!
//! Refuses to run unless both GLINT_* variables point at existing folders, so nothing
//! of the user's configuration is read or written. Generated files (10k-line Rust,
//! 50 MB file) live in `<scratch-dir>`; repository files are only opened and edited in
//! memory (never saved).
//!
//! Note: the headless context runs background tasks on the main thread (GPUI's
//! `TestDispatcher`), so "settle" numbers are upper bounds for main-thread work; the
//! "input + frame" numbers are the synchronous critical path of a keystroke.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::item::{ItemHandle, OpenMode};
use glint_base::tools::{Dock, ToolDescriptor, ToolId};
use glint_pickers::popup::PopupMode;
use glint_platform::num::saturate;
use glint_platform::process::Spawn as _;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::terminal::TerminalTool;
use glint_text::SelectionSet;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, px, size};

fn stats(mut samples: Vec<Duration>) -> String {
    samples.sort();
    let n = samples.len().max(1);
    let at = |q: usize| {
        samples
            .get((n * q / 100).min(n - 1))
            .copied()
            .unwrap_or_default()
    };
    let mean: Duration = samples.iter().sum::<Duration>() / saturate::<u32>(n);
    format!(
        "n={n:<4} median {:>8.3?}  p95 {:>8.3?}  p99 {:>8.3?}  max {:>8.3?}  mean {:>8.3?}",
        at(50),
        at(95),
        at(99),
        samples.last().copied().unwrap_or_default(),
        mean
    )
}

fn rss_mb() -> f64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output_alone();
    out.ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<f64>()
                .ok()
        })
        .map_or(0., |kb| kb / 1024.)
}

fn threads() -> usize {
    let out = std::process::Command::new("ps")
        .args(["-M", "-p", &std::process::id().to_string()])
        .output_alone();
    out.map_or(0, |o| {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .count()
            .saturating_sub(1)
    })
}

struct H {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
}

impl H {
    fn frame(&mut self) -> Duration {
        let started = Instant::now();
        self.cx
            .update_window(self.window, |_, window, cx| window.render_frame(cx))
            .ok();
        started.elapsed()
    }

    /// Runs pending tasks (main + background, serialized) and returns how long it took.
    fn park(&mut self) -> Duration {
        let started = Instant::now();
        self.cx.run_until_parked();
        started.elapsed()
    }

    fn advance(&mut self, by: Duration) -> Duration {
        let started = Instant::now();
        self.cx.advance_clock(by);
        self.cx.run_until_parked();
        started.elapsed()
    }

    fn ws<R>(
        &mut self,
        f: impl FnOnce(&mut Workspace, &mut gpui_kit::Window, &mut gpui_kit::Context<Workspace>) -> R,
    ) -> R {
        let ws = self.ws.clone();
        self.cx
            .update_window(self.window, |_, window, cx| {
                ws.update(cx, |w, cx| f(w, window, cx))
            })
            .expect("window")
    }

    fn active_editor(&mut self) -> Option<Entity<EditorItem>> {
        let ws = self.ws.clone();
        self.cx.update(|cx| ws.read(cx).active_editor(cx))
    }

    /// Opens `path` and waits until it is loaded and painted.
    fn open(&mut self, label: &str, path: &Path) -> Option<Entity<EditorItem>> {
        let started = Instant::now();
        let p = path.to_path_buf();
        self.ws(|ws, window, cx| ws.open_path(&p, OpenMode::Permanent, None, window, cx));
        let call = started.elapsed();
        let f0 = self.frame();
        let first_frame = started.elapsed();
        let mut loaded_at = None;
        let mut highlighted_at = None;
        let mut frames = Vec::new();
        for _ in 0..4000 {
            self.cx.run_until_parked();
            frames.push(self.frame());
            let item = self.active_editor()?;
            let (loading, highlighted, lines) = self.cx.update(|cx| {
                let doc = item.read(cx).document(cx);
                let d = doc.read(cx);
                (d.is_loading(), d.is_highlighted(), d.line_count())
            });
            if !loading && loaded_at.is_none() {
                loaded_at = Some((started.elapsed(), lines));
            }
            if highlighted && highlighted_at.is_none() {
                highlighted_at = Some(started.elapsed());
            }
            if loaded_at.is_some()
                && (highlighted_at.is_some() || started.elapsed() > Duration::from_secs(6))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        frames.sort();
        println!(
            "open {label:28} open_path call {call:>9.3?}  first frame (frame {f0:>8.3?}) at {first_frame:>9.3?}  loaded {:>9.3?} ({} lines)  highlighted {:>9.3?}  slowest frame while loading {:>8.3?}",
            loaded_at.map(|l| l.0).unwrap_or_default(),
            loaded_at.map(|l| l.1).unwrap_or_default(),
            highlighted_at.unwrap_or_default(),
            frames.last().copied().unwrap_or_default()
        );
        self.active_editor()
    }

    fn typing(&mut self, label: &str, item: &Entity<EditorItem>, caret_line: usize, keys: usize) {
        let editor = self.cx.update(|cx| item.read(cx).editor().clone());
        let caret = self.cx.update(|cx| {
            let doc = editor.read(cx).document().clone();
            let text = doc.read(cx).text().clone();
            let s = text.to_string();
            s.match_indices('\n')
                .nth(caret_line)
                .map_or(0, |(i, _)| i + 1)
        });
        self.cx.update(|cx| {
            editor.update(cx, |e, cx| {
                e.set_selections(SelectionSet::cursor(caret), cx)
            })
        });
        self.ws(|ws, window, cx| ws.focus_item(item.entity_id(), window, cx));
        self.park();
        self.frame();
        self.frame();
        let mut crit = Vec::new();
        let mut input_only = Vec::new();
        let mut editor_paint = Vec::new();
        let mut settle = Vec::new();
        let mut debounce = Vec::new();
        for i in 0..keys {
            let ch = if i % 10 == 9 { " " } else { "x" };
            let e = editor.clone();
            // The keystroke in its own update (effects and subscriptions flush when
            // it ends, as in the real event loop), then the frame that shows it.
            let started = Instant::now();
            self.cx
                .update_window(self.window, |_, _, cx| {
                    e.update(cx, |e, cx| e.handle_text_input(ch, cx));
                })
                .ok();
            let input = started.elapsed();
            let paint = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    window.render_frame(cx);
                    e.read(cx).last_frame_time()
                })
                .unwrap_or_default();
            let elapsed = started.elapsed();
            input_only.push(input);
            crit.push(elapsed);
            editor_paint.push(paint);
            // Work queued by the keystroke (subscriptions, reparse, structure,
            // info bar) + the next frame.
            let s = self.park() + self.frame();
            settle.push(s);
            // A typing pause every 25 keys: debounced work fires (gutter 250 ms,
            // search buffers 300 ms).
            if i % 25 == 24 {
                let d = self.advance(Duration::from_millis(320)) + self.frame();
                debounce.push(d);
            }
        }
        println!("\n== typing: {label}");
        println!("  input + frame (critical path)   {}", stats(crit));
        println!("    of which input + effects      {}", stats(input_only));
        println!("  editor prepaint+paint           {}", stats(editor_paint));
        println!("  queued work + next frame        {}", stats(settle));
        println!("  pause: debounced work + frame   {}", stats(debounce));
        let mut enters = Vec::new();
        for _ in 0..30 {
            let elapsed = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    let started = Instant::now();
                    window.dispatch_action(Box::new(glint_editor::actions::Newline), cx);
                    window.render_frame(cx);
                    started.elapsed()
                })
                .unwrap_or_default();
            enters.push(elapsed);
            self.park();
        }
        println!("  Enter (dispatch) + frame        {}", stats(enters));
    }

    fn scrolling(&mut self, label: &str, item: &Entity<EditorItem>) {
        let editor = self.cx.update(|cx| item.read(cx).editor().clone());
        self.ws(|ws, window, cx| ws.focus_item(item.entity_id(), window, cx));
        self.park();
        self.frame();
        let mut page = Vec::new();
        let mut small = Vec::new();
        for i in 0..120 {
            let e = editor.clone();
            let elapsed = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    let started = Instant::now();
                    e.update(cx, |e, cx| e.set_scroll_position(0., i as f32 * 700., cx));
                    window.render_frame(cx);
                    started.elapsed()
                })
                .unwrap_or_default();
            page.push(elapsed);
        }
        for i in 0..240 {
            let e = editor.clone();
            let elapsed = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    let started = Instant::now();
                    e.update(cx, |e, cx| {
                        e.set_scroll_position(0., 40_000. + i as f32 * 9., cx)
                    });
                    window.render_frame(cx);
                    started.elapsed()
                })
                .unwrap_or_default();
            small.push(elapsed);
        }
        let mut idle = Vec::new();
        for _ in 0..60 {
            let e = editor.clone();
            self.cx.update(|cx| e.update(cx, |_, cx| cx.notify()));
            idle.push(self.frame());
        }
        let mut full = Vec::new();
        for _ in 0..60 {
            let ws = self.ws.clone();
            self.cx.update(|cx| ws.update(cx, |_, cx| cx.notify()));
            full.push(self.frame());
        }
        println!("\n== scrolling (full window): {label}");
        println!("  page jump + frame               {}", stats(page));
        println!("  9px wheel step + frame          {}", stats(small));
        println!("  editor-only redraw (blink)      {}", stats(idle));
        println!("  whole-workspace redraw          {}", stats(full));
    }

    fn popup(&mut self, mode: PopupMode, label: &str, queries: &[&str]) {
        // Open → first frame.
        let started = Instant::now();
        self.ws(|ws, window, cx| ws.toggle_popup(mode, "", window, cx));
        let open_call = started.elapsed();
        self.frame();
        let open = started.elapsed();
        let rest = self.park();
        self.frame();
        print!(
            "popup {label:8} open: call {open_call:>8.3?} → first frame {open:>8.3?} (then {rest:>8.3?} queued work)"
        );
        let picker = self.cx.update(|cx| self.ws.read(cx).popup().cloned());
        let Some(picker) = picker else {
            println!("  (no popup)");
            return;
        };
        println!();
        for q in queries {
            let started = Instant::now();
            let q2 = q.to_string();
            let p = picker.clone();
            self.cx
                .update_window(self.window, |_, window, cx| {
                    p.update(cx, |p, cx| p.set_query(q2, window, cx));
                    window.render_frame(cx);
                })
                .ok();
            let sync = started.elapsed();
            // Results: Files arrive from a background task, Search from real threads.
            let mut until = Duration::ZERO;
            let mut last = Vec::new();
            let mut stable = 0;
            let mut first_step = None;
            for _ in 0..400 {
                let step = Instant::now();
                self.cx.advance_clock(Duration::from_millis(50));
                self.cx.run_until_parked();
                self.frame();
                first_step.get_or_insert(step.elapsed());
                let labels = self.cx.update(|cx| picker.read(cx).delegate.row_labels());
                if labels == last && !labels.is_empty() {
                    stable += 1;
                    if stable >= 6 {
                        break;
                    }
                } else {
                    stable = 0;
                    until = started.elapsed();
                    last = labels;
                }
                std::thread::sleep(Duration::from_millis(3));
            }
            print!(
                "    first clock step (debounce fired, main-thread work + frame) {:>8.3?}",
                first_step.unwrap_or_default()
            );
            let rows = self.cx.update(|cx| picker.read(cx).delegate.row_count());
            println!(
                "\n    query {q:>14?}: keystroke+frame {sync:>8.3?}  results painted by {until:>9.3?} (incl. simulated 50 ms clock steps)  rows {rows}"
            );
        }
        self.ws(|ws, window, cx| ws.close_popup(window, cx));
        self.park();
        self.frame();
    }
}

fn make_10k(repo: &Path) -> String {
    let sources = [
        "crates/glint-app/src/workspace.rs",
        "crates/glint-pickers/src/popup.rs",
        "crates/glint-app/src/workspace/render.rs",
        "crates/glint-editor/src/element.rs",
        "crates/glint-editor/src/document.rs",
    ];
    let mut out = String::new();
    let mut lines = 0;
    'outer: loop {
        for s in sources {
            let text = std::fs::read_to_string(repo.join(s)).unwrap_or_default();
            for line in text.lines() {
                out.push_str(line);
                out.push('\n');
                lines += 1;
                if lines == 10_000 {
                    break 'outer;
                }
            }
        }
    }
    out
}

fn main() -> Result<(), Box<dyn Error>> {
    glint_app::timing::mark_start();
    if let Some(ms) = std::env::var("QA_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        // Lets an external sampler attach before startup work begins.
        std::thread::sleep(Duration::from_millis(ms));
    }
    let args: Vec<String> = std::env::args().collect();
    let repo = PathBuf::from(
        args.get(1)
            .ok_or("usage: qa_perf <repo> <scratch> [shots]")?,
    );
    let scratch = PathBuf::from(
        args.get(2)
            .ok_or("usage: qa_perf <repo> <scratch> [shots]")?,
    );
    let shots = args.get(3).map(PathBuf::from);
    for var in ["GLINT_CONFIG_DIR", "GLINT_DATA_DIR"] {
        let dir = std::env::var_os(var).ok_or(format!("{var} must be set (sandbox)"))?;
        if !Path::new(&dir).is_dir() {
            return Err(format!("{var} must be an existing sandbox folder").into());
        }
    }
    std::fs::create_dir_all(&scratch)?;
    let only = std::env::var("QA_ONLY").unwrap_or_default();
    let want = |s: &str| only.is_empty() || only.split(',').any(|o| o == s);

    let ten_k = scratch.join("ten_k.rs");
    std::fs::write(&ten_k, make_10k(&repo))?;
    let fifty = scratch.join("fifty_mb.rs");
    {
        let unit = make_10k(&repo);
        let mut big = String::with_capacity(51 * 1024 * 1024);
        while big.len() < 50 * 1024 * 1024 {
            big.push_str(&unit);
        }
        std::fs::write(&fifty, big)?;
    }
    let seven = scratch.join("seven_mb.rs");
    {
        let unit = make_10k(&repo);
        let mut big = String::new();
        while big.len() + unit.len() < 7 * 1024 * 1024 + 900 * 1024 {
            big.push_str(&unit);
        }
        std::fs::write(&seven, big)?;
    }
    // Main-thread work the integration does per edit: EditorItem recomputes the
    // whole-file outline on every SyntaxChanged (each keystroke changes the syntax
    // generation), and Search buffers copy every dirty document to a String.
    if want("micro") {
        for (label, path) in [("10k-line", &ten_k), ("7.9 MB", &seven)] {
            let text = std::fs::read_to_string(path)?;
            let rope = glint_syntax::Rope::from_str(&text);
            let rss0 = rss_mb();
            let t = Instant::now();
            let tree = glint_syntax::SyntaxTree::parse(glint_syntax::LanguageId::Rust, &rope)?;
            let parse = t.elapsed();
            println!(
                "micro {label:9} source {:.1} MB, RSS +{:.1} MB for the syntax tree",
                text.len() as f64 / 1048576.,
                rss_mb() - rss0
            );
            let mut samples = Vec::new();
            let mut n = 0;
            for _ in 0..5 {
                let t = Instant::now();
                n = tree.outline(&rope).len();
                samples.push(t.elapsed());
            }
            let mut copy = Vec::new();
            for _ in 0..5 {
                let t = Instant::now();
                let s: Arc<str> = Arc::from(rope.to_string());
                std::hint::black_box(&s);
                copy.push(t.elapsed());
            }
            println!(
                "micro {label:9} full parse {parse:>9.3?}  outline ({n} symbols) {}",
                stats(samples)
            );
            // Incremental reparse after typing one character in the middle (the
            // editor's inline budget is 3 ms; ARCHITECTURE budget < 2 ms for 10k lines).
            let mut tree = tree;
            let mut rope = rope;
            let mid = text.len() / 2;
            let start = text[..mid].rfind('\n').map_or(0, |i| i + 1) + 4;
            let mut reparse = Vec::new();
            for at in (start..).take(30) {
                let edit = glint_syntax::TextEdit::insert(&rope, at, "x");
                rope.insert(at, "x");
                tree.edit(&[edit]);
                let t = Instant::now();
                tree.reparse(&rope);
                reparse.push(t.elapsed());
            }
            println!(
                "micro {label:9} incremental reparse (1 char)    {}",
                stats(reparse)
            );
            println!(
                "micro {label:9} rope.to_string (push_buffers)     {}",
                stats(copy)
            );
        }
    }
    // Startup: gpui_kit::init (gpui-base) in fresh app contexts,
    // repeated so a sampler can see it.
    if want("init") {
        let mut kit = Vec::new();
        let mut full = Vec::new();
        for _ in 0..25 {
            let mut cx = HeadlessAppContext::with_platform(
                gpui_kit::platform::current_platform(true).text_system(),
                Arc::new(glint_app::AppAssets),
                gpui_kit::platform::current_headless_renderer,
            );
            let t = Instant::now();
            cx.update(gpui_kit::init);
            kit.push(t.elapsed());
            let t = Instant::now();
            cx.update(|cx| {
                glint_base::config::init_static(cx);
                glint_app::app::init(cx);
            });
            full.push(t.elapsed());
        }
        println!("init: gpui_kit::init          {}", stats(kit));
        println!("init: rest of app::init       {}", stats(full));
    }
    println!(
        "rss at start                         {:7.1} MB  threads {}",
        rss_mb(),
        threads()
    );

    let t = Instant::now();
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(glint_app::AppAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
        glint_base::tools::register(
            ToolDescriptor::new(ToolId::Terminal, |ctx, window, cx| {
                let settings = ctx.settings.clone();
                Box::new(cx.new(|cx| {
                    TerminalTool::display_only(b"$ cargo build\r\n", &settings, window, cx)
                })) as Box<dyn ItemHandle>
            }),
            cx,
        );
        let mut theme = glint_theme::Theme::dark();
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
    });
    println!("headless app init                    {:>9.3?}", t.elapsed());

    let options = WorkspaceOptions {
        watch: true,
        persist: false,
        fake_traffic_lights: true,
        chrome: None,
        animate: false,
        first_run: false,
    };
    let t = Instant::now();
    let root = repo.clone();
    let (window, ws): (AnyWindowHandle, Entity<Workspace>) =
        glint_ui::testing::open_headless_window(
            &mut cx,
            size(px(1440.), px(900.)),
            |window, cx| {
                window.activate_window();
                cx.new(|cx| Workspace::new(Some(root.clone()), options, window, cx))
            },
        )?;
    let built = t.elapsed();
    let mut h = H { cx, window, ws };
    let f = h.frame();
    println!(
        "open repo: window+Workspace::new    {built:>9.3?}   first frame {f:>9.3?}   (total {:>9.3?})",
        t.elapsed()
    );
    let p = h.park();
    let f2 = h.frame();
    let rows = h.cx.update(|cx| {
        let ws = h.ws.read(cx);
        ws.items_of::<glint_tabs::items::tools::FilesItem>(cx)
            .first()
            .map(|f| f.read(cx).tool().read(cx).row_labels().len())
            .unwrap_or(0)
    });
    println!(
        "  queued work {p:>9.3?}, frame {f2:>9.3?}: file tree rows {rows} at {:>9.3?}",
        t.elapsed()
    );
    let index =
        h.cx.update(|cx| h.ws.read(cx).project().map(|p| p.read(cx).index().clone()));
    if let Some(index) = index {
        index.wait_ready(Duration::from_secs(20));
        println!("  file index ready at                {:>9.3?}", t.elapsed());
    }
    for _ in 0..3 {
        h.advance(Duration::from_millis(200));
        h.frame();
    }
    println!(
        "rss after opening repo               {:7.1} MB  threads {}",
        rss_mb(),
        threads()
    );

    // All panels open (left Files/Git/…, bottom terminal, right Structure).
    for dock in Dock::ALL {
        let open = h.cx.update(|cx| h.ws.read(cx).dock(dock).open);
        if !open {
            let t = Instant::now();
            h.ws(|ws, window, cx| ws.toggle_dock(dock, window, cx));
            let f = h.frame();
            println!(
                "open panel {dock:?}: toggle+frame {:>9.3?} (frame {f:>8.3?})",
                t.elapsed()
            );
        }
    }
    h.ws(|ws, window, cx| ws.focus_tool(ToolId::Search, window, cx));
    h.park();
    h.frame();
    h.ws(|ws, window, cx| ws.focus_tool(ToolId::Problems, window, cx));
    h.park();
    h.frame();
    h.ws(|ws, window, cx| ws.focus_tool(ToolId::Structure, window, cx));
    h.park();
    h.frame();

    // Several repository files (git gutter on).
    let repo_files = [
        "crates/glint-app/src/workspace.rs",
        "crates/glint-pickers/src/popup.rs",
        "crates/glint-app/src/workspace/render.rs",
        "crates/glint-editor/src/element.rs",
        "Cargo.toml",
        "docs/ARCHITECTURE.md",
    ];
    let mut repo_items = Vec::new();
    for rel in repo_files {
        if let Some(item) = h.open(rel, &repo.join(rel)) {
            repo_items.push(item);
        }
    }
    println!(
        "rss after 6 repo files               {:7.1} MB  threads {}",
        rss_mb(),
        threads()
    );
    let ten = h.open("10k-line Rust (scratch)", &ten_k);
    println!("rss after 10k-line file              {:7.1} MB", rss_mb());

    if let Some(shots) = &shots {
        std::fs::create_dir_all(shots)?;
        h.frame();
        let image = h.cx.capture_screenshot(h.window)?;
        image.save(shots.join("all-panels-10k.png"))?;
    }

    if want("type") {
        if let Some(item) = &ten {
            h.typing(
                "10k-line Rust, all panels open, caret line 5000",
                item,
                5000,
                300,
            );
        }
        if let Some(item) = repo_items.first().cloned() {
            h.typing(
                "workspace.rs (repo, git gutter), line 1000",
                &item,
                1000,
                200,
            );
        }
    }
    if want("scroll")
        && let Some(item) = &ten
    {
        h.scrolling("10k-line Rust", item);
    }
    if want("popup") {
        h.ws(|ws, window, cx| ws.focus_editor(window, cx));
        h.popup(
            PopupMode::GoTo,
            "Go to",
            &[
                "w",
                "wo",
                "work",
                "worksp",
                "workspace",
                "wsmod",
                "@",
                "#Editor",
                ":120",
            ],
        );
        h.popup(
            PopupMode::Actions,
            "Actions",
            &["t", "term", "toggle", "save"],
        );
        h.popup(
            PopupMode::Search,
            "Search",
            &["fn ", "visible_rows", "cx.notify()"],
        );
        h.popup(PopupMode::Tools, "Tools", &["g"]);
    }

    if want("big") {
        let seven_item = h.open("7.9 MB Rust (below syntax cap)", &seven);
        if let Some(item) = &seven_item {
            h.typing(
                "7.9 MB Rust (search buffers / gutter caps)",
                item,
                60_000,
                60,
            );
        }
        println!("rss after 7.9 MB file                {:7.1} MB", rss_mb());
        let big = h.open("50 MB (scratch)", &fifty);
        println!(
            "rss after 50 MB file                 {:7.1} MB  threads {}",
            rss_mb(),
            threads()
        );
        if let Some(item) = &big {
            h.typing("50 MB file, middle", item, 600_000, 100);
            h.scrolling("50 MB file", item);
            let id = item.entity_id();
            let t = Instant::now();
            h.ws(|ws, window, cx| ws.close_item(id, window, cx));
            h.park();
            h.frame();
            println!("close 50 MB tab (dirty → confirm?)   {:>9.3?}", t.elapsed());
        }
        for _ in 0..5 {
            h.advance(Duration::from_millis(400));
        }
        println!("rss after closing 50 MB              {:7.1} MB", rss_mb());
    }

    // Memory: does closing a clean 50 MB tab free its document?
    if want("leak") {
        for round in 0..3 {
            let before = rss_mb();
            let Some(item) = h.open("50 MB clean (leak check)", &fifty) else {
                break;
            };
            let opened = rss_mb();
            let doc = h.cx.update(|cx| item.read(cx).document(cx).downgrade());
            let id = item.entity_id();
            drop(item);
            h.ws(|ws, window, cx| ws.close_item(id, window, cx));
            for _ in 0..5 {
                h.advance(Duration::from_millis(300));
                h.frame();
            }
            let alive = doc.upgrade().is_some();
            println!(
                "leak round {round}: rss {before:7.1} → open {opened:7.1} → closed {:7.1} MB   document still alive after close: {alive}",
                rss_mb()
            );
        }
    }

    // Caret blink duty: with `Smooth` blinking the element requests a frame on every
    // display refresh while fading. How many frames per second does an idle,
    // focused editor draw?
    if want("blink") {
        let theme = glint_theme::Theme::dark();
        let period = theme.motion.caret_blink_period;
        let delay = theme.motion.caret_blink_delay;
        for hz in [60u32, 120] {
            let mut frames = 0;
            let mut timers = 0;
            let total = 10 * hz; // 10 s
            for i in 0..total {
                let since = delay + Duration::from_secs_f64(i as f64 / hz as f64);
                match glint_editor::motion::blink(
                    glint_editor::CursorBlinking::Smooth,
                    since,
                    period,
                    delay,
                )
                .wake
                {
                    glint_editor::motion::Wake::Frame => frames += 1,
                    glint_editor::motion::Wake::After(_) => timers += 1,
                    glint_editor::motion::Wake::Never => {}
                }
            }
            println!(
                "blink @ {hz} Hz: {:.1} animation frames/s while idle ({:.0}% of refreshes), period {period:?}",
                frames as f64 / 10.,
                100. * frames as f64 / total as f64
            );
            let _ = timers;
        }
        // What one such frame costs in the full window (all panels open).
        if let Some(item) = h.active_editor() {
            let editor = h.cx.update(|cx| item.read(cx).editor().clone());
            let mut idle = Vec::new();
            for _ in 0..120 {
                let e = editor.clone();
                h.cx.update(|cx| e.update(cx, |_, cx| cx.notify()));
                idle.push(h.frame());
            }
            println!(
                "  one caret-fade frame (editor notify → full window frame) {}",
                stats(idle)
            );
        }
    }

    // Idle in the headless app: how much queued work and how many frames per second
    // would the app want while nothing happens?
    let mut idle = Vec::new();
    for _ in 0..20 {
        idle.push(h.advance(Duration::from_millis(100)));
    }
    println!("\nidle: 100 ms clock step → queued work {}", stats(idle));
    println!(
        "final rss                            {:7.1} MB  threads {}",
        rss_mb(),
        threads()
    );
    std::fs::remove_file(&fifty).ok();
    std::fs::remove_file(&seven).ok();
    Ok(())
}
