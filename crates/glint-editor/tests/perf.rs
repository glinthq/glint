//! Editor timings with the real macOS text system (CoreText shaping) in a headless window.
//!
//!   cargo test -p glint-editor --release --test perf -- --ignored
//!
//! Skipped (exits successfully) without `--ignored`, so `cargo test` stays fast. This test
//! owns `main` (`harness = false`) because GPUI's headless platform must run on the main
//! thread.
//!
//! Measured per scenario:
//! - cold first frame (every visible row shaped),
//! - warm frame (caret blink: row cache hits),
//! - scroll frame (one page down per frame: every row new),
//! - keystroke: one character typed through the input handler + the frame that shows it
//!   (median / p95 / max over 200 keystrokes), and Enter through its action;
//!
//! for the 10k-line file without and with soft wrap (at the view width and at 40
//! columns), and for a 100 MB file.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

use glint_platform::{temp, timing};

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_editor::{Document, Editor, SoftWrap, actions::Newline};
use glint_syntax::LanguageId;
use glint_text::SelectionSet;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, Focusable as _, HeadlessAppContext,
    IntoElement, ParentElement, Render, Styled, Window, div, px, size,
};

const SOURCES: &[&str] = &[
    include_str!("../../glint-text/src/editor/edit.rs"),
    include_str!("../../glint-text/src/editor/movement.rs"),
    include_str!("../../glint-text/src/buffer.rs"),
    include_str!("../../glint-text/src/change.rs"),
    include_str!("../../glint-text/src/search.rs"),
    include_str!("../../glint-text/src/rope_ext.rs"),
    include_str!("../../glint-syntax/src/syntax.rs"),
    include_str!("../../glint-syntax/src/language.rs"),
    include_str!("../src/element.rs"),
    include_str!("../src/document.rs"),
];

struct Root {
    editor: Entity<Editor>,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.editor.clone())
    }
}

fn rust_10k() -> String {
    let mut out = String::new();
    let mut lines = 0;
    'outer: loop {
        for src in SOURCES {
            for line in src.lines() {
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

fn stats(mut samples: Vec<Duration>) -> String {
    samples.sort();
    let n = samples.len().max(1);
    let median = samples.get(n / 2).copied().unwrap_or_default();
    let p95 = samples.get(n * 95 / 100).copied().unwrap_or_default();
    let max = samples.last().copied().unwrap_or_default();
    format!("median {median:>9.3?}  p95 {p95:>9.3?}  max {max:>9.3?}")
}

struct Bench {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    editor: Entity<Editor>,
}

impl Bench {
    fn new(make_doc: impl FnOnce(&mut gpui_kit::App) -> Entity<Document> + 'static) -> Self {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(glint_ui::Assets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            glint_theme::init(cx);
            let mut theme = glint_theme::Theme::dark();
            theme.motion.animations = false;
            glint_theme::set_theme(theme, cx);
            glint_ui::init(cx);
            glint_editor::init(cx);
        });
        let slot: std::rc::Rc<std::cell::RefCell<Option<Entity<Editor>>>> = Default::default();
        let slot_in = slot.clone();
        let (window, _) = glint_ui::testing::open_headless_window(
            &mut cx,
            size(px(1200.), px(800.)),
            move |window, cx| {
                window.activate_window();
                let doc = make_doc(cx);
                let editor = cx.new(|cx| Editor::new(doc, window, cx));
                *slot_in.borrow_mut() = Some(editor.clone());
                cx.new(|_| Root { editor })
            },
        )
        .expect("headless window");
        let editor = slot.borrow_mut().take().expect("editor");
        cx.update_window(window, |_, window, cx| {
            let handle = editor.focus_handle(cx);
            window.focus(&handle, cx);
        })
        .ok();
        Self { cx, window, editor }
    }

    /// Runs the app until `doc` has finished loading; false (and a line saying so) after a
    /// minute.
    fn wait_loaded(&mut self, doc: &Entity<Document>) -> bool {
        let deadline = Instant::now() + timing::HANG_GUARD;
        loop {
            self.cx.run_until_parked();
            if !self.cx.update(|cx| doc.read(cx).is_loading()) {
                return true;
            }
            if Instant::now() > deadline {
                eprintln!("perf: the document did not finish loading in a minute");
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn frame(&mut self) -> Duration {
        let started = Instant::now();
        self.cx
            .update_window(self.window, |_, window, cx| window.render_frame(cx))
            .ok();
        started.elapsed()
    }

    fn editor_frame(&mut self) -> Duration {
        self.cx.update(|cx| self.editor.read(cx).last_frame_time())
    }

    fn run(&mut self, name: &str, caret: usize) {
        println!("\n== {name}");
        self.frame();
        // Cold: a new font size invalidates every cache (ours and GPUI's line layouts).
        let editor = self.editor.clone();
        let (cold, cache) = self
            .cx
            .update_window(self.window, |_, window, cx| {
                editor.update(cx, |e, cx| {
                    let mut o = e.options().clone();
                    o.font_size = 13.5;
                    e.set_options(o, cx);
                });
                let started = Instant::now();
                window.render_frame(cx);
                (started.elapsed(), editor.read(cx).last_frame_cache_stats())
            })
            .unwrap_or_default();
        println!(
            "first frame (cold)        {cold:>9.3?}  (editor {:?}, cache {cache:?})",
            self.editor_frame()
        );
        self.cx.update(|cx| {
            self.editor.update(cx, |e, cx| {
                let mut o = e.options().clone();
                o.font_size = 13.0;
                e.set_options(o, cx);
            })
        });
        self.frame();
        let mut warm = Vec::new();
        let mut warm_editor = Vec::new();
        for _ in 0..50 {
            self.cx
                .update(|cx| self.editor.update(cx, |_, cx| cx.notify()));
            warm.push(self.frame());
            warm_editor.push(self.editor_frame());
        }
        println!("warm frame (blink)        {}", stats(warm));
        println!("  editor prepaint+paint   {}", stats(warm_editor));
        let mut scroll = Vec::new();
        let mut scroll_cache = (0, 0, 0);
        for i in 0..50 {
            let editor = self.editor.clone();
            let (elapsed, stats) = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    let started = Instant::now();
                    editor.update(cx, |e, cx| e.set_scroll_position(0., i as f32 * 760., cx));
                    window.render_frame(cx);
                    (started.elapsed(), editor.read(cx).last_frame_cache_stats())
                })
                .unwrap_or_default();
            scroll.push(elapsed);
            scroll_cache = stats;
        }
        println!(
            "scroll frame (new page)   {}  (cache {scroll_cache:?})",
            stats(scroll)
        );

        // Typing in the middle of the document.
        self.cx.update(|cx| {
            self.editor.update(cx, |e, cx| {
                e.set_selections(SelectionSet::cursor(caret), cx);
            })
        });
        self.frame();
        self.frame();
        let mut keys = Vec::new();
        let mut keys_editor = Vec::new();
        let mut cache = (0, 0, 0);
        for i in 0..200 {
            let ch = if i % 10 == 9 { " " } else { "x" };
            let editor = self.editor.clone();
            let (elapsed, editor_time, stats) = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    // Timed inside one update: the input, then exactly one frame.
                    let started = Instant::now();
                    editor.update(cx, |e, cx| e.handle_text_input(ch, cx));
                    window.render_frame(cx);
                    let elapsed = started.elapsed();
                    let e = editor.read(cx);
                    (elapsed, e.last_frame_time(), e.last_frame_cache_stats())
                })
                .unwrap_or_default();
            keys.push(elapsed);
            keys_editor.push(editor_time);
            cache = stats;
            self.cx.run_until_parked();
        }
        let version = self
            .cx
            .update(|cx| self.editor.read(cx).document().read(cx).version());
        println!(
            "keystroke + frame         {}  (document version {version})",
            stats(keys)
        );
        println!("  editor prepaint+paint   {}", stats(keys_editor));
        println!("  keystroke frame cache (row hits, shape hits, shaped) {cache:?}");
        // As in the app: the keystroke's update ends (its events reach the views: folds,
        // soft wrap, find follow the edit), then the frame.
        let mut keys = Vec::new();
        for i in 0..100 {
            let ch = if i % 10 == 9 { " " } else { "y" };
            let editor = self.editor.clone();
            let started = Instant::now();
            self.cx
                .update_window(self.window, |_, _, cx| {
                    editor.update(cx, |e, cx| e.handle_text_input(ch, cx))
                })
                .ok();
            self.frame();
            keys.push(started.elapsed());
            self.cx.run_until_parked();
        }
        println!("keystroke, events, frame  {}", stats(keys));
        let mut enters = Vec::new();
        for _ in 0..50 {
            let elapsed = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    let started = Instant::now();
                    window.dispatch_action(Box::new(Newline), cx);
                    window.render_frame(cx);
                    started.elapsed()
                })
                .unwrap_or_default();
            enters.push(elapsed);
            self.cx.run_until_parked();
        }
        println!("enter (action) + frame    {}", stats(enters));
    }
}

impl Bench {
    /// Warm frames and keystrokes with the find bar open on a very common query (capped
    /// at 19 999 matches) and 5 000 diagnostics: the scrollbar markers and the find
    /// highlights must not make idle frames expensive.
    fn busy_markers(&mut self) {
        println!("\n== 10k-line Rust file, find \"e\" open + 5000 diagnostics");
        let editor = self.editor.clone();
        self.cx
            .update_window(self.window, |_, window, cx| {
                let doc = editor.read(cx).document().clone();
                doc.update(cx, |d, cx| {
                    let len = d.len();
                    let diagnostics = (0..5000)
                        .map(|i| {
                            let at = (i * 97) % len.max(1);
                            glint_editor::Diagnostic::new(
                                at..at + 1,
                                if i % 2 == 0 {
                                    glint_editor::Severity::Error
                                } else {
                                    glint_editor::Severity::Warning
                                },
                                "x",
                            )
                        })
                        .collect();
                    d.set_diagnostics(diagnostics, cx);
                });
                editor.update(cx, |e, cx| e.set_find_query("e", window, cx));
            })
            .ok();
        self.frame();
        let mut warm = Vec::new();
        for _ in 0..50 {
            self.cx
                .update(|cx| self.editor.update(cx, |_, cx| cx.notify()));
            self.frame();
            warm.push(self.editor_frame());
        }
        println!("warm frame editor          {}", stats(warm));
        let mut keys = Vec::new();
        for _ in 0..50 {
            let editor = self.editor.clone();
            let elapsed = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    let started = Instant::now();
                    editor.update(cx, |e, cx| e.handle_text_input("x", cx));
                    window.render_frame(cx);
                    started.elapsed()
                })
                .unwrap_or_default();
            keys.push(elapsed);
            self.cx.run_until_parked();
        }
        println!("keystroke + frame          {}", stats(keys));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // cargo-nextest asks every test binary for its tests with `--list`. This one lists none: it is
    // run by hand, in release, as the comment in Cargo.toml says. Nothing else may go to stdout
    // with the list.
    if args.iter().any(|a| a == "--list") {
        return;
    }
    if !args
        .iter()
        .any(|a| a == "--ignored" || a == "--include-ignored")
    {
        println!("perf: skipped (run with `-- --ignored`)");
        return;
    }

    // 10k-line Rust file (real code from this repository).
    let text = rust_10k();
    let caret = text
        .match_indices('\n')
        .nth(5_000)
        .map_or(0, |(i, _)| i + 1);
    let started = Instant::now();
    let source = text.clone();
    let mut bench =
        Bench::new(move |cx| cx.new(|cx| Document::new(&text, Some(LanguageId::Rust), cx)));
    println!("10k-line Rust document + parse: {:?}", started.elapsed());
    bench.run("10k-line Rust file", caret);
    bench.busy_markers();

    // The same file with soft wrap: at the view width (few rows wrap), and at 40 columns
    // (most rows wrap, every frame paints continuation rows).
    for (name, wrap) in [
        (
            "10k-line Rust file, soft wrap at the view width",
            SoftWrap::Viewport,
        ),
        (
            "10k-line Rust file, soft wrap at 40 columns",
            SoftWrap::Column(40),
        ),
    ] {
        let text = source.clone();
        let mut bench =
            Bench::new(move |cx| cx.new(|cx| Document::new(&text, Some(LanguageId::Rust), cx)));
        bench.frame();
        let editor = bench.editor.clone();
        let started = Instant::now();
        bench
            .cx
            .update_window(bench.window, |_, window, cx| {
                editor.update(cx, |e, cx| {
                    let mut o = e.options().clone();
                    o.soft_wrap = wrap;
                    e.set_options(o, cx);
                });
                window.render_frame(cx);
            })
            .ok();
        println!("\nwrap on (first wrapped frame): {:?}", started.elapsed());
        bench.run(name, caret);
    }

    // 100 MB file (plain text above the syntax limit).
    let dir = temp::run_dir("glint-editor-perf");
    if fs::create_dir_all(&dir).is_err() {
        eprintln!("perf: cannot create {}", dir.display());
        return;
    }
    let path: PathBuf = dir.join("big.rs");
    let mut big = String::with_capacity(101 * 1024 * 1024);
    let mut i = 0usize;
    while big.len() < 100 * 1024 * 1024 {
        let src = SOURCES[i % SOURCES.len()];
        big.push_str(src);
        i += 1;
    }
    if fs::write(&path, &big).is_err() {
        eprintln!("perf: cannot write {}", path.display());
        return;
    }
    let big_caret = big.len() / 2;
    let big_caret = big[..big_caret].rfind('\n').map_or(0, |i| i + 1);
    drop(big);
    let started = Instant::now();
    let open_path = path;
    let mut bench = Bench::new(move |cx| cx.new(|cx| Document::open(open_path, cx)));
    let doc = bench
        .cx
        .update(|cx| bench.editor.read(cx).document().clone());
    // The read runs on the background executor, which `run_until_parked` does not wait for:
    // wait until the document has its text. A file over the default 64 MB is refused until
    // "Open Anyway", so press it, as a person opening this file does.
    if !bench.wait_loaded(&doc) {
        return;
    }
    if bench.cx.update(|cx| doc.read(cx).load_refusal().is_some()) {
        bench
            .cx
            .update(|cx| doc.update(cx, |d, cx| d.open_anyway(cx)));
        if !bench.wait_loaded(&doc) {
            return;
        }
    }
    let elapsed = started.elapsed();
    let loaded = bench.cx.update(|cx| {
        let doc = doc.read(cx);
        (doc.len(), doc.line_count(), doc.is_highlighted())
    });
    assert!(
        loaded.0 >= 100 * 1024 * 1024,
        "the 100 MB file did not load: {} bytes",
        loaded.0
    );
    println!(
        "\n100 MB load (background read, no syntax): {elapsed:?}  ({} bytes, {} lines, highlighted: {})",
        loaded.0, loaded.1, loaded.2
    );
    bench.run("100 MB file", big_caret);
    fs::remove_dir_all(&dir).ok();
}
