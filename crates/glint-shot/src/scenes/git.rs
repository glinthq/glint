//! The Git tool, changes, review comments and a file's history.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_base::tools::{Dock, ToolId};
use glint_tabs::items::tools::DiffItem;
use gpui_kit::{App, px};

use crate::demo::{Demo, ELEMENT_RS, element_worktree, git, write};
use crate::scene::{Scene, Step, click_at, files, focus_editor, right_click_at, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "git-file-history",
    "git-file-history-renamed",
    "git",
    "git-graph",
    "git-commit-message",
    "git-commit-message-writing",
    "git-commit-message-filled",
    "git-side-by-side",
    "review-comments",
    "review-comments-changes",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = vec![
        // History as a graph: merges, the branches of note in their colors, a
        // remote one commit behind.
        scene("git-graph", graph_steps()),
        // The card of the commit under the pointer.
        scene("git-graph-card", {
            let mut steps = graph_steps();
            steps.push(step(|_, window, cx| {
                use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput, point};
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(px(180.), px(461.)),
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    }),
                    cx,
                );
            }));
            // The card shows after a moment, then reads what the commit changed.
            steps.push(step(|_, _, _| {}));
            steps.push(step(|_, _, _| {}));
            steps
        }),
        // The branches History shows: Auto, All, or one of them.
        scene("git-graph-refs", {
            let mut steps = graph_steps();
            steps.push(step(|ws, window, cx| {
                ws.open_branch_picker(glint_pickers::branches::BranchStart::History, window, cx)
            }));
            steps
        }),
        // The Git tool with staged / unstaged changes and the diff of a file.
        scene(
            "git",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
                step(|ws, window, cx| {
                    let root = ws.root(cx).unwrap_or_default();
                    ws.open_diff(
                        &root.join("crates/glint-editor/src/element.rs"),
                        false,
                        glint_base::item::OpenMode::Permanent,
                        window,
                        cx,
                    );
                    // Inline (the side-by-side scene switches the setting).
                    for diff in ws.items_of::<DiffItem>(cx) {
                        diff.update(cx, |d, cx| d.set_side_by_side(false, cx));
                    }
                }),
            ],
        ),
        // A working-tree diff side by side: the right side is the file's editor.
        scene(
            "git-edit",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
                step(|ws, window, cx| {
                    let root = ws.root(cx).unwrap_or_default();
                    ws.open_diff(
                        &root.join("crates/glint-editor/src/element.rs"),
                        false,
                        glint_base::item::OpenMode::Permanent,
                        window,
                        cx,
                    );
                    for diff in ws.items_of::<DiffItem>(cx) {
                        diff.update(cx, |d, cx| d.set_side_by_side(true, cx));
                    }
                }),
            ],
        ),
        scene(
            "git-side-by-side",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
                step(|ws, window, cx| {
                    let root = ws.root(cx).unwrap_or_default();
                    ws.open_diff(
                        &root.join("Cargo.toml"),
                        true,
                        glint_base::item::OpenMode::Permanent,
                        window,
                        cx,
                    );
                    for diff in ws.items_of::<DiffItem>(cx) {
                        diff.update(cx, |d, cx| d.set_side_by_side(true, cx));
                    }
                }),
            ],
        ),
        // Unsaved edits, then the file changes on disk: the conflict toast.
        scene(
            "conflict",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    focus_editor(ws, window, cx);
                    if let Some(item) = ws.active_editor(cx) {
                        let editor = item.read(cx).editor().clone();
                        editor.update(cx, |e, cx| {
                            e.go_to(1, 1, cx);
                            e.handle_text_input("// local edit\n", cx);
                        });
                    }
                }),
                step(|ws, _, cx| {
                    let root = ws.root(cx).unwrap_or_default();
                    let path = root.join("crates/glint-editor/src/element.rs");
                    std::fs::write(&path, format!("// changed elsewhere\n{ELEMENT_RS}")).ok();
                    if let Some(doc) = ws.document(&path) {
                        doc.update(cx, |doc, cx| doc.check_disk(cx));
                    }
                }),
                // The demo project is shared by the scenes that follow.
                step(|ws, _, cx| {
                    let root = ws.root(cx).unwrap_or_default();
                    let path = root.join("crates/glint-editor/src/element.rs");
                    std::fs::write(&path, element_worktree()).ok();
                }),
            ],
        ),
    ];

    // Git's questions in Glint: an SSH key's passphrase, a host seen for the
    // first time.
    for (name, prompt, kind) in [
        (
            "git-prompt",
            "Enter passphrase for key '/Users/me/.ssh/id_ed25519': ",
            glint_base::askpass::Kind::Secret,
        ),
        (
            "git-prompt-host",
            "The authenticity of host 'gitlab.example.com (203.0.113.7)' can't be established.\n\
             ED25519 key fingerprint is SHA256:Ql8nKC4mdW1F5vGx0q1tq2fJk9mW3dA7yZtLhS0bQnE.\n\
             This key is not known by any other names.\n\
             Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
            glint_base::askpass::Kind::Confirm,
        ),
    ] {
        scenes.push(scene(
            name,
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
                step(move |ws, window, cx| {
                    let (request, _) = glint_base::askpass::Request::new(prompt, kind);
                    ws.ask_git(request, window, cx);
                }),
            ],
        ));
    }
    // Changes: a feature branch against main — a commit of its own, an edit
    // not committed yet and a new file — beside the chat.
    scenes.push(scene(
        "changes",
        vec![
            files(open_files),
            step(|ws, _, cx| {
                let Some(root) = ws.root(cx) else { return };
                git(&root, &["switch", "-q", "-c", "feat/reduce-motion"]).ok();
                git(&root, &["commit", "-q", "-m", "Respect Reduce Motion"]).ok();
            }),
            step(|ws, window, cx| {
                ws.new_tool(
                    ToolId::Changes,
                    Some(glint_base::tools::Dock::Right),
                    window,
                    cx,
                )
            }),
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(600))),
        ],
    ));
    // A file's menu in Changes (a right click on element.rs).
    scenes.push(scene(
        "changes-menu",
        vec![
            files(open_files),
            step(|ws, _, cx| {
                let Some(root) = ws.root(cx) else { return };
                git(&root, &["switch", "-q", "-c", "feat/reduce-motion"]).ok();
                git(&root, &["commit", "-q", "-m", "Respect Reduce Motion"]).ok();
            }),
            step(|ws, window, cx| {
                ws.new_tool(
                    ToolId::Changes,
                    Some(glint_base::tools::Dock::Right),
                    window,
                    cx,
                )
            }),
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(600))),
            right_click_at(1150., 182.),
        ],
    ));
    // Comments on changed lines: the Git tool's diff of element.rs with two cards, the box open on
    // the removed line and the "+" of another row, the bar over them; and a Changes tab whose bar
    // counts two files. Each on a fresh copy of the project: a folder's comments stay with it, and
    // the other scenes' diffs show none.
    for (name, changes) in [
        ("review-comments", false),
        ("review-comments-changes", true),
    ] {
        let mut steps = vec![files(open_files)];
        steps.extend(review_comment_steps(changes));
        scenes.push(Scene {
            fresh: true,
            // The Changes tab lists the files above the diff: a taller window shows both
            // cards whole.
            height: if changes { 1150. } else { 900. },
            ..scene(name, steps)
        });
    }
    // The Git tool's "…" menu (and its Commit group).
    scenes.push(scene(
        "git-more-menu",
        vec![
            files(open_files),
            step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
            click_at(290., 92.),
        ],
    ));
    scenes.push(scene(
        "git-more-menu-commit",
        vec![
            files(open_files),
            step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
            click_at(290., 92.),
            // The Commit group.
            click_at(120., 223.),
        ],
    ));
    // The agent writes the commit message: the sparkle in the message field, writing, and the
    // message it wrote.
    for (name, shot) in [
        ("git-commit-message", MessageShot::Ready),
        ("git-commit-message-writing", MessageShot::Writing),
        ("git-commit-message-filled", MessageShot::Filled),
    ] {
        let mut steps = vec![files(open_files)];
        steps.extend(commit_message_steps(shot));
        scenes.push(scene(name, steps));
    }
    // A file's history: History filtered to element.rs, with a rename and uncommitted changes; the
    // renaming commit's diff of the file.
    scenes.extend(file_history_scenes());
    scenes
}

/// What a commit message scene shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MessageShot {
    /// The sparkle, ready.
    Ready,
    /// The agent writing: the spinner and "Writing…".
    Writing,
    /// The message it wrote, the caret at its end.
    Filled,
}

/// The Git tool with Claude Code as a stand-in that writes messages (it answers at once, or
/// holds while the scene is taken).
fn commit_message_steps(shot: MessageShot) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    use glint_git_ui::git::write_message;
    const MESSAGE: &str =
        "Editor: draw the caret on the baseline\n\nThe caret sat a pixel low on Retina screens.";
    let git = |ws: &Workspace, cx: &App| {
        ws.items_of::<glint_tabs::items::tools::GitItem>(cx)
            .first()
            .map(|item| item.read(cx).tool().clone())
    };
    vec![
        step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
        step(move |_, _, cx| {
            let dir = glint_platform::temp::run_dir("glint-shot-commit-message");
            let steps = if shot == MessageShot::Writing {
                vec![Say::ReadAll, Say::Wait("never".into())]
            } else {
                vec![
                    Say::ReadAll,
                    Say::Say(
                        serde_json::json!({
                            "type": "result", "is_error": false, "result": MESSAGE
                        })
                        .to_string(),
                    ),
                ]
            };
            let Ok(program) = fake::write(&dir, &steps) else {
                return;
            };
            let program = program.display().to_string();
            write_message::use_settings(
                move |_, _| write_message::Settings {
                    claude_path: program.clone(),
                    codex_path: program.clone(),
                    ..Default::default()
                },
                cx,
            );
        }),
        // The CLIs are looked up off the UI thread.
        step(|_, _, _| std::thread::sleep(Duration::from_millis(400))),
        step(move |ws, window, cx| {
            let Some(tool) = git(ws, cx) else { return };
            tool.update(cx, |tool, cx| match shot {
                MessageShot::Ready => tool.focus_message(window, cx),
                MessageShot::Writing => tool.write_message(window, cx),
                // What the stand-in answers, as it lands in the field.
                MessageShot::Filled => {
                    let field = tool.message_field().clone();
                    write_message::fill_field!(field, MESSAGE, false, window, cx);
                }
            });
        }),
    ]
}

/// The Git tool on a repository of its own, with a history worth drawing (the
/// other scenes keep theirs).
fn graph_steps() -> Vec<Step> {
    vec![
        step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
        step(|ws, _, cx| {
            let Some(root) = ws.root(cx) else { return };
            let Some(dir) = root.parent() else { return };
            let repo = dir.join("graph");
            if !repo.exists() && make_graph_repo(&repo, &dir.join("graph.git")).is_err() {
                return;
            }
            let Ok(Some(repository)) = glint_project::git::Repository::discover(&repo) else {
                return;
            };
            let repository = Arc::new(repository);
            for git in ws.items_of::<glint_tabs::items::tools::GitItem>(cx) {
                let tool = git.read(cx).tool().clone();
                tool.update(cx, |tool, cx| {
                    tool.set_repository(Some(repository.clone()), cx)
                });
            }
        }),
    ]
}

/// A repository with release branches merged into `main`, feature branches
/// merged into the releases, and a feature branch checked out that is one commit
/// ahead of its upstream at `remote`.
fn make_graph_repo(root: &Path, remote: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    std::fs::create_dir_all(remote)?;
    git(remote, &["init", "-q", "--bare", "-b", "main"])?;
    git(root, &["init", "-q", "-b", "main"])?;
    // Each commit adds a file of its own (named by its message), so branches
    // merge without conflicts and a commit's card has lines to count.
    let commit = |author: &str, message: &str| {
        let name = format!("user.name={author}");
        let file: String = message
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let lines = 3 + message.len() % 40;
        let text: String = (0..lines).map(|n| format!("line {n}\n")).collect();
        write(root, &format!("src/{file}.ts"), &text)?;
        git(root, &["add", "-A"])?;
        git(root, &["-c", &name, "commit", "-q", "-m", message])
    };
    // A feature branch with one commit, merged into `release`.
    let feature = |release: &str, branch: &str, author: &str, message: &str| {
        git(root, &["switch", "-q", "-c", branch])?;
        commit(author, message)?;
        git(root, &["switch", "-q", release])?;
        let merge = format!("Merge branch '{branch}' into '{release}'");
        git(root, &["merge", "-q", "--no-ff", branch, "-m", &merge])?;
        git(root, &["branch", "-q", "-D", branch])
    };
    let release = |version: &str, features: &[(&str, &str, &str)]| {
        let branch = format!("release/{version}");
        git(root, &["switch", "-q", "-c", &branch, "main"])?;
        for (name, author, message) in features {
            feature(&branch, name, author, message)?;
        }
        commit("someone", &format!("chore(release): {version}"))?;
        git(root, &["switch", "-q", "main"])?;
        let merge = format!("Merge branch '{branch}' into 'main'");
        git(root, &["merge", "-q", "--no-ff", &branch, "-m", &merge])?;
        git(root, &["branch", "-q", "-D", &branch])?;
        git(root, &["tag", &format!("v{version}")])
    };
    commit("someone", "chore(release): 0.3.1")?;
    release(
        "0.3.2",
        &[
            (
                "feat/NT-1225/keep-the-scroll-position-on-a-reload",
                "mira",
                "fix(notes): keep the scroll position when a note reloads [NT-1225]",
            ),
            (
                "feat/NT-1211/search-notes-and-their-tags",
                "someone",
                "feat(search): search notes and notebooks by their names and tags [NT-1211]",
            ),
            (
                "fix/NT-1214/say-why-a-list-did-not-load",
                "mira",
                "fix(lists): say why a list of notes did not load [NT-1214]",
            ),
        ],
    )?;
    release(
        "0.3.3",
        &[
            (
                "feat/NT-1236/reminders-with-a-countdown",
                "someone",
                "feat(reminders): show the time left until a reminder [NT-1236]",
            ),
            (
                "feat/NT-1288/weekly-digest",
                "mira",
                "feat(digest): send the notes changed in a week as one letter [NT-1288]",
            ),
            (
                "feat/NT-1227/errors-in-dialogs",
                "someone",
                "fix(errors): show errors in the dialog that caused them [NT-1227]",
            ),
        ],
    )?;
    let url = remote.display().to_string();
    git(root, &["remote", "add", "origin", &url])?;
    git(root, &["push", "-q", "-u", "origin", "main"])?;
    git(root, &["remote", "set-head", "origin", "main"])?;
    let work = "feat/NT-1301/shared-notebooks-page";
    git(root, &["switch", "-q", "-c", work])?;
    commit("someone", "feat(shared): shared notebooks page [NT-1301]")?;
    git(root, &["push", "-q", "-u", "origin", work])?;
    commit(
        "someone",
        "feat(shared): filters for the shared notebooks [NT-1301]",
    )
}

/// A file's history: `git-file-history`, the Git tool's History filtered to `element.rs` (renamed
/// from `paint.rs`) with its uncommitted changes first; `git-file-history-renamed`, the renaming
/// commit's diff of the file beside it. The commits go into a fresh copy of the demo project, so
/// the window's own repository (which the diff reads) is the one the Git tool shows.
fn file_history_scenes() -> Vec<Scene> {
    let history = || {
        vec![
            step(|_, _, cx| {
                glint_base::config::set_user_settings_text(
                    r#"{ "git.timeline.showUncommitted": true }"#,
                    cx,
                )
            }),
            step(|ws, _, cx| {
                if let Some(root) = ws.root(cx)
                    && let Err(error) = add_file_history(&root)
                {
                    eprintln!("file history scenes: {error}");
                }
                // The scenes watch nothing: the status is read again by hand.
                if let Some(project) = ws.project() {
                    project.update(cx, |project, cx| project.refresh_git(cx));
                }
            }),
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(400))),
            step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
            step(|ws, _, cx| {
                let Some(root) = ws.root(cx) else { return };
                let file = root.join("src/element.rs");
                for git in ws.items_of::<glint_tabs::items::tools::GitItem>(cx) {
                    let tool = git.read(cx).tool().clone();
                    tool.update(cx, |tool, cx| {
                        // The scenes watch nothing: the tool reads git again by hand.
                        tool.refresh(cx);
                        tool.show_file_history(file.clone(), cx)
                    });
                }
            }),
            // Git answers on a real thread, which the scene's clock does not move.
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(400))),
            step(|_, _, _| {}),
        ]
    };
    let fresh = |name: &'static str, steps: Vec<Step>| Scene {
        fresh: true,
        ..scene(name, steps)
    };
    vec![
        fresh("git-file-history", history()),
        fresh("git-file-history-renamed", {
            let mut steps = history();
            steps.push(step(|ws, _, cx| {
                for git in ws.items_of::<glint_tabs::items::tools::GitItem>(cx) {
                    let tool = git.read(cx).tool().clone();
                    // The renaming commit is the third of the file's commits.
                    tool.update(cx, |tool, cx| {
                        tool.select_file_commit(2, cx);
                        tool.open_file_commit_diff(2, true, cx);
                    });
                }
            }));
            steps.push(step(|_, _, _| {
                std::thread::sleep(std::time::Duration::from_millis(400))
            }));
            steps.push(step(|_, _, _| {}));
            steps
        }),
    ]
}

/// `src/paint.rs` grown over two commits by two people, renamed to `src/element.rs`,
/// changed twice more, with another file's commit between, and an uncommitted change:
/// commits of their own in the repository at `root`, the demo project's other changes
/// left as they are.
fn add_file_history(root: &Path) -> std::io::Result<()> {
    let mut text = String::from("//! Painting the caret.\n\npub fn paint() {}\n");
    let commit = |author: &str, message: &str, paths: &[&str]| {
        // A path the commit removed (a rename's old name) is staged already.
        let mut add = vec!["add", "-A", "--"];
        add.extend(paths.iter().filter(|path| root.join(path).exists()));
        git(root, &add)?;
        let name = format!("user.name={author}");
        let mut args = vec!["-c", &name, "commit", "-q", "-m", message, "--"];
        args.extend_from_slice(paths);
        git(root, &args)
    };
    write(root, "src/paint.rs", &text)?;
    commit("Ada Lovelace", "Paint the caret", &["src/paint.rs"])?;
    text.push_str("\npub fn glide(t: f32) -> f32 {\n    t * t\n}\n");
    write(root, "src/paint.rs", &text)?;
    commit(
        "Alan Turing",
        "Glide the caret between positions",
        &["src/paint.rs"],
    )?;
    write(root, "src/README.md", "# Caret\n")?;
    commit("Grace Hopper", "Add a README", &["src/README.md"])?;
    git(root, &["mv", "src/paint.rs", "src/element.rs"])?;
    commit(
        "Ada Lovelace",
        "Move painting into element.rs",
        &["src/paint.rs", "src/element.rs"],
    )?;
    text.push_str("\npub fn blink() -> bool {\n    true\n}\n");
    write(root, "src/element.rs", &text)?;
    commit("Alan Turing", "Blink while idle", &["src/element.rs"])?;
    text = text.replace("t * t", "1. - (1. - t).powi(3)");
    write(root, "src/element.rs", &text)?;
    commit("Ada Lovelace", "Ease out the glide", &["src/element.rs"])?;
    // Not committed yet.
    text.push_str("\npub fn hide() {}\n");
    write(root, "src/element.rs", &text)
}

/// The demo project's comments on element.rs's changed lines: one on the added line, one on
/// three lines, and a draft on the removed line that the box opens with; with `two_files`,
/// one on Cargo.toml too, for a Changes tab's count.
fn add_review_comments(root: &Path, two_files: bool, cx: &mut App) {
    use glint_git_ui::diff::comments::{Base, DraftKey, Side, comments_of};
    let element = Path::new("crates/glint-editor/src/element.rs");
    let lines: Vec<String> = element_worktree().lines().map(str::to_string).collect();
    let quote = |first: usize, last: usize| lines.get(first..=last).unwrap_or_default().to_vec();
    let store = comments_of(root, cx);
    store.update(cx, |store, cx| {
        store.clear(cx);
        store.add(
            element,
            Side::New,
            8,
            8,
            quote(8, 8),
            "Is Glide needed here? The caret keeps its own animation.",
            cx,
        );
        store.add(
            element,
            Side::New,
            18,
            20,
            quote(18, 20),
            "Two rows of overscan: a named constant would say why.",
            cx,
        );
        if two_files {
            store.add(
                Path::new("Cargo.toml"),
                Side::New,
                9,
                9,
                vec!["opt-level = 1".to_string()],
                "Keep debug builds at opt-level 0.",
                cx,
            );
        }
        store.set_draft(
            // On the Git tool's diff tab's removed line: its old side is the index.
            DraftKey {
                path: element.to_path_buf(),
                side: Side::Old,
                first: 5,
                last: 5,
                base: Some(Base::Index),
            },
            Vec::new(),
            "Keep the doc comment: it says what the element paints.",
        );
    });
}

/// A scene of comments on changed lines: a chat to send them to, out of sight (the bar names its
/// agent), then the comments, shown in the Git tool's diff tab of element.rs with the box open and
/// a row's "+" — or, with `changes`, in a Changes tab.
fn review_comment_steps(changes: bool) -> Vec<Step> {
    let mut steps = vec![
        // The window is the app's, as a project window is: Send finds its chat there.
        step(|ws, window, cx| {
            glint_app::app::track_workspace(&cx.entity(), window, cx);
            ws.open_agent_chat(window, cx);
        }),
        step(move |ws, window, cx| {
            if !changes {
                ws.toggle_dock(Dock::Right, window, cx);
            }
        }),
        step(move |ws, _, cx| {
            let root = ws.root(cx).unwrap_or_default();
            add_review_comments(&root, changes, cx);
        }),
    ];
    if changes {
        steps.push(step(|ws, window, cx| {
            ws.new_tool(ToolId::Changes, Some(Dock::Right), window, cx)
        }));
        steps.push(step(|_, _, _| {
            std::thread::sleep(Duration::from_millis(600))
        }));
        // element.rs picked in the list.
        steps.push(step(|ws, _, cx| {
            for item in ws.items_of::<glint_tabs::items::tools::ChangesItem>(cx) {
                let tool = item.read(cx).tool().clone();
                let at = tool.read(cx).comparison().and_then(|comparison| {
                    comparison
                        .files
                        .iter()
                        .position(|file| file.path.ends_with("element.rs"))
                });
                if let Some(at) = at {
                    tool.update(cx, |tool, cx| tool.select(at, cx));
                }
            }
        }));
        steps.push(step(|_, _, _| {
            std::thread::sleep(Duration::from_millis(300))
        }));
        return steps;
    }
    steps.push(step(|ws, window, cx| {
        ws.focus_tool(ToolId::Git, window, cx)
    }));
    steps.push(step(|ws, window, cx| {
        let root = ws.root(cx).unwrap_or_default();
        ws.open_diff(
            &root.join("crates/glint-editor/src/element.rs"),
            false,
            OpenMode::Permanent,
            window,
            cx,
        );
        for diff in ws.items_of::<DiffItem>(cx) {
            diff.update(cx, |d, cx| d.set_side_by_side(false, cx));
        }
    }));
    // The box under the removed line, with what was typed; the pointer on another row.
    steps.push(step(|ws, window, cx| {
        use glint_git_ui::diff::comments::Side;
        for diff in ws.items_of::<DiffItem>(cx) {
            let view = diff.read(cx).view().clone();
            view.update(cx, |view, cx| {
                if let Some(ix) = view.row_index(Side::Old, 5) {
                    view.open_comment_box(ix, ix, window, cx);
                }
                if let Some(ix) = view.row_index(Side::New, 11) {
                    view.hover_row(ix, true, cx);
                }
            });
        }
    }));
    steps
}
