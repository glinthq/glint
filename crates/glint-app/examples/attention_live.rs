//! A live check of a chat's sound and the app icon's badge: Glint's app for real, with the system's
//! sound output and the Dock.
//!
//! ```text
//! cargo run -p glint-app --example attention_live
//! ```
//!
//! In private config and data folders, it opens a project window on a throwaway git
//! repository, with a chat whose Claude Code is a stand-in that asks for a permission. It
//! sends a message and puts Finder in front, so the chat waits out of sight: `needs-you`
//! plays and the Dock icon says 1. It prints what the badge says, saves a picture of the
//! screen, answers the request, prints the badge again and quits. `RUST_LOG` defaults to
//! the sounds' own log lines ("attention: NeedsYou plays").

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::{Activity, AgentView};
use glint_platform::process::Spawn as _;
use glint_tabs::items::tools::AgentItem;
use gpui_kit::{App, AsyncApp, Entity};

/// How long a step may take before the check gives up.
const PATIENCE: Duration = Duration::from_secs(60);

fn main() {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("glint_app::attention=debug"),
    )
    .init();
    let dir = glint_platform::temp::run_dir("glint-attention-live");
    std::fs::remove_dir_all(&dir).ok();
    for sub in ["config", "data", "claude"] {
        if let Err(error) = std::fs::create_dir_all(dir.join(sub)) {
            eprintln!("cannot make {}: {error}", dir.join(sub).display());
            return;
        }
    }
    // SAFETY: set before the app starts any thread that reads them.
    unsafe {
        std::env::set_var("GLINT_CONFIG_DIR", dir.join("config"));
        std::env::set_var("GLINT_DATA_DIR", dir.join("data"));
        std::env::set_var("CLAUDE_CONFIG_DIR", dir.join("claude"));
    }
    let Some(root) = project(&dir.join("project")) else {
        return;
    };
    let steps = [
        Step::Read,
        fake::initialized(),
        fake::session_started("attention-live"),
        Step::Read,
        Step::Say(r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}}]}}"#.into()),
        Step::Say(r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cargo test"},"tool_use_id":"t1"}}"#.into()),
        Step::Read,
        Step::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"total_cost_usd":0.0}"#.into()),
        Step::Read,
    ];
    let program = match fake::write(&dir.join("fake"), &steps) {
        Ok(program) => program,
        Err(error) => {
            eprintln!("cannot write the stand-in Claude Code: {error}");
            return;
        }
    };
    let picture = dir.join("screen.png");
    gpui_kit::application()
        .with_assets(glint_app::assets::AppAssets)
        .run(move |cx| {
            glint_app::brand::install_app_icon();
            glint_app::app::init(cx);
            glint_app::attention::use_system(cx);
            glint_app::app::open_window(Some(root.clone()), cx).detach();
            let Some(chat) = open_chat(&program, cx) else {
                eprintln!("no chat to check with");
                cx.quit();
                return;
            };
            cx.spawn(async move |cx| {
                check(&chat, &picture, cx).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}

/// The check itself, once the chat is open.
async fn check(chat: &Entity<AgentView>, picture: &Path, cx: &AsyncApp) {
    cx.update(|cx| chat.update(cx, |chat, cx| chat.send("Run the tests", cx)));
    // Another app in front: the chat is out of sight.
    if let Err(error) = glint_platform::command("open")
        .args(["-a", "Finder"])
        .status_alone()
    {
        eprintln!("cannot put Finder in front: {error}");
    }
    if !until(cx, |cx| {
        cx.update(|cx| chat.read(cx).activity() == Activity::Waiting)
    })
    .await
    {
        eprintln!("the chat never asked for the permission");
        return;
    }
    // The Dock draws the label a moment after it is set.
    cx.background_executor().timer(Duration::from_secs(2)).await;
    println!("waiting: the Dock icon's badge says {:?}", dock_label());
    if let Err(error) = glint_platform::command("screencapture")
        .args(["-x"])
        .arg(picture)
        .status_alone()
    {
        eprintln!("cannot save a picture of the screen: {error}");
    } else {
        println!("a picture of the screen: {}", picture.display());
    }
    let request = cx.update(|cx| {
        chat.read(cx)
            .session()
            .thread()
            .pending_permissions()
            .first()
            .cloned()
    });
    if let Some(request) = request {
        cx.update(|cx| {
            chat.update(cx, |chat, cx| {
                chat.decide(
                    &request.request_id,
                    glint_agent::Decision::Allow {
                        input: request.request.input.clone(),
                        permissions: Vec::new(),
                    },
                    cx,
                )
            })
        });
    }
    if !until(cx, |cx| {
        cx.update(|cx| !chat.read(cx).session().thread().is_running())
    })
    .await
    {
        eprintln!("the turn never ended");
        return;
    }
    cx.background_executor().timer(Duration::from_secs(2)).await;
    println!("answered: the Dock icon's badge says {:?}", dock_label());
}

/// Waits until `done` holds, looking every tenth of a second, for at most [`PATIENCE`].
async fn until(cx: &AsyncApp, done: impl Fn(&AsyncApp) -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < PATIENCE {
        if done(cx) {
            return true;
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    false
}

/// A chat tab of the project window, talking to `program`.
fn open_chat(program: &Path, cx: &mut App) -> Option<Entity<AgentView>> {
    let (handle, workspace) = glint_app::app::open_windows(cx).into_iter().next()?;
    let program = program.display().to_string();
    handle
        .update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| ws.open_agent_chat(window, cx));
            let chat = workspace
                .read(cx)
                .items_of::<AgentItem>(cx)
                .first()?
                .read(cx)
                .tool()
                .clone();
            chat.update(cx, |chat, cx| chat.set_program(&program, window, cx));
            Some(chat)
        })
        .ok()
        .flatten()
}

/// A git repository with one commit, at `root`.
fn project(root: &Path) -> Option<PathBuf> {
    if let Err(error) = std::fs::create_dir_all(root)
        .and_then(|()| std::fs::write(root.join("README.md"), "hello\n"))
    {
        eprintln!("cannot make the project: {error}");
        return None;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.name=Glint",
            "-c",
            "user.email=glint@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    ] {
        let made = glint_platform::command("git")
            .current_dir(root)
            .args(args)
            .status_alone();
        if !made.is_ok_and(|status| status.success()) {
            eprintln!("git {args:?} failed");
            return None;
        }
    }
    Some(root.to_path_buf())
}

/// What the Dock icon's badge says, as AppKit has it.
#[cfg(target_os = "macos")]
fn dock_label() -> Option<String> {
    let main_thread = objc2::MainThreadMarker::new()?;
    let tile = objc2_app_kit::NSApplication::sharedApplication(main_thread).dockTile();
    tile.badgeLabel().map(|label| label.to_string())
}

/// Only macOS has a Dock.
#[cfg(not(target_os = "macos"))]
fn dock_label() -> Option<String> {
    None
}
