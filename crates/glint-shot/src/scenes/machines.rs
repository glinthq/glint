//! Agents and tasks on another machine, and this one as a host.

use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_agent::Agent;
use glint_app::workspace::Workspace;
use glint_base::tools::ToolId;
use glint_pickers::account::Account;
use glint_pickers::machine_setup::{Found, Origin, Program, Reach, Report, Who};
use glint_work::host::work_asks::*;
use gpui_kit::App;

use super::work::make_work_tasks;
use crate::demo::Demo;
use crate::scene::{Scene, Step, StepFn, click_on, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    // Agents on another machine.
    "machines",
    "machines-code",
    "machines-setup",
    "machines-setup-install",
    "machines-setup-failed",
    "machines-setup-sign-in",
    "host-code",
    "work-on-pc",
    "work-on-pc-away",
    "work-where-reasons",
    "remote-file",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = Vec::new();
    // Tasks on a paired PC.
    for (name, shot, locale) in [
        ("send-where", SendShot::Where, glint_l10n::Locale::En),
        ("send-away", SendShot::Away, glint_l10n::Locale::En),
        ("send-move", SendShot::Move, glint_l10n::Locale::En),
        ("send-filter", SendShot::Filter, glint_l10n::Locale::En),
        ("send-list", SendShot::List, glint_l10n::Locale::En),
        ("send-status", SendShot::Status, glint_l10n::Locale::En),
        ("ru-send-where", SendShot::Where, glint_l10n::Locale::Ru),
        (
            "work-where-reasons",
            SendShot::Reasons,
            glint_l10n::Locale::En,
        ),
        (
            "ru-work-where-reasons",
            SendShot::Reasons,
            glint_l10n::Locale::Ru,
        ),
        (
            "work-where-loop",
            SendShot::LoopReasons,
            glint_l10n::Locale::En,
        ),
        (
            "work-on-pc-away",
            SendShot::NoAnswer,
            glint_l10n::Locale::En,
        ),
    ] {
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, send_steps(shot, locale))
        });
    }
    // The list of Where of a task that runs on the PC: "Move to" over the machines.
    for (name, locale) in [
        ("send-where-list", glint_l10n::Locale::En),
        ("ru-send-where-list", glint_l10n::Locale::Ru),
    ] {
        let mut steps = send_steps(SendShot::Where, locale);
        steps.extend([click_on("task-where"), step(|_, _, _| {})]);
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, steps)
        });
    }
    scenes.extend(page_scenes(open_files));
    scenes.extend(machine_scenes(open_files));
    scenes
}

/// The settings of the scenes of other machines: the agent profiles, a PC paired by code and an old
/// laptop over SSH, and Auto, which may start tasks on the PC and here.
pub(super) const MACHINE_SETTINGS: &str = r#"{
    "glint.agent.profiles": [
        {"id": "work", "name": "Claude · work", "agent": "claude", "model": "opus"},
        {"id": "personal", "name": "Claude · personal", "agent": "claude"},
        {"id": "codex-team", "name": "Codex · team", "agent": "codex"}
    ],
    "glint.machines": [
        {"id": "pc", "name": "Home PC", "kind": "link", "key": "5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c",
         "addresses": ["192.168.1.20:47107"], "folder": "D:/glint-work", "maxAgents": 4},
        {"id": "laptop", "name": "Old laptop", "ssh": "laptop", "folder": "~/glint-work", "maxAgents": 1}
    ],
    "glint.work.runOn": ["pc", "local"]
}"#;

/// The Machines page and the pages beside it.
#[derive(Clone, Copy, PartialEq)]
enum PageShot {
    /// The page: this computer, a PC that is ready and selected, a laptop that does not answer.
    Machines,
    /// The code of a computer nearby, half typed; nothing is paired yet.
    Code,
    /// What is left on the PC: one thing.
    Setup,
    /// The same where tasks run with Codex: Claude Code is on neither computer, and only Codex's
    /// sign-in is left.
    SetupCodex,
    /// An installer that runs there.
    Install,
    /// An installer that did not work.
    InstallFailed,
    /// A sign-in there: its page is open in this computer's browser and gives a code to type here.
    SignIn,
    /// Add over SSH, with the hosts of `~/.ssh/config`.
    Ssh,
    /// The other computer's page: the switch is on and the code is shown.
    HostCode,
    /// The same page later: a Glint is paired, and agents wait while somebody is at the computer.
    HostPaired,
}

/// The pages of machines in English and in Russian, on macOS, Windows and Linux.
fn page_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_l10n::Locale::{En, Ru};
    use glint_platform::Platform::{Linux, Mac, Windows};
    let all: [(PageShot, &[(&'static str, _, _)]); 10] = [
        (
            PageShot::Machines,
            &[
                ("machines", Mac, En),
                ("win-machines", Windows, En),
                ("linux-machines", Linux, En),
                ("ru-machines", Mac, Ru),
            ],
        ),
        (
            PageShot::Code,
            &[
                ("machines-code", Mac, En),
                ("win-machines-code", Windows, En),
                ("linux-machines-code", Linux, En),
                ("ru-machines-code", Mac, Ru),
            ],
        ),
        (
            PageShot::Setup,
            &[
                ("machines-setup", Mac, En),
                ("win-machines-setup", Windows, En),
                ("linux-machines-setup", Linux, En),
                ("ru-machines-setup", Mac, Ru),
            ],
        ),
        (
            PageShot::SetupCodex,
            &[
                ("machines-setup-codex", Mac, En),
                ("ru-machines-setup-codex", Mac, Ru),
            ],
        ),
        (
            PageShot::Install,
            &[
                ("machines-setup-install", Mac, En),
                ("ru-machines-setup-install", Mac, Ru),
            ],
        ),
        (
            PageShot::InstallFailed,
            &[
                ("machines-setup-failed", Mac, En),
                ("ru-machines-setup-failed", Mac, Ru),
            ],
        ),
        (
            PageShot::SignIn,
            &[
                ("machines-setup-sign-in", Mac, En),
                ("ru-machines-setup-sign-in", Mac, Ru),
            ],
        ),
        (
            PageShot::Ssh,
            &[("machines-ssh", Mac, En), ("ru-machines-ssh", Mac, Ru)],
        ),
        (
            PageShot::HostCode,
            &[
                ("host-code", Mac, En),
                ("win-host-code", Windows, En),
                ("linux-host-code", Linux, En),
                ("ru-host-code", Mac, Ru),
                ("win-ru-host-code", Windows, Ru),
            ],
        ),
        (
            PageShot::HostPaired,
            &[
                ("win-host-paired", Windows, En),
                ("win-ru-host-paired", Windows, Ru),
            ],
        ),
    ];
    let mut scenes = Vec::new();
    for (shot, named) in all {
        for (name, platform, locale) in named {
            scenes.push(Scene {
                platform: *platform,
                locale: *locale,
                ..scene(name, page_steps(shot, open_files))
            });
        }
    }
    scenes
}

/// The steps that open the page of `shot`. Everything on it is stood in for: nothing is asked of
/// a machine or looked for on the network.
fn page_steps(shot: PageShot, open_files: &Arc<StepFn>) -> Vec<Step> {
    let files = open_files.clone();
    let mut steps = vec![
        step(move |ws, window, cx| files(ws, window, cx)),
        step(move |_, _, cx| {
            let settings = match shot {
                PageShot::Code => "{}",
                PageShot::HostCode => {
                    r#"{ "glint.host.enabled": true, "glint.host.background": true, "glint.host.folder": "~/GlintWork" }"#
                }
                PageShot::HostPaired => {
                    r#"{ "glint.host.enabled": true, "glint.host.background": true, "glint.host.onlyWhenIdle": true, "glint.host.folder": "D:\\GlintWork" }"#
                }
                _ => MACHINE_SETTINGS,
            };
            let codex =
                MACHINE_SETTINGS.replacen('{', r#"{ "glint.agent.defaultAgent": "codex","#, 1);
            let settings = if shot == PageShot::SetupCodex {
                &codex
            } else {
                settings
            };
            glint_base::config::set_user_settings_text(settings, cx);
        }),
        step(move |ws, window, cx| match shot {
            PageShot::HostCode | PageShot::HostPaired => {
                let code = (shot == PageShot::HostCode).then(|| ("482913".to_owned(), 581));
                let paired = glint_app::hosting::Paired {
                    key: "5c".repeat(32),
                    name: "Anna's MacBook Pro".into(),
                    last_seen: seconds_now().saturating_sub(180),
                    agents: 2,
                };
                glint_app::hosting::stand_in(
                    glint_app::hosting::HostState {
                        listening: true,
                        code,
                        paired: if shot == PageShot::HostPaired {
                            vec![paired]
                        } else {
                            Vec::new()
                        },
                        ..Default::default()
                    },
                    cx,
                );
                ws.stand_in_link_page(Vec::new(), None);
                ws.open_host_page(window, cx);
            }
            PageShot::Ssh => {
                let hosts = ["build-server", "home-pc", "laptop"];
                ws.stand_in_link_page(hosts.map(str::to_owned).to_vec(), None);
                ws.open_ssh_page(None, window, cx);
            }
            _ => {
                let nearby: &[&str] = match shot {
                    PageShot::Code => &["Home PC"],
                    _ => &[],
                };
                ws.stand_in_machines(reports(shot, glint_theme::platform(cx)), nearby);
                ws.open_machines(Some("pc"), window, cx);
                if shot == PageShot::Code
                    && let Some(page) = ws.machines_page()
                {
                    page.update(cx, |page, cx| page.set_query("482 91", window, cx));
                }
                if matches!(shot, PageShot::Install | PageShot::InstallFailed) {
                    let failed = shot == PageShot::InstallFailed;
                    let shown = installing(failed, glint_ui::locale(cx));
                    ws.stand_in_setup("pc", Some(shown), None, window, cx);
                }
            }
        }),
        step(|_, _, _| {}),
    ];
    if matches!(
        shot,
        PageShot::Setup
            | PageShot::SetupCodex
            | PageShot::Install
            | PageShot::InstallFailed
            | PageShot::SignIn
    ) {
        steps.push(click_on("machines-check"));
        steps.push(step(|_, _, _| {}));
    }
    if shot == PageShot::SignIn {
        steps.push(step(|ws, window, cx| {
            let page = glint_pickers::setup_card::SignInStep::Page {
                url: "https://claude.ai/oauth/authorize?code=true".into(),
                code: None,
            };
            ws.stand_in_setup("pc", None, Some(("claude".into(), page)), window, cx);
        }));
        steps.push(step(|_, _, _| {}));
    }
    steps
}

/// What the machines of [`MACHINE_SETTINGS`] answered: this computer and the PC, and that the
/// laptop does not answer.
fn reports(shot: PageShot, platform: glint_platform::Platform) -> HashMap<String, Report> {
    let who = |key: &str, agent, name: Option<&str>| Who {
        key: key.into(),
        agent,
        name: name.map(str::to_owned),
    };
    let claude = |account| (who("claude", Agent::Claude, None), account);
    let codex = |account| (who("codex", Agent::Codex, None), account);
    let signed_in = |email: &str| Account::SignedIn(email.into());
    let here = Report {
        reach: Reach::Online,
        git: Found::Yes,
        claude: Found::Yes,
        codex: Found::Yes,
        accounts: vec![
            claude(signed_in("anna@example.com · max")),
            codex(signed_in("Logged in using ChatGPT")),
        ],
        origin: Origin::NoProject,
        platform: Some(platform),
        ..Report::default()
    };
    if shot == PageShot::SetupCodex {
        // Neither computer has Claude Code.
        let without = |codex_account| Report {
            claude: Found::No,
            accounts: vec![claude(Account::Unknown), codex(codex_account)],
            ..here.clone()
        };
        let there = Report {
            platform: Some(glint_platform::Platform::Windows),
            origin: Origin::Reads {
                host: Some("github.com".into()),
            },
            ..without(Account::SignedOut)
        };
        let here = without(signed_in("Logged in using ChatGPT"));
        return HashMap::from([("local".into(), here), ("pc".into(), there)]);
    }
    let account = match shot {
        PageShot::Setup | PageShot::Install | PageShot::InstallFailed | PageShot::SignIn => {
            Account::SignedOut
        }
        _ => signed_in("anna@example.com · max"),
    };
    let there = Report {
        platform: Some(glint_platform::Platform::Windows),
        codex: if shot == PageShot::Machines {
            Found::Yes
        } else {
            Found::No
        },
        accounts: vec![claude(account), codex(signed_in("Logged in using ChatGPT"))],
        origin: Origin::Reads {
            host: Some("github.com".into()),
        },
        ..here.clone()
    };
    let laptop = Report {
        reach: Reach::Unreachable(
            "ssh: connect to host laptop port 22: Operation timed out".into(),
        ),
        ..Report::default()
    };
    HashMap::from([
        ("local".into(), here),
        ("pc".into(), there),
        ("laptop".into(), laptop),
    ])
}

/// Now, in seconds since 1970.
fn seconds_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The installer of Codex on the PC, at work or `failed`.
fn installing(failed: bool, locale: glint_l10n::Locale) -> glint_pickers::setup_card::Installing {
    let lines = if failed {
        [
            "npm error code ENOTFOUND",
            "npm error network request to https://registry.npmjs.org/@openai%2fcodex failed",
        ]
    } else {
        [
            "npm http fetch GET 200 https://registry.npmjs.org/@openai%2fcodex 412ms",
            "npm http fetch GET 200 https://registry.npmjs.org/@openai/codex/-/codex.tgz 3108ms",
        ]
    };
    let error = glint_pickers::machine_setup::InstallError::Code(1);
    glint_pickers::setup_card::Installing {
        program: Program::Codex,
        lines: lines.map(str::to_owned).to_vec(),
        failed: failed.then(|| error.text(locale)),
    }
}

/// A task's card and chat on the PC; a file of the PC read-only.
fn machine_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let settings =
        || step(|_, _, cx| glint_base::config::set_user_settings_text(MACHINE_SETTINGS, cx));
    vec![
        // On a project of its own, as the other scenes with tasks: no later scene shows these.
        Scene {
            fresh: true,
            ..scene("work-on-pc", work_on_pc_steps())
        },
        scene(
            "remote-file",
            vec![
                files(),
                settings(),
                step(|ws, window, cx| {
                    // A stand-in `ssh` whose "machine" is a folder of the sandbox.
                    let Some(data) = glint_base::persistence::data_dir() else {
                        return;
                    };
                    let home = data.join("pc-home");
                    let file = home.join("glint-work/.glint-worktrees/glint/068-runner/crates/glint-tasks/src/runner.rs");
                    if let Some(parent) = file.parent() {
                        std::fs::create_dir_all(parent).ok();
                    }
                    std::fs::write(&file, REMOTE_FILE_TEXT).ok();
                    let Ok(ssh) = glint_platform::remote::stand_in_ssh(&data.join("pc-bin"), &home)
                    else {
                        return;
                    };
                    let machine = glint_platform::remote::Machine {
                        ssh,
                        target: "anna@100.64.0.7".into(),
                        platform: glint_platform::Platform::Linux,
                        shell: glint_platform::remote::Shell::Posix,
                        carrier: glint_platform::remote::Carrier::Ssh,
                    };
                    let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
                        return;
                    };
                    ws.open_remote_file(
                        machine,
                        "Home PC".into(),
                        file.display().to_string(),
                        root.join("crates/glint-tasks/src/runner.rs"),
                        None,
                        window,
                        cx,
                    );
                }),
                // The file comes over the stand-in `ssh`, off the main thread.
                step(|_, _, _| std::thread::sleep(Duration::from_millis(400))),
                step(|_, _, _| {}),
            ],
        ),
    ]
}

/// What `remote-file` shows of the PC's file.
const REMOTE_FILE_TEXT: &str = "//! Which tasks the runner takes next.\n\n\
use std::collections::HashSet;\n\n\
/// Why a runnable task waits.\n\
pub enum Wait {\n    /// Every slot is taken: the limit.\n    Limit(usize),\n    /// A task in its `after` is not done.\n    After(u32),\n}\n";

/// `work-on-pc`: the board with 068 on the PC (its card says so), its panel's Roles, and a
/// chat set to run there.
fn work_on_pc_steps() -> Vec<Step> {
    let mut steps = vec![
        step(|_, _, cx| glint_base::config::set_user_settings_text(MACHINE_SETTINGS, cx)),
        step(move |ws, window, cx| {
            let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
                return;
            };
            if let Err(err) = make_work_tasks(&root) {
                eprintln!("work tasks: {err}");
            }
            if let Err(err) = place_on_pc(&root, "068-runner") {
                eprintln!("068 on the PC: {err}");
            }
            ws.pause_runner();
            ws.focus_tool(ToolId::Work, window, cx);
            ws.focus_tool(ToolId::Task, window, cx);
            ws.open_board(window, cx);
            ws.read_work(cx);
        }),
    ];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(|ws, window, cx| {
        ws.show_task(68, window, cx);
        ws.open_agent_chat(window, cx);
        let machine = glint_platform::remote::Machine {
            ssh: PathBuf::from("ssh"),
            target: "anna@100.64.0.7".into(),
            platform: glint_platform::Platform::Windows,
            shell: glint_platform::remote::Shell::PowerShell,
            carrier: glint_platform::remote::Carrier::Ssh,
        };
        let remote = glint_agent::remote::Remote {
            machine,
            id: "pc".into(),
            name: "Home PC".into(),
            cwd: r"D:\glint-work\.glint-worktrees\glint\068-runner".into(),
            folder: "D:/glint-work".into(),
            claude: String::new(),
            codex: String::new(),
            session: None,
            max: 0,
            chat: false,
        };
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            let remote = remote.clone();
            view.update(cx, |view, cx| view.set_machine(remote, cx));
        }
    }));
    steps.push(step(|_, _, _| {}));
    steps
}

/// Moves the task `name` of `root` onto the PC, as the runner leaves it: its record and the
/// mirror of its folder there, under Glint's data folder; nothing goes over SSH.
fn place_on_pc(root: &Path, name: &str) -> Result<(), Box<dyn Error>> {
    let data = glint_base::persistence::data_dir().ok_or("no data folder")?;
    let placed = glint_pickers::machines::Placed {
        machine: "pc".into(),
        task: name.into(),
        branch: format!("glint/{name}"),
        project: r"D:\glint-work\glint".into(),
        worktree: format!(r"D:\glint-work\.glint-worktrees\glint\{name}"),
        shell: "windows:powershell".into(),
        copy: None,
        unfinished: false,
    };
    let dir = glint_pickers::machines::task_dir(&data, root, name);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join(glint_pickers::machines::RECORD),
        serde_json::to_string_pretty(&placed)?,
    )?;
    let mirror = glint_pickers::machines::mirror_of(&dir)
        .join("tasks")
        .join(name);
    std::fs::create_dir_all(&mirror)?;
    std::fs::write(
        mirror.join("task.md"),
        format!(
            "---\nstage: in-progress\nbranch: glint/{name}\ncreated: 2026-12-14\n---\n# Runner and gates\n"
        ),
    )?;
    Ok(())
}

/// What a scene of sending tasks to a PC shows: tasks on the paired "Home PC".
#[derive(Clone, Copy, PartialEq)]
enum SendShot {
    /// The panel on 066, which runs on Home PC: Where, the fourth row of Roles, with Move to….
    Where,
    /// The board: 066's turn ended on Home PC while this Mac was away.
    Away,
    /// The panel on 066 after a move to this Mac failed at its first step.
    Move,
    /// The board filtered to Home PC, with the per-machine Agents chip.
    Filter,
    /// The List with its Where column.
    List,
    /// The status bar with both machines, Home PC in use.
    Status,
    /// The menu of Where on a new task, with a laptop that has no Glint.
    Reasons,
    /// The same on a task that works in rounds.
    LoopReasons,
    /// The board and the panel on a task there while Home PC does not answer.
    NoAnswer,
}

/// The settings of the scenes of sending tasks to a PC: one PC paired by code.
const SEND_SETTINGS: &str = r#"{ "glint.machines": [{ "id": "pc", "name": "Home PC", "kind": "link",
    "key": "5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c", "addresses": ["192.168.1.20:47107"], "folder": "~/GlintWork",
    "maxAgents": 4 }] }"#;

/// Tasks in `task.json`: 071 a new one, 072 one that works in rounds, 073 one an agent builds.
fn make_new_tasks(root: &Path) -> Result<(), Box<dyn Error>> {
    for (number, name, stage, title) in [
        (71, "071-dark-icons", "plan", "Icons for the dark theme"),
        (72, "072-green-tests", "plan", "Make the tests green"),
        (73, "073-quiet-log", "in-progress", "A quieter log"),
    ] {
        let dir = root.join("tasks").join(name);
        std::fs::create_dir_all(&dir)?;
        let text = format!("---\nstage: {stage}\ncreated: 2026-12-14\n---\n# {title}");
        glint_tasks::json::create(&dir, number, &text, None)?;
        if number == 73 {
            // An agent built it for a while before the machine went away.
            glint_tasks::json::update(&dir, |document| {
                document["chats"] = serde_json::json!([{
                    "id": "c-1", "agent": "claude", "role": "builder", "session": "away-73"
                }]);
                Ok(())
            })?;
        }
        if number == 72 {
            glint_tasks::json::update(&dir, |document| {
                document["loop"] = serde_json::json!({
                    "check": "cargo test", "rounds": 20, "state": "running", "why": null, "log": []
                });
                Ok(())
            })?;
        }
    }
    Ok(())
}

fn send_steps(shot: SendShot, locale: glint_l10n::Locale) -> Vec<Step> {
    use glint_tabs::items::work::BoardItem;
    use glint_work_ui::{Away, MachineCount, MoveFailed};
    use std::collections::HashMap;
    let board = |ws: &Workspace, cx: &App| {
        ws.items_of::<BoardItem>(cx)
            .first()
            .map(|item| item.read(cx).board().clone())
    };
    let mut steps = vec![step(move |ws, window, cx| {
        glint_base::config::set_user_settings_text(SEND_SETTINGS, cx);
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if let Err(err) = make_work_tasks(&root) {
            eprintln!("work tasks: {err}");
        }
        let new = matches!(
            shot,
            SendShot::Reasons | SendShot::LoopReasons | SendShot::NoAnswer
        );
        if new && let Err(err) = make_new_tasks(&root) {
            eprintln!("new tasks: {err}");
        }
        // The scenes draw tasks; no agent starts for them.
        ws.pause_runner();
        ws.focus_tool(ToolId::Task, window, cx);
        ws.open_board(window, cx);
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| {
        let in_use = shot == SendShot::Status;
        let machines = vec![
            MachineCount {
                id: "local".into(),
                // As Glint names this machine, in the scene's language.
                name: glint_l10n::tr!(locale, "This Mac").to_string(),
                running: 1,
                limit: 2,
                in_use: false,
                has_glint: true,
            },
            MachineCount {
                id: "pc".into(),
                name: "Home PC".into(),
                running: 1,
                limit: 4,
                in_use,
                has_glint: true,
            },
        ];
        let mut machines = machines;
        if matches!(shot, SendShot::Reasons | SendShot::LoopReasons) {
            machines.push(MachineCount {
                id: "laptop".into(),
                name: "Old laptop".into(),
                running: 0,
                limit: 1,
                in_use: false,
                has_glint: false,
            });
        }
        let mut away = HashMap::new();
        if shot == SendShot::Away {
            away.insert(
                66,
                Away {
                    machine: "Home PC".into(),
                    since: std::time::SystemTime::now() - Duration::from_secs(50 * 60),
                },
            );
        }
        let mut moves = HashMap::new();
        if shot == SendShot::Move {
            moves.insert(
                66,
                MoveFailed {
                    to: "This Mac".into(),
                    step: "Commit and push the branch".into(),
                    why: "origin refused the push: the branch moved on there.".into(),
                },
            );
        }
        if shot == SendShot::NoAnswer {
            let note = glint_work_ui::RunNote::NoAnswer {
                machine: "Home PC".into(),
                as_of: Some(std::time::SystemTime::now() - Duration::from_secs(12 * 60)),
            };
            ws.show_runner_state(HashMap::from([(73, note)]), HashMap::new(), (1, 6), cx);
        }
        let on: &[(u32, &str)] = match shot {
            SendShot::NoAnswer => &[(73, "pc")],
            _ => &[(66, "pc")],
        };
        ws.show_places(on, machines, away, moves, HashMap::new(), cx);
        match shot {
            SendShot::Where | SendShot::Move => ws.show_task(66, window, cx),
            SendShot::Reasons => ws.show_task(71, window, cx),
            SendShot::LoopReasons => ws.show_task(72, window, cx),
            SendShot::NoAnswer => ws.show_task(73, window, cx),
            SendShot::Away | SendShot::Status => {
                if let Some(board) = board(ws, cx) {
                    board.update(cx, |board, cx| board.select(66, cx));
                }
            }
            SendShot::Filter => {
                if let Some(board) = board(ws, cx) {
                    board.update(cx, |board, cx| {
                        board.select(66, cx);
                        board.set_filter(
                            glint_work_ui::BoardFilter {
                                machine: Some("pc".into()),
                                ..Default::default()
                            },
                            window,
                            cx,
                        );
                    });
                }
            }
            SendShot::List => {
                if let Some(board) = board(ws, cx) {
                    board.update(cx, |board, cx| {
                        board.select(66, cx);
                        board.set_mode(glint_work_ui::BoardViewMode::List, cx);
                    });
                }
            }
        }
    }));
    steps.push(step(|_, _, _| {}));
    if matches!(shot, SendShot::Reasons | SendShot::LoopReasons) {
        steps.push(click_on("task-where"));
        steps.push(step(|_, _, _| {}));
    }
    steps.push(step(|_, _, _| {}));
    steps
}
