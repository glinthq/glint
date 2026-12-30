//! Rough timings of the expensive paths (run with `--nocapture` to print them): diffing a 10k-line
//! file and loading a long History. `cargo test` checks what they do;
//! `cargo perf-test -p glint-git-ui` times the `#[perf]` ones against the budgets in their doc
//! comments.

extern crate gpui_kit as gpui;

use crate::common;

use std::time::{Duration, Instant};

use common::*;
use glint_git_ui::diff::{DiffModel, DiffView, InlineRow};
use glint_tools::test_support::{TempDir, git_options};
use gpui_kit::TestAppContext;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Budget (`cargo perf-test`): the model of a 10,000-line diff with 100 hunks builds in under 2 s.
/// One iteration a process: the window is the test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn big_diff_builds_and_renders(cx: &mut TestAppContext) {
    let old: String = (0..10_000)
        .map(|n| format!("    let value_{n} = compute({n}, \"text\");\n"))
        .collect();
    let new: String = old
        .lines()
        .enumerate()
        .map(|(n, line)| {
            if n % 100 == 0 {
                format!("{}\n", line.replace("compute", "compute_fast"))
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    let model = DiffModel::new(&old, &new);
    assert_eq!(model.hunks().len(), 100);
    let started = Instant::now();
    let (window, _view) = open(cx, move |window, cx| {
        let mut view = DiffView::new(window, cx);
        view.set_texts(&old, &new, Some(std::path::Path::new("big.rs")), cx);
        view
    });
    let open_ms = ms(started.elapsed());
    let started = Instant::now();
    for _ in 0..10 {
        press(cx, window, "f7");
    }
    let nav_ms = ms(started.elapsed()) / 10.0;
    eprintln!(
        "diff: 10k lines / 100 hunks view (rows + first frame, syntax parses in the background) {open_ms:.1} ms; next hunk + frame {nav_ms:.2} ms"
    );
}

/// A diff of 100,000 lines with 2,000 hunks, folded and expanded.
///
/// Budget (`cargo perf-test`): the folded rows in under 200 ms, the expanded split rows in under
/// 400 ms.
#[glint_perf_macros::perf]
fn many_folds_build_fast() {
    let old: String = (0..100_000).map(|n| format!("line {n}\n")).collect();
    let new: String = (0..100_000)
        .map(|n| {
            if n % 50 == 25 {
                format!("LINE {n}\n")
            } else {
                format!("line {n}\n")
            }
        })
        .collect();
    let model = DiffModel::new(&old, &new);
    assert_eq!(model.hunks().len(), 2000);
    let rows = model.inline_rows(|_| false);
    let open = model.split_rows(|_| true);
    eprintln!(
        "diff: {} folded rows, {} expanded split rows",
        rows.len(),
        open.len()
    );
    assert!(rows.iter().any(|r| matches!(r, InlineRow::Fold { .. })));
}

/// History of a repository of 3,000 commits, a third of them merges, with a tag every ten
/// (`big_repo`, shaped like the owner's work repository), read page by page from the top to its
/// last commit, its graph laid out and a frame drawn after every page: the way the list asks for
/// pages as it is scrolled down.
///
/// Budget (`cargo perf-test`): under 3 s in all (it was about 100 s while each page read and laid
/// out every commit before it again). One iteration a process: the window is the test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn history_to_three_thousand(cx: &mut TestAppContext) {
    use glint_git_ui::git::GitTool;
    use glint_tools::test_support::big_repo;

    let dir = TempDir::new("perf-history").expect("temp dir");
    big_repo(dir.path(), 3000).expect("big repo");
    let repo = std::sync::Arc::new(
        glint_project::git::Repository::discover_with(dir.path(), git_options())
            .expect("discover")
            .expect("repo"),
    );
    let started = Instant::now();
    let (window, tool) = open(cx, move |window, cx| {
        let mut tool = GitTool::new(window, cx);
        tool.set_repository(Some(repo), cx);
        tool
    });
    settle(cx, window);
    let mut pages = 1;
    while !cx.update(|cx| tool.read(cx).history_complete()) {
        tool.update(cx, |tool, cx| tool.load_more_history(cx));
        settle(cx, window);
        frame(cx, window);
        pages += 1;
        assert!(pages < 100, "History never ends");
    }
    let total_ms = ms(started.elapsed());
    let (shown, rows) = cx.update(|cx| {
        let tool = tool.read(cx);
        (tool.history_len(), tool.graph().len())
    });
    eprintln!("git: History to commit {shown} in {pages} pages, {total_ms:.0} ms");
    assert!(shown >= 3000, "{shown} commits");
    assert_eq!(rows, shown, "a graph row for each commit");
}
