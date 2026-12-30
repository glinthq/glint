//! What a scene is, and the steps many scenes share.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glint_app::workspace::{IslandRef, Workspace};
use glint_base::item::ItemHandle;
use glint_base::tools::Dock;
use glint_tabs::items::tools::FilesItem;
use glint_theme::Platform;
use glint_ui::WindowChrome;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Entity, Window, px};

pub(crate) type StepFn = dyn Fn(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>);

pub(crate) type Step = Rc<StepFn>;

#[derive(Clone)]
pub(crate) struct Scene {
    pub(crate) name: &'static str,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) project: bool,
    /// The platform whose interface the scene shows (keys, labels, window buttons).
    pub(crate) platform: Platform,
    /// The window chrome of the title bar; `None` draws the platform's plain window
    /// (macOS: stand-in traffic lights).
    pub(crate) chrome: Option<WindowChrome>,
    /// A fresh copy of the demo project, for a scene that changes its repository (a worktree
    /// scene's branches and merges must not show up in the scenes after it).
    pub(crate) fresh: bool,
    /// The interface language: Russian for the `ru-` scenes.
    pub(crate) locale: glint_l10n::Locale,
    /// Claude Code answers "signed in" without the machine's own `claude` being asked
    /// (`glint_agent_ui::agent::stand_in_auth`): the Agents window's scenes do not change with
    /// the machine's account or how fast its CLI answers.
    pub(crate) signed_in: bool,
    pub(crate) steps: Vec<Step>,
}

/// `scene` as Windows or Linux shows it.
pub(crate) fn on(platform: Platform, mut scene: Scene) -> Scene {
    scene.platform = platform;
    scene
}

/// One step of a scene. A step holds the main thread while it runs: the app's
/// own tasks (a background result applied, a download's end, a chat getting
/// its agent ready) run only between steps, when the scene settles. To wait
/// for the app, chain many short steps, as `agent-acp-live` does, never one
/// long loop in a single step.
pub(crate) fn step(
    f: impl Fn(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>) + 'static,
) -> Step {
    Rc::new(f)
}

pub(crate) fn scene(name: &'static str, steps: Vec<Step>) -> Scene {
    Scene {
        name,
        width: 1440.,
        height: 900.,
        project: true,
        platform: Platform::Mac,
        chrome: None,
        fresh: false,
        locale: glint_l10n::Locale::En,
        signed_in: false,
        steps,
    }
}

pub(crate) fn focus_editor(
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut gpui_kit::Context<Workspace>,
) {
    ws.focus_editor(window, cx);
}

pub(crate) fn find_item(ws: &Workspace, title: &str, cx: &App) -> Option<Box<dyn ItemHandle>> {
    for id in ws.center().panes() {
        let pane = ws.pane(id)?;
        for tab in pane.read(cx).tabs() {
            if tab.item.title(cx).as_ref() == title {
                return Some(tab.item.boxed_clone());
            }
        }
    }
    None
}

pub(crate) fn expand_tree(ws: &mut Workspace, root: &Path, cx: &mut gpui_kit::Context<Workspace>) {
    let Some(pane) = ws.island(IslandRef::Dock(Dock::Left)) else {
        return;
    };
    let files: Vec<Entity<FilesItem>> = pane
        .read(cx)
        .tabs()
        .iter()
        .filter_map(|t| t.item.to_any_entity().downcast::<FilesItem>().ok())
        .collect();
    for view in files {
        view.update(cx, |view, cx| {
            view.reveal(&root.join("crates/glint-editor/src/element.rs"), cx);
        });
    }
}

/// Spins the main thread's run loop for `duration` (sleeps elsewhere).
#[cfg(target_os = "macos")]
pub(crate) fn pump_run_loop(duration: std::time::Duration) {
    use std::ffi::c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source: u8) -> i32;
    }
    // SAFETY: the default mode is a valid CFString; running the current
    // thread's run loop for a while has no other requirements.
    unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, duration.as_secs_f64(), 0) };
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn pump_run_loop(duration: std::time::Duration) {
    std::thread::sleep(duration);
}

/// A left click at a window position (logical pixels), e.g. on a menu button.
/// A right click at (`x`, `y`): a context menu.
pub(crate) fn right_click_at(x: f32, y: f32) -> Step {
    step(move |_, window, cx| {
        use gpui_kit::{
            Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point,
        };
        let position = point(px(x), px(y));
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Right,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Right,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
    })
}

pub(crate) fn click_at(x: f32, y: f32) -> Step {
    step(move |_, window, cx| click(window, gpui_kit::point(px(x), px(y)), cx))
}

/// A click on the element drawn with `id` in the last frame, wherever the
/// layout put it (a blank chat scrolls as cards come under it). Only an
/// observed element (`.test_support()`, or a component that observes itself,
/// as a `Button`) is found; a miss is printed, since the picture is taken
/// all the same.
pub(crate) fn click_on(id: &'static str) -> Step {
    step(move |_, window, cx| match window.try_find(id) {
        Some(element) => click(window, element.bounds().center(), cx),
        None => println!("click_on: nothing observed is drawn with the id {id:?}"),
    })
}

/// A press and a release of the left button at `position`.
pub(crate) fn click(
    window: &mut Window,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    cx: &mut gpui_kit::App,
) {
    {
        use gpui_kit::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
    }
}

/// The chats of the scene's workspace.
pub(crate) fn shot_chats(
    ws: &Workspace,
    cx: &gpui_kit::App,
) -> Vec<Entity<glint_agent_ui::agent::AgentView>> {
    ws.items_of::<glint_tabs::items::tools::AgentItem>(cx)
        .iter()
        .map(|item| item.read(cx).tool().clone())
        .collect()
}

/// The agents the scenes added: GitHub Copilot, Gemini CLI, OpenCode and,
/// for uv's card, fast-agent, as the registry names them, their folders the
/// scene's own. Gemini CLI runs `gemini` when given; the others run this
/// program, which is there (nothing is sent to them).
pub(crate) fn shot_agents(ws: &Workspace, gemini: Option<PathBuf>, cx: &mut gpui_kit::App) {
    shot_agents_running(ws, &[("gemini", gemini)], cx);
}

/// [`shot_agents`], with the programs `programs` names by id.
pub(crate) fn shot_agents_running(
    ws: &Workspace,
    programs: &[(&str, Option<PathBuf>)],
    cx: &mut gpui_kit::App,
) {
    use glint_tools::agents::{self, AgentInfo, Agents};
    let Some(root) = ws.root(cx) else { return };
    let here = std::env::current_exe().ok();
    let program = |id: &str| {
        programs
            .iter()
            .find(|(named, _)| *named == id)
            .and_then(|(_, program)| program.clone())
            .or_else(|| here.clone())
    };
    let added = [
        (
            "github-copilot-cli",
            "GitHub Copilot",
            "GitHub",
            "npx @github/copilot 1.0.116",
        ),
        (
            "gemini",
            "Gemini CLI",
            "Google",
            "npx @google/gemini-cli 0.71.1",
        ),
        (
            "opencode",
            "OpenCode",
            "Anomaly",
            "OpenCode 2.4.2 · downloaded",
        ),
        (
            "fast-agent",
            "fast-agent",
            "fast-agent.ai",
            "uvx fast-agent-acp 0.10.66",
        ),
        // Brand colours: agents whose brands have one.
        (
            "auggie",
            "Auggie CLI",
            "Augment Code",
            "npx @augmentcode/auggie 0.37.0",
        ),
        ("kilo", "Kilo", "Kilo Code", "npx @kilocode/cli 7.2.10"),
        (
            "mistral-vibe",
            "Mistral Vibe",
            "Mistral AI",
            "uvx mistral-vibe 3.1.4",
        ),
    ]
    .into_iter()
    // fast-agent only where a scene names it (uv's card): five agents in all;
    // the brand-colour agents too.
    .filter(|(id, ..)| {
        !matches!(*id, "fast-agent" | "auggie" | "kilo" | "mistral-vibe")
            || programs.iter().any(|(named, _)| named == id)
    })
    .map(|(id, name, maker, runs)| {
        // Two have the registry's icon read (plain shapes here, one colour
        // as the registry requires); the others are drawn by a letter.
        let mark = shot_icon(&root, id)
            .map(|path| agents::Mark::Icon(path.display().to_string().into()))
            .unwrap_or_else(|| agents::monogram(name));
        let mut info = AgentInfo::added(
            glint_agent::Agent::added(id, name),
            Some(maker.into()),
            mark,
            glint_agent::acp::launch::ServerEntry {
                name: Some(name.into()),
                command: program(id).map(|path| path.display().to_string()),
                ..Default::default()
            },
        );
        info.runs = runs.into();
        info
    })
    .collect();
    let folders = glint_agent::acp::prepare::Folders {
        cache: root.join(".glint/shot-agents/cache"),
        state: root.join(".glint/shot-agents/state"),
    };
    agents::set_agents(
        Agents {
            added,
            folders: Some(folders),
            registry: String::new(),
            profiles: Vec::new(),
        },
        cx,
    );
}

/// The icon a scene keeps for the agent `id`, written into the scene's
/// folders: a plain shape in `currentColor` for two of them, as the
/// registry's icons are (not the agents' own marks).
fn shot_icon(root: &Path, id: &str) -> Option<PathBuf> {
    let shape = match id {
        "gemini" => r#"<path d="M8 1.5 14 5v6l-6 3.5L2 11V5z" fill="currentColor"/>"#,
        "auggie" => r#"<path d="M3 3h4v2H5v6h2v2H3zM13 3H9v2h2v6H9v2h4z" fill="currentColor"/>"#,
        "kilo" => r#"<rect x="2" y="2" width="12" height="12" rx="3" fill="currentColor"/>"#,
        "mistral-vibe" => {
            r#"<path d="M2 3h3v10H2zM6.5 3h3v10h-3zM11 3h3v10h-3z" fill="currentColor"/>"#
        }
        "opencode" => {
            r#"<rect x="2" y="2" width="12" height="12" rx="2" fill="none" stroke="currentColor" stroke-width="2"/><rect x="6" y="6" width="4" height="4" fill="currentColor"/>"#
        }
        _ => return None,
    };
    let path = glint_agent::icons::path(&root.join(".glint/shot-agents/cache"), id)?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(
        &path,
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{shape}</svg>"#),
    )
    .ok()?;
    Some(path)
}

/// The first chat's view.
pub(crate) fn chat_view(
    ws: &Workspace,
    cx: &App,
) -> Option<Entity<glint_agent_ui::agent::AgentView>> {
    ws.items_of::<glint_tabs::items::tools::AgentItem>(cx)
        .first()
        .map(|item| item.read(cx).tool().clone())
}

/// Opens the demo project's files: what most scenes start from.
pub(crate) fn files(open_files: &Arc<StepFn>) -> Step {
    let open_files = open_files.clone();
    step(move |ws, window, cx| open_files(ws, window, cx))
}
