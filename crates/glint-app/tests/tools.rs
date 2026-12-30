//! Prettier, Biome, Ruff and other formatters as Glint's extensions in the app's window: one that
//! is missing is offered and installed, one that is turned off is offered back, and each window
//! goes by its own project. What a format runs or says is tested in `project_host/format.rs`, how
//! the tools are run in glint-lint, how they are downloaded in glint-extensions. The stand-ins are
//! shell scripts, so these tests are for Unix only.

#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::extensions;
use glint_base::item::OpenMode;
use glint_base::notifications::NotificationAction;
use glint_editor::test_support::{put, shown};
use glint_extensions::glint::stand_in::GlintStandIn;
use glint_extensions::glint::{System, installed};
use glint_extensions::store::install::{Place, install};
use glint_extensions::store::stand_in::StoreStandIn;
use glint_extensions::tools::stand_in::Checksum;
use glint_extensions_ui::extensions_store::{self, RowState};
use glint_extensions_ui::{dev_tools, extension_updates};
use glint_lint::external::FormatterProgram;
use glint_platform::Platform;
use glint_tabs::items::extensions::ExtensionsItem;
use glint_tools::test_support::TempDir;
use gpui_kit::{App, Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use crate::common::*;

/// Every stand-in tool: it puts one space on each side of every `=`. As a linter, which is
/// `ruff check` and `biome lint`, it finds one thing.
const TOOL: &str = r#"#!/bin/sh
case "$1" in
  check)
    cat > /dev/null
    echo '[{"code":"F401","location":{"row":1,"column":1},"end_location":{"row":1,"column":2},"message":"unused","fix":null}]' ;;
  lint)
    echo '{"diagnostics":[{"category":"lint/style/useConst","severity":"warning","description":"const","location":{"span":[0,1]},"tags":[]}]}' ;;
  *) sed 's/ *= */ = /g' ;;
esac
"#;

/// The formatter of an extension of its own: capitals, once the argument in its manifest reaches it.
const CAPITALS: &str = "#!/bin/sh\n[ \"$1\" = --loud ] && exec tr a-z A-Z\nexit 1\n";

/// The machine the downloads are for: this one.
fn system() -> System {
    System::native().expect("a system Glint has builds for")
}

fn program(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
    std::fs::write(path, script).expect("a program");
    let executable = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(path, executable).expect("an executable");
}

/// Stand-ins for all that Glint fetches: npm, the store, and a `PATH` that has Node.js or not.
/// Prettier, which Node.js runs, Biome and Ruff are in the store at 1.0.0.
pub(super) struct Tools {
    npm: GlintStandIn,
    store: StoreStandIn,
    dir: TempDir,
}

impl Tools {
    pub(super) fn new(node: bool) -> Self {
        let tools = Self {
            npm: GlintStandIn::start().expect("npm"),
            store: StoreStandIn::start().expect("the store"),
            dir: TempDir::new("tools").expect("a folder"),
        };
        if node {
            let node = tools.dir.path().join("bin/node");
            program(&node, "#!/bin/sh\nexec /bin/sh \"$@\"\n");
        }
        for id in ["prettier", "biome", "ruff"] {
            tools.publish(id, "1.0.0");
        }
        tools
    }

    /// Publishes the extension of one of Glint's own tools.
    fn publish(&self, id: &str, version: &str) {
        let gives = json!({ "tools": [{ "id": id, "download": id }] });
        let manifest = self.manifest(id, version, gives, TOOL, id == "prettier");
        self.sell(id, version, &manifest);
    }

    /// The manifest of an extension with a Markdown formatter of its own.
    fn formatter(&self, id: &str, with_node: bool) -> String {
        let formatter = json!({
            "id": id, "name": named(id), "languages": ["markdown"],
            "program": { "download": id }, "args": ["--loud"],
        });
        let gives = json!({ "formatters": [formatter] });
        self.manifest(id, "1.0.0", gives, CAPITALS, with_node)
    }

    /// The manifest of an extension whose program is an npm package, which is published.
    fn manifest(
        &self,
        id: &str,
        version: &str,
        contributes: Value,
        script: &str,
        with_node: bool,
    ) -> String {
        let (package, program) = npm(id);
        let files = [(program, script.as_bytes())];
        let integrity = self
            .npm
            .publish_npm(&package, version, &files, Checksum::Right);
        let mut download = json!({
            "npm": package, "version": version, "program": program,
            "integrity": { system().name(): integrity.expect("published") },
        });
        if with_node {
            download["runsWith"] = "node".into();
        }
        let manifest = json!({
            "id": id, "name": named(id), "version": version, "publisher": "glint",
            "description": "For the tests.", "license": "MIT",
            "repository": "https://github.com/glinthq/extensions", "glint": ">=0.7.0",
            "contributes": contributes, "downloads": { (id): download },
        });
        manifest.to_string()
    }

    fn sell(&self, id: &str, version: &str, manifest: &str) {
        let size = self.npm.npm_size(&npm(id).0, version).expect("published");
        let files = [("glint-extension.json", manifest.as_bytes())];
        let sold = self
            .store
            .publish_sized(&files, &[(id, system().name(), size)]);
        sold.expect("sold");
    }

    /// Glint's folder of extensions. What an earlier Glint installed is beside it, in `tools`.
    fn extensions(&self) -> PathBuf {
        self.dir.path().join("data/extensions")
    }

    /// Makes them what the app asks.
    pub(super) fn give(&self, cx: &mut App) {
        let path = self.dir.path().join("bin");
        dev_tools::configure(Some(path.into_os_string()), cx);
        cx.set_global(extensions::ExtensionSources(self.npm.sources()));
        extensions::set_glint_extensions_dir(self.extensions(), cx);
        extensions_store::use_store(self.store.store(), cx);
        extensions::reload_glint_extensions(cx);
    }

    /// Installs an extension of the store, apart from the app.
    pub(super) fn install(&self, id: &str) {
        let place = Place {
            root: &self.extensions(),
            host: &extensions::host(),
            system: system(),
            sources: &self.npm.sources(),
        };
        let index = self.store.fresh_index();
        install(&index, id, &place, &mut |_| {}, &Default::default()).expect("installed");
    }

    /// The version that is installed.
    fn installed(&self, id: &str) -> Option<String> {
        let records = installed::records(&self.extensions());
        let record = records.into_iter().find(|record| record.id == id);
        record.map(|record| record.version)
    }

    /// A tool as Glint 0.5 left it.
    fn left_by_glint_05(&self, id: &str, version: &str, script: &str) {
        let home = self.dir.path().join("data/tools").join(id);
        program(&home.join(version).join(id), script);
        let note = json!({ "version": version, "program": format!("{version}/{id}") });
        std::fs::write(home.join("installed.json"), note.to_string()).expect("its note");
    }
}

/// The npm package of an extension and the program in it. Prettier's and Biome's are the real ones:
/// what Glint 0.5 installed is updated without a question only to the same program.
fn npm(id: &str) -> (String, &'static str) {
    match id {
        "prettier" => (id.into(), "bin/prettier.cjs"),
        "biome" => {
            let (os, cpu) = (system().npm_os(), system().npm_cpu());
            (format!("@biomejs/cli-{os}-{cpu}"), "biome")
        }
        _ => (id.into(), "program"),
    }
}

/// "Ruff" of `ruff`.
fn named(id: &str) -> String {
    format!("{}{}", id[..1].to_uppercase(), &id[1..])
}

/// A trusted window on the project, with the stand-ins.
fn tools_window<'a>(
    project: &Project,
    tools: &Tools,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    cx.update(|cx| glint_theme::set_platform(Platform::native(), cx));
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    cx.update(|_, cx| {
        tools.give(cx);
        workspace.update(cx, |ws, cx| {
            ws.format_unattended(cx);
            ws.lint_unattended(cx);
        });
    });
    trust(&workspace, cx);
    (workspace, cx)
}

/// Opens a file of the project and gives its text view.
fn opened(
    path: &str,
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<glint_editor::Editor> {
    open(&project.path(path), OpenMode::Permanent, workspace, cx);
    active_text(workspace, cx)
}

fn text(editor: &Entity<glint_editor::Editor>, cx: &mut VisualTestContext) -> String {
    shown(editor, cx).replace("ˇ", "")
}

fn formatted(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    until(cx, "the formatter ends", |cx| {
        cx.update(|_, cx| !workspace.read(cx).is_formatting())
    });
}

/// Format Document, to its end.
fn format(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    run("editor.action.formatDocument", workspace, cx);
    formatted(workspace, cx);
}

/// Runs a command of the tools for one of them, or for none.
fn tool(
    command: &str,
    id: Option<&str>,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    let known = cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.run_tool_command(command, id, window, cx))
    });
    assert!(known, "{command}");
    cx.run_until_parked();
}

/// ⚡'s lines for the file in front: its linters and its formatter.
fn lines(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> (Option<String>, Option<String>) {
    cx.update(|_, cx| {
        workspace.update(cx, |ws, cx| {
            (ws.active_linters(cx), ws.active_formatter(cx))
        })
    })
}

/// Waits until ⚡ names a linter, and gives its line.
fn linter(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    until(cx, "the linters", |cx| lines(workspace, cx).0.is_some());
    lines(workspace, cx).0.expect("a linter")
}

/// Waits until ⚡ names a formatter, and gives its line.
fn formatter(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    until(cx, "the formatter", |cx| lines(workspace, cx).1.is_some());
    lines(workspace, cx).1.expect("a formatter")
}

/// The rules of what the linters found in a file.
fn found(
    path: &str,
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let path = project.path(path);
    let findings = cx.update(|_, cx| workspace.read(cx).lint_findings(&path));
    findings
        .into_iter()
        .filter_map(|finding| finding.code)
        .collect()
}

fn press_button(
    button: &NotificationAction,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.run_notification_action(&button.command, button.argument.as_deref(), window, cx)
        })
    });
    cx.run_until_parked();
}

/// A linter that the project configures and nobody installed is named in ⚡'s tooltip and nowhere
/// else. Installed, it lints the open file.
#[gpui_kit::test]
fn an_extensions_linter_lints_once_installed(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    let project = Project::new(&[
        ("ruff.toml", ""),
        ("biome.json", "{}"),
        ("app.py", "import os\n"),
        ("app.ts", "let a = 1\n"),
    ]);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    let mut says = Vec::new();
    for (file, id, name, rule) in [
        ("app.py", "ruff", "Ruff", "F401"),
        ("app.ts", "biome", "Biome", "lint/style/useConst"),
    ] {
        opened(file, &project, &workspace, cx);
        let missing = format!("{name} (not installed: Extensions › Glint)");
        assert_eq!(linter(&workspace, cx), missing);
        assert_eq!(said(&workspace, cx), says);
        tool("glint.tools.install", Some(id), &workspace, cx);
        until(cx, rule, |cx| {
            found(file, &project, &workspace, cx) == [rule]
        });
        assert_eq!(linter(&workspace, cx), name);
        says.insert(0, format!("{name} 1.0.0 is installed."));
    }

    // Off and on again before the first look for the linters has answered.
    for text in [r#"{ "glint.extensions.disabled": ["biome"] }"#, "{}"] {
        cx.update(|_, cx| glint_base::config::set_user_settings_text(text, cx));
    }
    cx.run_until_parked();
    assert_eq!(linter(&workspace, cx), "Biome");

    // Drawing, which asks for ⚡'s lines, reads no extensions.
    let looks = cx.update(|_, cx| dev_tools::looks(cx));
    for _ in 0..3 {
        cx.update(|_, cx| workspace.update(cx, |_, cx| cx.notify()));
        frame(cx);
        cx.run_until_parked();
    }
    assert_eq!(cx.update(|_, cx| dev_tools::looks(cx)), looks);
}

/// Without Node.js, what it runs is not "not installed": ⚡ names what is missing, and Format
/// Document's button shows it in the tool's row.
#[gpui_kit::test]
fn a_tool_that_needs_node_says_so(cx: &mut TestAppContext) {
    let tools = Tools::new(false);
    tools.install("prettier");
    tools.sell("shout", "1.0.0", &tools.formatter("shout", true));
    tools.install("shout");
    let project = Project::new(&[(".prettierrc", "{}"), ("notes.md", ""), ("app.ts", "")]);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    let shout = r#"{ "[markdown]": { "editor.defaultFormatter": "shout" } }"#;
    settings(shout, cx);
    for (file, line) in [
        ("notes.md", "Shout (needs Node.js)"),
        ("app.ts", "Prettier (needs Node.js)"),
    ] {
        opened(file, &project, &workspace, cx);
        assert_eq!(formatter(&workspace, cx), line);
    }
    format(&workspace, cx);
    press("Prettier needs Node.js", &workspace, cx);
    let selected = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = workspace.read(cx).extensions_view(cx).expect("open");
            let content = view.read(cx).content();
            let state = content.selected_store().map(|row| row.state.clone());
            (state, content.selected_label(), content.selected_note())
        })
    };
    until(cx, "Node.js looked for", |cx| {
        selected(cx).0 == Some(RowState::NeedsNode { installed: true })
    });
    let (_, label, note) = selected(cx);
    assert_eq!(label.as_deref(), Some("Prettier"));
    assert_eq!(note.as_deref(), Some("Needs Node.js · Install Guide"));
}

/// The button of a missing tool's notice installs it and formats the file that waited, this once.
#[gpui_kit::test]
fn missing_tools_offer_to_install(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    let project = Project::new(&[
        ("app.py", "x=1\n"),
        ("web/.prettierrc", "{}"),
        ("web/app.ts", "let a=1\n"),
        ("plain/app.ts", "let b=2\n"),
    ]);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    let ruff = r#"{ "[python]": { "editor.defaultFormatter": "ruff" } }"#;
    settings(ruff, cx);
    let no_formatter = "No formatter for TypeScript files";
    let second = |cx: &mut VisualTestContext| notification(no_formatter, &workspace, cx).secondary;
    for (file, title, want) in [
        ("app.py", "Ruff is not installed", "x = 1\n"),
        ("plain/app.ts", no_formatter, "let b = 2\n"),
        (
            "web/app.ts",
            "Prettier is not installed in this project",
            "let a = 1\n",
        ),
    ] {
        tool("glint.tools.uninstall", Some("prettier"), &workspace, cx);
        until(cx, "no Prettier", |_| tools.installed("prettier").is_none());
        let editor = opened(file, &project, &workspace, cx);
        format(&workspace, cx);
        if title == no_formatter {
            let install = second(cx).expect("Install Prettier");
            press_button(&install, &workspace, cx);
        } else {
            press(title, &workspace, cx);
        }
        until(cx, want, |cx| text(&editor, cx) == want);
    }
    // An install that was asked for says how it ended.
    for installed in ["Ruff 1.0.0 is installed.", "Prettier 1.0.0 is installed."] {
        notification(installed, &workspace, cx);
    }

    // The project still does not ask for Prettier, and there is nothing to install.
    let editor = opened("plain/app.ts", &project, &workspace, cx);
    put(&editor, "let b=3ˇ\n", cx);
    format(&workspace, cx);
    assert_eq!(shown(&editor, cx), "let b=3ˇ\n");
    assert_eq!(second(cx), None);
}

/// Only a notice's button makes a format wait for an install, and only of the text it was asked
/// for.
#[gpui_kit::test]
fn an_install_from_elsewhere_formats_nothing(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    let project = Project::new(&[(".prettierrc", "{}"), ("app.ts", "let a=1\n")]);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    let editor = opened("app.ts", &project, &workspace, cx);
    format(&workspace, cx);
    let missing = "Prettier is not installed in this project";
    assert_eq!(said(&workspace, cx), [missing]);
    tool("glint.tools.install", Some("prettier"), &workspace, cx);
    until(cx, "installed", |cx| said(&workspace, cx).len() == 2);
    settle(cx);
    assert_eq!(text(&editor, cx), "let a=1\n");

    put(&editor, "let a=2ˇ\n", cx);
    press(missing, &workspace, cx);
    formatted(&workspace, cx);
    assert_eq!(shown(&editor, cx), "let a=2ˇ\n");
}

/// What one window installs works in all. What a project turns off is off in its windows only,
/// also in one behind that has not seen its settings change, and Enable there turns it on.
#[gpui_kit::test]
fn each_window_uses_its_own_projects_tools(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    let first = Project::new(&[("app.py", "x=1\n")]);
    let second = Project::new(&[("ruff.toml", ""), ("app.py", "import os\n")]);
    let (behind, cx) = tools_window(&first, &tools, cx);
    let ruff = r#"{ "[python]": { "editor.defaultFormatter": "ruff" } }"#;
    settings(ruff, cx);
    let editor = opened("app.py", &first, &behind, cx);
    let (front, front_cx) = window(Some(second.root()), options(), cx);
    let front_cx = &mut front_cx.clone();
    front_cx.update(|_, cx| front.update(cx, |ws, cx| ws.lint_unattended(cx)));
    trust(&front, front_cx);
    opened("app.py", &second, &front, front_cx);
    assert!(linter(&front, front_cx).starts_with("Ruff (not installed"));
    tool("glint.tools.install", Some("ruff"), &behind, cx);
    until(front_cx, "Ruff's finding", |cx| {
        found("app.py", &second, &front, cx) == ["F401"]
    });

    let off = r#"{ "glint.extensions.disabled": ["ruff"] }"#;
    first.write(".glint/settings.json", off);
    format(&behind, cx);
    assert_eq!(text(&editor, cx), "x=1\n");
    assert_eq!(linter(&front, front_cx), "Ruff");
    press("Ruff is disabled", &behind, cx);
    formatted(&behind, cx);
    assert_eq!(text(&editor, cx), "x = 1\n");
}

/// An extension that is turned off is said to be, never "not installed", and only where it would
/// format. Enable turns it on and runs the format that asked, unless the text has changed.
#[gpui_kit::test]
fn a_turned_off_extension_offers_enable(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    tools.sell("upper", "1.0.0", &tools.formatter("upper", false));
    // Biome's stays on.
    for id in ["ruff", "prettier", "upper", "biome"] {
        tools.install(id);
    }
    let files = [
        ("ruff.toml", ""),
        ("app.py", "x=1\n"),
        ("notes.md", ""),
        ("app.ts", ""),
        ("site.css", ""),
    ];
    let project = Project::new(&files);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    let off = r#"{ "glint.extensions.disabled": ["ruff", "prettier", "upper"], "locale": "en",
        "editor.defaultFormatter": "upper", "[python]": { "editor.defaultFormatter": "ruff" },
        "[css]": { "editor.defaultFormatter": "prettier" } }"#;
    settings(off, cx);

    let python = opened("app.py", &project, &workspace, cx);
    assert_eq!(linter(&workspace, cx), "Ruff (disabled)");
    assert_eq!(formatter(&workspace, cx), "Ruff (disabled)");
    format(&workspace, cx);
    assert_eq!(text(&python, cx), "x=1\n");
    press("Ruff is disabled", &workspace, cx);
    formatted(&workspace, cx);
    assert_eq!(text(&python, cx), "x = 1\n");
    until(cx, "Ruff's finding", |cx| {
        // The format's edit is linted after a pause, as typing is.
        cx.executor().advance_clock(Duration::from_secs(1));
        found("app.py", &project, &workspace, cx) == ["F401"]
    });

    opened("site.css", &project, &workspace, cx);
    assert_eq!(formatter(&workspace, cx), "Prettier (disabled)");
    opened("app.ts", &project, &workspace, cx);
    format(&workspace, cx);
    let elsewhere = notification("Upper does not format TypeScript files", &workspace, cx);
    assert_eq!(elsewhere.action, None);

    let notes = opened("notes.md", &project, &workspace, cx);
    assert_eq!(formatter(&workspace, cx), "Upper (disabled)");
    let item = active_editor(&workspace, cx).entity_id();
    let menu = cx.update(|window, cx| {
        let place = gpui_kit::point(gpui_kit::px(20.), gpui_kit::px(20.));
        workspace.update(cx, |ws, cx| {
            ws.open_editor_menu(item, place, window, cx);
            ws.editor_menu_rows().expect("open")
        })
    });
    assert!(menu.contains(&Some("Format Document")), "{menu:?}");
    keys("escape", cx);
    format(&workspace, cx);
    put(&notes, "typedˇ\n", cx);
    press("Upper is disabled", &workspace, cx);
    formatted(&workspace, cx);
    assert_eq!(text(&notes, cx), "typed\n");
    format(&workspace, cx);
    assert_eq!(text(&notes, cx), "TYPED\n");

    settings(&off.replace("\"en\"", "\"ru\""), cx);
    assert_eq!(formatter(&workspace, cx), "Upper (отключен)");
    format(&workspace, cx);
    let button = notification("Upper отключен", &workspace, cx).action;
    assert_eq!(button.expect("a button").label, "Включить Upper");
}

/// A notice's button runs the format that notice was for. A format on save waits for nothing: its
/// button only turns the extension on.
#[gpui_kit::test]
fn an_enable_button_runs_only_its_own_format(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    tools.install("ruff");
    let project = Project::new(&[("a.py", "a=1\n"), ("b.py", "b=2\n")]);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    let off = r#"{ "glint.extensions.disabled": ["ruff"],
        "[python]": { "editor.defaultFormatter": "ruff" } }"#;
    // Of the notices, the newest first.
    let buttons = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let entries = workspace.read(cx).notifications().entries().iter();
            let off = entries.filter(|entry| entry.notification.title == "Ruff is disabled");
            off.filter_map(|entry| entry.notification.action.clone())
                .collect::<Vec<_>>()
        })
    };
    settings(off, cx);
    let a = opened("a.py", &project, &workspace, cx);
    format(&workspace, cx);
    let b = opened("b.py", &project, &workspace, cx);
    format(&workspace, cx);
    let asked = buttons(cx);
    assert_eq!(asked.len(), 2);
    press_button(&asked[1], &workspace, cx);
    formatted(&workspace, cx);
    assert_eq!(
        (text(&a, cx), text(&b, cx)),
        ("a = 1\n".into(), "b=2\n".into())
    );
    // Pressed once more, it has no format to run.
    put(&a, "a=1\nˇ", cx);
    settings(off, cx);
    press_button(&asked[1], &workspace, cx);
    formatted(&workspace, cx);
    assert_eq!(text(&a, cx), "a=1\n");
    assert_eq!(
        cx.update(|_, cx| extensions::disabled(cx)),
        extensions::Disabled::default()
    );

    settings(
        &off.replacen('{', r#"{ "editor.formatOnSave": true,"#, 1),
        cx,
    );
    format(&workspace, cx);
    run("workbench.action.files.save", &workspace, cx);
    until(cx, "the save's notice", |cx| buttons(cx).len() == 4);
    press_button(&buttons(cx)[0], &workspace, cx);
    formatted(&workspace, cx);
    assert_eq!(text(&b, cx), "b=2\n");
    assert_eq!(
        cx.update(|_, cx| extensions::disabled(cx)),
        extensions::Disabled::default()
    );
}

/// With a tool the commands act on its extension, without one they open the list of what they would
/// act on.
#[gpui_kit::test]
fn tool_commands_act_on_extensions(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    // It gives no tool: the list is not narrowed to tools.
    tools.sell("upper", "1.0.0", &tools.formatter("upper", false));
    let project = Project::new(&[]);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    for (command, version) in [
        ("glint.tools.install", Some("1.0.0")),
        ("glint.tools.update", Some("1.1.0")),
        ("glint.tools.uninstall", None),
    ] {
        tool(command, Some("ruff"), &workspace, cx);
        until(cx, command, |_| {
            tools.installed("ruff").as_deref() == version
        });
        tools.publish("ruff", "1.1.0");
        // The store's list is asked for again an hour later.
        cx.executor().advance_clock(Duration::from_secs(61 * 60));
    }

    for (command, filter) in [
        ("glint.tools.install", "@store "),
        ("glint.tools.update", "@updates "),
        ("glint.tools.uninstall", "@installed "),
        ("glint.extensions.showTools", "@store "),
    ] {
        tool(command, None, &workspace, cx);
        until(cx, command, |cx| {
            cx.update(|_, cx| {
                let view = workspace.read(cx).extensions_view(cx).expect("open");
                let rows = view.read(cx).content().row_labels().into_iter();
                let names: Vec<_> = rows.filter(|row| !row.starts_with(['#', '~'])).collect();
                view.read(cx).text(cx).as_ref() == filter
                    && (filter != "@store " || names == ["Biome", "Prettier", "Ruff", "Upper"])
            })
        });
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                for view in ws.items_of::<ExtensionsItem>(cx) {
                    ws.close_item(view.entity_id(), window, cx);
                }
            })
        });
        cx.run_until_parked();
    }
    assert_eq!(tools.installed("ruff"), None);
}

/// What Glint 0.5 installed becomes extensions at the programs' own versions and works with no
/// network. The next check for updates replaces it with the store's and removes the old folder.
#[gpui_kit::test]
fn tools_from_glint_05_become_extensions(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    tools.left_by_glint_05("biome", "2.2.0", &TOOL.replace("useConst", "noVar"));
    tools.left_by_glint_05("prettier", "3.6.0", TOOL);
    let project = Project::new(&[("biome.json", "{}"), ("app.js", "let a = 1\n")]);
    tools.store.set_offline(true);
    tools.npm.set_offline(true);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    settings(r#"{ "extensions.autoUpdate": false }"#, cx);
    cx.update(|_, cx| extensions::load_glint_extensions(cx));
    let versions = |tools: &Tools| (tools.installed("biome"), tools.installed("prettier"));
    until(cx, "the extensions", |_| {
        versions(&tools) == (Some("2.2.0".into()), Some("3.6.0".into()))
    });
    opened("app.js", &project, &workspace, cx);
    until(cx, "the old Biome's finding", |cx| {
        found("app.js", &project, &workspace, cx) == ["lint/style/noVar"]
    });
    assert_eq!(tools.npm.requests(), Vec::<String>::new());
    let daily = cx.update(|_, cx| extensions_store::peek(cx).is_some_and(|store| store.scheduled));
    assert!(daily, "the check for updates looks after them");

    tools.store.set_offline(false);
    tools.npm.set_offline(false);
    tool("glint.extensions.showTools", Some("biome"), &workspace, cx);
    let row = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = workspace.read(cx).extensions_view(cx).expect("open");
            let row = view.read(cx).content().selected_store();
            row.map(|row| (row.state.note(), row.state.action()))
        })
    };
    let update = Some("Update to 1.0.0".to_string());
    until(cx, "the update", |cx| {
        row(cx).is_some_and(|(_, action)| action == update)
    });
    let note = "✓ 2.2.0 (installed by an earlier Glint)";
    assert_eq!(row(cx).expect("selected").0, note);

    settings("{}", cx);
    cx.update(|_, cx| extension_updates::check(false, cx));
    until(cx, "the store's versions", |_| {
        versions(&tools) == (Some("1.0.0".into()), Some("1.0.0".into()))
    });
    until(cx, "the old folder removed", |_| {
        !tools.dir.path().join("data/tools").exists()
    });
    until(cx, "the store's Biome's finding", |cx| {
        found("app.js", &project, &workspace, cx) == ["lint/style/useConst"]
    });
}

/// A linter that is updated while it runs: the run that the update stops starts again as the new
/// program. Which of the run and the look for the linters is first is the seed's, so there are
/// several.
#[gpui_kit::test(iterations = 8)]
fn a_linter_updated_while_it_runs_starts_again_as_the_new_one(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    tools.left_by_glint_05("ruff", "0.12.0", &TOOL.replace("F401", "E501"));
    let project = Project::new(&[("ruff.toml", ""), ("app.py", "import os\n")]);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    cx.update(|_, cx| extensions::load_glint_extensions(cx));
    until(cx, "the extension", |_| tools.installed("ruff").is_some());
    opened("app.py", &project, &workspace, cx);

    // Lints again, and stops with the old Ruff's run under way.
    cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lint_unattended(cx)));
    let running = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let path = project.path("app.py");
            let linters = workspace.update(cx, |ws, cx| ws.linters_of(&path, cx));
            linters.iter().any(|linter| linter.running)
        })
    };
    while !running(cx) {
        assert!(cx.executor().tick(), "the old Ruff never ran");
    }
    tools.install("ruff");
    cx.update(|_, cx| extensions::reload_glint_extensions(cx));
    until(cx, "the new Ruff's finding", |cx| {
        found("app.py", &project, &workspace, cx) == ["F401"]
    });
}

/// Two installs that end together each read the list of extensions. The older reading may have seen
/// the other extension half replaced, and may come last: it undoes nothing.
#[gpui_kit::test]
fn an_older_reading_of_the_extensions_undoes_nothing(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    let (_workspace, cx) = tools_window(&Project::new(&[]), &tools, cx);
    let older = extensions::read_installed(&tools.extensions(), &extensions::host());
    tools.install("ruff");
    let listed = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let listed = extensions::glint_extensions(cx);
            let ids = listed.iter().map(|listed| listed.record.id.clone());
            ids.collect::<Vec<_>>()
        })
    };
    cx.update(|_, cx| extensions::reload_glint_extensions(cx));
    assert_eq!(listed(cx), ["ruff"]);
    cx.update(|_, cx| extensions::glint_extensions_read(older, cx));
    assert_eq!(listed(cx), ["ruff"]);
}

/// The formatter of an extension that its author linked from a folder is downloaded, formats where
/// the settings name it, and is listed with the file's others.
#[gpui_kit::test]
fn a_linked_folders_formatter_is_fetched(cx: &mut TestAppContext) {
    let tools = Tools::new(true);
    let folder = tools.dir.path().join("author/shout");
    std::fs::create_dir_all(&folder).expect("a folder");
    let manifest = tools.formatter("shout", false);
    std::fs::write(folder.join("glint-extension.json"), manifest).expect("a manifest");
    let project = Project::new(&[("notes.md", "quiet\n")]);
    let (workspace, cx) = tools_window(&project, &tools, cx);
    let shout = r#"{ "[markdown]": { "editor.defaultFormatter": "shout" } }"#;
    settings(shout, cx);
    let notes = opened("notes.md", &project, &workspace, cx);
    cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.link_extension_folder(folder, cx)));
    until(cx, "the formatter's program", |cx| {
        let formatters = cx.update(|_, cx| dev_tools::formatters(None, cx));
        formatters.iter().any(|formatter| {
            let program = &formatter.run.program;
            matches!(program, FormatterProgram::Download { program, .. } if program.is_some())
        })
    });
    format(&workspace, cx);
    assert_eq!(text(&notes, cx), "QUIET\n");

    run("editor.action.formatDocument.multiple", &workspace, cx);
    until(cx, "the formatters", |cx| {
        cx.update(|_, cx| workspace.read(cx).formatter_picker().is_some())
    });
    let rows = cx.update(|_, cx| {
        let picker = workspace.read(cx).formatter_picker().expect("open");
        picker.read(cx).delegate.row_labels()
    });
    assert_eq!(rows, ["Shout (default)", "Configure Default Formatter…"]);
}
