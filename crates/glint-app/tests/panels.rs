//! What the tools share (spec 135): one top with its line in one place, the search on that line with
//! no box of its own, and rows of two heights whose words stand on one vertical.

use std::path::PathBuf;
use std::sync::Arc;

use glint_base::extensions;
use glint_base::tools::{Dock, ToolId};
use glint_extensions::store::stand_in::StoreStandIn;
use glint_extensions::{Extension, Manifest, Source};
use glint_extensions_ui::extensions_picker::SearchOverride;
use glint_extensions_ui::extensions_store;
use glint_tabs::items::tools::ProblemsItem;
use glint_tools::TextPosition;
use glint_tools::problems::{Diagnostic, Severity};
use gpui_kit::{Bounds, Pixels, TestAppContext, px};
use serde_json::{Value, json};

use crate::app::{App, past_chat};
use crate::common::{self, Project};

impl App<'_> {
    /// Where `part` is drawn.
    #[track_caller]
    fn drawn_at(&mut self, part: &str) -> Bounds<Pixels> {
        self.bounds_of(part)
            .unwrap_or_else(|| panic!("{part} is not drawn"))
    }

    fn bounds_of(&mut self, part: &str) -> Option<Bounds<Pixels>> {
        common::frame(self.cx);
        self.cx.debug_bounds(part.to_owned().leak())
    }

    /// Shows `tool` with no other panel open: their tops would be found in its place.
    fn alone(&mut self, tool: ToolId) {
        self.act(|ws, window, cx| {
            ws.focus_tool(tool, window, cx);
            for dock in Dock::ALL {
                let open = ws.panel_geometry()[dock.index()].open;
                if open && dock != tool.default_dock() {
                    ws.toggle_dock(dock, window, cx);
                }
            }
        });
    }

    /// Problems lists one.
    fn lists_a_problem(&mut self) {
        let problem = Diagnostic {
            path: self.project.path("src/lib.rs"),
            range: TextPosition::new(0, 0)..TextPosition::new(0, 3),
            severity: Severity::Error,
            message: "a mistake".into(),
            source: None,
            code: None,
        };
        self.act(|ws, _, cx| {
            for problems in ws.items_of::<ProblemsItem>(cx) {
                let tool = problems.read(cx).tool().clone();
                tool.update(cx, |tool, cx| {
                    tool.set_diagnostics(vec![problem.clone()], cx)
                });
            }
        });
    }
}

/// No agent is looked for.
fn settings() -> Value {
    json!({ "glint.agent.claudePath": "/nobody/claude" })
}

/// An empty store, and an Open VSX that finds nothing: Extensions asks nobody outside.
fn nothing_to_install(app: &mut App) -> StoreStandIn {
    let store = StoreStandIn::start().expect("the store");
    let source = store.store();
    app.cx.update(|_, cx| {
        extensions_store::use_store(source, cx);
        cx.set_global(SearchOverride(Arc::new(|_: &str| Ok(Vec::new()))));
    });
    store
}

/// A project with a file, a repository, two tasks and a chat.
fn project() -> Project {
    let project = Project::rust();
    for (name, title) in [("001-parser", "The parser"), ("002-caret", "The caret")] {
        let text = format!("---\nstage: plan\n---\n# {title}\n");
        project.write(&format!(".glint/tasks/{name}/task.md"), text);
    }
    project.commit();
    past_chat("alpha", "Alpha plan", project.root());
    project
}

/// The first row of every tool is as high as the others', its line is in one place, and its search
/// stands in the row itself, from the row's own padding on.
#[gpui_kit::test]
fn every_tool_has_the_same_top(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, settings(), cx);
    let _store = nothing_to_install(&mut app);
    app.open_file(&project.path("src/lib.rs"));
    let mut tops = Vec::new();
    for (tool, searches) in [
        (ToolId::Work, true),
        (ToolId::Chats, true),
        (ToolId::Extensions, true),
        (ToolId::Search, true),
        (ToolId::Structure, true),
        (ToolId::Problems, true),
        (ToolId::Git, false),
        (ToolId::Actions, false),
    ] {
        app.alone(tool);
        if tool == ToolId::Problems {
            // With nothing to list it says so, and has no top.
            app.lists_a_problem();
        }
        let top = app.drawn_at("tool-top");
        tops.push((tool, top));
        let search = app.bounds_of("tool-search");
        assert_eq!(search.is_some(), searches, "{tool:?}");
        if let Some(search) = search {
            assert!(
                search.top() >= top.top() && search.bottom() <= top.bottom(),
                "{tool:?}: {search:?} in {top:?}"
            );
            if tool != ToolId::Problems {
                // With no box around it, the loupe itself starts there. The counters of Problems
                // stand before its search.
                assert_eq!(search.left(), top.left() + px(14.), "{tool:?}");
            }
        }
    }
    let first = tops[0].1;
    for (tool, top) in tops {
        assert_eq!(top.size.height, first.size.height, "{tool:?}");
        // The panel under the editor stands lower, of course.
        if tool != ToolId::Problems {
            assert_eq!(top.bottom(), first.bottom(), "{tool:?}");
        }
    }
}

/// An extension of another editor, with or without words about it.
fn extension(name: &str, description: &str) -> Extension {
    let id = name.to_lowercase();
    let manifest = json!({
        "publisher": "acme", "name": id, "displayName": name, "version": "2.0.0",
        "description": description,
        "contributes": { "themes": [{ "label": name, "uiTheme": "vs-dark", "path": "./a.json" }] },
    });
    Extension {
        manifest: Manifest::parse(&PathBuf::from("ext"), &manifest.to_string(), None)
            .expect("the manifest"),
        dir: PathBuf::from("ext"),
        source: Source::VsCode,
    }
}

/// The rows of Work, Chats and Extensions have one or two lines and one height for each, a mark of
/// one size, and their words start on one vertical, the row that installs a file among them.
#[gpui_kit::test]
fn rows_of_the_tools_line_up(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, settings(), cx);
    let _store = nothing_to_install(&mut app);
    let listed = vec![
        extension("Dusk", "A dusk theme."),
        extension("Nord", "A north theme."),
    ];
    app.cx
        .update(|_, cx| extensions::set_extensions(listed, cx));
    let mut words = Vec::new();
    // The rows as the tools name them, and at least how many there are.
    for (tool, row, inner, least) in [
        (ToolId::Work, "work-row", "work-row", 2),
        (ToolId::Chats, "agents-row", "agents-row", 1),
        (
            ToolId::Extensions,
            "extensions-row",
            "extensions-row-fill",
            3,
        ),
    ] {
        app.alone(tool);
        let first = format!("{inner}-0-mark");
        let second = format!("{inner}-1-mark");
        app.until("its rows", |app| {
            app.bounds_of(&first).is_some() || app.bounds_of(&second).is_some()
        });
        let mut starts = Vec::new();
        for ix in 0..12 {
            let Some(mark) = app.bounds_of(&format!("{inner}-{ix}-mark")) else {
                continue;
            };
            // "Open the board" goes by a name of its own.
            let place = app
                .bounds_of(&format!("{row}-{ix}"))
                .unwrap_or_else(|| app.drawn_at("work-open-board-row"));
            assert!(
                [px(28.), px(46.)].contains(&place.size.height),
                "{row}-{ix}: {place:?}"
            );
            assert_eq!([mark.size.width, mark.size.height], [px(18.); 2]);
            starts.push(app.drawn_at(&format!("{inner}-{ix}-words")).left());
        }
        assert!(starts.len() >= least, "{tool:?}: {starts:?}");
        words.extend(starts);
    }
    words.dedup();
    assert_eq!(words.len(), 1, "one vertical in the three tools: {words:?}");
}
