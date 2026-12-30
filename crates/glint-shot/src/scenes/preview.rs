//! The preview of a dev server beside a chat.

use std::sync::Arc;

use crate::demo::{Demo, write};
use crate::scene::{Scene, Step, StepFn, chat_view, click_on, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-preview-menu",
    "agent-preview-chips",
    "agent-preview-empty",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    preview_scenes(open_files)
}

/// The `.claude/launch.json` of the Preview scenes: two dev servers.
const PREVIEW_LAUNCH_JSON: &str = r#"{
  // The site and its API, as Claude's desktop app reads them.
  "version": "0.0.1",
  "configurations": [
    { "name": "web", "runtimeExecutable": "npm", "runtimeArgs": ["run", "dev"], "port": 3000 },
    { "name": "api", "program": "server/index.js", "port": 4000 }
  ]
}
"#;

/// The scenes of Preview, each in a fresh copy of the demo project (they write its
/// `.claude/launch.json`): the Preview menu with two configurations, one running; the chips
/// starting, ready and failed; the menu with no file.
fn preview_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_agent_ui::agent::preview::{DevServer, ServerState};
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let launch_json = || {
        step(|ws, _, cx| {
            if let Some(root) = ws.root(cx) {
                write(&root, ".claude/launch.json", PREVIEW_LAUNCH_JSON).ok();
            }
        })
    };
    // A chat whose stand-in agent answered one message (`blank`: none sent).
    let chat = |blank: bool| {
        step(move |ws, window, cx| {
            use glint_agent::fake::{self, Step as Say};
            let Some(root) = ws.root(cx) else { return };
            let mut steps = vec![Say::Read, fake::initialized()];
            if !blank {
                steps.extend([
                    fake::session_started("shot-preview"),
                    Say::Read,
                    Say::Say(
                        serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                            {"type": "text", "text": "The pricing page is at /pricing, with the three plans side by side. Start web from Preview to see it."}]}})
                        .to_string(),
                    ),
                    Say::Say(
                        r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":31000}"#
                            .into(),
                    ),
                ]);
            }
            let Ok(script) = fake::write(&root.join(".glint/fake-preview-agent"), &steps) else {
                return;
            };
            ws.open_agent_chat(window, cx);
            if let Some(view) = chat_view(ws, cx) {
                view.update(cx, |view, cx| {
                    view.set_program(&script.display().to_string(), window, cx);
                    if !blank {
                        view.send("Add a pricing page with the three plans", cx);
                    }
                });
            }
        })
    };
    // The chat takes in what its agent said, and reads its folder for the menu.
    let pump = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if let Some(view) = chat_view(ws, cx) {
                view.update(cx, |view, cx| {
                    view.pump(cx);
                    view.read_launch_json(cx);
                });
            }
        })
    };
    // The app's servers as the scene shows them, for the chat's folder.
    let servers = |shown: &'static [(&'static str, u16, ServerState)]| {
        step(move |ws, _, cx| {
            let Some(root) = ws.root(cx) else { return };
            let shown: Vec<DevServer> = shown
                .iter()
                .enumerate()
                .map(|(ix, (name, port, state))| DevServer {
                    id: ix as u64 + 1,
                    name: (*name).to_owned(),
                    folder: root.clone(),
                    port: *port,
                    url: format!("http://localhost:{port}"),
                    state: state.clone(),
                })
                .collect();
            glint_agent_ui::agent::preview::dev_servers(cx)
                .update(cx, |servers, cx| servers.set(shown, cx));
        })
    };
    // Signed in by the stand-in: no "Sign in" card that comes and goes with how fast the
    // machine's own `claude` answers.
    let fresh = |name: &'static str, steps: Vec<Step>| Scene {
        fresh: true,
        signed_in: true,
        ..scene(name, steps)
    };
    vec![
        // Two configurations, web running: its row opens its own menu.
        fresh(
            "agent-preview-menu",
            vec![
                files(),
                launch_json(),
                chat(false),
                pump(),
                pump(),
                servers(&[("web", 3000, ServerState::Ready)]),
                pump(),
                click_on("agent-preview-button"),
            ],
        ),
        // Starting, ready and failed, on the bar above the field.
        fresh(
            "agent-preview-chips",
            vec![
                files(),
                launch_json(),
                chat(false),
                pump(),
                pump(),
                servers(&[
                    ("web", 3000, ServerState::Starting),
                    ("api", 4000, ServerState::Ready),
                    ("docs", 5173, ServerState::Exited(Some(1))),
                ]),
            ],
        ),
        // No file: Set Up Preview.
        fresh(
            "agent-preview-empty",
            vec![
                files(),
                chat(true),
                pump(),
                click_on("agent-preview-button"),
            ],
        ),
    ]
}
