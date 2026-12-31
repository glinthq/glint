//! git on another machine, over SSH: the project cloned or fetched there, a task's worktree made
//! and removed there, its files written and committed there, and its branch pushed from there to
//! the project's own `origin`.
//!
//! Every command is `git -C <folder> …`, quoted for that machine's shell by
//! [`glint_platform::remote::Command`]. Every call is blocking and goes over the network:
//! never on the UI thread.

use glint_platform::Platform;
use glint_platform::remote::{Command, Error, Machine};

/// The `ssh` that meets a host for the first time: its key is taken, since nobody is there to say
/// yes. A key that changed still fails. It goes in `GIT_SSH_COMMAND`, which git takes before any
/// other way to say it.
const MEET_HOST: &str = "ssh -o StrictHostKeyChecking=accept-new";

/// git on a machine: the machine, and its `git`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Git {
    /// The machine.
    pub machine: Machine,
    /// git there: `git`, unless the machine says otherwise.
    pub program: String,
}

/// What [`clone_or_fetch`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    /// The project's folder there: `{folder}/{repo name}`.
    pub path: String,
    /// Whether it was cloned now (else fetched).
    pub cloned: bool,
}

/// Why [`clone_or_fetch`] gave no project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectError {
    /// No folder name can be taken from the project's `origin`.
    NoName {
        /// The URL, without its password.
        url: String,
    },
    /// The folder the project would be in is a checkout of something else.
    OtherRepository {
        /// The folder there.
        folder: String,
        /// The repository it is a checkout of, as [`repository_shown`] says it; `None`: it
        /// has no `origin`.
        found: Option<String>,
        /// The project's repository, said the same way.
        wanted: String,
    },
    /// The clone or the fetch failed.
    Git {
        /// The folder there: where projects live for a clone, the checkout for a fetch.
        folder: String,
        /// The command, as it would be typed there, without a password.
        command: String,
        /// Why.
        source: Error,
    },
    /// The folder could not be looked at, or the machine did not answer.
    Machine(Error),
}

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProjectError::NoName { url } => {
                write!(f, "No project folder name can be taken from {url}.")
            }
            ProjectError::OtherRepository {
                folder,
                found,
                wanted,
            } => {
                match found {
                    Some(found) => write!(f, "{folder} is a checkout of {found}, not {wanted}.")?,
                    None => write!(
                        f,
                        "{folder} is a git repository with no origin, not a checkout of {wanted}."
                    )?,
                }
                write!(
                    f,
                    " On the computer that sends the task, change this machine's \"folder\" in \
                     glint.machines (settings.json) to another folder, or to a checkout of \
                     {wanted}."
                )
            }
            ProjectError::Git { source, .. } | ProjectError::Machine(source) => {
                write!(f, "{source}")
            }
        }
    }
}

impl std::error::Error for ProjectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ProjectError::Git { source, .. } | ProjectError::Machine(source) => Some(source),
            ProjectError::NoName { .. } | ProjectError::OtherRepository { .. } => None,
        }
    }
}

impl From<Error> for ProjectError {
    fn from(error: Error) -> Self {
        ProjectError::Machine(error)
    }
}

impl Git {
    /// git on `machine`.
    pub fn new(machine: Machine) -> Git {
        Git {
            machine,
            program: "git".into(),
        }
    }

    /// `git -C <folder> <args>`.
    pub fn command<I, S>(&self, folder: &str, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Command::new(self.program.clone())
            .args(["-C", folder])
            .args(args)
    }

    /// Runs `git -C <folder> <args>` there; its stdout.
    pub fn run<I, S>(&self, folder: &str, args: I) -> Result<String, Error>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let output = self.machine.run(&self.command(folder, args))?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Whether `folder` there is a git checkout.
    pub fn is_repository(&self, folder: &str) -> Result<bool, Error> {
        if !self.machine.is_dir(folder)? {
            return Ok(false);
        }
        match self.run(folder, ["rev-parse", "--git-dir"]) {
            Ok(_) => Ok(true),
            Err(Error::Failed { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// The name of the project's folder there: the last part of `origin`'s URL without `.git`
/// (`https://github.com/glinthq/glint.git` and `git@github.com:glinthq/glint` are `glint`).
pub fn repo_name(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let last = url.rsplit(['/', ':', '\\']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    let usable = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    usable.then(|| name.to_string())
}

/// Where a git URL points: its host, for one that names a host, and the path there.
struct Address {
    host: Option<String>,
    /// Without a `/` at its ends and without a last `.git`.
    path: String,
    /// The host is a name from someone's `~/.ssh/config`, not one others know.
    alias: bool,
}

fn address(url: &str) -> Address {
    let url = url.trim();
    let (ssh, authority, path) = match url.split_once("://") {
        Some((scheme, rest)) if !scheme.eq_ignore_ascii_case("file") => {
            let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
            (scheme.to_ascii_lowercase().contains("ssh"), authority, path)
        }
        Some((_, path)) => (false, "", path),
        // `git@github.com:glinthq/glint`: a `:` before any slash. One letter before it is a
        // drive (`D:\glint`).
        None => match url.split_once(':') {
            Some((authority, path)) if authority.len() > 1 && !authority.contains(['/', '\\']) => {
                (true, authority, path)
            }
            _ => (false, "", url),
        },
    };
    if authority.is_empty() {
        let path = path.replace('\\', "/");
        let path = path.trim_end_matches('/');
        return Address {
            host: None,
            path: path.strip_suffix(".git").unwrap_or(path).to_string(),
            alias: false,
        };
    }
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    // The port goes; an IPv6 address keeps its colons, in brackets.
    let host = match host.split_once(']') {
        Some((address, _)) => address.trim_start_matches('['),
        None => host.split_once(':').map_or(host, |(host, _)| host),
    };
    let path = path.trim_matches('/');
    let host = host.to_ascii_lowercase();
    // No name others know ends like `github.com-work` (but for one in another script, `xn--…`).
    let last = host.rsplit('.').next().unwrap_or_default();
    let alias = ssh
        && !host.contains(':')
        && (!host.contains('.') || (last.contains('-') && !last.starts_with("xn--")));
    Address {
        // GitHub's SSH on the port of https has a host of its own.
        host: Some(match host.as_str() {
            "ssh.github.com" => "github.com".into(),
            _ => host,
        }),
        path: path.strip_suffix(".git").unwrap_or(path).to_string(),
        alias,
    }
}

/// Whether two git URLs name one repository: `git@github.com:glinthq/glint` and
/// `https://github.com/glinthq/glint.git` do. An SSH host that is an alias from someone's
/// `~/.ssh/config` (`github-work`, `github.com-work`) says nothing here, so only its path is
/// compared.
pub fn same_repository(one: &str, other: &str) -> bool {
    let (one, other) = (address(one), address(other));
    match (&one.host, &other.host) {
        (Some(a), Some(b)) => {
            (a == b || one.alias || other.alias) && one.path.eq_ignore_ascii_case(&other.path)
        }
        (None, None) => one.path == other.path,
        _ => false,
    }
}

/// The repository a git URL names, to show: `github.com/glinthq/glint`. The user name and the
/// password a URL may hold are left out.
pub fn repository_shown(url: &str) -> String {
    let address = address(url);
    match address.host {
        Some(host) => format!("{host}/{}", address.path),
        None => address.path,
    }
}

/// `url` without the password it may hold; an https one also without the user name, which may
/// be a token.
pub fn without_password(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let (authority, path) = match rest.find('/') {
        Some(slash) => rest.split_at(slash),
        None => (rest, ""),
    };
    let Some((user, host)) = authority.rsplit_once('@') else {
        return url.to_string();
    };
    if scheme.to_ascii_lowercase().starts_with("http") {
        return format!("{scheme}://{host}{path}");
    }
    let user = user.split_once(':').map_or(user, |(user, _)| user);
    format!("{scheme}://{user}@{host}{path}")
}

/// Why the machine cannot read a project's `origin`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OriginRefused {
    /// `host` refused the machine's SSH key, or it has none.
    Key {
        /// The host, as `ssh` names it.
        host: String,
    },
    /// `host` asks for a sign-in over https, and git there has none.
    SignIn {
        /// The host of the URL.
        host: String,
    },
    /// Anything else, in git's own words: their last line.
    Said(String),
    /// The machine did not answer.
    Unreachable(Error),
}

impl std::fmt::Display for OriginRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OriginRefused::Key { host } => {
                write!(f, "{host} did not accept the SSH key of the machine.")
            }
            OriginRefused::SignIn { host } => {
                write!(f, "git on the machine is not signed in to {host}.")
            }
            OriginRefused::Said(line) => f.write_str(line),
            OriginRefused::Unreachable(source) => write!(f, "{source}"),
        }
    }
}

impl std::error::Error for OriginRefused {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            OriginRefused::Unreachable(source) => Some(source),
            OriginRefused::Key { .. } | OriginRefused::SignIn { .. } | OriginRefused::Said(_) => {
                None
            }
        }
    }
}

/// Asks from the machine whether its git can read `url`, a project's `origin` here, with the
/// machine's own sign-in: a password in `url` stays here. git may not ask anything there, where
/// nobody would see the question. Blocking.
pub fn can_read_origin(git: &Git, url: &str) -> Result<(), OriginRefused> {
    let url = without_password(url.trim());
    let args = ["ls-remote", "--quiet", "--", &url, "HEAD"];
    let quiet = [("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never")];
    let stderr = match run_asking_the_host(git, None, &url, &args, &quiet) {
        Ok(()) => return Ok(()),
        Err(Error::Failed { stderr, .. }) => stderr,
        Err(error) => return Err(OriginRefused::Unreachable(error)),
    };
    if let Some(host) = host_that_refused_the_key(&stderr) {
        return Err(OriginRefused::Key { host });
    }
    let asked = [
        "could not read Username",
        "could not read Password",
        "Authentication failed",
        "terminal prompts disabled",
        "user interactivity has been disabled",
    ];
    if asked.iter().any(|words| stderr.contains(words))
        && let Some(host) = address(&url).host
    {
        return Err(OriginRefused::SignIn { host });
    }
    let last = stderr.lines().rev().map(str::trim).find(|l| !l.is_empty());
    Err(OriginRefused::Said(last.unwrap_or_default().to_owned()))
}

/// The host of a git URL (`github.com`); `None` for a folder.
pub fn host_of(url: &str) -> Option<String> {
    address(url).host
}

/// Where an account on `host` takes a new SSH key, for a host Glint knows.
pub fn new_key_page(host: &str) -> Option<&'static str> {
    ["github.com", "ssh.github.com"]
        .contains(&host)
        .then_some("https://github.com/settings/ssh/new")
}

/// What a folder there is to git.
enum Checkout {
    /// Not the top folder of a checkout, or not there.
    None,
    /// The top folder of a checkout, with its `origin`'s URL, if any: as it is written there,
    /// then as git reads it (`url.….insteadOf` may turn it into another).
    Of(Vec<String>),
}

fn checkout(git: &Git, folder: &str) -> Result<Checkout, Error> {
    if !git.machine.is_dir(folder)? {
        return Ok(Checkout::None);
    }
    let said = match git.run(
        folder,
        ["rev-parse", "--is-inside-work-tree", "--show-prefix"],
    ) {
        Ok(said) => said,
        // A checkout git does not read: one of another account (`safe.directory`), or one with
        // a broken setting. git's words say why. A folder inside it is a plain folder.
        Err(Error::Failed { code, stderr })
            if !stderr.contains("not a git repository") && has_git_entry(git, folder)? =>
        {
            return Err(Error::Failed { code, stderr });
        }
        Err(Error::Failed { .. }) => return Ok(Checkout::None),
        Err(error) => return Err(error),
    };
    // The second line is the way from the top folder to this one: empty in the top folder.
    let mut lines = said.lines();
    let inside = lines.next().is_some_and(|line| line.trim() == "true");
    if !inside || lines.next().is_some_and(|prefix| !prefix.trim().is_empty()) {
        return Ok(Checkout::None);
    }
    let mut urls = Vec::new();
    for ask in [
        ["config", "--get", "remote.origin.url"],
        ["remote", "get-url", "origin"],
    ] {
        match git.run(folder, ask) {
            Ok(url) => urls.push(url.trim().to_string()),
            Err(Error::Failed { .. }) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(Checkout::Of(urls))
}

/// Whether `folder` there has a `.git`: a folder, or the file of a worktree or a submodule.
fn has_git_entry(git: &Git, folder: &str) -> Result<bool, Error> {
    let entry = git.machine.join(folder, &[".git"]);
    Ok(git.machine.is_dir(&entry)? || git.machine.read_file(&entry)?.is_some())
}

/// [`run_asking_the_host`]; a refused SSH key says what to do before what git said.
fn run_with_origin(
    git: &Git,
    folder: Option<&str>,
    remote: &str,
    args: &[&str],
) -> Result<(), Error> {
    match run_asking_the_host(git, folder, remote, args, &[]) {
        Err(Error::Failed { code, stderr }) => Err(Error::Failed {
            code,
            stderr: match refused_key(&stderr, folder) {
                Some(advice) => format!("{advice}\n{stderr}"),
                None => stderr,
            },
        }),
        done => done,
    }
}

/// Runs git there with `args`, which talk to `remote` (a URL, or a remote's name); in the
/// checkout `folder`, or in none for a clone. It runs as git is set up there, with `env` too. Only
/// when `ssh` has never seen the host, the host's key is taken by a harmless question first and the
/// command runs again, so the person's own `core.sshCommand`, wherever they set it, is what
/// clones, fetches and pushes.
fn run_asking_the_host(
    git: &Git,
    folder: Option<&str>,
    remote: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<(), Error> {
    let command = |args: &[&str]| {
        let command = match folder {
            Some(folder) => git.command(folder, args.iter().copied()),
            None => Command::new(git.program.clone()).args(args.iter().copied()),
        };
        env.iter()
            .fold(command, |command, (name, value)| command.env(*name, *value))
    };
    let run = |args: &[&str]| git.machine.run(&command(args)).map(drop);
    let mut done = run(args);
    if matches!(&done, Err(Error::Failed { stderr, .. }) if is_new_host(stderr)) {
        // What it answers does not matter: a key that is refused, say, is refused again below.
        let ask =
            command(&["ls-remote", "--quiet", "--", remote]).env("GIT_SSH_COMMAND", MEET_HOST);
        git.machine.run(&ask).ok();
        done = run(args);
    }
    done
}

/// Whether `ssh` stopped because it has never seen the host and could not ask. With
/// `StrictHostKeyChecking yes`, or a key that changed, it says that strict checking was
/// requested: then the key is not Glint's to take. (`ssh` speaks only English.)
fn is_new_host(said: &str) -> bool {
    said.contains("Host key verification failed") && !said.contains("strict checking")
}

/// The host that refused the machine's key: `ssh` says
/// `git@github.com: Permission denied (publickey).`
fn host_that_refused_the_key(said: &str) -> Option<String> {
    let who = said.lines().find_map(|line| {
        let (who, methods) = line.split_once(": Permission denied (")?;
        methods.contains("publickey").then_some(who.trim())
    })?;
    Some(
        who.rsplit_once('@')
            .map_or(who, |(_, host)| host)
            .to_owned(),
    )
}

/// What to do when `said` has a host's refusal of the key. For the checkout `folder` there, it is
/// that checkout's `origin` that counts, not the project's here.
fn refused_key(said: &str, folder: Option<&str>) -> Option<String> {
    let host = host_that_refused_the_key(said)?;
    let place = match new_key_page(&host) {
        Some(page) => format!("at {page}"),
        None => format!("to your account on {host}"),
    };
    let project = match folder {
        Some(folder) => format!("the checkout in {folder}"),
        None => "the project".to_string(),
    };
    Some(format!(
        "{host} denied the SSH key of the computer the task runs on. Make one there with \
         ssh-keygen -t ed25519 and add it {place}, or give {project} an https origin."
    ))
}

/// Whether `folder`, a full path there, is the home folder there.
fn is_home(git: &Git, folder: &str) -> Result<bool, Error> {
    let plain = |path: &str| {
        let path = git.machine.join(path, &[]);
        let path = path.trim_end_matches(['/', '\\']).to_string();
        match git.machine.platform {
            Platform::Windows => path.replace('\\', "/").to_lowercase(),
            Platform::Mac | Platform::Linux => path,
        }
    };
    Ok(plain(folder) == plain(&git.machine.home()?))
}

/// Makes sure the project is on the machine and up to date. `folder` is where projects live
/// there, `url` the project's `origin` here. The project is `folder` itself when that is a
/// checkout of it, else `{folder}/{repo name}`: fetched when it is there, cloned when it is
/// missing. A checkout of another repository in either place is refused, and nothing is
/// cloned. Its path is a full path there.
pub fn clone_or_fetch(git: &Git, folder: &str, url: &str) -> Result<Project, ProjectError> {
    let name = repo_name(url).ok_or_else(|| ProjectError::NoName {
        url: without_password(url),
    })?;
    let folder = git.machine.absolute(folder)?;
    let folder = folder.as_str();
    let path = git.machine.join(folder, &[name.as_str()]);
    let is_project = |found: &Checkout| matches!(found, Checkout::Of(origins) if origins.iter().any(|origin| same_repository(origin, url)));
    let fetched = |path: &str| {
        let args = ["fetch", "--prune", "origin"];
        run_with_origin(git, Some(path), "origin", &args).map_err(|source| ProjectError::Git {
            folder: path.to_string(),
            command: format!("git {}", args.join(" ")),
            source,
        })?;
        Ok(Project {
            path: path.to_string(),
            cloned: false,
        })
    };
    let chosen = checkout(git, folder)?;
    if is_project(&chosen) {
        return fetched(folder);
    }
    let inner = checkout(git, &path)?;
    if is_project(&inner) {
        return fetched(&path);
    }
    for (place, found) in [(folder, chosen), (path.as_str(), inner)] {
        let Checkout::Of(origins) = found else {
            continue;
        };
        // The home folder holds projects even when it is a repository itself (dotfiles).
        if place == folder && is_home(git, folder)? {
            continue;
        }
        return Err(ProjectError::OtherRepository {
            folder: place.to_string(),
            found: origins.first().map(|origin| repository_shown(origin)),
            wanted: repository_shown(url),
        });
    }
    // clone makes the project's own folder, not the folders above it.
    git.machine.make_dir(folder)?;
    run_with_origin(git, None, url, &["clone", "--", url, &path]).map_err(|source| {
        ProjectError::Git {
            folder: folder.to_string(),
            command: format!("git clone -- {} {path}", without_password(url)),
            source,
        }
    })?;
    Ok(Project { path, cloned: true })
}

/// Adds the worktree `worktree` there on `branch`: a new branch from `base` (`origin/main`)
/// when the project there has no such branch, else that branch. A folder already on
/// `branch` is kept as it is.
pub fn worktree_add(
    git: &Git,
    project: &str,
    worktree: &str,
    branch: &str,
    base: &str,
) -> Result<(), Error> {
    // git takes a relative worktree from the project's folder, not from the home folder.
    let worktree = git.machine.absolute(worktree)?;
    let worktree = worktree.as_str();
    if git.is_repository(worktree)? {
        let head = git.run(worktree, ["rev-parse", "--abbrev-ref", "HEAD"])?;
        if head.trim() == branch {
            return Ok(());
        }
    }
    let has_branch = git
        .run(
            project,
            [
                "rev-parse".to_string(),
                "--verify".into(),
                "--quiet".into(),
                format!("refs/heads/{branch}"),
            ],
        )
        .is_ok();
    if has_branch {
        git.run(project, ["worktree", "add", "--", worktree, branch])?;
    } else {
        // A branch on `origin` already (a task taken before) is taken as it is.
        let on_origin = git
            .run(
                project,
                [
                    "rev-parse".to_string(),
                    "--verify".into(),
                    "--quiet".into(),
                    format!("refs/remotes/origin/{branch}"),
                ],
            )
            .is_ok();
        let start = if on_origin {
            format!("origin/{branch}")
        } else {
            base.to_string()
        };
        git.run(
            project,
            [
                "worktree".to_string(),
                "add".into(),
                "--no-track".into(),
                "-b".into(),
                branch.into(),
                "--".into(),
                worktree.into(),
                start,
            ],
        )?;
    }
    Ok(())
}

/// Removes the worktree `worktree` there; `force` removes one with changes too. The branch
/// stays.
pub fn worktree_remove(git: &Git, project: &str, worktree: &str, force: bool) -> Result<(), Error> {
    let worktree = git.machine.absolute(worktree)?;
    let worktree = worktree.as_str();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.extend(["--", worktree]);
    git.run(project, args)?;
    Ok(())
}

/// `git status --porcelain` of `folder` there: one line per changed file.
pub fn status(git: &Git, folder: &str) -> Result<Vec<String>, Error> {
    Ok(git
        .run(folder, ["status", "--porcelain"])?
        .lines()
        .map(str::to_string)
        .collect())
}

/// Commits only `paths` (relative to `folder`, with `/`) there, with `message`: they are
/// added first, and anything else staged stays staged. Nothing to commit is no error.
pub fn commit_paths(git: &Git, folder: &str, message: &str, paths: &[String]) -> Result<(), Error> {
    let mut add = vec!["add".to_string(), "--".into()];
    add.extend(paths.iter().cloned());
    git.run(folder, add)?;
    let changed = git.run(
        folder,
        ["diff", "--cached", "--name-only", "--"]
            .into_iter()
            .map(str::to_string)
            .chain(paths.iter().cloned()),
    )?;
    if changed.trim().is_empty() {
        return Ok(());
    }
    let mut commit = vec![
        "commit".to_string(),
        "--no-verify".into(),
        "-m".into(),
        message.into(),
        "--only".into(),
        "--".into(),
    ];
    commit.extend(paths.iter().cloned());
    git.run(folder, commit)?;
    Ok(())
}

/// Pushes `branch` from `folder` there to `origin`, setting it as the branch's upstream.
pub fn push(git: &Git, folder: &str, branch: &str) -> Result<(), Error> {
    let refspec = format!("{branch}:{branch}");
    // It may go to another host than a fetch (`pushurl`, `pushInsteadOf`).
    let to = git.run(folder, ["remote", "get-url", "--push", "origin"])?;
    run_with_origin(
        git,
        Some(folder),
        to.trim(),
        &["push", "--set-upstream", "origin", &refspec],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_named_after_the_repository() {
        assert_eq!(
            repo_name("https://github.com/glinthq/glint.git").as_deref(),
            Some("glint")
        );
        assert_eq!(
            repo_name("git@github.com:glinthq/glint").as_deref(),
            Some("glint")
        );
        assert_eq!(
            repo_name("/srv/git/extensions/").as_deref(),
            Some("extensions")
        );
        assert_eq!(repo_name("https://example.com/.."), None);
        assert_eq!(repo_name(""), None);
    }

    #[test]
    fn urls_of_one_repository() {
        let same = [
            "git@github.com:glinthq/glint.git",
            "git@github.com:glinthq/glint",
            "github.com:glinthq/glint/",
            "https://github.com/glinthq/glint",
            "https://github.com/glinthq/glint.git/",
            "https://anna:secret@GitHub.com/GlintHQ/Glint.git",
            "ssh://git@github.com:22/glinthq/glint.git",
            "git+ssh://git@github.com/glinthq/glint",
            // An alias from `~/.ssh/config`.
            "git@github-work:glinthq/glint.git",
            "git@github.com-work:glinthq/glint.git",
            "ssh://git@ssh.github.com:443/glinthq/glint.git",
        ];
        for one in same {
            for other in same {
                assert!(same_repository(one, other), "{one} and {other}");
            }
        }
        for other in [
            "git@github.com:anna/glint.git",
            "git@github.com:glinthq/extensions.git",
            "https://gitlab.com/glinthq/glint",
            "https://github.com/glinthq/glint/more",
            "git@github-work:anna/glint.git",
            "git@git.my-company.com:glinthq/glint.git",
            "git@git.xn--p1ai:glinthq/glint.git",
            "/srv/git/glinthq/glint",
            "glinthq/glint",
            r"D:\glinthq\glint",
            "",
        ] {
            assert!(!same_repository(same[0], other), "{other}");
            assert!(!same_repository(same[3], other), "{other}");
        }
        assert!(same_repository(
            "/srv/git/glint.git",
            "file:///srv/git/glint/"
        ));
        assert!(same_repository(r"D:\git\glint", "D:/git/glint.git"));
        assert!(!same_repository("/srv/git/glint", "/srv/git/Glint"));
        assert!(!same_repository("/srv/git/glint", "/srv/other/glint"));
    }

    #[test]
    fn a_shown_repository_keeps_no_password() {
        assert_eq!(
            repository_shown("https://anna:secret@github.com:443/glinthq/glint.git"),
            "github.com/glinthq/glint"
        );
        assert_eq!(repository_shown("ssh://git@[::1]:22/glint"), "::1/glint");
        assert_eq!(repository_shown("/srv/git/glint.git"), "/srv/git/glint");
        for (url, plain) in [
            (
                "https://token@github.com/a/b.git",
                "https://github.com/a/b.git",
            ),
            ("https://anna:secret@github.com", "https://github.com"),
            (
                "ssh://git:secret@example.com:22/a/b",
                "ssh://git@example.com:22/a/b",
            ),
            ("https://github.com/a/b@2", "https://github.com/a/b@2"),
            ("git@github.com:a/b.git", "git@github.com:a/b.git"),
        ] {
            assert_eq!(without_password(url), plain);
        }
    }

    #[test]
    fn a_refused_key_names_its_host() {
        let said = refused_key(
            "Cloning into 'x'...\ngit@gitlab.com: Permission denied (publickey,password).",
            Some("/srv/glint"),
        )
        .expect("advice");
        assert!(said.starts_with("gitlab.com denied"), "{said}");
        assert!(said.contains("to your account on gitlab.com"), "{said}");
        assert!(
            said.ends_with("or give the checkout in /srv/glint an https origin."),
            "{said}"
        );
        assert_eq!(refused_key("Host key verification failed.", None), None);
        assert_eq!(refused_key("fatal: x: Permission denied", None), None);
    }
}
