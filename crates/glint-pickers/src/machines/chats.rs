//! An ordinary chat on a machine paired by code: its worktree is made there from its branch on
//! `origin`, and what runs there of this computer's chats is counted and cleared up.
//!
//! Every function here is blocking and goes over the network.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glint_agent::remote::Remote;
use glint_agent::remote_chat::{self, IDLE_FOR, There};
use glint_agent_ui::agent::paired::{Machines, MadeThere, Making, Refused, TakeThere};
use glint_link::wire::SessionInfo;
use glint_platform::remote::{self, Machine};
use glint_project::git::Repository;
use glint_project::git::remote_machine::{self, Git};
use glint_project::git::remote_work;
use glint_project::git::worktree::name_from_message;
use glint_settings::settings::{MachineKind, MachineSettings};
use glint_tasks::fix::Step;

use super::{
    Refusal, SetUp, clone_refused, git_on, machine_lock, origin_url, ping, reach, remote_for,
    sessions_there, setup_there, task_worktree_there, worktree_path,
};

/// The folder in Glint's data folder with the records of chats on other machines.
const RECORDS: &str = "machine-chats";

/// How many numbered names are tried for a worktree.
const MAX_TRIES: usize = 1000;

/// Where the records of chats on other machines are; `None` without a data folder.
pub fn records() -> Option<PathBuf> {
    glint_base::persistence::data_dir().map(|data| data.join(RECORDS))
}

/// The app's way to the machines, for its chats.
#[derive(Clone, Copy, Debug, Default)]
pub struct Paired;

impl Paired {
    /// Itself, as the chats take it.
    pub fn shared() -> Arc<dyn Machines> {
        Arc::new(Paired)
    }
}

impl From<Refusal> for Refused {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Unreachable(why) => {
                log::info!("machines: no answer: {why}");
                Refused::Away
            }
            Refusal::VersionsDiffer(theirs) => Refused::OtherVersion(theirs),
            other => Refused::Step(other.to_string()),
        }
    }
}

impl Machines for Paired {
    fn records(&self) -> Option<PathBuf> {
        records()
    }

    fn remote(&self, settings: &MachineSettings) -> Result<Remote, Refused> {
        Ok(remote_of(settings, reached(settings)?))
    }

    fn chats_there(&self, settings: &MachineSettings) -> Result<Vec<String>, Refused> {
        Ok(chats_of(&sessions_there(&reached(settings)?)?))
    }

    fn take(&self, take: &TakeThere, say: &dyn Fn(Making)) -> Result<MadeThere, Refused> {
        take_steps(take, say).map_err(|refusal| refusal.on(&take.machine).into())
    }

    fn drop_worktree(&self, settings: &MachineSettings, there: &There) {
        match reached(settings) {
            Ok(machine) => drop_made(&git_on(&machine), there),
            Err(refusal) => log::warn!(
                "machines: {} stays on {}: {refusal}",
                there.worktree,
                there.name
            ),
        }
    }

    fn end_chat(&self, settings: &MachineSettings, chat: &str) -> Result<(), Refused> {
        let machine = reached(settings)?;
        for session in sessions_there(&machine)? {
            if remote_chat::record_of(&session.id) == Some(chat) {
                machine.end_session(&session.id).map_err(Refusal::from)?;
            }
        }
        Ok(())
    }
}

/// The machine, if it is paired by code.
fn reached(settings: &MachineSettings) -> Result<Machine, Refusal> {
    if settings.kind != MachineKind::Link {
        return Err(Refusal::NoGlint);
    }
    let data = glint_base::persistence::data_dir()
        .ok_or_else(|| Refusal::Failed("Glint has no folder for its data.".into()))?;
    reach(settings, std::path::Path::new(""), &data)
}

/// The chats whose agent runs in one of `sessions`, by their records.
pub fn chats_of(sessions: &[SessionInfo]) -> Vec<String> {
    let run = sessions.iter().filter(|session| session.exited.is_none());
    run.filter_map(|session| Some(remote_chat::record_of(&session.id)?.to_owned()))
        .collect()
}

/// How a chat's agent is started on `machine`. Its host refuses none for the number that runs
/// there: it counts every agent that is kept between turns, and Glint counted the places before the
/// chat went there. A chat that rests goes on when the person writes in it, full or not.
fn remote_of(settings: &MachineSettings, machine: Machine) -> Remote {
    Remote {
        max: 0,
        chat: true,
        ..remote_for(settings, machine)
    }
}

fn take_steps(take: &TakeThere, say: &dyn Fn(Making)) -> Result<MadeThere, Refusal> {
    let url = origin_url(&take.folder, &take.git).ok_or(Refusal::NoOrigin)?;
    let repo = Repository::discover_with(&take.folder, take.git.clone())
        .ok()
        .flatten()
        .ok_or_else(|| Refusal::Failed("The project is not a git repository.".into()))?;
    let settings = &take.machine;
    let machine = reached(settings)?;
    // A machine that is away, or runs another Glint, takes nothing: asked once before any step, so
    // the refusal says which it is.
    ping(&machine)?;
    let git = git_on(&machine);
    say(Making::Project);
    // Two of them at once would clone into one folder, or find the same name free.
    let lock = machine_lock(&settings.id);
    let one_at_a_time = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let project = remote_machine::clone_or_fetch(&git, &settings.folder, &url)
        .map_err(|error| clone_refused(&settings.folder, error))?
        .path;
    say(Making::Worktree);
    let name = name_from_message(&take.message);
    let name = free_name(&git, &project, &take.branch_prefix, &name)?;
    let branch = format!("{}{name}", take.branch_prefix);
    let worktree = task_worktree_there(&machine, &project, &name);
    let from = format!("origin/{}", take.from);
    let refused = |error| {
        let command = format!("git worktree add -b {branch} {worktree} {from}");
        Refusal::of_step(Step::Worktree, &project, command, error)
    };
    remote_machine::worktree_add(&git, &project, &worktree, &branch, &from).map_err(refused)?;
    drop(one_at_a_time);
    let mut there = There {
        machine: settings.id.clone(),
        name: settings.shown_name().to_owned(),
        cwd: folder_in(&machine, &worktree, &repo, &take.folder),
        project,
        worktree,
        branch,
        base: take.from.clone(),
        start: String::new(),
        over: None,
    };
    let finished = || -> Result<(String, SetUp), Refusal> {
        let start = git.run(&there.worktree, ["rev-parse", "HEAD"])?;
        let set_up = setup_there(
            take.setup.as_ref(),
            &take.folder,
            take.locale,
            &machine,
            &there.worktree,
            &|line| say(Making::Setup(line.to_owned())),
        )?;
        Ok((start.trim().to_owned(), set_up))
    };
    let (start, set_up) = match finished() {
        Ok(done) => done,
        Err(refusal) => {
            // The message goes back to the field, and the next try starts anew.
            drop_made(&git, &there);
            return Err(refusal);
        }
    };
    there.start = start;
    Ok(MadeThere {
        there,
        remote: remote_of(settings, machine),
        setup_left_out: set_up == SetUp::NotTrusted,
    })
}

/// Removes a worktree that was just made there, and its branch.
fn drop_made(git: &Git, there: &There) {
    let There {
        project,
        worktree,
        branch,
        ..
    } = there;
    if let Err(error) = remote_work::remove_there(git, project, worktree, branch, true, true) {
        log::warn!("machines: {worktree} stays on {}: {error}", there.name);
    }
}

/// The first of `name`, `name-2` and so on that neither a worktree nor a branch has there, on
/// `origin` too.
fn free_name(git: &Git, project: &str, prefix: &str, name: &str) -> Result<String, Refusal> {
    let refs = git.run(
        project,
        [
            "for-each-ref".to_owned(),
            "--format=%(refname)".into(),
            format!("refs/heads/{prefix}{name}*"),
            format!("refs/remotes/origin/{prefix}{name}*"),
        ],
    )?;
    // Windows and macOS take two names for one when only their case differs.
    let refs: HashSet<String> = refs.lines().map(str::to_lowercase).collect();
    let taken = |name: &str| {
        let branch = format!("{prefix}{name}").to_lowercase();
        ["refs/heads", "refs/remotes/origin"]
            .iter()
            .any(|place| refs.contains(&format!("{place}/{branch}")))
    };
    let numbered = (2..=MAX_TRIES).map(|n| format!("{name}-{n}"));
    for name in std::iter::once(name.to_owned()).chain(numbered) {
        // A folder there that git knows nothing of is asked for only where it matters.
        if !taken(&name)
            && !git
                .machine
                .is_dir(&worktree_path(&git.machine, project, &name))?
        {
            return Ok(name);
        }
    }
    Err(Refusal::Failed(format!(
        "Every name from {name} to {name}-{MAX_TRIES} is taken there."
    )))
}

/// The folder of the worktree that is the chat's folder here: a project may be a folder inside its
/// repository.
fn folder_in(
    machine: &Machine,
    worktree: &str,
    repo: &Repository,
    folder: &std::path::Path,
) -> String {
    let inside = |root: &std::path::Path, folder: &std::path::Path| {
        folder.strip_prefix(root).ok().map(|below| {
            below
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        })
    };
    let below = inside(repo.work_dir(), folder).or_else(|| {
        // git says a path without links, and the project may be opened through one.
        let root = std::fs::canonicalize(repo.work_dir()).ok()?;
        inside(&root, &std::fs::canonicalize(folder).ok()?)
    });
    match below {
        Some(below) if !below.is_empty() => {
            let below: Vec<&str> = below.iter().map(String::as_str).collect();
            machine.join(worktree, &below)
        }
        _ => worktree.to_owned(),
    }
}

/// How long a chat that is open nowhere and was at work when Glint saw it last keeps its agent
/// there: nobody here sees that turn end, and it may wait for an answer.
const WORKS_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// Ends the sessions there that nothing needs: of chats this computer has no record of any more (one
/// was removed while the machine was away), and of chats that were closed with Glint a while ago:
/// with nothing to do, or in a turn that is long over. `open` are the records of the chats that are
/// open now.
pub fn sweep(settings: &MachineSettings, open: &HashSet<String>) -> Result<(), Refusal> {
    let Some(folder) = records() else {
        return Ok(());
    };
    let machine = reached(settings)?;
    // The sessions first: a chat that starts meanwhile has its record before its session.
    let sessions = sessions_there(&machine)?;
    let known = remote_chat::list(&folder);
    for session in sessions {
        let Some(chat) = remote_chat::record_of(&session.id) else {
            continue;
        };
        let head = known.iter().find(|(record, _)| record.id() == chat);
        let needed = open.contains(chat)
            || match head {
                Some((_, head)) => {
                    let stays = if head.busy { WORKS_FOR } else { IDLE_FOR };
                    !head.modified().elapsed().is_ok_and(|since| since > stays)
                }
                // One that cannot be read now says nothing of its agent.
                None => remote_chat::has(&folder, chat),
            };
        if needed {
            continue;
        }
        match machine.end_session(&session.id) {
            Ok(()) => {}
            Err(error @ remote::Error::Unreachable(_)) => return Err(error.into()),
            Err(error) => log::warn!("machines: could not end session {}: {error}", session.id),
        }
    }
    Ok(())
}
