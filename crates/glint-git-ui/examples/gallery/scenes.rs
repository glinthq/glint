//! Gallery scenes: each builds tool entities and returns a render closure that
//! places them in islands on the canvas.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_git_ui::diff::{DiffView, HunkActions};
use glint_git_ui::git::GitTool;
use glint_git_ui::git::commit::CommitView;
use glint_project::{Project, ProjectOptions};
use glint_tools::TextPosition;
use glint_tools::files::FilesTool;
use glint_tools::onboarding::{OnboardingView, Step};
use glint_tools::problems::{Diagnostic, ProblemsTool, Severity};
use glint_tools::search::SearchTool;
use glint_tools::settings_view::{SettingsPaths, SettingsView};
use glint_tools::structure::StructureTool;
use glint_tools::test_support::ELEMENT_RS_NEW;
use glint_tools::test_support::{CARET_RS, TempDir, demo_repo, git_at, git_options};
use glint_tools::test_support::{ELEMENT_RS_OLD, write};
use glint_tools::welcome::{RecentWorkspace, WelcomeView};
use glint_ui::{Island, IslandTab, Tone};
use gpui_kit::{
    AnyElement, App, AppContext as _, Entity, IntoElement, ParentElement, Styled, Window, div,
};
use std::time::{Duration, SystemTime};

use crate::{RenderFn, Scene};

pub struct Fixture {
    _dir: TempDir,
    pub root: PathBuf,
    /// A fake home with VS Code and Cursor settings (onboarding detection).
    pub home: PathBuf,
    /// A Glint config dir with a user settings.json.
    pub config: PathBuf,
}

impl Fixture {
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let dir = TempDir::new("gallery")?;
        let root = dir.path().join("glint");
        std::fs::create_dir_all(&root)?;
        demo_repo(&root)?;
        let home = dir.path().join("home");
        let code = "Library/Application Support/Code/User";
        write(
            &home,
            &format!("{code}/settings.json"),
            r#"{
    // VS Code user settings
    "editor.fontSize": 14,
    "editor.tabSize": 2,
    "editor.fontFamily": "JetBrains Mono",
    "editor.formatOnSave": true,
    "editor.rulers": [100],
    "files.autoSave": "onFocusChange",
    "workbench.startupEditor": "none",
    "editor.minimap.enabled": false,
    "[rust]": { "editor.formatOnSave": true, "editor.defaultFormatter": "rust-lang.rust-analyzer" },
    "git.autofetch": true
}"#,
        )?;
        write(
            &home,
            &format!("{code}/keybindings.json"),
            r#"[
    { "key": "cmd+d", "command": "editor.action.copyLinesDownAction" },
    { "key": "ctrl+tab", "command": "workbench.action.nextEditor" },
    { "key": "cmd+k cmd+t", "command": "workbench.action.selectTheme" },
    { "key": "cmd+shift+l", "command": "extension.unknownThing" }
]"#,
        )?;
        write(
            &home,
            "Library/Application Support/Cursor/User/settings.json",
            "{ \"editor.fontSize\": 13 }",
        )?;
        let config = dir.path().join("config");
        write(
            &config,
            "settings.json",
            r#"{
    // Glint user settings
    "editor.fontSize": 13,
    "editor.cursorStyle": "block",
    "editor.rulers": [80, 100],
    "glint.layout.left": ["files", "git"],
}"#,
        )?;
        write(
            &root,
            ".glint/settings.json",
            "{\n    \"editor.tabSize\": 2\n}\n",
        )?;
        Ok(Self {
            _dir: dir,
            root,
            home,
            config,
        })
    }

    pub fn project(&self) -> Project {
        Project::open_with_git(&self.root, ProjectOptions::default(), git_options())
            .expect("demo project opens")
    }
}

fn render(f: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> RenderFn {
    Box::new(f)
}

fn theme(cx: &App) -> &glint_theme::Theme {
    glint_theme::theme(cx)
}

/// The canvas with the 8px window inset.
fn canvas(cx: &App, content: impl IntoElement) -> AnyElement {
    let t = theme(cx);
    div()
        .size_full()
        .p(t.space.panel_gap)
        .flex()
        .gap(t.space.panel_gap)
        .bg(t.surface.canvas)
        .font_family(t.font.ui_family.clone())
        .child(content)
        .into_any_element()
}

fn left_island(active: &'static str, focused: bool) -> Island {
    Island::new("left")
        .size_full()
        .focused(focused)
        .tab(IslandTab::new("files", "Files").selected(active == "files"))
        .tab(IslandTab::new("search", "Search").selected(active == "search"))
        .tab(
            IslandTab::new("git", "Git")
                .badge("4", Tone::Accent)
                .selected(active == "git"),
        )
        .show_add(true)
}

fn focus<V: gpui_kit::Focusable>(entity: &Entity<V>, window: &mut Window, cx: &mut App) {
    let handle = entity.read(cx).focus_handle(cx);
    window.focus(&handle, cx);
}

fn right_island(focused: bool) -> Island {
    Island::new("right")
        .size_full()
        .focused(focused)
        .tab(IslandTab::new("structure", "Structure").selected(true))
        .show_add(true)
}

fn bottom_island(focused: bool) -> Island {
    Island::new("bottom")
        .size_full()
        .focused(focused)
        .tab(IslandTab::new("terminal", "Terminal").lucide(glint_ui::IconName::Terminal))
        .tab(
            IslandTab::new("problems", "Problems")
                .badge("5", Tone::Warning)
                .selected(true),
        )
        .show_add(true)
}

pub fn outline() -> Vec<glint_syntax::Symbol> {
    let rope = glint_syntax::Rope::from_str(ELEMENT_RS_NEW);
    glint_syntax::SyntaxTree::parse(glint_syntax::LanguageId::Rust, &rope)
        .map(|tree| tree.outline(&rope))
        .unwrap_or_default()
}

fn caret_in(name: &str) -> Option<std::ops::Range<usize>> {
    let at = ELEMENT_RS_NEW.find(name)? + name.len() + 40;
    Some(at..at)
}

fn diagnostics(root: &Path) -> Vec<Diagnostic> {
    let d = |path: &str,
             line: u32,
             col: u32,
             severity,
             message: &str,
             source: &str,
             code: Option<&str>| Diagnostic {
        path: root.join(path),
        range: TextPosition::new(line, col)..TextPosition::new(line, col + 4),
        severity,
        message: message.to_string(),
        source: Some(source.to_string()),
        code: code.map(str::to_string),
    };
    vec![
        d(
            "crates/glint-editor/src/element.rs",
            27,
            46,
            Severity::Error,
            "cannot find function `ease_out_cubic` in this scope",
            "rustc",
            Some("E0425"),
        ),
        d(
            "crates/glint-editor/src/element.rs",
            8,
            4,
            Severity::Warning,
            "field `animation` is never read",
            "rustc",
            Some("dead_code"),
        ),
        d(
            "crates/glint-editor/src/editor.rs",
            5,
            4,
            Severity::Warning,
            "field `scroll_top` is never read",
            "rustc",
            Some("dead_code"),
        ),
        d(
            "crates/glint-editor/src/editor.rs",
            11,
            4,
            Severity::Warning,
            "you should consider adding a `Default` implementation for `Editor`",
            "clippy",
            Some("new_without_default"),
        ),
        d(
            "crates/glint-editor/src/caret.rs",
            13,
            72,
            Severity::Info,
            "consider using `Duration::as_secs_f32` once",
            "clippy",
            None,
        ),
        d(
            "crates/glint-theme/src/lib.rs",
            2,
            0,
            Severity::Warning,
            "missing documentation for a constant",
            "rustc",
            Some("missing_docs"),
        ),
    ]
}

fn editor_island(title: &'static str, focused: bool) -> Island {
    Island::new("editor")
        .size_full()
        .focused(focused)
        .tab(
            IslandTab::new("diff", title)
                .lucide(glint_ui::IconName::GitCompare)
                .selected(true)
                .closable(true),
        )
        .tab(IslandTab::new("editor", "editor.rs").icon(glint_ui::FileIcon::for_path("editor.rs")))
        .show_add(true)
}

/// A window-like canvas: 38px title-bar band, then one island filling the rest.
fn window_canvas(cx: &App, content: impl IntoElement) -> AnyElement {
    let t = theme(cx);
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(t.surface.canvas)
        .font_family(t.font.ui_family.clone())
        .child(div().h(t.metrics.titlebar_height).flex_none())
        .child(
            div()
                .flex_1()
                .min_h_0()
                .px(t.space.panel_gap)
                .pb(t.space.panel_gap)
                .child(content),
        )
        .into_any_element()
}

fn recent() -> Vec<RecentWorkspace> {
    let now = SystemTime::now();
    let ago = |secs: u64| now - Duration::from_secs(secs);
    vec![
        RecentWorkspace {
            name: "ide".into(),
            path: "/Users/me/Projects/ide".into(),
            branch: Some("main".into()),
            last_opened: ago(20),
        },
        RecentWorkspace {
            name: "map-viewer".into(),
            path: "/Users/me/Projects/map-viewer".into(),
            branch: Some("main".into()),
            last_opened: ago(26 * 3600),
        },
        RecentWorkspace {
            name: "photo-studio".into(),
            path: "/Users/me/Projects/photo-studio".into(),
            branch: Some("dev".into()),
            last_opened: ago(2 * 86400 + 100),
        },
        RecentWorkspace {
            name: "mail-gateway".into(),
            path: "/Users/me/Projects/mail-gateway".into(),
            branch: None,
            last_opened: ago(3 * 86400 + 100),
        },
    ]
}

pub fn all(fixture: &Rc<Fixture>) -> Vec<Scene> {
    let mut scenes = commits(fixture);
    scenes.extend(more(fixture));
    scenes.extend(base(fixture));
    scenes.extend(interaction(fixture));
    scenes.extend(stress(fixture));
    scenes.extend(actions());
    scenes
}

/// A repository whose HEAD edits, adds, renames and deletes files, with a body.
fn commit_repo(dir: &Path) -> Result<(), Box<dyn Error>> {
    std::fs::remove_dir_all(dir).ok();
    std::fs::create_dir_all(dir)?;
    git_at(dir, &["init", "-q"], None)?;
    write(dir, "crates/glint-editor/src/element.rs", ELEMENT_RS_OLD)?;
    write(
        dir,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
    )?;
    write(
        dir,
        "docs/caret-notes.md",
        "# Caret\n\nBlink: hard on/off.\n",
    )?;
    write(
        dir,
        "crates/glint-editor/src/blink.rs",
        "pub const BLINK_MS: u64 = 530;\n",
    )?;
    git_at(dir, &["add", "-A"], Some(Duration::from_secs(26 * 3600)))?;
    git_at(
        dir,
        &["commit", "-q", "-m", "editor: first caret"],
        Some(Duration::from_secs(26 * 3600)),
    )?;
    write(dir, "crates/glint-editor/src/element.rs", ELEMENT_RS_NEW)?;
    write(dir, "crates/glint-editor/src/caret.rs", CARET_RS)?;
    write(
        dir,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[profile.dev]\nopt-level = 1\n",
    )?;
    git_at(dir, &["mv", "docs/caret-notes.md", "docs/caret.md"], None)?;
    std::fs::remove_file(dir.join("crates/glint-editor/src/blink.rs"))?;
    git_at(dir, &["add", "-A"], Some(Duration::from_secs(3 * 3600)))?;
    git_at(
        dir,
        &[
            "commit",
            "-q",
            "-m",
            "Editor: smooth caret and focus-aware selection\n\nThe caret fades instead of blinking hard and pauses while typing; the\nselection dims when the editor loses focus.\n\nCloses #42",
        ],
        Some(Duration::from_secs(3 * 3600)),
    )?;
    Ok(())
}

fn commits(fixture: &Rc<Fixture>) -> Vec<Scene> {
    let dir = fixture
        .root
        .parent()
        .expect("fixture dir")
        .join("commit-demo");
    let scene = |name: &'static str, side_by_side: bool| {
        let dir = dir.clone();
        Scene {
            name,
            width: 1300.,
            height: 760.,
            hover: None,
            build: Box::new(move |window, cx| {
                commit_repo(&dir).expect("commit demo repository");
                let repo = glint_project::git::Repository::discover_with(&dir, git_options())
                    .expect("discover")
                    .expect("a repository");
                let view =
                    cx.new(|cx| CommitView::new(std::sync::Arc::new(repo), "HEAD", window, cx));
                let diff = view.read(cx).diff().clone();
                diff.update(cx, |d, cx| d.set_side_by_side(side_by_side, cx));
                focus(&view, window, cx);
                render(move |_, cx| {
                    let island = Island::new("editor")
                        .size_full()
                        .focused(true)
                        .tab(
                            IslandTab::new("commit", "Commit 4f2c1e9")
                                .lucide(glint_ui::IconName::GitCommitHorizontal)
                                .selected(true)
                                .closable(true),
                        )
                        .tab(
                            IslandTab::new("editor", "element.rs")
                                .icon(glint_ui::FileIcon::for_path("element.rs")),
                        )
                        .show_add(true);
                    canvas(cx, island.child(view.clone()))
                })
            }),
        }
    };
    vec![
        scene("commit-details", false),
        scene("commit-details-split", true),
    ]
}

fn more(fixture: &Rc<Fixture>) -> Vec<Scene> {
    let f1 = fixture.clone();
    let f2 = fixture.clone();
    let f3 = fixture.clone();
    let f4 = fixture.clone();
    vec![
        Scene {
            name: "diff-inline",
            width: 1000.,
            height: 700.,
            hover: None,
            build: Box::new(move |window, cx| {
                let diff = cx.new(|cx| {
                    let mut view = DiffView::new(window, cx);
                    view.set_texts(
                        ELEMENT_RS_OLD,
                        ELEMENT_RS_NEW,
                        Some(Path::new("crates/glint-editor/src/element.rs")),
                        cx,
                    );
                    view.set_labels("Index", "Working Tree", cx);
                    view.set_hunk_actions(HunkActions::StageRevert, cx);
                    view
                });
                focus(&diff, window, cx);
                render(move |_, cx| {
                    canvas(cx, editor_island("element.rs", true).child(diff.clone()))
                })
            }),
        },
        Scene {
            name: "diff-split",
            width: 1300.,
            height: 700.,
            hover: None,
            build: Box::new(move |window, cx| {
                let diff = cx.new(|cx| {
                    let mut view = DiffView::new(window, cx);
                    view.set_texts(
                        ELEMENT_RS_OLD,
                        ELEMENT_RS_NEW,
                        Some(Path::new("crates/glint-editor/src/element.rs")),
                        cx,
                    );
                    view.set_labels("HEAD", "Index", cx);
                    view.set_hunk_actions(HunkActions::Unstage, cx);
                    view.set_side_by_side(true, cx);
                    view
                });
                render(move |_, cx| {
                    canvas(cx, editor_island("element.rs", false).child(diff.clone()))
                })
            }),
        },
        Scene {
            name: "welcome",
            width: 1440.,
            height: 900.,
            hover: None,
            build: Box::new(move |window, cx| {
                let welcome = cx.new(|cx| {
                    let mut view = WelcomeView::new(window, cx);
                    view.set_home(Some("/Users/me".into()), cx);
                    view.set_recent(recent(), cx);
                    view
                });
                render(move |_, cx| {
                    window_canvas(
                        cx,
                        Island::new("welcome")
                            .size_full()
                            .header(false)
                            .child(welcome.clone()),
                    )
                })
            }),
        },
        Scene {
            name: "onboarding-theme",
            width: 1440.,
            height: 900.,
            hover: None,
            build: Box::new(move |window, cx| {
                let config = f1.config.clone();
                let home = f1.home.clone();
                let view = cx.new(|cx| {
                    let mut view = OnboardingView::new(config, window, cx);
                    view.detect(Some(&home), cx);
                    view
                });
                render(move |_, cx| {
                    window_canvas(
                        cx,
                        Island::new("onboarding")
                            .size_full()
                            .header(false)
                            .child(view.clone()),
                    )
                })
            }),
        },
        Scene {
            name: "onboarding-import",
            width: 1440.,
            height: 900.,
            hover: None,
            build: Box::new(move |window, cx| {
                let config = f2.config.clone();
                let home = f2.home.clone();
                let view = cx.new(|cx| {
                    let mut view = OnboardingView::new(config, window, cx);
                    view.detect(Some(&home), cx);
                    view.set_step(Step::Import, cx);
                    view
                });
                render(move |_, cx| {
                    window_canvas(
                        cx,
                        Island::new("onboarding")
                            .size_full()
                            .header(false)
                            .child(view.clone()),
                    )
                })
            }),
        },
        Scene {
            name: "settings",
            width: 1200.,
            height: 820.,
            hover: None,
            build: Box::new(move |window, cx| {
                let paths = SettingsPaths {
                    user: f3.config.join("settings.json"),
                    workspace: Some(f3.root.join(".glint/settings.json")),
                };
                let view = cx.new(|cx| SettingsView::new(paths, window, cx));
                render(move |_, cx| {
                    canvas(
                        cx,
                        Island::new("settings")
                            .size_full()
                            .focused(false)
                            .tab(
                                IslandTab::new("settings", "Settings")
                                    .lucide(glint_ui::IconName::Settings)
                                    .selected(true)
                                    .closable(true),
                            )
                            .show_add(true)
                            .child(view.clone()),
                    )
                })
            }),
        },
        Scene {
            name: "settings-search",
            width: 1200.,
            height: 820.,
            hover: None,
            build: Box::new(move |window, cx| {
                let paths = SettingsPaths {
                    user: f4.config.join("settings.json"),
                    workspace: Some(f4.root.join(".glint/settings.json")),
                };
                let view = cx.new(|cx| {
                    let mut view = SettingsView::new(paths, window, cx);
                    view.set_search("cursor", window, cx);
                    view
                });
                render(move |_, cx| {
                    canvas(
                        cx,
                        Island::new("settings")
                            .size_full()
                            .focused(true)
                            .tab(
                                IslandTab::new("settings", "Settings")
                                    .lucide(glint_ui::IconName::Settings)
                                    .selected(true)
                                    .closable(true),
                            )
                            .show_add(true)
                            .child(view.clone()),
                    )
                })
            }),
        },
    ]
}

fn interaction(fixture: &Rc<Fixture>) -> Vec<Scene> {
    let f_stash = fixture.clone();
    let f1 = fixture.clone();
    let f2 = fixture.clone();
    let f_new = fixture.clone();
    vec![
        // What git ignores (`.env`, `node_modules`), listed dimmed as VS Code lists it
        // (`explorer.excludeGitIgnore` off, the default). A project of its own, so the
        // shared fixture's git status stays as the other scenes expect it.
        Scene {
            name: "files-git-ignored",
            width: 340.,
            height: 420.,
            hover: None,
            build: Box::new(move |window, cx| {
                let dir = TempDir::new("gallery-ignored").expect("temp dir");
                let root = dir.path().join("glint");
                std::fs::create_dir_all(&root).expect("root");
                demo_repo(&root).expect("demo repo");
                write(&root, ".gitignore", "/target\n*.log\n.env\nnode_modules/\n")
                    .expect("gitignore");
                write(&root, ".env", "TOKEN=standin\n").expect("ignored file");
                write(
                    &root,
                    "node_modules/left-pad/index.js",
                    "module.exports = 1;\n",
                )
                .expect("ignored folder");
                let options = ProjectOptions {
                    tree_show_ignored: true,
                    ..ProjectOptions::default()
                };
                let project =
                    Project::open_with_git(&root, options, git_options()).expect("project");
                let files = cx.new(|cx| {
                    let mut tool = FilesTool::new(window, cx);
                    tool.set_project(Some(project), cx);
                    tool
                });
                render(move |_, cx| {
                    // The folder lives as long as the scene draws.
                    let _keep = &dir;
                    canvas(cx, left_island("files", true).child(files.clone()))
                })
            }),
        },
        // A new folder in glint-editor: its input sits after the open src folder,
        // before the folder's files.
        Scene {
            name: "files-new-folder",
            width: 340.,
            height: 420.,
            hover: None,
            build: Box::new(move |window, cx| {
                let project = f_new.project();
                let files = cx.new(|cx| {
                    let mut tool = FilesTool::new(window, cx);
                    tool.set_project(Some(project), cx);
                    tool.reveal(Path::new("crates/glint-editor/src/editor.rs"), cx);
                    tool.reveal(Path::new("crates/glint-editor"), cx);
                    tool.start_new_folder(window, cx);
                    tool
                });
                render(move |_, cx| canvas(cx, left_island("files", true).child(files.clone())))
            }),
        },
        Scene {
            name: "files-rename",
            width: 340.,
            height: 420.,
            hover: None,
            build: Box::new(move |window, cx| {
                let project = f1.project();
                let files = cx.new(|cx| {
                    let mut tool = FilesTool::new(window, cx);
                    tool.set_project(Some(project), cx);
                    tool.reveal(Path::new("crates/glint-editor/src/editor.rs"), cx);
                    tool.start_rename(window, cx);
                    tool
                });
                render(move |_, cx| canvas(cx, left_island("files", true).child(files.clone())))
            }),
        },
        Scene {
            name: "git-hover-stash",
            width: 340.,
            height: 560.,
            // Over the stash row (Stashes expanded): its buttons cover the age.
            hover: Some((170., 487.)),
            build: Box::new(move |window, cx| {
                let project = f_stash.project();
                let git = cx.new(|cx| {
                    let mut tool = GitTool::new(window, cx);
                    tool.set_repository(project.repository().cloned(), cx);
                    tool.toggle_section(glint_git_ui::git::Section::Stashes, cx);
                    tool
                });
                render(move |_, cx| canvas(cx, left_island("git", true).child(git.clone())))
            }),
        },
        Scene {
            name: "git-hover",
            width: 340.,
            height: 560.,
            // Over the "editor.rs" row of the Unstaged section.
            hover: Some((170., 386.)),
            build: Box::new(move |window, cx| {
                let project = f2.project();
                let git = cx.new(|cx| {
                    let mut tool = GitTool::new(window, cx);
                    tool.set_repository(project.repository().cloned(), cx);
                    tool
                });
                render(move |_, cx| canvas(cx, left_island("git", true).child(git.clone())))
            }),
        },
    ]
}

fn base(fixture: &Rc<Fixture>) -> Vec<Scene> {
    let f_multi = fixture.clone();
    let f1 = fixture.clone();
    let f2 = fixture.clone();
    let f3 = fixture.clone();
    let f4 = fixture.clone();
    let f5 = fixture.clone();
    let f6 = fixture.clone();
    vec![
        Scene {
            name: "search",
            width: 360.,
            height: 640.,
            hover: None,
            build: Box::new(move |window, cx| {
                let root = f4.root.clone();
                let search = cx.new(|cx| {
                    let mut tool = SearchTool::new(window, cx);
                    tool.set_root(Some(root), ProjectOptions::default(), cx);
                    tool.set_query("caret", window, cx);
                    tool
                });
                focus(&search, window, cx);
                render(move |_, cx| canvas(cx, left_island("search", true).child(search.clone())))
            }),
        },
        Scene {
            name: "search-replace",
            width: 360.,
            height: 640.,
            hover: None,
            build: Box::new(move |window, cx| {
                let root = f5.root.clone();
                let search = cx.new(|cx| {
                    let mut tool = SearchTool::new(window, cx);
                    tool.set_root(Some(root), ProjectOptions::default(), cx);
                    tool.set_query("style", window, cx);
                    tool.set_replacement("theme", window, cx);
                    tool
                });
                render(move |_, cx| canvas(cx, left_island("search", false).child(search.clone())))
            }),
        },
        Scene {
            name: "search-empty",
            width: 360.,
            height: 480.,
            hover: None,
            build: Box::new(move |window, cx| {
                let root = f6.root.clone();
                let search = cx.new(|cx| {
                    let mut tool = SearchTool::new(window, cx);
                    tool.set_root(Some(root), ProjectOptions::default(), cx);
                    tool
                });
                render(move |_, cx| canvas(cx, left_island("search", false).child(search.clone())))
            }),
        },
        Scene {
            name: "structure",
            width: 340.,
            height: 520.,
            hover: None,
            build: Box::new(move |window, cx| {
                let structure = cx.new(|cx| {
                    let mut tool = StructureTool::new(window, cx);
                    tool.set_outline(outline(), caret_in("fn paint_carets"), cx);
                    tool
                });
                render(move |_, cx| canvas(cx, right_island(false).child(structure.clone())))
            }),
        },
        Scene {
            name: "structure-filter",
            width: 340.,
            height: 360.,
            hover: None,
            build: Box::new(move |window, cx| {
                let structure = cx.new(|cx| {
                    let mut tool = StructureTool::new(window, cx);
                    tool.set_outline(outline(), None, cx);
                    tool.set_filter("rows", window, cx);
                    tool
                });
                render(move |_, cx| canvas(cx, right_island(true).child(structure.clone())))
            }),
        },
        Scene {
            name: "problems",
            width: 1000.,
            height: 300.,
            hover: None,
            build: Box::new(move |window, cx| {
                let root = f1.root.clone();
                let problems = cx.new(|cx| {
                    let mut tool = ProblemsTool::new(window, cx);
                    tool.set_root(Some(root.clone()), cx);
                    tool.set_diagnostics(diagnostics(&root), cx);
                    tool
                });
                render(move |_, cx| canvas(cx, bottom_island(false).child(problems.clone())))
            }),
        },
        Scene {
            name: "problems-empty",
            width: 700.,
            height: 260.,
            hover: None,
            build: Box::new(move |window, cx| {
                let problems = cx.new(|cx| ProblemsTool::new(window, cx));
                render(move |_, cx| canvas(cx, bottom_island(false).child(problems.clone())))
            }),
        },
        Scene {
            name: "files",
            width: 340.,
            height: 640.,
            hover: None,
            build: Box::new(move |window, cx| {
                let project = f2.project();
                let files = cx.new(|cx| {
                    let mut tool = FilesTool::new(window, cx);
                    tool.set_project(Some(project), cx);
                    tool.reveal(Path::new("crates/glint-editor/src/element.rs"), cx);
                    tool
                });
                focus(&files, window, cx);
                render(move |_, cx| canvas(cx, left_island("files", true).child(files.clone())))
            }),
        },
        Scene {
            name: "files-multi-select",
            width: 340.,
            height: 640.,
            hover: None,
            build: Box::new(move |window, cx| {
                let project = f_multi.project();
                let files = cx.new(|cx| {
                    let mut tool = FilesTool::new(window, cx);
                    tool.set_project(Some(project), cx);
                    tool.reveal(Path::new("crates/glint-editor/src/element.rs"), cx);
                    tool.toggle_in_selection(Path::new("crates/glint-editor/src/editor.rs"), cx);
                    tool.toggle_in_selection(Path::new("crates/glint-editor/src/layout.rs"), cx);
                    tool.toggle_in_selection(Path::new("README.md"), cx);
                    tool
                });
                focus(&files, window, cx);
                render(move |_, cx| canvas(cx, left_island("files", true).child(files.clone())))
            }),
        },
        Scene {
            name: "files-confirm",
            width: 340.,
            height: 480.,
            hover: None,
            build: Box::new(move |window, cx| {
                let project = f3.project();
                let files = cx.new(|cx| {
                    let mut tool = FilesTool::new(window, cx);
                    tool.set_project(Some(project), cx);
                    tool.reveal(Path::new("README.md"), cx);
                    tool.delete_selected(false, cx);
                    tool
                });
                focus(&files, window, cx);
                render(move |_, cx| canvas(cx, left_island("files", true).child(files.clone())))
            }),
        },
        Scene {
            name: "files-empty",
            width: 340.,
            height: 480.,
            hover: None,
            build: Box::new(move |window, cx| {
                let files = cx.new(|cx| FilesTool::new(window, cx));
                render(move |_, cx| canvas(cx, left_island("files", false).child(files.clone())))
            }),
        },
        Scene {
            name: "git",
            width: 340.,
            height: 760.,
            hover: None,
            build: Box::new({
                let f = fixture.clone();
                move |window, cx| {
                    let project = f.project();
                    let git = cx.new(|cx| {
                        let mut tool = GitTool::new(window, cx);
                        tool.set_repository(project.repository().cloned(), cx);
                        tool.set_message(
                            "editor: smooth caret\n\nThe caret glides 70 ms with ease-out.",
                            window,
                            cx,
                        );
                        tool
                    });
                    render(move |_, cx| canvas(cx, left_island("git", false).child(git.clone())))
                }
            }),
        },
        Scene {
            name: "git-norepo",
            width: 340.,
            height: 420.,
            hover: None,
            build: Box::new(move |window, cx| {
                let git = cx.new(|cx| GitTool::new(window, cx));
                render(move |_, cx| canvas(cx, left_island("git", false).child(git.clone())))
            }),
        },
    ]
}

/// Small sizes, long names and unusual text: the layouts must not clip or spill.
fn stress(fixture: &Rc<Fixture>) -> Vec<Scene> {
    let f1 = fixture.clone();
    let f2 = fixture.clone();
    let f3 = fixture.clone();
    let f4 = fixture.clone();
    let f5 = fixture.clone();
    let f6 = fixture.clone();
    vec![
        Scene {
            name: "tiny-git",
            width: 240.,
            height: 520.,
            hover: None,
            build: Box::new(move |window, cx| {
                let project = f1.project();
                let git = cx.new(|cx| {
                    let mut tool = GitTool::new(window, cx);
                    tool.set_repository(project.repository().cloned(), cx);
                    tool
                });
                render(move |_, cx| canvas(cx, left_island("git", true).child(git.clone())))
            }),
        },
        Scene {
            name: "tiny-files",
            width: 220.,
            height: 360.,
            hover: None,
            build: Box::new(move |window, cx| {
                let project = f2.project();
                let files = cx.new(|cx| {
                    let mut tool = FilesTool::new(window, cx);
                    tool.set_project(Some(project), cx);
                    tool.reveal(Path::new("crates/glint-editor/src/element.rs"), cx);
                    tool.delete_selected(false, cx);
                    tool
                });
                focus(&files, window, cx);
                render(move |_, cx| canvas(cx, left_island("files", true).child(files.clone())))
            }),
        },
        Scene {
            name: "tiny-search",
            width: 240.,
            height: 420.,
            hover: None,
            build: Box::new(move |window, cx| {
                let root = f3.root.clone();
                let search = cx.new(|cx| {
                    let mut tool = SearchTool::new(window, cx);
                    tool.set_root(Some(root), ProjectOptions::default(), cx);
                    tool.set_query("caret", window, cx);
                    tool.set_replacement("cursor", window, cx);
                    tool
                });
                render(move |_, cx| canvas(cx, left_island("search", false).child(search.clone())))
            }),
        },
        Scene {
            name: "tiny-problems",
            width: 520.,
            height: 240.,
            hover: None,
            build: Box::new(move |window, cx| {
                let root = f4.root.clone();
                let problems = cx.new(|cx| {
                    let mut tool = ProblemsTool::new(window, cx);
                    tool.set_root(Some(root.clone()), cx);
                    tool.set_diagnostics(diagnostics(&root), cx);
                    tool
                });
                render(move |_, cx| canvas(cx, bottom_island(false).child(problems.clone())))
            }),
        },
        Scene {
            name: "tiny-diff",
            width: 560.,
            height: 420.,
            hover: None,
            build: Box::new(move |window, cx| {
                let diff = cx.new(|cx| {
                    let mut view = DiffView::new(window, cx);
                    view.set_texts(
                        "fn main() {\r\n\tlet s = \"héllo 世界\";\r\n\tprintln!(\"{s}\");\r\n}\r\n",
                        "fn main() {\r\n\tlet s = \"héllo 世界 🌍\";\r\n\tprintln!(\"{s} {}\", s.len());\r\n}\r\n",
                        Some(Path::new("src/main.rs")),
                        cx,
                    );
                    view.set_hunk_actions(HunkActions::StageRevert, cx);
                    view
                });
                render(move |_, cx| canvas(cx, editor_island("main.rs", true).child(diff.clone())))
            }),
        },
        Scene {
            name: "tiny-welcome",
            width: 760.,
            height: 560.,
            hover: None,
            build: Box::new(move |window, cx| {
                let welcome = cx.new(|cx| {
                    let mut view = WelcomeView::new(window, cx);
                    view.set_home(Some("/Users/me".into()), cx);
                    view.set_recent(recent(), cx);
                    view
                });
                render(move |_, cx| {
                    window_canvas(
                        cx,
                        Island::new("welcome")
                            .size_full()
                            .header(false)
                            .child(welcome.clone()),
                    )
                })
            }),
        },
        Scene {
            name: "tiny-onboarding",
            width: 960.,
            height: 600.,
            hover: None,
            build: Box::new(move |window, cx| {
                let config = f5.config.clone();
                let home = f5.home.clone();
                let view = cx.new(|cx| {
                    let mut view = OnboardingView::new(config, window, cx);
                    view.detect(Some(&home), cx);
                    view.set_step(Step::Import, cx);
                    view
                });
                render(move |_, cx| {
                    window_canvas(
                        cx,
                        Island::new("onboarding")
                            .size_full()
                            .header(false)
                            .child(view.clone()),
                    )
                })
            }),
        },
        Scene {
            name: "tiny-settings",
            width: 640.,
            height: 520.,
            hover: None,
            build: Box::new(move |window, cx| {
                let paths = SettingsPaths {
                    user: f6.config.join("settings.json"),
                    workspace: Some(f6.root.join(".glint/settings.json")),
                };
                let view = cx.new(|cx| {
                    let mut view = SettingsView::new(paths, window, cx);
                    view.set_search("rulers", window, cx);
                    view
                });
                render(move |_, cx| {
                    canvas(
                        cx,
                        Island::new("settings")
                            .size_full()
                            .tab(IslandTab::new("settings", "Settings").selected(true))
                            .child(view.clone()),
                    )
                })
            }),
        },
    ]
}

// ----- GitHub Actions -----

/// A left island with GitHub Actions in front, as the app opens it beside Files and Git.
fn actions_island() -> Island {
    Island::new("left")
        .size_full()
        .focused(true)
        .tab(IslandTab::new("files", "Files"))
        .tab(IslandTab::new("git", "Git"))
        .tab(IslandTab::new("actions", "GitHub Actions").selected(true))
        .show_add(true)
}

fn github_value(json: &str, key: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(json)
        .map(|value| value[key].clone())
        .unwrap_or_default()
}

/// The list under `key` of a recorded answer (`workflow_runs`, `workflows`, `jobs`).
macro_rules! github_list {
    ($json:expr, $key:expr) => {
        serde_json::from_value(github_value($json, $key)).unwrap_or_default()
    };
}

/// GitHub's recorded answers for `glinthq/glint`, signed in, on `main`.
fn actions_model() -> glint_tools::actions::ActionsModel {
    use glint_github::fake::answers;
    use glint_tools::actions::{Access, ActionsModel, Head, Loaded};
    let mut model = ActionsModel {
        access: Access::SignedIn,
        repo: Some(glint_github::Repo {
            owner: answers::OWNER.into(),
            name: answers::REPO.into(),
        }),
        head: Some(Head::Branch(answers::BRANCH.into())),
        branch_runs: Some(github_list!(answers::BRANCH_RUNS, "workflow_runs")),
        workflows: Some(github_list!(answers::WORKFLOWS, "workflows")),
        ..ActionsModel::default()
    };
    model.jobs.insert(
        answers::RUN,
        Loaded::Ready(github_list!(answers::JOBS, "jobs")),
    );
    model
}

fn actions_scene(
    name: &'static str,
    model: impl Fn() -> glint_tools::actions::ActionsModel + 'static,
    open: &'static [&'static str],
    selected: Option<&'static str>,
) -> Scene {
    use glint_tools::actions::ActionsTool;
    Scene {
        name,
        width: 340.,
        height: 640.,
        hover: None,
        build: Box::new(move |window, cx| {
            let tool = cx.new(|cx| {
                let mut tool = ActionsTool::new(cx);
                tool.set_model(model(), cx);
                for label in open {
                    tool.select_row(label, cx);
                    tool.expand_selected(cx);
                }
                if let Some(label) = selected {
                    tool.select_row(label, cx);
                }
                tool
            });
            // The jobs asked for while opening are the recorded ones.
            tool.update(cx, |tool, cx| tool.set_model(model(), cx));
            focus(&tool, window, cx);
            render(move |_, cx| canvas(cx, actions_island().child(tool.clone())))
        }),
    }
}

fn actions() -> Vec<Scene> {
    use glint_tools::actions::{Access, ActionsModel, Problem};
    vec![
        actions_scene(
            "actions-signed-out",
            || ActionsModel {
                access: Access::SignedOut,
                ..actions_model()
            },
            &[],
            None,
        ),
        actions_scene("actions-runs", actions_model, &[], Some("#412")),
        actions_scene(
            "actions-open-run",
            actions_model,
            &["#412", "test (macos-latest)"],
            Some("Run cargo test --workspace"),
        ),
        actions_scene(
            "actions-no-runs",
            || ActionsModel {
                branch_runs: Some(Vec::new()),
                head: Some(glint_tools::actions::Head::Branch("spec/012".into())),
                ..actions_model()
            },
            &[],
            None,
        ),
        actions_scene(
            "actions-error",
            || ActionsModel {
                problem: Some(Problem {
                    title: "This sign-in cannot see glinthq/glint".into(),
                    help: Some(
                        "A fine-grained token needs read access to Actions for this repository."
                            .into(),
                    ),
                }),
                ..actions_model()
            },
            &[],
            None,
        ),
        actions_scene(
            "actions-loading",
            || ActionsModel {
                loading: true,
                branch_runs: None,
                workflows: None,
                ..actions_model()
            },
            &[],
            None,
        ),
        actions_scene(
            "actions-no-remote",
            || ActionsModel {
                access: Access::NoRemote,
                repo: None,
                ..ActionsModel::default()
            },
            &[],
            None,
        ),
    ]
    .into_iter()
    .chain(actions_writes())
    .collect()
}

// ----- GitHub Actions: runs started, re-run and cancelled -----

/// The recorded runs, created minutes ago, #411 still running, re-run #410 on its second
/// attempt; CI can be started by hand.
fn actions_write_model() -> glint_tools::actions::ActionsModel {
    use glint_github::fake::answers;
    let mut model = actions_model();
    let mut runs: Vec<glint_github::Run> =
        github_list!(&answers::recent(answers::BRANCH_RUNS, 3), "workflow_runs");
    if let Some(run) = runs.get_mut(2) {
        run.status = "in_progress".into();
        run.conclusion = None;
    }
    if let Some(run) = runs.get_mut(3) {
        run.run_attempt = 2;
    }
    model.branch_runs = Some(runs);
    model.dispatchable = [answers::CI].into_iter().collect();
    model.confirm_cancel = true;
    model
}

/// A scene of the tool after `act` (asking before a cancel).
fn actions_act_scene(
    name: &'static str,
    model: impl Fn() -> glint_tools::actions::ActionsModel + 'static,
    selected: &'static str,
    act: fn(
        &mut glint_tools::actions::ActionsTool,
        &mut gpui_kit::Context<glint_tools::actions::ActionsTool>,
    ),
    width: f32,
    height: f32,
) -> Scene {
    use glint_tools::actions::ActionsTool;
    Scene {
        name,
        width,
        height,
        hover: None,
        build: Box::new(move |window, cx| {
            let tool = cx.new(|cx| {
                let mut tool = ActionsTool::new(cx);
                tool.set_model(model(), cx);
                tool.select_row(selected, cx);
                act(&mut tool, cx);
                tool
            });
            focus(&tool, window, cx);
            render(move |_, cx| canvas(cx, actions_island().child(tool.clone())))
        }),
    }
}

fn actions_writes() -> Vec<Scene> {
    use glint_github::Remedy;
    use glint_tools::actions::{ActionsModel, ReadOnlyLine};
    vec![
        // The question before a cancel, over a window-sized scrim.
        actions_act_scene(
            "actions-cancel-question",
            actions_write_model,
            "#411",
            |tool, cx| tool.cancel_selected(cx),
            900.,
            560.,
        ),
        // A cancel GitHub accepted, and a re-run's second attempt.
        actions_scene(
            "actions-cancelling",
            || {
                let mut model = actions_write_model();
                model.cancelling.insert(9003);
                model.loading = true;
                model
            },
            &[],
            Some("#411"),
        ),
        // ▶ on a workflow that can be started by hand (selected), none on the others.
        actions_scene("actions-run-workflow", actions_write_model, &[], Some("CI")),
        // A sign-in that cannot write: the line under the header, no actions.
        actions_scene(
            "actions-read-only",
            || ActionsModel {
                read_only: Some(ReadOnlyLine {
                    text: glint_github::ReadOnly::Token.sentence(
                        &glint_github::Repo {
                            owner: "glinthq".into(),
                            name: "glint".into(),
                        },
                        false,
                    ),
                    remedy: Remedy::TokenSettings,
                }),
                ..actions_write_model()
            },
            &[],
            Some("CI"),
        ),
        actions_scene(
            "actions-read-only-role",
            || ActionsModel {
                read_only: Some(ReadOnlyLine {
                    text: glint_github::ReadOnly::Role.sentence(
                        &glint_github::Repo {
                            owner: "glinthq".into(),
                            name: "glint".into(),
                        },
                        false,
                    ),
                    remedy: Remedy::None,
                }),
                ..actions_write_model()
            },
            &[],
            None,
        ),
    ]
}
