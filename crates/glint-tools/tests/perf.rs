//! Rough timings of the expensive paths (run with `--nocapture` to print them): opening a large
//! folder, rendering big lists and streaming a search over many files. `cargo test` checks what
//! they do; `cargo perf-test -p glint-tools` times the `#[perf]` ones against the budgets in their
//! doc comments.

extern crate gpui_kit as gpui;

use crate::common;

use std::time::{Duration, Instant};

use common::*;
use glint_project::{Project, ProjectOptions};
use glint_tools::files::FilesTool;
use glint_tools::structure::StructureTool;
use glint_tools::test_support::{TempDir, git_options, write};
use gpui_kit::TestAppContext;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Budget (`cargo perf-test`): the files tool opens on 5,000 entries and draws its first frame in
/// under 1 s. Timed, it opens ten times after writing the files once, so the table's number is
/// under 10 s. One iteration a process: the window is the test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn large_folder_opens_and_renders_quickly(cx: &mut TestAppContext) {
    let dir = TempDir::new("perf-tree").expect("temp dir");
    for n in 0..5000 {
        write(dir.path(), &format!("file{n:05}.rs"), "").expect("write");
    }
    let root = dir.path().to_path_buf();
    // Timed, the tool opens ten times, so writing the files is a small part of the number.
    let opens = if cfg!(perf_enabled) { 10 } else { 1 };
    let mut opened = None;
    for _ in 0..opens {
        let root = root.clone();
        opened = Some(open(cx, move |window, cx| {
            let mut tool = FilesTool::new(window, cx);
            tool.set_project(
                Some(
                    Project::open_with_git(&root, ProjectOptions::default(), git_options())
                        .expect("project"),
                ),
                cx,
            );
            tool
        }));
    }
    let (window, files) = opened.expect("opened");
    let started = Instant::now();
    for _ in 0..10 {
        press(cx, window, "pagedown");
    }
    let frame_ms = ms(started.elapsed()) / 10.0;
    let rows = cx.update(|cx| files.read(cx).row_labels().len());
    eprintln!("files: 5000 entries, page-down + frame {frame_ms:.2} ms");
    assert_eq!(rows, 5000);
}

fn nested_outline(n: usize) -> Vec<glint_syntax::Symbol> {
    (0..n)
        .map(|i| glint_syntax::Symbol {
            name: format!("item_{i}"),
            kind: if i % 10 == 0 {
                glint_syntax::SymbolKind::Impl
            } else {
                glint_syntax::SymbolKind::Method
            },
            range: i * 100..i * 100 + 90,
            name_range: i * 100 + 4..i * 100 + 10,
            depth: if i % 10 == 0 {
                0
            } else {
                1 + (i % 3 == 0) as usize
            },
        })
        .collect()
}

/// The structure tool takes an outline of 20,000 symbols, nested and flat.
///
/// Budget (`cargo perf-test`): setting the outline and drawing its frame, and a filter over one
/// parent with 20,000 children, each under 500 ms. One iteration a process: the window is the
/// test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn big_outlines_rebuild_fast(cx: &mut TestAppContext) {
    let symbols = nested_outline(20_000);
    let (window, view) = open(cx, StructureTool::new);
    view.update(cx, |view, cx| {
        view.set_outline(symbols.clone(), Some(1_000_000..1_000_000), cx)
    });
    frame(cx, window);
    let started = Instant::now();
    for caret in 0..50 {
        view.update(cx, |view, cx| {
            view.set_active(Some(caret * 3000..caret * 3000), cx)
        });
    }
    frame(cx, window);
    eprintln!(
        "structure: 50 caret moves {:.1} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    view.update(cx, |view, cx| {
        view.set_outline(symbols.clone(), Some(500_000..500_000), cx)
    });
    frame(cx, window);
    assert!(cx.update(|cx| view.read(cx).active_symbol().is_some()));

    // One class with 20k methods (keys and ancestor walks must not be quadratic).
    let mut flat = nested_outline(20_000);
    for (ix, symbol) in flat.iter_mut().enumerate() {
        symbol.depth = usize::from(ix > 0);
    }
    view.update(cx, |view, cx| view.set_outline(flat, None, cx));
    with_window(cx, window, &view, |view, window, cx| {
        view.set_filter("item_1999", window, cx)
    });
    frame(cx, window);
    let names = cx.update(|cx| view.read(cx).visible_names());
    assert_eq!(
        names.first().map(String::as_str),
        Some("item_0"),
        "the parent stays as context"
    );
    assert!(names.iter().any(|n| n.trim() == "item_19990") && names.len() > 11);
}
