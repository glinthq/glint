//! A live check of tasks on another machine: a real `ssh`, a real PC and the real `claude` there.
//!
//! ```text
//! cargo run -p glint-app --example machines_live -- <machine id> [<project folder>] [--task]
//! ```
//!
//! The machine comes from `glint.machines` in the user's settings; the project defaults to
//! the current folder and must have an `origin` the machine can reach. Step by step, as the
//! runner does it, and each step printed:
//!
//! 1. Check: `ssh` reaches the machine, its system, git and the agents' versions there.
//! 2. The project there: cloned from `origin`, or fetched.
//! 3. A worktree there on a throwaway branch `glint/live-check-<time>` from `origin/<base>`.
//! 4. Claude Code there in that worktree, over `ssh`, asked to answer one word; its answer
//!    comes back through the same stream a chat reads.
//! 5. The worktree and the branch there removed.
//!
//! With `--task`, on a machine paired by code, a `task.json` task then goes there and back:
//!
//! 6. A throwaway task is made in the project's folder of tasks and sent there. Claude Code there
//!    runs `Glint task` in the task's copy, waits, and runs it again.
//! 7. Once the first command is here, this machine may sleep: what the agent did meanwhile has to
//!    come, once, after it wakes.
//! 8. The task moves back. This pushes its branch, `glint/…-live-check`, to `origin`.
//! 9. The branch, the worktree here and the task are removed.
//!
//! It ends with `PASS` or `FAIL` and why. The full run (plan, build, review, merge) is then
//! the app's: set `glint.work.runOn` to `["<id>", "local"]`, give a task Autostart, and watch
//! it on the board.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::Session;
use glint_agent::remote::Remote;
use glint_agent::thread::EntryKind;
use glint_project::git::remote_machine;
use glint_settings::settings::MachineSettings;
use glint_settings::settings::store::{LayerKind, SettingsStore};

fn fail(why: impl std::fmt::Display) -> ! {
    println!("FAIL: {why}");
    std::process::exit(1);
}

/// How long the agent waits between its two commands: long enough for a sleep of ten minutes.
const AGENT_WAITS: Duration = Duration::from_secs(9 * 60);

/// How long the second command may take to come, the sleep of this machine included.
const COMES_WITHIN: Duration = Duration::from_secs(40 * 60);

/// Steps 6 to 9.
fn a_task_there_and_back(
    project: &Path,
    data: &Path,
    ssh: &Path,
    settings: &glint_settings::settings::GlintSettings,
    machine: &MachineSettings,
) -> Result<(), String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let config = glint_tasks::Config::new(&settings.work_folder, &[]);
    let number = glint_tasks::next_number(project, &config).map_err(|e| text(&e))?;
    let name = format!("{number:03}-live-check");
    let task = project.join(&config.folder).join(&name);
    std::fs::create_dir_all(&task).map_err(|e| text(&e))?;
    let front = "---\nstage: in-progress\nautostart: false\n---\n# Live check";
    glint_tasks::json::create(&task, number, front, None).map_err(|e| text(&e))?;
    let result = task_steps(project, data, ssh, &config, machine, number, &name);
    // 9. Clean up here, whatever the steps did. A task that is still there keeps its folder: it
    // says where its copy is.
    let document = glint_tasks::json::read(&task).map_err(|e| text(&e))?;
    if glint_tasks::guest::away(&document).is_some() {
        println!(
            "9. {} stays: the task is still on {}. Move it back in Glint, then delete it.",
            task.display(),
            machine.shown_name()
        );
        return result;
    }
    if let Some(branch) = document["branch"].as_str() {
        let repo = glint_project::git::Repository::discover(project)
            .ok()
            .flatten()
            .ok_or("the project is not a git repository")?;
        let worktree = project.join(".glint/worktrees").join(&name);
        let worktree = worktree.display().to_string();
        for args in [
            vec!["worktree", "remove", "--force", &worktree],
            vec!["branch", "-D", branch],
            vec!["push", "origin", "--delete", branch],
        ] {
            if let Err(why) = repo.run(&args) {
                println!("9. left: git {}: {why}", args.join(" "));
            }
        }
    }
    std::fs::remove_dir_all(&task).map_err(|e| text(&e))?;
    println!("9. cleaned up here");
    result
}

fn task_steps(
    project: &Path,
    data: &Path,
    ssh: &Path,
    config: &glint_tasks::Config,
    machine: &MachineSettings,
    number: u32,
    name: &str,
) -> Result<(), String> {
    use glint_pickers::machines::{self, copies};
    let text = |error: machines::Refusal| error.to_string();
    let task = project.join(&config.folder).join(name);
    let git = glint_project::git::GitOptions::default();

    // 6. There.
    let take = machines::Take {
        project: project.to_path_buf(),
        data: data.to_path_buf(),
        number,
        stage: glint_tasks::Stage::InProgress,
        config: config.clone(),
        settings: machine.clone(),
        ssh: ssh.to_path_buf(),
        branch_prefix: "glint/".into(),
        setup: None,
        locale: glint_l10n::Locale::En,
    };
    let (placed, dir) = machines::take_there(&take).map_err(text)?;
    let copy = placed.copy.clone().ok_or("no copy of the task there")?;
    println!("6. the task is there: {}", copy.folder);
    let remote = Remote {
        machine: machines::machine_of(&placed, machine, ssh),
        id: machine.id.clone(),
        name: machine.shown_name().to_owned(),
        cwd: placed.worktree.clone(),
        folder: machine.folder.clone(),
        claude: machine.claude_path.clone(),
        codex: machine.codex_path.clone(),
        session: Some(machines::new_session_id(name, "build")),
        max: machine.max_agents,
        chat: false,
    };
    let mut session = Session::new(&machines::mirror_of(&dir), "claude");
    session.set_mode(glint_agent::PermissionMode::Bypass);
    session.set_remote(Some(remote));
    session.set_task_there(&copy.folder, "builder");
    let ask = format!(
        "This is a check of Glint, change no files. The environment variable GLINT holds the path \
         of a program (`& $env:GLINT …` in PowerShell, `\"$GLINT\" …` in another shell). Run it \
         with `task step add Before`. Then wait {} seconds, in one or more commands. Then run it \
         with `task step add After`, and stop.",
        AGENT_WAITS.as_secs()
    );
    session.send(&ask, &[], Instant::now());

    let exchange = copies::Exchange {
        project,
        data,
        tasks: &config.folder,
        settings: machine,
        ssh,
        git: &git,
    };
    let steps = || -> Result<Vec<String>, String> {
        let document = glint_tasks::json::read(&task).map_err(|e| e.to_string())?;
        let steps = document["steps"].as_array().into_iter().flatten();
        let names = steps.filter_map(|step| step["text"].as_str());
        Ok(names.map(str::to_owned).collect())
    };
    let mut wait_for = |wanted: &[&str], within: Duration| -> Result<(), String> {
        // The clock of the world: this machine may sleep in between.
        let began = std::time::SystemTime::now();
        let mut asked = Instant::now();
        while steps()? != wanted {
            if began.elapsed().unwrap_or_default() > within {
                return Err(format!("the task has {:?}, not {wanted:?}", steps()?));
            }
            session.pump(Instant::now());
            session.send_due(Instant::now());
            std::thread::sleep(Duration::from_millis(50));
            if asked.elapsed() > Duration::from_secs(10) {
                asked = Instant::now();
                if let Err(why) = copies::exchange(&exchange, &placed, &dir) {
                    println!("   no exchange now: {why}");
                }
            }
        }
        Ok(())
    };
    wait_for(&["Before"], Duration::from_secs(300))?;

    // 7. The sleep.
    println!(
        "7. the first command is here. Let this machine sleep now for ten minutes, then wake it."
    );
    wait_for(&["Before", "After"], COMES_WITHIN)?;
    println!("   what was done meanwhile came, once");
    drop(session);

    // 8. Back.
    let document = glint_tasks::json::read(&task).map_err(|e| e.to_string())?;
    let job = machines::Move {
        project: project.to_path_buf(),
        data: data.to_path_buf(),
        number,
        name: name.to_owned(),
        stage: glint_tasks::Stage::InProgress,
        branch: document["branch"].as_str().map(str::to_owned),
        here: None,
        from: Some(machine.clone()),
        from_placed: Some((placed.clone(), dir.clone())),
        to: None,
        to_name: "this machine".into(),
        config: config.clone(),
        ssh_path: ssh.display().to_string(),
        worktree: glint_project::git::worktree::WorktreeSettings::default(),
        git: git.clone(),
        setup: None,
        locale: glint_l10n::Locale::En,
    };
    machines::move_task(&job).map_err(|(step, why)| format!("{step}: {why}"))?;
    let document = glint_tasks::json::read(&task).map_err(|e| e.to_string())?;
    if glint_tasks::guest::away(&document).is_some() {
        return Err("the task still says that it is there".into());
    }
    if steps()? != ["Before", "After"] {
        return Err(format!("the task came back with {:?}", steps()?));
    }
    println!("8. the task is here again, with both steps");
    Ok(())
}

fn main() {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    let with_task = args.iter().any(|arg| arg == "--task");
    args.retain(|arg| arg != "--task");
    let mut args = args.into_iter();
    let id = args.next().unwrap_or_else(|| "pc".into());
    let project = args
        .next()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();

    let mut store = SettingsStore::new();
    if let Some(paths) = glint_settings::paths::ConfigPaths::user() {
        let report = store.load_file(LayerKind::User, paths.settings());
        if !report.diagnostics.is_empty() {
            println!("note: the user settings have problems; the machine may read wrong");
        }
    }
    let settings = store.settings().glint.clone();
    let Some(machine) = settings.machines.iter().find(|m| m.id == id).cloned() else {
        fail(format!("glint.machines has no machine \"{id}\""));
    };
    let data = glint_settings::paths::data_dir().unwrap_or_else(std::env::temp_dir);
    let ssh = glint_pickers::machines::ssh_program(&settings.ssh_path);
    println!(
        "machine {} ({}), ssh {}",
        machine.shown_name(),
        machine.ssh,
        ssh.display()
    );

    // 1. Check.
    let checked = glint_pickers::machines::check(&machine, &ssh, &data);
    if let Err(why) = &checked.reached {
        fail(format!("ssh did not reach it: {why}"));
    }
    println!(
        "1. reached: {:?}; git {:?}; Claude Code {:?}; Codex {:?}",
        checked.platform, checked.git, checked.claude, checked.codex
    );
    let missing = checked.missing();
    if missing.contains(&"git") || missing.contains(&"Claude Code") {
        fail(format!("missing there: {}", missing.join(", ")));
    }
    let reached = match glint_pickers::machines::reach(&machine, &ssh, &data) {
        Ok(reached) => reached,
        Err(why) => fail(why),
    };

    // 2. The project there.
    let git = glint_project::git::GitOptions::default();
    let Some(url) = glint_pickers::machines::origin_url(&project, &git) else {
        fail(format!("{} has no origin remote", project.display()));
    };
    let remote_git = glint_pickers::machines::git_on(&reached);
    let there = match remote_machine::clone_or_fetch(&remote_git, &machine.folder, &url) {
        Ok(there) => there,
        Err(why) => fail(format!("clone or fetch there: {why}")),
    };
    println!(
        "2. project there: {} ({})",
        there.path,
        if there.cloned { "cloned" } else { "fetched" }
    );

    // 3. A worktree on a throwaway branch.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let branch = format!("glint/live-check-{stamp}");
    let worktree = reached.join(&there.path, &["..", ".glint-worktrees", "live-check"]);
    if let Err(why) =
        remote_machine::worktree_add(&remote_git, &there.path, &worktree, &branch, "origin/HEAD")
    {
        fail(format!("worktree there: {why}"));
    }
    println!("3. worktree there: {worktree} on {branch}");

    // 4. Claude Code there.
    let remote = Remote {
        machine: reached,
        id: machine.id.clone(),
        name: machine.shown_name().to_owned(),
        cwd: worktree.clone(),
        folder: machine.folder.clone(),
        claude: machine.claude_path.clone(),
        codex: machine.codex_path.clone(),
        session: None,
        max: 0,
        chat: false,
    };
    let local = std::env::temp_dir().join("glint-machines-live");
    if let Err(why) = std::fs::create_dir_all(&local) {
        fail(format!("a local folder: {why}"));
    }
    let mut session = Session::new(&local, "claude");
    session.set_remote(Some(remote));
    session.send(
        "Reply with the single word PONG and nothing else.",
        &[],
        Instant::now(),
    );
    let deadline = Instant::now() + Duration::from_secs(180);
    let answered = |session: &Session| {
        session
            .thread()
            .entries()
            .iter()
            .any(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
    };
    while !answered(&session) && !session.lost_machine() && Instant::now() < deadline {
        session.pump(Instant::now());
        session.send_due(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
    let said: Vec<String> = session
        .thread()
        .entries()
        .iter()
        .filter_map(|entry| match &entry.kind {
            EntryKind::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    let lost = session.lost_machine();
    drop(session);
    println!("4. Claude Code there said: {said:?}");

    // 5. Clean up there, whatever 4 did.
    let removed = remote_machine::worktree_remove(&remote_git, &there.path, &worktree, true);
    let deleted = remote_git.run(&there.path, ["branch", "-D", branch.as_str()]);
    println!(
        "5. cleaned up there: worktree {}, branch {}",
        if removed.is_ok() { "removed" } else { "left" },
        if deleted.is_ok() { "deleted" } else { "left" }
    );

    if lost {
        fail("the connection was lost while Claude Code ran");
    }
    if !said.iter().any(|text| text.contains("PONG")) {
        fail("no PONG came back");
    }
    if with_task && let Err(why) = a_task_there_and_back(&project, &data, &ssh, &settings, &machine)
    {
        fail(why);
    }
    println!(
        "PASS: {} runs tasks. Now the full run: \"glint.work.runOn\": [\"{id}\", \"local\"], a task with Autostart, plan → build → review → merge on the board.",
        machine.shown_name()
    );
}
