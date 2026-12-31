//! Headless screenshots of the whole app.
//!
//! ```text
//! cargo run -p glint-shot -- <out-dir> [scene-filter]
//! ```
//!
//! Renders real `Workspace` windows through GPUI's offscreen renderer (Metal on macOS, Vulkan
//! on Linux; no visible window, no Screen Recording permission) into
//! `<out-dir>/<scene>-<dark|light>.png` at 2× scale. Everything runs against a generated demo
//! project and private temporary config/data directories, so nothing of the user's is read or
//! written.
//! Also prints headless timings (scene render, popup open → frame).

mod demo;
mod scene;
mod scenes;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::item::ItemHandle;
use glint_base::tools::{ToolDescriptor, ToolId};
use glint_tabs::items::terminal::TerminalTool;
use glint_theme::{Platform, Theme};
use glint_ui::WindowChrome;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, px, size};

use crate::demo::{
    Demo, Project, make_demo_project, make_fake_home, make_setup_tools, write_recent,
};
use crate::scene::Scene;

fn main() -> Result<(), Box<dyn Error>> {
    // The link's helper to the PC of the scenes in `machine_chats.rs`, which this program runs as
    // Glint runs itself.
    if let Some(code) = glint_link::cli::main_if_asked(std::env::args_os()) {
        std::process::exit(code);
    }
    glint_app::timing::mark_start();
    let out_dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/glint-shot".into()),
    );
    let filter = std::env::args().nth(2);
    std::fs::create_dir_all(&out_dir)?;
    // Private state: never read or write the user's configuration. The sandbox
    // lives under $GLINT_SHOT_SANDBOX when set (otherwise /tmp).
    let temp = match std::env::var_os("GLINT_SHOT_SANDBOX") {
        Some(dir) => PathBuf::from(dir),
        None if cfg!(unix) => PathBuf::from("/tmp"),
        None => std::env::temp_dir(),
    };
    let sandbox = temp.join(format!("glint-shot-{}", std::process::id()));
    std::fs::remove_dir_all(&sandbox).ok();
    std::fs::create_dir_all(sandbox.join("config"))?;
    std::fs::create_dir_all(sandbox.join("data"))?;
    // Git run by the app itself, such as a task's commit in its worktree, is a made-up person's,
    // with none of the user's settings. A machine whose git knows no name draws the same.
    let git_config = sandbox.join("gitconfig");
    std::fs::write(
        &git_config,
        "[user]\n\tname = Demo\n\temail = demo@example.invalid\n",
    )?;
    // SAFETY: single-threaded at this point.
    unsafe {
        std::env::set_var("GLINT_CONFIG_DIR", sandbox.join("config"));
        std::env::set_var("GLINT_DATA_DIR", sandbox.join("data"));
        std::env::set_var("GIT_CONFIG_GLOBAL", &git_config);
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        // Claude Code's transcripts, not the person's own.
        std::env::set_var("CLAUDE_CONFIG_DIR", sandbox.join("claude"));
        // A stand-in `npm` for the worktree setup scenes, found first.
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut entries = vec![sandbox.join("bin")];
        entries.extend(std::env::split_paths(&path));
        if let Ok(path) = std::env::join_paths(entries) {
            std::env::set_var("PATH", path);
        }
    }
    make_setup_tools(&sandbox.join("bin"))?;
    let project_dir = sandbox.join("glint");
    let mut project = Project::make(&project_dir)?;
    make_fake_home(&sandbox.join("home"))?;
    write_recent(&sandbox.join("data"), &project_dir)?;
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(glint_app::AppAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
        // A display-only terminal with canned output instead of a live shell.
        glint_base::tools::register(
            ToolDescriptor::new(ToolId::Terminal, |ctx, window, cx| {
                let settings = ctx.settings.clone();
                Box::new(cx.new(|cx| {
                    TerminalTool::display_only(TERMINAL_OUTPUT.as_bytes(), &settings, window, cx)
                })) as Box<dyn ItemHandle>
            }),
            cx,
        );
    });
    let demo = Demo {
        sandbox: sandbox.clone(),
        open_files: demo::open_files(&project_dir),
    };

    let scenes = scenes::all(&demo);
    // The Extensions view's scenes are drawn after all the others, in both
    // appearances: what they give the app (extensions of their own) shows in
    // no other scene's picture.
    let (tabs, others): (Vec<_>, Vec<_>) = scenes.into_iter().partition(|scene| {
        scene.name.contains("extensions-view") || scene.name.contains("extensions-page")
    });
    let mut timings = Vec::new();
    for (group, appearance) in [
        (&others, "dark"),
        (&others, "light"),
        (&tabs, "dark"),
        (&tabs, "light"),
    ] {
        for scene in group {
            // A scene that runs a real agent only when it is named in full.
            let live = scene.name.ends_with("-live");
            if filter.as_deref().is_some_and(|f| !scene.name.contains(f))
                || (live && filter.as_deref() != Some(scene.name))
            {
                continue;
            }
            // Each scene starts with no past chats: a scene writes the transcripts it shows
            // (`one-window-chats`).
            let transcripts = sandbox.join("claude");
            if transcripts.exists() {
                std::fs::remove_dir_all(&transcripts)?;
            }
            // …and from the preset (a scene may change the theme).
            cx.update(|cx| -> Result<(), Box<dyn Error>> {
                // …and no setting of the scene before (git blame's note): first, as a font or a
                // theme among them builds the theme anew.
                glint_base::config::set_user_settings_text("{}", cx);
                let mut theme = if appearance == "dark" {
                    Theme::dark()
                } else {
                    Theme::light()
                };
                theme.motion.animations = false;
                glint_theme::set_theme(theme, cx);
                // …and with no update in sight (a scene may show one).
                glint_base::updater::preview(glint_base::updater::Status::Quiet, cx);
                // …nor an Open VSX extension on its way.
                cx.default_global::<glint_extensions_ui::extensions_picker::OpenVsxInstalls>()
                    .0
                    .clear();
                // …nor a dev server running (a scene may show some).
                glint_agent_ui::agent::preview::dev_servers(cx)
                    .update(cx, |servers, cx| servers.set(Vec::new(), cx));
                // …nor chats left unread on purpose (a scene shows a list reading).
                glint_agent_ui::agent::chat_search::hold_reading(false, cx);
                // …nor an agent's limits a scene handed in (the status bar shows them).
                glint_agent_ui::agent::usage::clear(cx);
                // …nor the project's main chat as a scene left it, nor the chats it started.
                glint_tabs::main_chat::keep_main_chats_in(None, cx);
                glint_agent_ui::agent::children::keep_child_chats_in(None, cx);
                // …nor the zoom a scene stepped to (`zoomed`): the window would draw every
                // later scene at 120%, and a click would land on what sits there instead.
                glint_app::zoom::reset(cx);
                Ok(())
            })?;
            if appearance == "light" && !scenes::in_light(scene.name) {
                continue;
            }
            let path = out_dir.join(format!("{}-{appearance}.png", scene.name));
            let started = Instant::now();
            let popup_latency = render_scene(&mut cx, scene, &mut project, &path)?;
            let elapsed = started.elapsed();
            timings.push((scene.name, appearance, elapsed, popup_latency));
            println!("saved {}", path.display());
        }
    }
    println!();
    println!(
        "headless timings (scene = project open + steps + frames; popup = action → first frame with the popup):"
    );
    for (name, appearance, elapsed, popup) in timings {
        match popup {
            Some(popup) => println!(
                "  {name:22} {appearance:5} {:7.1} ms   popup open → frame {:6.2} ms",
                elapsed.as_secs_f64() * 1000.,
                popup.as_secs_f64() * 1000.
            ),
            None => println!(
                "  {name:22} {appearance:5} {:7.1} ms",
                elapsed.as_secs_f64() * 1000.
            ),
        }
    }
    std::fs::remove_dir_all(&sandbox).ok();
    Ok(())
}

const TERMINAL_OUTPUT: &str = "\x1b[32mglint\x1b[0m \x1b[34mmain\x1b[0m \x1b[90m❯\x1b[0m cargo run -p glint-app\r\n\
\x1b[1;32m   Compiling\x1b[0m glint-editor v0.1.0 (crates/glint-editor)\r\n\
\x1b[1;33mwarning\x1b[0m\x1b[1m: unused variable: `glide`\x1b[0m\r\n\
\x1b[1;32m    Finished\x1b[0m `dev` profile [optimized] target(s) in 2.31s\r\n\
\x1b[1;32m     Running\x1b[0m `target/debug/glint`\r\n\
\x1b[32mglint\x1b[0m \x1b[34mmain\x1b[0m \x1b[90m❯\x1b[0m ";

fn render_scene(
    cx: &mut HeadlessAppContext,
    scene: &Scene,
    project: &mut Project,
    path: &Path,
) -> Result<Option<Duration>, Box<dyn Error>> {
    let root = match (scene.project, scene.fresh) {
        (false, _) => None,
        (true, false) => Some(project.as_made()?.to_path_buf()),
        // A copy of its own, made anew for each run of the scene.
        (true, true) => {
            static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let parent = project.root().parent().unwrap_or(project.root());
            let fresh = parent.join(format!("fresh-{run}")).join("glint");
            std::fs::remove_dir_all(&fresh).ok();
            Some(make_demo_project(&fresh)?)
        }
    };
    // No chat an agent started, which lives in no tab, is left from another scene, nor the programs
    // those scenes set.
    cx.update(|cx| {
        use glint_agent_ui::agent::{chats_list, children};
        let live = chats_list::chats(cx).read(cx).live();
        let started = live.iter().any(|chat| children::is_held(chat, cx));
        for chat in live {
            children::let_go(&chat, cx);
        }
        if started {
            glint_base::config::set_user_settings_text("{}", cx);
        }
    });
    // The agents of the settings: a scene that added some leaves none behind for the next.
    cx.update(glint_app::agents::sync);
    // The keymap, the key labels and the title bar follow the scene's platform.
    cx.update(|cx| glint_app::app::set_platform(scene.platform, cx));
    // No Glint extension is left from another scene.
    cx.update(glint_base::extensions::reset_glint_extensions);
    // Claude Code signed in by a stand-in, for the scenes that ask for it; the others ask
    // the CLI, as before.
    glint_agent_ui::agent::stand_in_auth(scene.signed_in.then(|| glint_agent::auth::AuthStatus {
        logged_in: true,
        method: "claude.ai".to_owned(),
        email: None,
        subscription: Some("max".to_owned()),
    }));
    // The interface language, as a machine whose language it is gives it (`locale` stays "auto").
    cx.update(|cx| {
        let system = match scene.locale {
            glint_l10n::Locale::En => Vec::new(),
            locale => vec![locale.tag().to_string()],
        };
        glint_app::locale::set_system_languages(system, cx)
    });
    let options = WorkspaceOptions {
        watch: false,
        persist: false,
        fake_traffic_lights: scene.platform.is_mac(),
        chrome: scene
            .chrome
            .or_else(|| (!scene.platform.is_mac()).then(|| WindowChrome::of(scene.platform))),
        animate: false,
        first_run: false,
    };
    let (handle, workspace): (AnyWindowHandle, Entity<Workspace>) =
        glint_ui::testing::open_headless_window(
            cx,
            size(px(scene.width), px(scene.height)),
            |window, cx| cx.new(|cx| Workspace::new(root.clone(), options, window, cx)),
        )?;
    settle(cx, handle)?;
    // Wait for the index so Go to has files and the title bar is idle.
    let index = cx.update(|cx| {
        workspace
            .read(cx)
            .project()
            .map(|p| p.read(cx).index().clone())
    });
    if let Some(index) = index {
        index.wait_ready(Duration::from_secs(5));
    }
    settle(cx, handle)?;
    let mut popup_latency = None;
    for (ix, step) in scene.steps.iter().enumerate() {
        let measure = ix + 1 == scene.steps.len() && scene.name.starts_with("popup");
        let started = Instant::now();
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |ws, cx| step(ws, window, cx));
            if measure {
                window.render_frame(cx);
            }
        })?;
        if measure {
            popup_latency = Some(started.elapsed());
        }
        settle(cx, handle)?;
    }
    // Popup scenes: let searches finish (they stream on real threads).
    for _ in 0..20 {
        cx.advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    // A headless window draws only the views that were notified: refresh first, so the
    // frame pictured is of every view as it stands now.
    for _ in 0..2 {
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.render_frame(cx)
        })?;
    }
    let image = cx.capture_screenshot(handle)?;
    image.save(path)?;
    cx.update_window(handle, |_, window, cx| {
        // What a scene still drags belongs to the app: the next window would draw it too.
        cx.stop_active_drag(window);
        window.remove_window();
    })?;
    cx.run_until_parked();
    cx.update(|cx| glint_app::app::set_platform(Platform::Mac, cx));
    Ok(popup_latency)
}

fn settle(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> Result<(), Box<dyn Error>> {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        // Every view is drawn again, not only the notified ones: a view that reads
        // its layout from the frame before (the tab strip's overflow, its scroll to the
        // active tab) settles as it does in a window that keeps drawing. The app does
        // this with a look after each frame, which a headless window does not run.
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.render_frame(cx)
        })?;
    }
    Ok(())
}
