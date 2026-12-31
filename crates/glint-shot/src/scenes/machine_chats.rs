//! Ordinary chats on a paired PC. The PC is a second Glint in this process: a host on loopback with
//! its projects, git settings and agent in the sandbox. GitHub is a bare repository there.

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_agent::fake::{self, Step as Say};
use glint_agent_ui::agent::{AgentView, paired};
use glint_base::tools::Dock;
use glint_link::{Host, HostConfig, find};
use gpui_kit::{Context, Global, Window};
use serde_json::json;

use super::worktrees::worktree_edit;
use crate::demo::{Demo, git, write};
use crate::scene::{Scene, Step, chat_view, click_at, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "chat-where-pc",
    "chat-where-pc-away",
    "chat-on-pc",
    "chat-on-pc-merge",
    "chat-on-pc-away",
];

const GITHUB: &str = "https://github.com/glinthq/glint.git";
const MESSAGE: &str = "Fix the caret blink while typing";
const NAME: &str = "fix-the-caret-blink";
/// Where the button that says where the chat works is drawn over a line of two rows.
const WHERE: (f32, f32) = (1335., 796.);
/// The same over three rows: in Russian, with the dock 320 px wide.
const WHERE_HIGHER: (f32, f32) = (1335., 778.);
const CARET: &str = "crates/glint-editor/src/caret.rs";

/// What the agent makes of the caret.
const SOLID: &str = "\
/// Caret blink and glide.
pub struct Caret {
    pub visible: bool,
    pub last_typed: Option<Instant>,
}

/// How long the caret stays solid after a key.
pub const TYPING_PAUSE: Duration = Duration::from_millis(500);

impl Caret {
    /// The next beat of its blink: none while the person types.
    pub fn blink(&mut self, now: Instant) {
        let typed = self.last_typed.is_some_and(|at| now - at < TYPING_PAUSE);
        self.visible = typed || !self.visible;
    }
}
";

/// The PC of the scene that is drawn.
struct Pc(#[allow(dead_code)] Option<Host>);

impl Global for Pc {}

/// How far the chat there is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// Its agent is at work.
    Running,
    /// Its turn ended, with a commit and a file that is not committed.
    Done,
}

/// The scenes of this file.
pub(crate) fn scenes(_demo: &Demo) -> Vec<Scene> {
    let mut scenes = vec![
        fresh("chat-where-pc", {
            let mut steps = where_pc(true);
            steps.extend(opens_menu(WHERE));
            steps
        }),
        fresh("chat-where-pc-away", where_pc(false)),
        fresh("chat-on-pc", on_pc(Turn::Running)),
        fresh("chat-on-pc-done", on_pc(Turn::Done)),
        fresh("chat-on-pc-merge", {
            let mut steps = on_pc(Turn::Done);
            steps.push(with_chat(|chat, window, cx| {
                chat.open_merge_card(window, cx)
            }));
            steps.extend((0..4).map(|_| pump()));
            steps
        }),
        fresh("chat-on-pc-away", {
            let mut steps = on_pc(Turn::Running);
            // Its network is off.
            steps.push(step(|_, _, cx| cx.set_global(Pc(None))));
            steps.extend((0..6).map(|_| pump()));
            steps
        }),
    ];
    let mut copies = Vec::new();
    for base in &scenes {
        let named = |prefix: &str| -> &'static str {
            Box::leak(format!("{prefix}-{}", base.name).into_boxed_str())
        };
        let mut russian = base.clone();
        russian.name = named("ru");
        russian.locale = glint_l10n::Locale::Ru;
        let mut narrow = base.clone();
        narrow.name = named("fit-320");
        let mut both = russian.clone();
        both.name = named("fit-320-ru");
        let menu = base.name == "chat-where-pc";
        copies.push(russian);
        for (mut copy, button) in [(narrow, WHERE), (both, WHERE_HIGHER)] {
            if menu {
                // It is opened where its button is once the dock is narrow.
                copy.steps
                    .truncate(copy.steps.len() - opens_menu(WHERE).len());
            }
            copy.steps
                .push(step(|ws, _, cx| ws.set_dock_size(Dock::Right, 320., cx)));
            copy.steps.push(pump());
            if menu {
                copy.steps.extend(opens_menu(button));
            }
            copies.push(copy);
        }
    }
    scenes.extend(copies);
    scenes
}

fn fresh(name: &'static str, steps: Vec<Step>) -> Scene {
    Scene {
        fresh: true,
        ..scene(name, steps)
    }
}

/// Time for what runs on other threads and on the PC, and the chats take in what was said.
fn pump() -> Step {
    step(|ws, _, cx| {
        std::thread::sleep(Duration::from_millis(350));
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let chat = item.read(cx).tool().clone();
            chat.update(cx, |chat, cx| chat.pump(cx));
        }
    })
}

fn with_chat(act: fn(&mut AgentView, &mut Window, &mut Context<AgentView>)) -> Step {
    step(move |ws, window, cx| {
        if let Some(chat) = chat_view(ws, cx) {
            chat.update(cx, |chat, cx| act(chat, window, cx));
        }
    })
}

/// Opens the menu that says where the chat works, whose button is at `button`.
fn opens_menu(button: (f32, f32)) -> [Step; 2] {
    [click_at(button.0, button.1), pump()]
}

/// A blank chat that goes to the PC, beside which there is a laptop that is off. Without `answers`
/// the PC itself is off.
fn where_pc(answers: bool) -> Vec<Step> {
    let mut steps = vec![
        paired_pc(Turn::Done),
        step(|ws, window, cx| ws.open_agent_chat(window, cx)),
    ];
    if !answers {
        steps.push(step(|_, _, cx| {
            cx.set_global(Pc(None));
            if let Some(watch) = paired::watch(cx) {
                watch.update(cx, |watch, _| watch.changed("pc"));
            }
        }));
    }
    steps.push(with_chat(|chat, window, cx| {
        chat.pick_machine("pc", cx);
        chat.insert_into_prompt(MESSAGE, window, cx);
    }));
    steps.extend((0..6).map(|_| pump()));
    steps
}

/// A chat on the PC, whose agent is as far as `turn` says.
fn on_pc(turn: Turn) -> Vec<Step> {
    let mut steps = vec![
        // Nothing here waits for a commit, so that the work can be merged.
        step(|ws, _, cx| {
            let Some(root) = ws.root(cx) else { return };
            for args in [&["add", "-A"][..], &["commit", "-qm", "Smooth scrolling"]] {
                if let Err(error) = git(&root, args) {
                    eprintln!("the scene's project: {error}");
                }
            }
            if let Some(project) = ws.project().cloned() {
                project.update(cx, |project, cx| project.refresh_git(cx));
            }
        }),
        paired_pc(turn),
        step(|ws, window, cx| ws.open_agent_chat(window, cx)),
        with_chat(|chat, _, cx| chat.pick_machine("pc", cx)),
        pump(),
        pump(),
        with_chat(|chat, _, cx| chat.send(MESSAGE, cx)),
    ];
    // A clone, a worktree, the agent and the read of its work.
    steps.extend((0..14).map(|_| pump()));
    steps
}

/// Pairs this Glint with a PC that has the project's `main`. Its agent is a stand-in.
fn paired_pc(turn: Turn) -> Step {
    step(move |ws, _, cx| {
        let Some(root) = ws.root(cx) else { return };
        match pair(&root, turn) {
            Ok((host, settings)) => {
                cx.set_global(Pc(Some(host)));
                glint_base::config::set_user_settings_text(&settings, cx);
                if let Some(watch) = paired::watch(cx) {
                    watch.update(cx, |watch, _| {
                        watch.changed("pc");
                        watch.changed("laptop");
                    });
                }
            }
            Err(error) => eprintln!("the scene's PC: {error}"),
        }
    })
}

fn pair(root: &Path, turn: Turn) -> anyhow::Result<(Host, String)> {
    let home = root.with_file_name("home-pc");
    let github = home.join("github.git");
    std::fs::create_dir_all(&home)?;
    // What is on GitHub: the project as it was committed. The rest stays here.
    let bare = github.display().to_string();
    git(root, &["clone", "-q", "--bare", ".", &bare])?;
    git(root, &["remote", "add", "origin", GITHUB])?;
    git(
        root,
        &["update-ref", "refs/remotes/origin/main", "refs/heads/main"],
    )?;

    write(
        &home,
        "gitconfig",
        &format!(
            "[user]\n\tname = Home PC\n\temail = pc@example.invalid\n\
             [url \"{bare}\"]\n\tinsteadOf = {GITHUB}\n"
        ),
    )?;
    let own = std::env::var_os("PATH").unwrap_or_default();
    let real = glint_platform::find_executable("git").unwrap_or_else(|| PathBuf::from("git"));
    program(
        &home.join("bin/git"),
        &format!(
            "#!/bin/sh\nGIT_CONFIG_GLOBAL='{}' GIT_CONFIG_NOSYSTEM=1 exec '{}' \"$@\"\n",
            home.join("gitconfig").display(),
            real.display()
        ),
    )?;
    let path = std::iter::once(home.join("bin")).chain(std::env::split_paths(&own));

    let work = home.join("glint-work");
    std::fs::create_dir_all(&work)?;
    let mut config = HostConfig::new(home.join("state"), "Home PC", work.display().to_string());
    config.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    config.port = 0;
    config.announce = false;
    config.session_log = home.join("sessions");
    config.path = Some(std::env::join_paths(path)?);
    config.sensor = Arc::new(|| (glint_platform::load::Load::default(), None));
    let host = Host::start(config)?;

    let data = glint_base::persistence::data_dir()
        .ok_or_else(|| anyhow::anyhow!("no folder for the data"))?;
    let (code, _) = host.new_code()?;
    let found = find::Found {
        name: "Home PC".into(),
        addresses: vec![(Ipv4Addr::LOCALHOST, host.port()).into()],
        key: Some(host.key()),
        via: find::Via::Local,
    };
    let connected = glint_base::link::connect_by_code(&data, &code, &[found], &[])?;
    let mut entry = glint_base::link::entry(&connected.settings);
    entry["id"] = json!("pc");
    entry["claudePath"] = json!(agent(&home, &work, turn)?);
    let laptop = json!({
        "id": "laptop", "name": "Old laptop", "kind": "link", "key": "5c".repeat(32),
        "addresses": ["127.0.0.1:9"], "folder": "~/glint-work", "maxAgents": 1,
    });
    let settings = json!({ "glint.machines": [entry, laptop] });
    Ok((host, settings.to_string()))
}

/// The stand-in Claude Code of the PC.
fn agent(home: &Path, work: &Path, turn: Turn) -> anyhow::Result<String> {
    const GIT: &str = "git -c user.name=Agent -c user.email=agent@example.invalid";
    write(home, "solid.rs", SOLID)?;
    let worktree = work.join("glint/.glint/worktrees").join(NAME);
    let mut steps = vec![
        Say::Read,
        fake::initialized(),
        fake::session_started("shot-pc"),
        Say::Read,
    ];
    steps.extend(worktree_edit(&worktree, CARET, "being written"));
    steps.push(Say::Shell(format!(
        "cp '{}' {CARET} && {GIT} commit -qam 'Keep the caret solid while typing'",
        home.join("solid.rs").display()
    )));
    steps.push(Say::Write {
        path: "crates/glint-editor/src/beat.rs".into(),
        text: "//! The beat of the caret, shared by every view.".into(),
    });
    match turn {
        Turn::Running => steps.push(Say::Wait("never".into())),
        Turn::Done => {
            let text = "The caret stays solid while you type and blinks again after 500 ms.";
            let message = json!({"id": "m3", "content": [{"type": "text", "text": text}]});
            let message = json!({"type": "assistant", "message": message});
            steps.push(Say::Say(message.to_string()));
            let result = json!({"type": "result", "subtype": "success", "is_error": false,
                "duration_ms": 2_460_000});
            steps.push(Say::Say(result.to_string()));
        }
    }
    let script = fake::write(&home.join("agent"), &steps)?;
    Ok(script.display().to_string())
}

/// Writes a program, a shell script.
fn program(path: &Path, script: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, script)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}
