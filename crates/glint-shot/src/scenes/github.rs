//! GitHub: signing in, the runs of Actions, starting and stopping them.

use std::path::Path;

use glint_app::workspace::Workspace;
use glint_base::tools::{Dock, ToolId};
use glint_theme::Platform;
use gpui_kit::{App, Entity};

use crate::demo::{Demo, git};
use crate::scene::{Scene, Step, on, right_click_at, scene, step};

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let sandbox = &demo.sandbox;
    github_scenes(sandbox)
}

/// GitHub's API for the GitHub scenes: a stand-in on this machine with the recorded
/// answers for `glinthq/glint`. Nothing reaches GitHub.
pub(crate) fn github_server() -> &'static glint_github::fake::Server {
    static SERVER: std::sync::OnceLock<glint_github::fake::Server> = std::sync::OnceLock::new();
    SERVER.get_or_init(glint_github::fake::Server::github)
}

/// The branch's recorded runs with the newest commit's two runs in `states`.
fn github_runs(states: [(&str, Option<&str>); 2]) -> String {
    let mut value: serde_json::Value =
        serde_json::from_str(glint_github::fake::answers::BRANCH_RUNS).unwrap_or_default();
    if let Some(runs) = value["workflow_runs"].as_array_mut() {
        for (run, (status, conclusion)) in runs.iter_mut().zip(states) {
            run["status"] = status.into();
            run["conclusion"] = conclusion.map_or(serde_json::Value::Null, Into::into);
        }
    }
    value.to_string()
}

/// Signs the scene in with a pasted token (an in-memory keychain, a state file in the
/// sandbox), gives the project an `origin` on github.com and has git read it again.
fn github_sign_in(sandbox: &Path, runs: Option<String>) -> Step {
    let state = sandbox.join("github-state.json");
    step(move |ws, _window, cx| {
        use glint_github::fake::{Reply, answers};
        let server = github_server();
        server.route(
            &answers::branch_runs_path(answers::BRANCH),
            Reply::json(200, runs.as_deref().unwrap_or(answers::BRANCH_RUNS)),
        );
        let keychain = glint_base::github::MemoryKeychain::default();
        std::fs::write(&state, r#"{ "signIn": "token", "login": "octocat" }"#).ok();
        let env = glint_base::github::GitHubEnv {
            api: server.url().to_string(),
            path: Some(std::ffi::OsString::new()),
            keychain: glint_base::github::Keychain::Memory(keychain.clone()),
            state_file: Some(state.clone()),
        };
        keychain.insert(
            glint_base::github::KEYCHAIN_URL,
            "octocat",
            b"github_pat_scene",
        );
        glint_base::github::install(env, cx);
        let Some(root) = ws.root(cx) else { return };
        git(&root, &["remote", "remove", "origin"]).ok();
        git(
            &root,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/glinthq/glint.git",
            ],
        )
        .ok();
        if let Some(project) = ws.project().cloned() {
            project.update(cx, |project, cx| project.refresh_git(cx));
        }
    })
}

/// GitHub Actions' tool of the window.
fn actions_tool(ws: &Workspace, cx: &App) -> Option<Entity<glint_tools::actions::ActionsTool>> {
    Dock::ALL.into_iter().find_map(|dock| {
        ws.dock(dock).pane.read(cx).tabs().iter().find_map(|tab| {
            tab.item
                .to_any_entity()
                .downcast::<glint_tabs::items::tools::ActionsItem>()
                .ok()
                .map(|item| item.read(cx).tool().clone())
        })
    })
}

/// In GitHub Actions: selects the row `label` and presses `key` (`right`, `enter`).
fn actions_key(label: &'static str, key: &'static str) -> Step {
    step(move |ws, _window, cx| {
        let Some(tool) = actions_tool(ws, cx) else {
            return;
        };
        tool.update(cx, |tool, cx| {
            tool.select_row(label, cx);
            match key {
                "right" => tool.expand_selected(cx),
                "select" => {}
                _ => tool.open_selected(cx),
            }
        });
    })
}

fn github_scenes(sandbox: &Path) -> Vec<Scene> {
    let mut scenes = Vec::new();
    let title_bar = |name: &'static str, runs: String| Scene {
        fresh: true,
        width: 1200.,
        height: 160.,
        ..scene(name, vec![github_sign_in(sandbox, Some(runs))])
    };
    let failed = github_runs([
        ("completed", Some("failure")),
        ("completed", Some("success")),
    ]);
    let passed = github_runs([
        ("completed", Some("success")),
        ("completed", Some("success")),
    ]);
    let running = github_runs([("in_progress", None), ("completed", Some("success"))]);
    for (platform, prefix) in [
        (Platform::Mac, ""),
        (Platform::Windows, "win-"),
        (Platform::Linux, "linux-"),
    ] {
        for (state, runs) in [
            ("failed", &failed),
            ("passed", &passed),
            ("running", &running),
        ] {
            let name: &'static str =
                Box::leak(format!("{prefix}github-title-bar-{state}").into_boxed_str());
            scenes.push(on(platform, title_bar(name, runs.clone())));
        }
    }
    // GitHub Actions open beside Files and Git, a run open to its jobs, a job to its
    // steps, and the failed job's log in the editor area.
    scenes.push(Scene {
        fresh: true,
        ..scene(
            "github-actions",
            vec![
                github_sign_in(sandbox, None),
                step(|ws, window, cx| ws.focus_tool(ToolId::Actions, window, cx)),
                actions_key("#412", "right"),
                actions_key("test (macos-latest)", "right"),
                actions_key("test (macos-latest)", "enter"),
            ],
        )
    });
    // Signed out: the tool says what to do, the title bar has no dot.
    scenes.push(Scene {
        fresh: true,
        ..scene(
            "github-signed-out",
            vec![step(|ws, window, cx| {
                glint_base::github::install(
                    glint_base::github::GitHubEnv {
                        api: github_server().url().to_string(),
                        path: Some(std::ffi::OsString::new()),
                        keychain: glint_base::github::Keychain::Memory(Default::default()),
                        state_file: None,
                    },
                    cx,
                );
                if let Some(root) = ws.root(cx) {
                    git(
                        &root,
                        &[
                            "remote",
                            "add",
                            "origin",
                            "https://github.com/glinthq/glint.git",
                        ],
                    )
                    .ok();
                }
                if let Some(project) = ws.project().cloned() {
                    project.update(cx, |project, cx| project.refresh_git(cx));
                }
                ws.focus_tool(ToolId::Actions, window, cx);
            })],
        )
    });
    // The sign-in dialog, without the GitHub CLI on the PATH.
    scenes.push(Scene {
        fresh: true,
        ..scene(
            "github-sign-in",
            vec![step(|ws, window, cx| {
                glint_base::github::install(
                    glint_base::github::GitHubEnv {
                        api: github_server().url().to_string(),
                        path: Some(std::ffi::OsString::new()),
                        keychain: glint_base::github::Keychain::Memory(Default::default()),
                        state_file: None,
                    },
                    cx,
                );
                ws.open_github_sign_in(window, cx);
            })],
        )
    });
    scenes.extend(github_write_scenes(sandbox));
    scenes
}

/// The branch's runs created minutes ago, the first two in `states`.
fn github_recent_runs(states: [(&str, Option<&str>); 2]) -> String {
    glint_github::fake::answers::recent(&github_runs(states), 3)
}

const GITHUB_CI_FILE: &str = "name: CI\non: [push, workflow_dispatch]\njobs: {}\n";

const GITHUB_RELEASE_FILE: &str = "name: Release\non:\n  push:\n    tags: [ \"v*\" ]\n  workflow_dispatch:\n    inputs:\n      version:\n        description: Version to publish\n        required: true\n      channel:\n        type: choice\n        options: [ stable, preview ]\n        default: stable\n      dry_run:\n        description: Build without publishing\n        type: boolean\n        default: true\n      retries:\n        type: number\n        default: 3\n      target:\n        description: Environment\n        type: environment\n        default: production\njobs: {}\n";

/// Writes workflow files into the scene's project.
fn github_workflows(files: &'static [(&'static str, &'static str)]) -> Step {
    step(move |ws, _, cx| {
        let Some(root) = ws.root(cx) else { return };
        let dir = root.join(".github").join("workflows");
        std::fs::create_dir_all(&dir).ok();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).ok();
        }
    })
}

fn github_wait() -> Step {
    step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(700)))
}

/// The Run workflow form, while it shows.
fn github_form(
    ws: &Workspace,
) -> Option<Entity<glint_app::workspace::github_run::RunWorkflowDialog>> {
    ws.github_run_form()
}

fn github_write_scenes(sandbox: &Path) -> Vec<Scene> {
    let mut scenes = Vec::new();
    let tool_scene = |name: &'static str,
                      runs: String,
                      files: &'static [(&'static str, &'static str)],
                      mut tail: Vec<Step>| {
        let mut steps = vec![
            github_workflows(files),
            github_sign_in(sandbox, Some(runs)),
            step(|ws, window, cx| ws.focus_tool(ToolId::Actions, window, cx)),
            github_wait(),
        ];
        steps.append(&mut tail);
        Scene {
            fresh: true,
            ..scene(name, steps)
        }
    };
    let failed = github_recent_runs([
        ("completed", Some("failure")),
        ("completed", Some("success")),
    ]);
    let running = github_recent_runs([("in_progress", None), ("completed", Some("success"))]);
    // A failed run's menu: Re-run, Re-run Failed Jobs, then Open on GitHub.
    scenes.push(tool_scene(
        "github-run-menu-failed",
        failed.clone(),
        &[],
        vec![actions_key("#412", "select"), right_click_at(180., 158.)],
    ));
    // A running run's menu: Cancel Run, then Open on GitHub.
    scenes.push(tool_scene(
        "github-run-menu-running",
        running,
        &[],
        vec![actions_key("#412", "select"), right_click_at(180., 158.)],
    ));
    // ▶ and the menu of a workflow that can be started by hand.
    scenes.push(tool_scene(
        "github-workflow-menu",
        failed.clone(),
        &[("ci.yml", GITHUB_CI_FILE)],
        vec![actions_key("CI", "select"), right_click_at(100., 354.)],
    ));
    // The Run workflow form, with every input type.
    scenes.push(tool_scene(
        "github-run-form",
        failed.clone(),
        &[("release.yml", GITHUB_RELEASE_FILE)],
        vec![
            step(|ws, window, cx| ws.run_command("glint.github.runWorkflow", window, cx)),
            github_wait(),
        ],
    ));
    // The form with what is wrong under its fields, and GitHub's refusal at its foot.
    scenes.push(tool_scene(
        "github-run-form-errors",
        failed.clone(),
        &[("release.yml", GITHUB_RELEASE_FILE)],
        vec![
            step(|ws, window, cx| ws.run_command("glint.github.runWorkflow", window, cx)),
            github_wait(),
            step(|ws, window, cx| {
                let Some(form) = github_form(ws) else { return };
                form.update(cx, |form, cx| {
                    form.set_text(Some("retries"), "three", window, cx);
                    form.submit(cx);
                    form.set_refused(
                        glint_base::github::Refusal {
                            message: "Provided value 'nightly' for input 'channel' not in the list of allowed values".into(),
                            hint: Some("GitHub reads release.yml as it is on main there. If the file here is newer, push it first.".into()),
                        },
                        cx,
                    );
                });
            }),
        ],
    ));
    // ⇧⌘P GitHub: Run Workflow… with two workflows that can be started by hand.
    scenes.push(tool_scene(
        "github-run-picker",
        failed,
        &[
            ("ci.yml", GITHUB_CI_FILE),
            ("release.yml", GITHUB_RELEASE_FILE),
        ],
        vec![
            step(|ws, window, cx| ws.run_command("glint.github.runWorkflow", window, cx)),
            github_wait(),
        ],
    ));
    scenes
}
