//! What another machine has and lacks for tasks, and what puts it right from here.
//!
//! - **One pass** ([`ask`]) asks a machine everything at once: whether it answers, its git, Claude
//!   Code and Codex, who is signed in there, and whether its git reads this project's `origin`. It
//!   blocks; each [`Answer`] is said as it comes and [`Report::hear`] keeps it. A question that
//!   fails never stops the others.
//! - **What it comes to**: [`Report::left`] counts what is left to do, [`Report::rows`] says it in
//!   words, each row with what mends it ([`Fix`]).
//! - **Installing** ([`Install`]) runs a program's own installer there and says its output line by
//!   line.
//!
//! Nothing here reads a sign-in, a key or a token of this machine: a project's address goes there
//! without its password, and an account is made there by the agent's own sign-in.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glint_agent::remote::Remote;
use glint_agent::worktree_setup::LineSplitter;
use glint_agent::{Agent, Profile};
use glint_l10n::{Locale, tr, trn};
use glint_platform::Platform;
use glint_platform::process::{Spawn as _, kill_tree};
use glint_platform::remote::{Command, Machine};
use glint_project::git::GitOptions;
use glint_project::git::remote_machine::{self, OriginRefused};
use glint_settings::settings::MachineSettings;

use crate::account::Account;
use crate::machines::{self, Refusal};

/// A program that tasks need on a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Program {
    /// git: a task's branch is made and pushed there.
    Git,
    /// Claude Code.
    Claude,
    /// Codex.
    Codex,
}

impl Program {
    /// The program of `agent`, one of the two that run on other machines.
    pub fn of(agent: Agent) -> Program {
        match agent {
            Agent::Codex => Program::Codex,
            _ => Program::Claude,
        }
    }

    /// Its name, as its makers write it.
    pub fn name(self) -> &'static str {
        match self {
            Program::Git => "Git",
            Program::Claude => "Claude Code",
            Program::Codex => "Codex",
        }
    }

    /// The command that installs it on `platform`.
    pub fn install_command(self, platform: Platform) -> &'static str {
        match (self, platform) {
            // The two agreements are winget's own questions, which nobody could answer there.
            (Program::Git, Platform::Windows) => {
                "winget install --id Git.Git -e --source winget --accept-source-agreements \
                 --accept-package-agreements"
            }
            (Program::Git, Platform::Mac) => "xcode-select --install",
            (Program::Git, Platform::Linux) => "sudo apt install git",
            (Program::Claude, _) => Agent::Claude.install_command_on(platform),
            (Program::Codex, _) => Agent::Codex.install_command_on(platform),
        }
    }

    /// Whether the command runs through with nobody at that machine: git's asks for a password on
    /// Linux and opens a window on macOS.
    pub fn installs_alone(self, platform: Platform) -> bool {
        self != Program::Git || platform == Platform::Windows
    }
}

/// Whether a program is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Found {
    /// Not answered yet.
    #[default]
    Asking,
    /// It is there.
    Yes,
    /// It is not.
    No,
}

/// Whether the machine's git reads the open project's `origin`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    /// Not answered yet.
    #[default]
    Asking,
    /// No project is open here.
    NoProject,
    /// The project has no `origin`.
    None,
    /// There is no git there to ask.
    NeedsGit {
        /// The host of `origin`.
        host: Option<String>,
    },
    /// It reads it.
    Reads {
        /// The host of `origin`.
        host: Option<String>,
    },
    /// It does not.
    Refused {
        /// The host of `origin`.
        host: Option<String>,
        /// Why.
        why: OriginRefused,
        /// The command that asks the same on that machine, without a password.
        command: String,
    },
}

/// Whether the machine answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    /// Not asked since Glint started.
    #[default]
    Unchecked,
    /// Being asked.
    Checking,
    /// It answers.
    Online,
    /// It does not, and why.
    Unreachable(String),
    /// The Glint there runs another version: its version.
    VersionsDiffer(String),
}

/// One answer of the pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// It runs this system, as it said now or once before.
    System(Platform),
    /// It answers.
    Reached,
    /// It stopped answering, or never did.
    Lost(Refusal),
    /// Whether a program is there.
    Program(Program, Found),
    /// The account there of the profile with this key.
    Account(String, Account),
    /// Whether it reads `origin`.
    Origin(Origin),
}

/// Whose account a [`Report`] holds: a profile by its key (its id, or the agent's name for its
/// default profile).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Who {
    /// The key.
    pub key: String,
    /// Claude Code or Codex.
    pub agent: Agent,
    /// What the profile is called; `None` for an agent's default one.
    pub name: Option<String>,
}

/// The default profiles of both agents, then `profiles`.
pub fn everyone(profiles: &[Profile]) -> Vec<Who> {
    [Agent::Claude, Agent::Codex]
        .into_iter()
        .map(|agent| Who {
            key: agent.as_str().to_owned(),
            agent,
            name: None,
        })
        .chain(profiles.iter().map(|profile| Who {
            key: profile.id.clone(),
            agent: profile.agent,
            name: Some(profile.name.clone()),
        }))
        .collect()
}

/// Whose tasks a machine has to run. That agent has to be there and signed in; the other one is
/// optional.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Needs {
    /// Claude Code's.
    #[default]
    Claude,
    /// Codex's.
    Codex,
    /// Both agents'.
    Both,
}

impl Needs {
    /// What tasks need whose roles run with `agents`. The agents that run on this computer only
    /// (Cursor, added ones) say nothing of a machine; with none but them it is Claude Code.
    pub fn of(agents: &[Agent]) -> Needs {
        match (
            agents.contains(&Agent::Claude),
            agents.contains(&Agent::Codex),
        ) {
            (true, true) => Needs::Both,
            (false, true) => Needs::Codex,
            (_, false) => Needs::Claude,
        }
    }

    /// The agents that have to be there.
    pub fn agents(self) -> &'static [Agent] {
        match self {
            Needs::Claude => &[Agent::Claude],
            Needs::Codex => &[Agent::Codex],
            Needs::Both => &[Agent::Claude, Agent::Codex],
        }
    }
}

/// Whether an agent can work on a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Works {
    /// It is there and somebody is signed in.
    Yes,
    /// It is not there, or nobody is signed in.
    No,
    /// It is there and did not say who is signed in.
    Unknown,
}

/// What is known of a machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The agents it has to have. Whoever shows the report says it: the machine does not know.
    pub needs: Needs,
    /// Whether it answers.
    pub reach: Reach,
    /// Its system, once it said.
    pub platform: Option<Platform>,
    /// git there.
    pub git: Found,
    /// Claude Code there.
    pub claude: Found,
    /// Codex there.
    pub codex: Found,
    /// Each profile's account there.
    pub accounts: Vec<(Who, Account)>,
    /// Whether it reads the open project's `origin`.
    pub origin: Origin,
}

/// How far a machine is from taking tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// Not everything is answered yet.
    Asking,
    /// So many things are left to do; none: it is ready.
    Things(usize),
}

impl Report {
    /// The report of a pass that starts now, for the accounts of `who`. The system stays: it does
    /// not change.
    pub fn starts(&self, who: Vec<Who>) -> Report {
        Report {
            reach: Reach::Checking,
            platform: self.platform,
            accounts: who
                .into_iter()
                .map(|who| (who, Account::Checking))
                .collect(),
            ..Report::default()
        }
    }

    /// Keeps `answer`.
    pub fn hear(&mut self, answer: Answer) {
        match answer {
            Answer::System(platform) => self.platform = Some(platform),
            Answer::Reached => self.reach = Reach::Online,
            Answer::Lost(Refusal::VersionsDiffer(theirs)) => {
                self.reach = Reach::VersionsDiffer(theirs);
            }
            Answer::Lost(why) => self.reach = Reach::Unreachable(why.to_string()),
            Answer::Program(Program::Git, found) => self.git = found,
            Answer::Program(Program::Claude, found) => self.claude = found,
            Answer::Program(Program::Codex, found) => self.codex = found,
            Answer::Account(key, account) => {
                if let Some((_, known)) = self.accounts.iter_mut().find(|(who, _)| who.key == key) {
                    *known = account;
                }
            }
            Answer::Origin(origin) => self.origin = origin,
        }
    }

    /// `program` and what needs it are asked again: until they answer, nothing old is shown for the
    /// accounts and `origin`.
    pub fn asks_again(&mut self, program: Program) {
        let agent = match program {
            Program::Git => {
                self.origin = Origin::Asking;
                return;
            }
            Program::Claude => Agent::Claude,
            Program::Codex => Agent::Codex,
        };
        for (_, account) in self
            .accounts
            .iter_mut()
            .filter(|(who, _)| who.agent == agent)
        {
            *account = Account::Checking;
        }
    }

    /// Whether `program` is there.
    pub fn found(&self, program: Program) -> Found {
        match program {
            Program::Git => self.git,
            Program::Claude => self.claude,
            Program::Codex => self.codex,
        }
    }

    /// The account of the profile `key` there.
    pub fn account(&self, key: &str) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|(who, _)| who.key == key)
            .map(|(_, account)| account)
    }

    /// The account of `agent` there: that of the first profile signed in, else the default one's.
    /// With the profile's name, when it is not the default one.
    fn account_of(&self, agent: Agent) -> (Option<&str>, &Account) {
        let accounts = || {
            self.accounts
                .iter()
                .filter(|(who, _)| who.agent == agent)
                .map(|(who, account)| (who.name.as_deref(), account))
        };
        accounts()
            .find(|(_, account)| matches!(account, Account::SignedIn(_)))
            .or_else(|| accounts().find(|(_, account)| **account == Account::Checking))
            .or_else(|| accounts().next())
            .unwrap_or((None, &Account::Unknown))
    }

    /// Whether `agent` can work there; `None` while that is asked.
    fn works(&self, agent: Agent) -> Option<Works> {
        match (self.found(Program::of(agent)), self.account_of(agent).1) {
            (Found::No, _) => Some(Works::No),
            (Found::Asking, _) | (_, Account::Checking) => None,
            (_, Account::SignedIn(_)) => Some(Works::Yes),
            (_, Account::SignedOut) => Some(Works::No),
            (_, Account::Unknown) => Some(Works::Unknown),
        }
    }

    /// How many things are left before tasks can run there. An agent that no task needs is never one
    /// of them, and neither is `origin` without a project that has one.
    pub fn left(&self) -> Left {
        let program = |found: Found| match found {
            Found::Asking => None,
            Found::Yes => Some(0),
            Found::No => Some(1),
        };
        // One that is not there cannot be signed in either: two things.
        let agents = self.needs.agents().iter().flat_map(|agent| {
            let account = self.works(*agent).map(|works| match works {
                Works::Yes => 0,
                Works::No | Works::Unknown => 1,
            });
            [program(self.found(Program::of(*agent))), account]
        });
        let origin = match &self.origin {
            Origin::Asking => None,
            Origin::NoProject | Origin::None | Origin::Reads { .. } => Some(0),
            Origin::NeedsGit { .. } | Origin::Refused { .. } => Some(1),
        };
        [program(self.git), origin]
            .into_iter()
            .chain(agents)
            .sum::<Option<usize>>()
            .map_or(Left::Asking, Left::Things)
    }

    /// Whether tasks can run there: it answers and nothing is left.
    pub fn is_ready(&self) -> bool {
        self.reach == Reach::Online && self.left() == Left::Things(0)
    }

    /// The state in a few words, for the list: "Online", "2 things left", "Unreachable".
    pub fn state_in(&self, locale: Locale) -> String {
        match (&self.reach, self.left()) {
            (Reach::Unchecked, _) => tr!(locale, "Not checked").to_owned(),
            (Reach::Checking, _) => tr!(locale, "Checking…").to_owned(),
            (Reach::Unreachable(_), _) => tr!(locale, "Unreachable").to_owned(),
            (Reach::VersionsDiffer(_), _) => tr!(locale, "Another version").to_owned(),
            (Reach::Online, Left::Things(0) | Left::Asking) => tr!(locale, "Online").to_owned(),
            (Reach::Online, Left::Things(n)) => things_left(n, locale),
        }
    }

    /// The state in full: what is wrong, or "Ready for tasks".
    pub fn header_in(&self, locale: Locale) -> String {
        match (&self.reach, self.left()) {
            (Reach::Unchecked, _) => tr!(locale, "Not checked").to_owned(),
            (Reach::Checking, _) | (Reach::Online, Left::Asking) => {
                tr!(locale, "Checking…").to_owned()
            }
            (Reach::Unreachable(why), _) => tr!(locale, "Unreachable: {why}", why = why),
            (Reach::VersionsDiffer(theirs), _) => versions_differ(theirs, locale),
            (Reach::Online, Left::Things(0)) => tr!(locale, "Ready for tasks").to_owned(),
            (Reach::Online, Left::Things(n)) => things_left(n, locale),
        }
    }

    /// The programs that tasks need and it lacks.
    pub fn missing(&self) -> Vec<Program> {
        std::iter::once(Program::Git)
            .chain(self.needs.agents().iter().copied().map(Program::of))
            .filter(|program| self.found(*program) == Found::No)
            .collect()
    }

    /// [`Report::header_in`] for this computer: the names of what is missing, as nothing here says
    /// them otherwise.
    pub fn header_here(&self, locale: Locale) -> String {
        let missing: Vec<&str> = self.missing().into_iter().map(Program::name).collect();
        if missing.is_empty() {
            let mut agents = self.needs.agents().iter();
            let without = agents.find_map(|agent| match self.works(*agent)? {
                Works::Yes => None,
                works => Some((*agent, works)),
            });
            return match (self.left(), without) {
                (Left::Things(1..), Some(without)) => match without {
                    (Agent::Codex, Works::Unknown) => {
                        tr!(locale, "Codex did not say who is signed in here")
                    }
                    (Agent::Codex, _) => tr!(locale, "Nobody is signed in to Codex here"),
                    (_, Works::Unknown) => {
                        tr!(locale, "Claude Code did not say who is signed in here")
                    }
                    _ => tr!(locale, "Nobody is signed in to Claude here"),
                }
                .to_owned(),
                _ => self.header_in(locale),
            };
        }
        tr!(
            locale,
            "Not installed here: {programs}",
            programs = missing.join(", ")
        )
    }

    /// The rows of the pass, what tasks can do without at the end. None while the machine does not
    /// answer: then its state says why.
    /// `by_code`: Glint is there, so it can install; over SSH the commands are only shown.
    pub fn rows(&self, by_code: bool, locale: Locale) -> Vec<Row> {
        if matches!(
            self.reach,
            Reach::Unchecked | Reach::Unreachable(_) | Reach::VersionsDiffer(_)
        ) {
            return Vec::new();
        }
        let mut rows = vec![self.program_row(Program::Git, by_code, locale)];
        for agent in self.needs.agents() {
            rows.push(self.program_row(Program::of(*agent), by_code, locale));
            rows.push(self.account_row(*agent, locale));
        }
        rows.push(self.origin_row(locale));
        let others = [Agent::Claude, Agent::Codex].into_iter();
        rows.extend(
            others
                .filter(|agent| !self.needs.agents().contains(agent))
                .map(|agent| self.program_row(Program::of(agent), by_code, locale)),
        );
        rows
    }

    fn program_row(&self, program: Program, by_code: bool, locale: Locale) -> Row {
        let mut needed = self.needs.agents().iter().copied().map(Program::of);
        let optional = program != Program::Git && !needed.any(|needed| needed == program);
        let row = Row::new(Need::Program(program), program.name());
        match self.found(program) {
            Found::Asking => row.asking(locale),
            Found::Yes => row.says(Mark::Good, tr!(locale, "found")),
            Found::No => {
                let command = self
                    .platform
                    .map(|platform| program.install_command(platform).to_owned())
                    .unwrap_or_default();
                let alone = self
                    .platform
                    .is_some_and(|platform| program.installs_alone(platform));
                let fix = if by_code && alone {
                    Fix::Install(program)
                } else {
                    Fix::Copy(command.clone())
                };
                let row = if optional {
                    row.says(Mark::Optional, tr!(locale, "not installed, optional"))
                } else {
                    row.says(Mark::Left, tr!(locale, "not installed"))
                };
                row.command(command).fix(fix)
            }
        }
    }

    fn account_row(&self, agent: Agent, locale: Locale) -> Row {
        let key = agent.as_str().to_owned();
        let (name, first) = match agent {
            Agent::Codex => (
                tr!(locale, "Codex account"),
                tr!(locale, "needs Codex first"),
            ),
            _ => (
                tr!(locale, "Claude account"),
                tr!(locale, "needs Claude Code first"),
            ),
        };
        let row = Row::new(Need::Account(key.clone()), name);
        let found = self.found(Program::of(agent));
        if found == Found::No {
            return row.says(Mark::Left, first);
        }
        let (profile, account) = self.account_of(agent);
        match account {
            _ if found == Found::Asking => row.asking(locale),
            Account::Checking => row.asking(locale),
            Account::SignedIn(who) => match profile {
                Some(profile) => row.says(Mark::Good, format!("{profile}: {who}")),
                None => row.says(Mark::Good, who),
            },
            Account::SignedOut => row
                .says(Mark::Left, tr!(locale, "not signed in there"))
                .fix(Fix::SignIn(key)),
            Account::Unknown => row
                .says(Mark::Left, tr!(locale, "did not say who is signed in"))
                .fix(Fix::SignIn(key)),
        }
    }

    fn origin_row(&self, locale: Locale) -> Row {
        let host = match &self.origin {
            Origin::NeedsGit { host } | Origin::Reads { host } | Origin::Refused { host, .. } => {
                host.as_deref()
            }
            Origin::Asking | Origin::NoProject | Origin::None => Some(GITHUB),
        };
        let name = match host {
            Some(GITHUB) => "GitHub".to_owned(),
            Some(host) => host.to_owned(),
            None => tr!(locale, "The project's origin").to_owned(),
        };
        let row = Row::new(Need::Origin, name);
        match &self.origin {
            Origin::Asking => row.asking(locale),
            Origin::NoProject => row.says(
                Mark::NotAsked,
                tr!(locale, "no project is open here to ask about"),
            ),
            Origin::None => row.says(Mark::NotAsked, tr!(locale, "this project has no origin")),
            Origin::NeedsGit { .. } => row.says(Mark::Left, tr!(locale, "needs Git first")),
            Origin::Reads { .. } => row.says(Mark::Good, tr!(locale, "can fetch this project")),
            Origin::Refused { why, command, .. } => row
                .says(Mark::Left, tr!(locale, "cannot fetch this project"))
                .advice(origin_advice(why, locale), command.clone()),
        }
    }
}

/// The host whose name people know better than its address.
const GITHUB: &str = "github.com";

/// "2 things left".
fn things_left(n: usize, locale: Locale) -> String {
    trn!(locale, n, "{n} thing left", "{n} things left")
}

/// "Glint there is 0.11.2, here 0.12.0. Update it there."
fn versions_differ(theirs: &str, locale: Locale) -> String {
    if ours_is_older(theirs) {
        tr!(
            locale,
            "Glint there is {theirs}, here {ours}. Update it here.",
            theirs = theirs,
            ours = glint_link::VERSION
        )
    } else {
        tr!(
            locale,
            "Glint there is {theirs}, here {ours}. Update it there.",
            theirs = theirs,
            ours = glint_link::VERSION
        )
    }
}

/// Whether the Glint here is older than `theirs`, so that this one is to be updated.
pub fn ours_is_older(theirs: &str) -> bool {
    let parts = |version: &str| -> Vec<u64> {
        version
            .split(['.', '-', '+'])
            .map_while(|part| part.parse().ok())
            .collect()
    };
    parts(glint_link::VERSION) < parts(theirs)
}

/// What to do about an `origin` the machine cannot read: for a refused key, what the clone step
/// says for the same address.
fn origin_advice(why: &OriginRefused, locale: Locale) -> String {
    match why {
        OriginRefused::Key { host } => match remote_machine::new_key_page(host) {
            Some(page) => tr!(
                locale,
                "{host} denied that computer's SSH key. Make one there with ssh-keygen -t ed25519 and add it at {page}, or give the project an https origin.",
                host = host,
                page = page
            ),
            None => tr!(
                locale,
                "{host} denied that computer's SSH key. Make one there with ssh-keygen -t ed25519 and add it to your account on {host}, or give the project an https origin.",
                host = host
            ),
        },
        OriginRefused::SignIn { host } => tr!(
            locale,
            "{host} asks for a sign-in. Run this command once on that computer and sign in: its git remembers it.",
            host = host
        ),
        OriginRefused::Said(why) => why.clone(),
        OriginRefused::Unreachable(why) => why.to_string(),
    }
}

/// What a row is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Need {
    /// A program.
    Program(Program),
    /// The account of the profile with this key.
    Account(String),
    /// Reading the project's `origin`.
    Origin,
}

/// The sign before a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Being asked.
    Asking,
    /// As it should be.
    Good,
    /// Left to do.
    Left,
    /// Missing, and fine without it.
    Optional,
    /// Nothing to ask about.
    NotAsked,
}

/// What a row's button does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Runs the program's installer there.
    Install(Program),
    /// Puts the command on the clipboard: it has to be run at that machine.
    Copy(String),
    /// Signs the profile with this key in there.
    SignIn(String),
    /// Shows [`Row::advice`].
    HowToFix,
}

/// One row of the pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// What it is about.
    pub need: Need,
    /// Its name: "Git", "Claude account".
    pub name: String,
    /// What was found: "found", "not signed in there".
    pub says: String,
    /// The sign before it.
    pub mark: Mark,
    /// The command that mends it, shown before it runs.
    pub command: Option<String>,
    /// What to do, in a sentence, for [`Fix::HowToFix`].
    pub advice: Option<String>,
    /// Its button.
    pub fix: Option<Fix>,
}

impl Row {
    fn new(need: Need, name: impl Into<String>) -> Row {
        Row {
            need,
            name: name.into(),
            says: String::new(),
            mark: Mark::Asking,
            command: None,
            advice: None,
            fix: None,
        }
    }

    fn says(mut self, mark: Mark, says: impl Into<String>) -> Row {
        self.mark = mark;
        self.says = says.into();
        self
    }

    fn asking(self, locale: Locale) -> Row {
        self.says(Mark::Asking, tr!(locale, "checking…"))
    }

    fn command(mut self, command: String) -> Row {
        self.command = Some(command).filter(|command| !command.is_empty());
        self
    }

    fn fix(mut self, fix: Fix) -> Row {
        self.fix = Some(fix);
        self
    }

    fn advice(mut self, advice: String, command: String) -> Row {
        self.advice = Some(advice);
        self.command(command).fix(Fix::HowToFix)
    }

    /// The row of the profile `who`, for a sign-in begun from the machine's accounts.
    pub fn of_account(who: &Who, account: &Account, locale: Locale) -> Row {
        let name = who
            .name
            .clone()
            .unwrap_or_else(|| who.agent.product().to_owned());
        let row = Row::new(Need::Account(who.key.clone()), name);
        match account {
            Account::Checking => row.asking(locale),
            Account::SignedIn(as_whom) => row.says(Mark::Good, as_whom),
            Account::SignedOut | Account::Unknown => row
                .says(Mark::Optional, tr!(locale, "not signed in there"))
                .fix(Fix::SignIn(who.key.clone())),
        }
    }
}

/// What the pass asks a machine with.
#[derive(Clone)]
pub struct Asking {
    /// The machine.
    pub settings: MachineSettings,
    /// The `ssh` program.
    pub ssh: PathBuf,
    /// Glint's data folder.
    pub data: PathBuf,
    /// The profiles beside the agents' default ones.
    pub profiles: Vec<Profile>,
    /// The open project and how git runs here, to find its `origin`.
    pub project: Option<(PathBuf, GitOptions)>,
}

impl Asking {
    /// The machine reached now.
    pub fn reach(&self) -> Result<Machine, Refusal> {
        machines::reach(&self.settings, &self.ssh, &self.data)
    }
}

/// How an agent's own commands (its account, its sign-in) run on `machine`: in no project's
/// folder.
pub fn remote_for(settings: &MachineSettings, machine: Machine) -> Remote {
    Remote {
        machine,
        id: settings.id.clone(),
        name: settings.shown_name().to_owned(),
        cwd: String::new(),
        folder: settings.folder.clone(),
        claude: settings.claude_path.clone(),
        codex: settings.codex_path.clone(),
        session: None,
        max: 0,
        chat: false,
    }
}

/// Asks the machine everything, saying each answer as it comes. Blocking, and over the network.
pub fn ask(asking: &Asking, say: &(dyn Fn(Answer) + Sync)) {
    let reached = asking.reach().and_then(|machine| {
        say(Answer::System(machine.platform));
        machines::ping(&machine).map(|()| machine)
    });
    let machine = match reached {
        Ok(machine) => machine,
        Err(why) => return say(Answer::Lost(why)),
    };
    say(Answer::Reached);
    // Three questions at a time, so that a slow one holds up only what needs it.
    std::thread::scope(|scope| {
        for program in [Program::Git, Program::Claude, Program::Codex] {
            let machine = &machine;
            let asked = std::thread::Builder::new()
                .name("glint-machine-ask".into())
                .spawn_scoped(scope, move || ask_about(program, asking, machine, say));
            if let Err(error) = asked {
                say(Answer::Lost(Refusal::Failed(error.to_string())));
            }
        }
    });
}

/// Asks for `program`, then for what needs it: the accounts of an agent, `origin` for git.
pub fn ask_about(
    program: Program,
    asking: &Asking,
    machine: &Machine,
    say: &(dyn Fn(Answer) + Sync),
) {
    let name = match program {
        Program::Git => "",
        Program::Claude => asking.settings.claude_path.trim(),
        Program::Codex => asking.settings.codex_path.trim(),
    };
    let name = match (name, program) {
        ("", Program::Git) => "git",
        ("", Program::Claude) => "claude",
        ("", Program::Codex) => "codex",
        (configured, _) => configured,
    };
    let there = match machines::version_there(machine, name) {
        Ok(version) => version.is_some(),
        Err(lost) => return say(Answer::Lost(lost)),
    };
    let found = if there { Found::Yes } else { Found::No };
    say(Answer::Program(program, found));
    let agent = match program {
        Program::Git => return say(Answer::Origin(ask_origin(asking, machine, there))),
        Program::Claude => Agent::Claude,
        Program::Codex => Agent::Codex,
    };
    let remote = remote_for(&asking.settings, machine.clone());
    let default = std::iter::once((agent.as_str().to_owned(), None));
    let added = asking.profiles.iter().filter(|p| p.agent == agent);
    for (key, profile) in default.chain(added.map(|p| (p.id.clone(), Some(p)))) {
        let account = if there {
            account_there(agent, &remote, profile)
        } else {
            Account::Unknown
        };
        say(Answer::Account(key, account));
    }
}

/// Who is signed in there in `profile` (`None`: the agent's default one). Blocking.
pub fn account_there(agent: Agent, remote: &Remote, profile: Option<&Profile>) -> Account {
    if agent == Agent::Codex {
        return match glint_agent::auth::codex_status_there(remote, profile) {
            Some(Some(who)) => Account::SignedIn(who),
            Some(None) => Account::SignedOut,
            None => Account::Unknown,
        };
    }
    match glint_agent::auth::status_there(remote, profile) {
        Some(status) if status.logged_in => Account::SignedIn(
            [status.email, status.subscription]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
        ),
        Some(_) => Account::SignedOut,
        None => Account::Unknown,
    }
}

/// Whether the machine's git reads the open project's `origin`.
fn ask_origin(asking: &Asking, machine: &Machine, has_git: bool) -> Origin {
    let Some((project, git)) = &asking.project else {
        return Origin::NoProject;
    };
    let Some(url) = machines::origin_url(project, git) else {
        return Origin::None;
    };
    let host = remote_machine::host_of(&url);
    if !has_git {
        return Origin::NeedsGit { host };
    }
    match remote_machine::can_read_origin(&machines::git_on(machine), &url) {
        Ok(()) => Origin::Reads { host },
        Err(why) => Origin::Refused {
            host,
            why,
            command: format!("git ls-remote {}", remote_machine::without_password(&url)),
        },
    }
}

/// What an installer that runs there says.
#[derive(Debug)]
pub enum InstallNews {
    /// More lines of its output.
    Output(Vec<String>),
    /// It ended, or did not run.
    Ended(Result<(), InstallError>),
}

/// Why an installer did not do its work.
#[derive(Debug)]
pub enum InstallError {
    /// The machine did not answer.
    Unreached(Refusal),
    /// It could not be started, or its end could not be waited for.
    Run(std::io::Error),
    /// It ended with this exit code.
    Code(i32),
    /// A signal ended it.
    Signal,
}

impl InstallError {
    /// The error as it is shown, in `locale`; its cause speaks as it does.
    pub fn text(&self, locale: Locale) -> String {
        match self {
            InstallError::Unreached(why) => why.to_string(),
            InstallError::Run(error) => error.to_string(),
            InstallError::Code(code) => tr!(locale, "exit code {code}", code = code),
            InstallError::Signal => tr!(locale, "It was stopped there.").to_owned(),
        }
    }
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text(Locale::En))
    }
}

impl std::error::Error for InstallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            InstallError::Unreached(why) => Some(why),
            InstallError::Run(error) => Some(error),
            InstallError::Code(_) | InstallError::Signal => None,
        }
    }
}

/// An installer that runs on another machine. Dropping it stops the installer.
pub struct Install {
    stopped: Arc<AtomicBool>,
    child: Arc<std::sync::Mutex<Option<std::process::Child>>>,
}

impl Install {
    /// Runs the installer of `program` on the machine of `asking`, on a thread of its own; its
    /// output and its end go to `say`.
    pub fn start(
        program: Program,
        asking: Asking,
        say: impl Fn(InstallNews) + Send + Sync + 'static,
    ) -> Install {
        let install = Install {
            stopped: Arc::default(),
            child: Arc::default(),
        };
        let (stopped, child) = (install.stopped.clone(), install.child.clone());
        let say = Arc::new(say);
        let told = say.clone();
        let spawned = std::thread::Builder::new()
            .name("glint-machine-install".into())
            .spawn(move || {
                let ended = run_installer(program, &asking, &stopped, &child, &*say);
                if !stopped.load(Ordering::SeqCst) {
                    say(InstallNews::Ended(ended));
                }
            });
        if let Err(error) = spawned {
            told(InstallNews::Ended(Err(InstallError::Run(error))));
        }
        install
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(child) = lock(&self.child).as_mut() {
            kill_tree(child);
        }
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The command that runs `line`, an installer's own command, with the shell it is written for.
fn installer(line: &str, platform: Platform) -> Command {
    match platform {
        Platform::Mac | Platform::Linux => Command::new("sh").args(["-c", line]),
        Platform::Windows => Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
            ])
            // Its output is read as UTF-8 here. A process without a console cannot set it.
            .arg(format!(
                "try {{ [Console]::OutputEncoding = [Text.Encoding]::UTF8 }} catch {{ }}; {line}"
            )),
    }
}

fn run_installer(
    program: Program,
    asking: &Asking,
    stopped: &AtomicBool,
    running: &std::sync::Mutex<Option<std::process::Child>>,
    say: &(dyn Fn(InstallNews) + Sync),
) -> Result<(), InstallError> {
    let machine = asking.reach().map_err(InstallError::Unreached)?;
    let line = program.install_command(machine.platform);
    let mut carrier = machine.carry(&installer(line, machine.platform));
    carrier
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let (stdout, stderr) = {
        let mut running = lock(running);
        // Stopped before it began.
        if stopped.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut child = carrier.spawn_alone().map_err(InstallError::Run)?;
        let pipes = (child.stdout.take(), child.stderr.take());
        *running = Some(child);
        pipes
    };
    std::thread::scope(|scope| {
        let errors = stderr.map(|stderr| {
            std::thread::Builder::new()
                .name("glint-machine-install-errors".into())
                .spawn_scoped(scope, move || read_lines(stderr, say))
        });
        if let Some(stdout) = stdout {
            read_lines(stdout, say);
        }
        if let Some(Err(error)) = errors {
            log::warn!("the installer's errors were not read: {error}");
        }
    });
    // Out of the lock: stopping must not wait for it.
    let Some(mut child) = lock(running).take() else {
        return Ok(());
    };
    let ended = child.wait().map_err(InstallError::Run)?;
    match ended.code() {
        Some(0) => Ok(()),
        Some(code) => Err(InstallError::Code(code)),
        None => Err(InstallError::Signal),
    }
}

/// Reads `from` to its end, saying whole lines.
fn read_lines(mut from: impl std::io::Read, say: &(dyn Fn(InstallNews) + Sync)) {
    let mut splitter = LineSplitter::default();
    let mut buffer = [0; 8192];
    let told = |lines: Vec<String>| {
        let lines: Vec<String> = lines
            .into_iter()
            .filter(|line| !line.trim().is_empty())
            .collect();
        if !lines.is_empty() {
            say(InstallNews::Output(lines));
        }
    };
    loop {
        match from.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => told(splitter.push(buffer.get(..read).unwrap_or_default())),
        }
    }
    told(splitter.finish().into_iter().collect());
}

/// The system's name in a row.
pub fn system_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "macOS",
        Platform::Windows => "Windows",
        Platform::Linux => "Linux",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> Report {
        let mut report = Report::default().starts(everyone(&[]));
        report.hear(Answer::System(Platform::Windows));
        report.hear(Answer::Reached);
        report
    }

    fn hear(report: &mut Report, answers: impl IntoIterator<Item = Answer>) {
        for answer in answers {
            report.hear(answer);
        }
    }

    /// The count waits for every answer, then says what is left: a row that needs another first is
    /// left too, Codex never is, and neither is `origin` without a project.
    #[test]
    fn what_is_left() {
        let mut report = report();
        assert_eq!(report.left(), Left::Asking);
        hear(
            &mut report,
            [
                Answer::Program(Program::Git, Found::No),
                Answer::Program(Program::Codex, Found::No),
                Answer::Account("codex".into(), Account::Unknown),
                Answer::Program(Program::Claude, Found::No),
                Answer::Account("claude".into(), Account::Unknown),
            ],
        );
        assert_eq!(report.left(), Left::Asking);
        let host = Some("github.com".to_owned());
        report.hear(Answer::Origin(Origin::NeedsGit { host: host.clone() }));
        assert_eq!(report.header_in(Locale::En), "4 things left");
        hear(
            &mut report,
            [
                Answer::Program(Program::Git, Found::Yes),
                Answer::Program(Program::Claude, Found::Yes),
                Answer::Account("claude".into(), Account::SignedOut),
                Answer::Origin(Origin::Reads { host }),
            ],
        );
        assert_eq!(report.header_in(Locale::En), "1 thing left");
        // This computer says what it is.
        let nobody = "Nobody is signed in to Claude here";
        assert_eq!(report.header_here(Locale::En), nobody);
        report.hear(Answer::Account("claude".into(), Account::Unknown));
        let silent = "Claude Code did not say who is signed in here";
        assert_eq!(report.header_here(Locale::En), silent);
        report.hear(Answer::Account(
            "claude".into(),
            Account::SignedIn("me@home.dev".into()),
        ));
        assert_eq!(report.header_in(Locale::En), "Ready for tasks");
        assert!(report.is_ready());
        // Signed in to a profile alone, it is ready too: the row says which one.
        report.accounts[0].1 = Account::SignedOut;
        let work = Who {
            key: "work".into(),
            agent: Agent::Claude,
            name: Some("Work".into()),
        };
        let account = Account::SignedIn("me@office.dev".into());
        report.accounts.push((work, account));
        assert!(report.is_ready());
        assert_eq!(report.rows(true, Locale::En)[2].says, "Work: me@office.dev");
        for origin in [Origin::NoProject, Origin::None] {
            report.hear(Answer::Origin(origin));
            assert!(report.is_ready());
        }
        report.hear(Answer::Lost(Refusal::Unreachable("it is asleep".into())));
        assert!(!report.is_ready());
        assert_eq!(report.header_in(Locale::En), "Unreachable: it is asleep");
    }

    /// The agents of the roles have to be there, and no other one.
    #[test]
    fn whose_agents_are_needed() {
        use Agent::{Claude, Codex, Cursor};
        let cases = [
            (vec![Claude, Claude], Needs::Claude),
            (vec![Codex, Codex], Needs::Codex),
            (vec![Codex, Cursor], Needs::Codex),
            (vec![Claude, Codex], Needs::Both),
            (vec![Cursor], Needs::Claude),
        ];
        for (agents, needs) in cases {
            assert_eq!(Needs::of(&agents), needs, "{agents:?}");
        }
    }

    /// What is left follows the agents that are needed: Codex and its account alone, or those of
    /// both, and this computer names the one that is missing.
    #[test]
    fn the_needed_agents_are_counted() {
        let mut report = report();
        hear(
            &mut report,
            [
                Answer::Program(Program::Git, Found::Yes),
                Answer::Program(Program::Claude, Found::No),
                Answer::Account("claude".into(), Account::Unknown),
                Answer::Program(Program::Codex, Found::Yes),
                Answer::Account("codex".into(), Account::SignedOut),
                Answer::Origin(Origin::NoProject),
            ],
        );
        let names = |report: &Report| -> Vec<String> {
            let rows = report.rows(true, Locale::En).into_iter();
            rows.map(|row| row.name).collect()
        };
        report.needs = Needs::Codex;
        assert_eq!(report.left(), Left::Things(1));
        assert_eq!(
            report.header_here(Locale::En),
            "Nobody is signed in to Codex here"
        );
        assert_eq!(
            names(&report),
            ["Git", "Codex", "Codex account", "GitHub", "Claude Code"]
        );
        let account = &report.rows(true, Locale::En)[2];
        assert_eq!(account.fix, Some(Fix::SignIn("codex".into())));
        report.needs = Needs::Both;
        assert_eq!(report.left(), Left::Things(3));
        assert_eq!(
            report.header_here(Locale::En),
            "Not installed here: Claude Code"
        );
        assert_eq!(names(&report).len(), 6);
    }

    /// A machine paired by code installs what installs alone; over SSH, and where a password is
    /// asked for, there is a command to copy.
    #[test]
    fn what_a_row_offers() {
        let mut report = report();
        let row = |report: &Report, by_code: bool, at: usize| {
            report.rows(by_code, Locale::En).swap_remove(at)
        };
        hear(
            &mut report,
            [
                Answer::Program(Program::Git, Found::No),
                Answer::Program(Program::Codex, Found::No),
            ],
        );
        assert_eq!(row(&report, true, 0).fix, Some(Fix::Install(Program::Git)));
        assert_eq!(row(&report, true, 4).mark, Mark::Optional);
        let winget = Program::Git.install_command(Platform::Windows);
        assert_eq!(row(&report, false, 0).fix, Some(Fix::Copy(winget.into())));
        report.platform = Some(Platform::Linux);
        let apt = Fix::Copy("sudo apt install git".into());
        assert_eq!(row(&report, true, 0).fix, Some(apt));
        assert_eq!(
            row(&report, true, 4).fix,
            Some(Fix::Install(Program::Codex))
        );
    }

    #[test]
    fn the_older_glint_is_the_one_to_update() {
        assert!(ours_is_older("999.0.0"));
        assert!(!ours_is_older("0.1.0"));
        assert!(!ours_is_older(glint_link::VERSION));
        assert!(versions_differ("999.0.0", Locale::En).ends_with("Update it here."));
        assert!(versions_differ("0.1.0", Locale::En).ends_with("Update it there."));
    }
}
