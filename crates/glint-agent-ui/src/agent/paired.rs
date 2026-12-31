//! The machines of `glint.machines` as a chat sees them: whether each answers, how many agents run
//! there, and what only the app can do with one ([`Machines`]). An ordinary chat goes to a machine
//! paired by code, where another Glint runs its agent ([`super::machine_chat`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_agent::remote::Remote;
use glint_agent::remote_chat::There;
use glint_l10n::{Locale, tr, trn};
use glint_platform::Platform;
use glint_platform::num::saturate;
use glint_project::git::{
    GitError, GitOptions, Head, Repository, StatusOptions, publish, remote_machine,
};
use glint_settings::settings::worktree_setup::WorktreeCommands;
use glint_settings::settings::{MachineKind, MachineSettings};
use gpui_kit::{App, AppContext as _, BorrowAppContext as _, Context, Entity, Global, Task};

/// How long what a machine said is good for: the menu asks again after it.
const GOOD_FOR: Duration = Duration::from_secs(10);

/// Why a machine did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It does not answer.
    Away,
    /// The Glint there runs this other version.
    OtherVersion(String),
    /// A step failed there, in the words that say why.
    Step(String),
}

impl Refused {
    /// Why the machine `name` did not do it.
    pub fn text(&self, name: &str, locale: Locale) -> String {
        match self {
            Refused::Away => tr!(locale, "{machine} does not answer", machine = name),
            Refused::OtherVersion(theirs) => tr!(
                locale,
                "{machine} runs Glint {theirs}, not the version here",
                machine = name,
                theirs = theirs
            ),
            Refused::Step(why) => why.clone(),
        }
    }
}

/// What a chat's worktree on a machine is made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakeThere {
    /// The machine.
    pub machine: MachineSettings,
    /// The chat's folder here: the project, or its subfolder in a repository.
    pub folder: PathBuf,
    /// The chat's first message: the worktree and its branch are named after it.
    pub message: String,
    /// The branch it starts from, as `origin` has it.
    pub from: String,
    /// What each branch name starts with (`glint/`).
    pub branch_prefix: String,
    /// How the project's git runs here.
    pub git: GitOptions,
    /// `glint.agent.worktreeSetup`: what runs in the worktree before the agent.
    pub setup: Option<WorktreeCommands>,
    /// The language of what a failure says.
    pub locale: Locale,
}

/// What is done there, while a chat's worktree is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Making {
    /// The project is cloned there, or fetched.
    Project,
    /// The worktree is added.
    Worktree,
    /// This command of its setup runs.
    Setup(String),
}

/// A chat's worktree on a machine, made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MadeThere {
    /// Where it is.
    pub there: There,
    /// How its agent is started there.
    pub remote: Remote,
    /// The project's own files name a setup and the project is not trusted: it did not run.
    pub setup_left_out: bool,
}

/// What only the app can do with a machine: it knows how one is reached. Every call is blocking
/// and goes over the network, but the first: never on the UI thread.
pub trait Machines: Send + Sync {
    /// The folder of the records of chats on other machines; `None` when Glint has no folder for
    /// its data. This one does not wait for anything.
    fn records(&self) -> Option<PathBuf>;

    /// How an agent is started on `machine`.
    fn remote(&self, machine: &MachineSettings) -> Result<Remote, Refused>;

    /// The chats of this computer whose agent runs on `machine`, by their records.
    fn chats_there(&self, machine: &MachineSettings) -> Result<Vec<String>, Refused>;

    /// Makes a chat's worktree there, and says what it does. What a failure leaves there is
    /// removed.
    fn take(&self, take: &TakeThere, say: &dyn Fn(Making)) -> Result<MadeThere, Refused>;

    /// Removes a worktree [`Machines::take`] made, with its branch: its chat is gone.
    fn drop_worktree(&self, machine: &MachineSettings, there: &There);

    /// Ends what still runs there of the chat whose record is `chat`: its worktree is removed next.
    fn end_chat(&self, machine: &MachineSettings, chat: &str) -> Result<(), Refused>;
}

/// What a machine said when it was asked last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It answers, and runs the agents of these chats of this computer.
    Answers {
        /// The chats, by their records.
        chats: Vec<String>,
    },
    /// It cannot be used now.
    Refused(Refused),
}

/// What is known of the machines, for every window.
#[derive(Default)]
pub struct Watch {
    known: HashMap<String, Known>,
}

#[derive(Default)]
struct Known {
    standing: Option<Standing>,
    asked: Option<Instant>,
    asking: Option<Task<()>>,
}

impl Watch {
    /// What the machine `id` said last; `None` until it said something.
    pub fn standing(&self, id: &str) -> Option<&Standing> {
        self.known.get(id)?.standing.as_ref()
    }

    /// Asks each of `machines` paired by code that was not asked lately.
    pub fn ask(&mut self, machines: &[MachineSettings], cx: &mut Context<Self>) {
        let Some(app) = machines_of(cx) else {
            return;
        };
        for machine in machines {
            if machine.kind != MachineKind::Link {
                continue;
            }
            let known = self.known.entry(machine.id.clone()).or_default();
            let lately = known.asked.is_some_and(|asked| asked.elapsed() < GOOD_FOR);
            if lately || known.asking.is_some() {
                continue;
            }
            known.asked = Some(Instant::now());
            let (app, asked) = (app.clone(), machine.clone());
            let answer = cx.background_spawn(async move { app.chats_there(&asked) });
            let id = machine.id.clone();
            known.asking = Some(cx.spawn(async move |this, cx| {
                let standing = match answer.await {
                    Ok(chats) => Standing::Answers { chats },
                    Err(refused) => Standing::Refused(refused),
                };
                this.update(cx, |this, cx| {
                    let known = this.known.entry(id).or_default();
                    known.asking = None;
                    if known.standing.as_ref() != Some(&standing) {
                        known.standing = Some(standing);
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
    }

    /// The machine `id` was asked for its sessions elsewhere, and runs those of `chats`.
    pub fn heard(&mut self, id: &str, chats: Vec<String>, cx: &mut Context<Self>) {
        let known = self.known.entry(id.to_owned()).or_default();
        known.asked = Some(Instant::now());
        let standing = Some(Standing::Answers { chats });
        if known.standing != standing {
            known.standing = standing;
            cx.notify();
        }
    }

    /// The chat with the record `chat` runs nothing on the machine `id` any more.
    pub(super) fn left(&mut self, id: &str, chat: &str) {
        if let Some(known) = self.known.get_mut(id)
            && let Some(Standing::Answers { chats }) = &mut known.standing
        {
            chats.retain(|known| known != chat);
        }
        self.changed(id);
    }

    /// Something was started or ended on the machine `id`, or it was lost: what it said is not good
    /// any more.
    pub fn changed(&mut self, id: &str) {
        if let Some(known) = self.known.get_mut(id) {
            known.asked = None;
        }
    }
}

struct Paired {
    machines: Arc<dyn Machines>,
    watch: Entity<Watch>,
}

impl Global for Paired {}

/// Gives every chat the app's `machines`. Without them a chat cannot go to one (tests, scenes).
pub fn set_machines(machines: Arc<dyn Machines>, cx: &mut App) {
    if cx.has_global::<Paired>() {
        cx.update_global::<Paired, _>(|paired, _| paired.machines = machines);
        return;
    }
    let watch = cx.new(|_| Watch::default());
    cx.set_global(Paired { machines, watch });
}

/// What the app can do with a machine.
pub(super) fn machines_of(cx: &App) -> Option<Arc<dyn Machines>> {
    cx.try_global::<Paired>()
        .map(|paired| paired.machines.clone())
}

/// What is known of the machines, for every window.
pub fn watch(cx: &App) -> Option<Entity<Watch>> {
    cx.try_global::<Paired>().map(|paired| paired.watch.clone())
}

/// Where a chat sent to a machine would start: the project's branch as `origin` has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    /// Not read yet.
    #[default]
    Unknown,
    /// The project has no `origin`.
    None,
    /// The project has no branch checked out: a chat there has none to start from.
    NoBranch,
    /// The branch is not there: it was never pushed.
    NotThere {
        /// The branch checked out here.
        branch: String,
        /// Where `origin` is ("GitHub").
        host: String,
    },
    /// It starts from this branch.
    Ready {
        /// The branch checked out here.
        branch: String,
        /// Where `origin` is ("GitHub").
        host: String,
        /// Commits of it that are only here.
        unpushed: usize,
        /// Changed files that are not committed.
        uncommitted: usize,
    },
}

/// Why a chat cannot go to a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CannotGo {
    /// Its agent runs only on this computer.
    Agent(&'static str),
    /// There is no Glint on the machine: it is reached over SSH.
    NoGlint,
    /// The project has no address both computers reach.
    NoAddress,
    /// No branch is checked out here.
    NoBranch,
    /// The branch was never pushed.
    NotPushed {
        /// The branch.
        branch: String,
        /// Where it is not ("GitHub").
        host: String,
    },
    /// The machine cannot be used now.
    Refused(Refused),
    /// As many agents run there as may.
    Full {
        /// How many run.
        running: usize,
        /// How many may.
        limit: usize,
    },
}

impl Origin {
    /// Reads it of the project at `project`. Blocking.
    pub(super) fn read(project: &Path, git: &GitOptions) -> Self {
        match Self::try_read(project, git) {
            Ok(origin) => origin,
            Err(error) => {
                log::debug!("agent chat: where a chat on a machine would start: {error}");
                Origin::Unknown
            }
        }
    }

    fn try_read(project: &Path, git: &GitOptions) -> Result<Self, GitError> {
        let Some(repo) = Repository::discover_with(project, git.clone())? else {
            return Ok(Origin::None);
        };
        let Some(url) = repo.remote_url("origin")?.filter(|url| !url.is_empty()) else {
            return Ok(Origin::None);
        };
        let host = match remote_machine::host_of(&url) {
            Some(host) if ["github.com", "ssh.github.com"].contains(&host.as_str()) => {
                "GitHub".to_owned()
            }
            Some(host) => host,
            None => "origin".to_owned(),
        };
        let branch = match repo.head()? {
            Head::Branch { name, .. } => name,
            Head::Unborn { name } => return Ok(Origin::NotThere { branch: name, host }),
            Head::Detached { .. } => return Ok(Origin::NoBranch),
        };
        let there = publish::publish_state(&repo, &branch, None, "HEAD")?;
        if !there.pushed {
            return Ok(Origin::NotThere { branch, host });
        }
        Ok(Origin::Ready {
            branch,
            host,
            unpushed: saturate(there.unpushed),
            uncommitted: repo.status(StatusOptions::default())?.entries.len(),
        })
    }

    /// Why no chat can start from it.
    pub(super) fn refuses(&self) -> Option<CannotGo> {
        match self {
            Origin::Unknown | Origin::Ready { .. } => None,
            Origin::None => Some(CannotGo::NoAddress),
            Origin::NoBranch => Some(CannotGo::NoBranch),
            Origin::NotThere { branch, host } => Some(CannotGo::NotPushed {
                branch: branch.clone(),
                host: host.clone(),
            }),
        }
    }

    /// Where a chat starts and what stays here, for the line under its field.
    pub(super) fn text(&self, locale: Locale, platform: Platform) -> Option<String> {
        let Origin::Ready {
            branch,
            host,
            unpushed,
            uncommitted,
        } = self
        else {
            return None;
        };
        let mut text = tr!(
            locale,
            "Starts from {branch} on {host}",
            branch = branch,
            host = host
        );
        let mut add = |more: String| {
            text.push_str(" · ");
            text.push_str(&more);
        };
        if *uncommitted > 0 {
            add(match platform {
                Platform::Mac => trn!(
                    locale,
                    *uncommitted,
                    "{n} uncommitted change stays on this Mac",
                    "{n} uncommitted changes stay on this Mac"
                ),
                Platform::Windows => trn!(
                    locale,
                    *uncommitted,
                    "{n} uncommitted change stays on this PC",
                    "{n} uncommitted changes stay on this PC"
                ),
                Platform::Linux => trn!(
                    locale,
                    *uncommitted,
                    "{n} uncommitted change stays on this computer",
                    "{n} uncommitted changes stay on this computer"
                ),
            });
        }
        if *unpushed > 0 {
            add(trn!(
                locale,
                *unpushed,
                "{n} commit is not pushed",
                "{n} commits are not pushed"
            ));
        }
        Some(text)
    }
}

/// What `program`, an agent or a terminal, is dimmed with when another machine is picked.
pub(super) fn runs_only_here(program: &str, locale: Locale, platform: Platform) -> String {
    match platform {
        Platform::Mac => tr!(locale, "{agent} runs only on this Mac", agent = program),
        Platform::Windows => tr!(locale, "{agent} runs only on this PC", agent = program),
        Platform::Linux => tr!(
            locale,
            "{agent} runs only on this computer",
            agent = program
        ),
    }
}

impl CannotGo {
    /// Whether asking the machine again changes nothing: a message for it stays in the field.
    pub(super) fn stays(&self) -> bool {
        !matches!(self, CannotGo::Refused(_) | CannotGo::Full { .. })
    }

    /// Whether the reason names what it is about: the machine, the agent or the branch.
    fn names_it(&self) -> bool {
        match self {
            CannotGo::Agent(_) | CannotGo::NotPushed { .. } => true,
            CannotGo::Refused(refused) => !matches!(refused, Refused::Step(_)),
            CannotGo::NoGlint
            | CannotGo::NoAddress
            | CannotGo::NoBranch
            | CannotGo::Full { .. } => false,
        }
    }

    /// The reason under the machine's own name, in its row.
    pub(super) fn row(&self, name: &str, locale: Locale, platform: Platform) -> String {
        let text = self.text(name, locale, platform);
        if self.names_it() {
            return text;
        }
        let mut letters = text.chars();
        match letters.next() {
            Some(first) => first.to_uppercase().chain(letters).collect(),
            None => text,
        }
    }

    /// The reason by itself, where nothing else says which machine it is.
    pub(super) fn line(&self, name: &str, locale: Locale, platform: Platform) -> String {
        let text = self.text(name, locale, platform);
        match self.names_it() {
            true => text,
            false => format!("{name}: {text}"),
        }
    }

    /// The reason, of the machine `name`; `platform` is this computer's.
    pub fn text(&self, name: &str, locale: Locale, platform: Platform) -> String {
        match self {
            CannotGo::Agent(agent) => runs_only_here(agent, locale, platform),
            CannotGo::NoGlint => tr!(locale, "no Glint there: connect it by code").to_string(),
            CannotGo::NoAddress => {
                tr!(locale, "this project has no address both machines reach").to_string()
            }
            CannotGo::NoBranch => tr!(locale, "the project has no branch checked out").to_string(),
            CannotGo::NotPushed { branch, host } => tr!(
                locale,
                "{branch} is not on {host} yet. Push it first",
                branch = branch,
                host = host
            ),
            CannotGo::Refused(refused) => refused.text(name, locale),
            CannotGo::Full { running, limit } => trn!(
                locale,
                *limit,
                "runs {busy} of {n} agent",
                "runs {busy} of {n} agents",
                busy = running
            ),
        }
    }
}
