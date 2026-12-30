//! Linked worktrees for agent chats: a separate checkout of the project on a branch of its own,
//! where one agent works without touching the project's files or another agent's.
//!
//! - [`create`] makes one from the project's `HEAD`, named after the chat's first message
//!   ([`name_from_message`]), keeps its folder out of the project's `git status` (one line
//!   in the common `info/exclude`) and copies the ignored files `.worktreeinclude` lists.
//! - Glint's record ([`Record`], `glint.json` in the worktree's own git dir) keeps where the
//!   chat started and that Glint made it. git leaves the file alone and removes it with the
//!   worktree. Only a worktree with a record is ever removed by Glint ([`remove`]).
//! - [`Repository::linked_worktrees`] lists every linked worktree, whoever made it, for Past
//!   Chats; [`removal_loss`] says what a removal would lose, so the person is asked first.
//!
//! Every call is blocking and runs git: call them off the UI thread.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::{GitError, GitOptions, Head, Repository, StatusOptions};

/// The file in a worktree's git dir that marks it as made by Glint.
pub const RECORD_FILE: &str = "glint.json";
/// Where worktrees go when `glint.agent.worktreeFolder` is not set: inside the project.
pub const DEFAULT_FOLDER: &str = ".glint/worktrees";
/// What a worktree's branch starts with when `glint.agent.worktreeBranchPrefix` is not set.
pub const DEFAULT_BRANCH_PREFIX: &str = "glint/";
/// The file at the project root that lists ignored files a new worktree gets a copy of.
pub const INCLUDE_FILE: &str = ".worktreeinclude";
/// The name of a worktree whose first message has no word to take one from.
const FALLBACK_NAME: &str = "chat";
/// The longest name taken from a message (a number for a taken name comes on top).
const MAX_NAME: usize = 32;
/// How many words of the message the name takes.
const NAME_WORDS: usize = 4;
/// How many numbered names are tried before giving up.
const MAX_TRIES: u32 = 1000;

/// Why a worktree could not be made, listed or removed.
#[derive(Debug)]
#[non_exhaustive]
pub enum WorktreeError {
    /// The project folder is not inside a git repository.
    NotARepository,
    /// The repository has no commit for a worktree to start from.
    NoCommitYet,
    /// The worktree has no Glint record: it was made by hand, by Claude Code or Codex.
    NotMadeByGlint,
    /// The folder is not a linked worktree of the project's repository.
    NotAWorktree(PathBuf),
    /// `glint.agent.worktreeFolder` cannot be used (it leaves the project with `..`).
    Folder(String),
    /// git refused; its words are in the error.
    Git(GitError),
    /// Reading or writing a file failed.
    Io(io::Error),
}

impl fmt::Display for WorktreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorktreeError::NotARepository => f.write_str("The project is not a git repository."),
            WorktreeError::NoCommitYet => f.write_str("The repository has no commit yet."),
            WorktreeError::NotMadeByGlint => {
                f.write_str("Made outside Glint. Remove it where it was made.")
            }
            WorktreeError::NotAWorktree(path) => write!(
                f,
                "{} is not a worktree of this repository.",
                path.display()
            ),
            WorktreeError::Folder(message) => f.write_str(message),
            WorktreeError::Git(err) => f.write_str(&err.words()),
            WorktreeError::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for WorktreeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WorktreeError::Git(err) => Some(err),
            WorktreeError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<GitError> for WorktreeError {
    fn from(err: GitError) -> Self {
        WorktreeError::Git(err)
    }
}

impl From<io::Error> for WorktreeError {
    fn from(err: io::Error) -> Self {
        WorktreeError::Io(err)
    }
}

impl GitError {
    /// What git itself said, for a person to read: its error output when it refused,
    /// this error's description otherwise.
    pub fn words(&self) -> String {
        match self {
            GitError::Command { stderr, .. } if !stderr.trim().is_empty() => {
                stderr.trim().to_owned()
            }
            other => other.to_string(),
        }
    }
}

/// Where new worktrees go and what their branches are called (the
/// `glint.agent.worktreeFolder` and `glint.agent.worktreeBranchPrefix` settings).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeSettings {
    /// A folder relative to the project, absolute, or `~/…`.
    pub folder: String,
    /// What each branch name starts with (`glint/`).
    pub branch_prefix: String,
    /// The person's home folder, for a `~/…` folder.
    pub home: Option<PathBuf>,
    /// Folders of the project, relative to its repository, linked into each new worktree instead of
    /// starting without them (`glint.agent.worktreeSharedFolders`, Orca's
    /// `worktree.sharedDirectories`). Only folders git ignores are shared.
    pub shared_folders: Vec<PathBuf>,
}

impl Default for WorktreeSettings {
    fn default() -> Self {
        Self {
            folder: DEFAULT_FOLDER.to_owned(),
            branch_prefix: DEFAULT_BRANCH_PREFIX.to_owned(),
            home: None,
            shared_folders: Vec::new(),
        }
    }
}

/// The folder a project's worktrees go into ([`worktrees_folder`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreesFolder {
    /// Where each worktree's own folder is made.
    pub path: PathBuf,
    /// The folder relative to the project root when it is inside the project: the tree,
    /// the index, search and the watcher leave it out, and git status is told to.
    pub inside_project: Option<PathBuf>,
}

/// Where the worktrees of the project at `project` go, from the `glint.agent.worktreeFolder`
/// value `setting`. A relative folder is inside the project; an absolute or `~/…` one holds
/// each project apart, in a folder named as the project's.
pub fn worktrees_folder(
    project: &Path,
    setting: &str,
    home: Option<&Path>,
) -> Result<WorktreesFolder, WorktreeError> {
    let setting = setting.trim();
    let setting = if setting.is_empty() {
        DEFAULT_FOLDER
    } else {
        setting
    };
    let project_name = project
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| OsString::from("project"));
    let home_rest = setting
        .strip_prefix('~')
        .filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
    if let Some(rest) = home_rest {
        let home = home.ok_or_else(|| {
            WorktreeError::Folder(format!("{setting} needs a home folder, and there is none."))
        })?;
        let rest = rest.trim_start_matches(['/', '\\']);
        let base = if rest.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rest)
        };
        return Ok(WorktreesFolder {
            path: base.join(project_name),
            inside_project: None,
        });
    }
    let path = Path::new(setting);
    if path.is_absolute() {
        return Ok(WorktreesFolder {
            path: path.join(project_name),
            inside_project: None,
        });
    }
    let mut relative = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            _ => {
                return Err(WorktreeError::Folder(format!(
                    "{setting} is not a folder inside the project."
                )));
            }
        }
    }
    if relative.as_os_str().is_empty() {
        return Err(WorktreeError::Folder(format!(
            "{setting} is the project itself, not a folder inside it."
        )));
    }
    Ok(WorktreesFolder {
        path: project.join(&relative),
        inside_project: Some(relative),
    })
}

/// A worktree's name from the chat's first message: its first four words of ASCII letters
/// and digits, lower case, joined by `-`, at most 32 characters ("Fix the caret blink" →
/// `fix-the-caret-blink`). Cyrillic is transliterated first, by GOST 7.79-2000 system B
/// («Почини мигание курсора» → `pochini-miganie-kursora`); with no such word, `chat`.
pub fn name_from_message(message: &str) -> String {
    let text = transliterate(message);
    let mut name = String::new();
    for word in text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(NAME_WORDS)
    {
        let word = word.to_ascii_lowercase();
        let extra = usize::from(!name.is_empty()) + word.len();
        if name.len() + extra > MAX_NAME {
            if name.is_empty() {
                name = word[..MAX_NAME].to_owned();
            }
            break;
        }
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(&word);
    }
    if name.is_empty() {
        FALLBACK_NAME.to_owned()
    } else {
        name
    }
}

/// Cyrillic letters in Latin ones, by GOST 7.79-2000 system B, without its apostrophes and
/// backticks (a name has no use for them). Every other character stays as it is.
fn transliterate(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let lower = c.to_lowercase().next().unwrap_or(c);
        let latin = match lower {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' | 'ґ' => "g",
            'д' => "d",
            'е' => "e",
            'ё' => "yo",
            'є' => "ye",
            'ж' => "zh",
            'з' => "z",
            'и' | 'і' => "i",
            'ї' => "yi",
            'й' => "j",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' | 'ў' => "u",
            'ф' => "f",
            'х' => "x",
            // `c` before i, e, y and j (the letters that follow it in Latin), `cz` elsewhere.
            'ц' => match chars.get(i + 1).and_then(|next| next.to_lowercase().next()) {
                Some('и' | 'і' | 'е' | 'є' | 'ы' | 'й') => "c",
                _ => "cz",
            },
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "shh",
            'ъ' | 'ь' => "",
            'ы' => "y",
            'э' => "e",
            'ю' => "yu",
            'я' => "ya",
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(latin);
    }
    out
}

/// Where a chat started: the project's `HEAD` when its worktree was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The branch the project had checked out; `None` for a detached `HEAD`.
    pub base_branch: Option<String>,
    /// The commit the worktree started from.
    pub base_commit: String,
    /// The branch Glint made with the worktree; `None` in a record written before Glint kept
    /// it, and for a worktree made on a branch of another name.
    pub own_branch: Option<String>,
}

impl Record {
    /// The record as `glint.json` holds it.
    pub fn to_json(&self) -> String {
        let or_null = |text: &Option<String>| match text {
            Some(text) => json_string(text),
            None => "null".to_owned(),
        };
        format!(
            "{{\n  \"madeBy\": \"glint\",\n  \"baseBranch\": {},\n  \"baseCommit\": {},\n  \"ownBranch\": {}\n}}\n",
            or_null(&self.base_branch),
            json_string(&self.base_commit),
            or_null(&self.own_branch)
        )
    }

    /// Reads a record written by [`to_json`](Self::to_json). `None` for anything else,
    /// a file another program wrote included.
    pub fn parse(text: &str) -> Option<Record> {
        let fields = parse_flat_object(text)?;
        let field = |key: &str| {
            fields
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        };
        if field("madeBy")?.as_deref() != Some("glint") {
            return None;
        }
        let base_commit = field("baseCommit")??;
        if base_commit.is_empty() {
            return None;
        }
        Some(Record {
            base_branch: field("baseBranch").flatten(),
            base_commit,
            own_branch: field("ownBranch").flatten(),
        })
    }

    /// Where the chat started, as a person reads it: the branch, or the short commit.
    pub fn base_label(&self) -> String {
        match &self.base_branch {
            Some(branch) => branch.clone(),
            None => short_id(&self.base_commit).to_owned(),
        }
    }
}

/// The first seven characters of a commit id, as git shows it.
pub fn short_id(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// `text` as a JSON string, quoted and escaped.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A JSON object whose values are strings or `null`, as its (key, value) pairs. `None`
/// when the text is anything else. glint-project reads only its own record, so it needs no
/// general JSON parser.
fn parse_flat_object(text: &str) -> Option<Vec<(String, Option<String>)>> {
    let mut chars = text.trim().chars().peekable();
    let skip_space = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>| {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
    };
    let read_string = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>| -> Option<String> {
        if chars.next()? != '"' {
            return None;
        }
        let mut out = String::new();
        loop {
            match chars.next()? {
                '"' => return Some(out),
                '\\' => match chars.next()? {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let hex: String = (0..4).map(|_| chars.next()).collect::<Option<_>>()?;
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    _ => return None,
                },
                c => out.push(c),
            }
        }
    };
    if chars.next()? != '{' {
        return None;
    }
    let mut fields = Vec::new();
    skip_space(&mut chars);
    if chars.peek() == Some(&'}') {
        chars.next();
        return chars.next().is_none().then_some(fields);
    }
    loop {
        skip_space(&mut chars);
        let key = read_string(&mut chars)?;
        skip_space(&mut chars);
        if chars.next()? != ':' {
            return None;
        }
        skip_space(&mut chars);
        let value = if chars.peek() == Some(&'n') {
            let word: String = (0..4).map(|_| chars.next()).collect::<Option<_>>()?;
            if word != "null" {
                return None;
            }
            None
        } else {
            Some(read_string(&mut chars)?)
        };
        fields.push((key, value));
        skip_space(&mut chars);
        match chars.next()? {
            ',' => continue,
            '}' => break,
            _ => return None,
        }
    }
    chars.next().is_none().then_some(fields)
}

/// Where a worktree made now would start ([`start_point`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartPoint {
    /// The project's branch; `None` when `HEAD` is detached.
    pub branch: Option<String>,
    /// The project's `HEAD` commit.
    pub commit: String,
    /// The project's uncommitted changes, new files included: they stay in the project.
    pub uncommitted: usize,
}

/// Where a worktree of the project at `project` would start now, or why it cannot be made.
pub fn start_point(project: &Path, options: &GitOptions) -> Result<StartPoint, WorktreeError> {
    let repo = discover(project, options)?;
    let (branch, commit) = base_of(&repo)?;
    let uncommitted = repo.status(StatusOptions::default())?.entries.len();
    Ok(StartPoint {
        branch,
        commit,
        uncommitted,
    })
}

fn discover(path: &Path, options: &GitOptions) -> Result<Repository, WorktreeError> {
    Repository::discover_with(path, options.clone())?.ok_or(WorktreeError::NotARepository)
}

/// The project's branch (if any) and commit, or why there is none to start from.
fn base_of(repo: &Repository) -> Result<(Option<String>, String), WorktreeError> {
    match repo.head()? {
        Head::Branch { name, oid } => Ok((Some(name), oid)),
        Head::Detached { oid } => Ok((None, oid)),
        Head::Unborn { .. } => Err(WorktreeError::NoCommitYet),
    }
}

/// An ignored file `.worktreeinclude` lists that could not be copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyFailure {
    /// The file, relative to the project.
    pub path: PathBuf,
    /// Why, in the system's words.
    pub error: String,
}

/// A worktree just made ([`create`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Created {
    /// The worktree's own folder.
    pub path: PathBuf,
    /// The chat's folder: the worktree, or the project's subfolder inside it when the
    /// project is a subfolder of its repository.
    pub cwd: PathBuf,
    /// The worktree's name (the last part of its folder).
    pub name: String,
    /// Its new branch.
    pub branch: String,
    /// Where it started.
    pub record: Record,
    /// The ignored files copied from the project, relative to the project.
    pub copied: Vec<PathBuf>,
    /// The ones that could not be copied.
    pub copy_failures: Vec<CopyFailure>,
    /// The shared folders linked into it, relative to the repository.
    pub shared: Vec<PathBuf>,
    /// The shared folders that were not linked, and why.
    pub not_shared: Vec<NotShared>,
}

/// A shared folder that was not linked into a new worktree ([`Created::not_shared`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotShared {
    /// The folder, relative to the repository, as it was listed.
    pub path: PathBuf,
    /// Why not.
    pub reason: NotSharedReason,
}

/// Why a shared folder was not linked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotSharedReason {
    /// The project has no such folder (or the path leaves the repository).
    Missing,
    /// git does not ignore it: its files are the branch's own.
    NotIgnored,
    /// Something is at its place in the worktree already.
    InTheWay,
    /// The link could not be made: the system's words.
    Failed(String),
}

impl NotShared {
    /// The creation step's line: "Not shared: .cache (not ignored by git)".
    pub fn text(&self) -> String {
        let why = match &self.reason {
            NotSharedReason::Missing => "not in the project".to_owned(),
            NotSharedReason::NotIgnored => "not ignored by git".to_owned(),
            NotSharedReason::InTheWay => "something is in its place in the worktree".to_owned(),
            NotSharedReason::Failed(error) => error.clone(),
        };
        format!("Not shared: {} ({why})", merge_path_text(&self.path))
    }
}

/// A path with `/` between its parts, as git and the step write it.
fn merge_path_text(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The file in a linked worktree's git folder that lists the shared folders linked into
/// it, one per line, relative to the repository: removal takes those links away first.
pub const SHARED_FILE: &str = "glint-shared";

/// Makes a linked worktree of the project at `project` for a chat whose first message is
/// `message`: a new branch `<prefix><name>` from the project's `HEAD`, checked out at
/// `<folder>/<name>`. The project's own changes, committed or not, are not touched.
pub fn create(
    project: &Path,
    message: &str,
    settings: &WorktreeSettings,
    options: &GitOptions,
) -> Result<Created, WorktreeError> {
    create_in(project, message, None, None, settings, options)
}

/// As [`create`], named `name` as it is (a task's folder, `065-tasks-format`, on
/// `<prefix>065-tasks-format`) instead of a name made from a message. A taken name gets `-2`, `-3`…
/// as any other.
pub fn create_named(
    project: &Path,
    name: &str,
    settings: &WorktreeSettings,
    options: &GitOptions,
) -> Result<Created, WorktreeError> {
    create_in(project, name, None, Some(name), settings, options)
}

/// One run of a request sent to several agents: which agent, and the commit every run of the
/// request starts from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunPlace {
    /// The agent's id ("claude", "codex", an added agent's): the name's last part.
    pub agent: String,
    /// The commit to start from; `None`: the project's `HEAD`.
    pub base_commit: Option<String>,
    /// How many runs of the same agent come before this one in the request: its name gets
    /// `-2`, `-3`… by its place, not by which worktree happened to be made first.
    pub same_before: usize,
}

/// As [`create`], for one run of several: the worktree's name ends in the agent
/// (`fix-the-caret-blink-claude`, `…-claude-2` for the same agent twice), and it starts from
/// the run's commit.
pub fn create_run(
    project: &Path,
    message: &str,
    run: &RunPlace,
    settings: &WorktreeSettings,
    options: &GitOptions,
) -> Result<Created, WorktreeError> {
    create_in(project, message, Some(run), None, settings, options)
}

/// The agent's part of a run's name: its id in the letters a name takes ("Gemini CLI" →
/// `gemini-cli`).
fn run_suffix(agent: &str) -> String {
    let words: Vec<String> = agent
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if words.is_empty() {
        "agent".to_owned()
    } else {
        words.join("-")
    }
}

/// A run's name: the message's name, cut so the agent fits within the longest name.
fn run_name(message: &str, agent: &str) -> String {
    let suffix = run_suffix(agent);
    let mut name = name_from_message(message);
    let room = MAX_NAME.saturating_sub(suffix.len() + 1).max(1);
    while name.len() > room {
        match name.rfind('-') {
            Some(cut) => name.truncate(cut),
            None => name.truncate(room),
        }
    }
    format!("{name}-{suffix}")
}

/// Two chats whose first messages start alike, sent at once, would both find the same name
/// free: one worktree is made at a time.
static CREATING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Makes a worktree again on `branch`, which exists already: a done task's that was removed and is
/// wanted back. Its folder is named `name`, with `-2`, `-3`… when that is taken. `record` is the
/// one the removed worktree had; without it the base is the project's branch, and the start is
/// where `branch` left it. A branch checked out in another folder is refused, in git's words.
pub fn create_on_branch(
    project: &Path,
    branch: &str,
    name: &str,
    record: Option<Record>,
    settings: &WorktreeSettings,
    options: &GitOptions,
) -> Result<Created, WorktreeError> {
    let _one_at_a_time = CREATING.lock();
    let repo = discover(project, options)?;
    let record = match record {
        Some(record) => record,
        None => {
            let (base_branch, head) = base_of(&repo)?;
            // Histories with nothing in common have no such commit: the project's own then.
            let start = repo
                .run_text(["merge-base", &head, &format!("refs/heads/{branch}")])
                .ok()
                .filter(|commit| !commit.is_empty());
            Record {
                base_branch,
                base_commit: start.unwrap_or(head),
                // A worktree of this name had this branch: it is Glint's.
                own_branch: (branch == format!("{}{name}", settings.branch_prefix)
                    || is_its_own(Path::new(name), branch))
                .then(|| branch.to_owned()),
            }
        }
    };
    let folder = worktrees_folder(project, &settings.folder, settings.home.as_deref())?;
    let (name, path) = (1..=MAX_TRIES)
        .map(|n| match n {
            1 => name.to_owned(),
            n => format!("{name}-{n}"),
        })
        .map(|name| {
            let path = folder.path.join(&name);
            (name, path)
        })
        .find(|(_, path)| std::fs::symlink_metadata(path).is_err())
        .ok_or_else(|| {
            WorktreeError::Folder(format!(
                "Every name from {name} to {name}-{MAX_TRIES} is taken."
            ))
        })?;
    keep_out_of_git(&repo, project, &folder)?;
    // A person who deleted the folder by hand left git's record of it, which still holds the
    // branch: `--force` goes past that record, and is given for nothing else.
    let on_branch: Vec<LinkedWorktree> = repo
        .linked_worktrees()?
        .into_iter()
        .filter(|linked| linked.branch.as_deref() == Some(branch))
        .collect();
    let only_gone = !on_branch.is_empty()
        && on_branch.iter().all(|linked| !linked.path.exists())
        && repo.head()?.branch_name() != Some(branch);
    let mut args: Vec<OsString> = vec!["worktree".into(), "add".into(), "-q".into()];
    if only_gone {
        args.push("--force".into());
    }
    args.push(path.clone().into_os_string());
    args.push(branch.into());
    repo.run(&args)?;
    if let Err(err) = write_record(&path, options, &record) {
        take_back(&repo, &path);
        return Err(err);
    }
    furnish(
        &repo,
        project,
        &folder,
        settings,
        options,
        Placed {
            path,
            name,
            branch: branch.to_owned(),
            record,
        },
    )
}

fn create_in(
    project: &Path,
    message: &str,
    run: Option<&RunPlace>,
    exact: Option<&str>,
    settings: &WorktreeSettings,
    options: &GitOptions,
) -> Result<Created, WorktreeError> {
    let _one_at_a_time = CREATING.lock();
    let repo = discover(project, options)?;
    let (base_branch, head_commit) = base_of(&repo)?;
    let base_commit = run
        .and_then(|run| run.base_commit.clone())
        .unwrap_or(head_commit);
    let folder = worktrees_folder(project, &settings.folder, settings.home.as_deref())?;
    // A run of the same agent as runs before it in its request takes the numbers after
    // theirs (`-claude-2` for the second Claude Code run); a taken name goes on counting
    // from there, never `-claude-2-2`.
    let (wanted, first) = match (run, exact) {
        (Some(run), _) => (run_name(message, &run.agent), run.same_before + 1),
        (None, Some(name)) => (name.to_owned(), 1),
        (None, None) => (name_from_message(message), 1),
    };
    let (name, path, branch) =
        free_name(&repo, &folder.path, &settings.branch_prefix, &wanted, first)?;
    keep_out_of_git(&repo, project, &folder)?;
    // `-q`: git's words on a refusal are its error alone, without "Preparing worktree".
    let mut args: Vec<OsString> = vec!["worktree".into(), "add".into(), "-q".into(), "-b".into()];
    args.push(branch.clone().into());
    args.push(path.clone().into_os_string());
    args.push(base_commit.clone().into());
    if let Err(err) = repo.run(&args) {
        // git makes the branch before the folder, and keeps it when the folder fails. The
        // name was free a moment ago, so the branch is this attempt's own.
        if branch_exists(&repo, &branch)
            && let Err(error) = repo.run(["branch", "-D", "--", &branch])
        {
            log::warn!("could not delete the branch {branch}: {error}");
        }
        return Err(err.into());
    }

    let record = Record {
        base_branch,
        base_commit,
        own_branch: Some(branch.clone()),
    };
    if let Err(err) = write_record(&path, options, &record) {
        // A worktree without its record would pass for one made by hand, and Glint
        // would never remove it: take it back.
        take_back(&repo, &path);
        if let Err(error) = repo.run(["branch", "-D", &branch]) {
            log::warn!("could not delete the branch {branch}: {error}");
        }
        return Err(err);
    }
    furnish(
        &repo,
        project,
        &folder,
        settings,
        options,
        Placed {
            path,
            name,
            branch,
            record,
        },
    )
}

/// Keeps the folder worktrees go into out of the project's git. Called before a worktree's
/// folder exists, so git status never lists it, not even for a moment.
fn keep_out_of_git(
    repo: &Repository,
    project: &Path,
    folder: &WorktreesFolder,
) -> Result<(), WorktreeError> {
    if let Some(inside) = &folder.inside_project {
        exclude_folder(repo, &project.join(inside))?;
        // Glint's own folder keeps all of itself out of git.
        if crate::glint_folder::is_inside(inside) {
            crate::glint_folder::ensure_gitignore(project)?;
        }
    }
    Ok(())
}

/// Removes a worktree this attempt made and could not finish.
fn take_back(repo: &Repository, path: &Path) {
    if let Err(error) = repo.run([
        OsString::from("worktree"),
        "remove".into(),
        "--force".into(),
        path.to_path_buf().into_os_string(),
    ]) {
        log::warn!("could not remove the worktree {}: {error}", path.display());
    }
}

/// A worktree git has made and Glint has recorded, before its shared folders and copies.
struct Placed {
    path: PathBuf,
    name: String,
    branch: String,
    record: Record,
}

/// Links the shared folders into a worktree just made and copies the ignored files
/// `.worktreeinclude` lists.
fn furnish(
    repo: &Repository,
    project: &Path,
    folder: &WorktreesFolder,
    settings: &WorktreeSettings,
    options: &GitOptions,
    placed: Placed,
) -> Result<Created, WorktreeError> {
    let Placed {
        path,
        name,
        branch,
        record,
    } = placed;
    let prefix = repo.relative_path(project)?;
    let cwd = if prefix.as_os_str().is_empty() {
        path.clone()
    } else {
        path.join(&prefix)
    };
    // Before the copies, so a shared folder's files are not copied as well.
    let (shared, not_shared) = link_shared(repo, &path, &settings.shared_folders);
    if !shared.is_empty() {
        let list: String = shared
            .iter()
            .map(|path| format!("{}\n", merge_path_text(path)))
            .collect();
        if let Ok(linked) = discover(&path, options)
            && let Err(error) = std::fs::write(linked.git_dir().join(SHARED_FILE), list)
        {
            log::warn!(
                "could not write {:?}: {error}",
                linked.git_dir().join(SHARED_FILE)
            );
        }
    }
    let (copied, copy_failures) = copy_included(repo, project, &prefix, &path, folder, &shared);
    Ok(Created {
        path,
        cwd,
        name,
        branch,
        record,
        copied,
        copy_failures,
        shared,
        not_shared,
    })
}

/// Links each of `folders` (relative to the repository) from the project into the new
/// worktree at `worktree`, where the project has it, git ignores it there and its place in
/// the worktree is free.
fn link_shared(
    repo: &Repository,
    worktree: &Path,
    folders: &[PathBuf],
) -> (Vec<PathBuf>, Vec<NotShared>) {
    let mut shared = Vec::new();
    let mut not_shared = Vec::new();
    for listed in folders {
        let refuse = |reason| NotShared {
            path: listed.clone(),
            reason,
        };
        let inside = !listed.as_os_str().is_empty()
            && listed
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        let source = repo.work_dir().join(listed);
        if !inside || !source.is_dir() {
            not_shared.push(refuse(NotSharedReason::Missing));
            continue;
        }
        // `check-ignore` exits 0 for an ignored path and 1 for one that is not.
        let ignored = repo
            .run([
                "check-ignore",
                "-q",
                "--",
                &format!("{}/", merge_path_text(listed)),
            ])
            .is_ok();
        if !ignored {
            not_shared.push(refuse(NotSharedReason::NotIgnored));
            continue;
        }
        let target = worktree.join(listed);
        if std::fs::symlink_metadata(&target).is_ok() {
            not_shared.push(refuse(NotSharedReason::InTheWay));
            continue;
        }
        let linked = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| glint_platform::link_folder(&source, &target));
        // A `.gitignore` line for folders (`node_modules/`) does not match a link, which
        // git sees as a file: without this line Merge would commit the link.
        let linked = linked.and_then(|()| {
            exclude_link(repo, listed).inspect_err(|_| {
                // A link git would commit is worse than no link.
                if let Err(error) = glint_platform::unlink_folder(&target) {
                    log::warn!("could not remove the link {}: {error}", target.display());
                }
            })
        });
        match linked {
            Ok(()) => shared.push(listed.clone()),
            Err(err) => not_shared.push(refuse(NotSharedReason::Failed(err.to_string()))),
        }
    }
    (shared, not_shared)
}

/// Keeps the link of a shared folder (`listed`, relative to the repository) out of git
/// status in every worktree: one anchored line without the trailing slash in the common
/// `info/exclude`, unless it is there. In the project's own checkout the line matches the
/// folder, which git already ignores, so nothing there changes.
fn exclude_link(repo: &Repository, listed: &Path) -> io::Result<()> {
    let line = format!("/{}", merge_path_text(listed));
    let exclude = repo.common_dir().join("info").join("exclude");
    let existing = match std::fs::read_to_string(&exclude) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };
    if existing.lines().any(|l| l.trim() == line) {
        return Ok(());
    }
    if let Some(dir) = exclude.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&line);
    text.push('\n');
    std::fs::write(&exclude, text)
}

/// The shared folders linked into the worktree whose git folder is `git_dir`.
fn shared_of(git_dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(git_dir.join(SHARED_FILE))
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(PathBuf::from)
        .collect()
}

fn write_record(path: &Path, options: &GitOptions, record: &Record) -> Result<(), WorktreeError> {
    let linked = discover(path, options)?;
    std::fs::write(linked.git_dir().join(RECORD_FILE), record.to_json())?;
    Ok(())
}

/// The first of `base`, `base-2`, `base-3`, … whose folder and branch are both free.
fn free_name(
    repo: &Repository,
    folder: &Path,
    prefix: &str,
    base: &str,
    first: usize,
) -> Result<(String, PathBuf, String), WorktreeError> {
    for n in first..first + MAX_TRIES as usize {
        let name = if n == 1 {
            base.to_owned()
        } else {
            format!("{base}-{n}")
        };
        let path = folder.join(&name);
        let branch = format!("{prefix}{name}");
        let folder_taken = std::fs::symlink_metadata(&path).is_ok();
        if !folder_taken && !branch_exists(repo, &branch) {
            return Ok((name, path, branch));
        }
    }
    Err(WorktreeError::Folder(format!(
        "Every name from {base} to {base}-{MAX_TRIES} is taken."
    )))
}

/// Whether the project's repository has the local branch `branch`: a removed worktree can be
/// made again on it ([`create_on_branch`]).
pub fn has_branch(project: &Path, branch: &str, options: &GitOptions) -> bool {
    discover(project, options).is_ok_and(|repo| branch_exists(&repo, branch))
}

fn branch_exists(repo: &Repository, branch: &str) -> bool {
    repo.run([
        "show-ref",
        "--verify",
        "--quiet",
        &format!("refs/heads/{branch}"),
    ])
    .is_ok()
}

/// Keeps `folder` (inside the work tree) out of git status: one line in the common
/// `info/exclude`, unless git already ignores it or the line is there. The person's
/// `.gitignore` is not changed.
fn exclude_folder(repo: &Repository, folder: &Path) -> Result<(), WorktreeError> {
    exclude(repo, folder, true)
}

/// Keeps `file` out of the git status of the repository it is in, as the folder of Glint's
/// worktrees is kept: a line in `info/exclude`, unless git ignores it already. A file in no
/// repository needs nothing. Runs git: never on the UI thread.
pub fn exclude_file(file: &Path) -> Result<(), WorktreeError> {
    let folder = file.parent().unwrap_or(file);
    match Repository::discover(folder)? {
        Some(repo) => exclude(&repo, file, false),
        None => Ok(()),
    }
}

fn exclude(repo: &Repository, path: &Path, is_folder: bool) -> Result<(), WorktreeError> {
    let rel = repo.relative_path(path)?;
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        return Ok(());
    }
    let mut rel_text = parts.join("/");
    if is_folder {
        rel_text.push('/');
    }
    let line = format!("/{rel_text}");
    let exclude = repo.common_dir().join("info").join("exclude");
    let existing = match std::fs::read_to_string(&exclude) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.into()),
    };
    if existing.lines().any(|l| l.trim() == line) {
        return Ok(());
    }
    // `check-ignore` exits 0 for an ignored path and 1 for one that is not.
    let ignored = repo
        .run(["check-ignore", "-q", "--no-index", "--", &rel_text])
        .is_ok();
    if ignored {
        return Ok(());
    }
    if let Some(dir) = exclude.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&line);
    text.push('\n');
    std::fs::write(&exclude, text)?;
    Ok(())
}

/// Copies into the new worktree each file `.worktreeinclude` lists that git ignores in the
/// project. Links are skipped, a file already there is kept, and a file that fails is
/// reported while the rest are copied.
fn copy_included(
    repo: &Repository,
    project: &Path,
    prefix: &Path,
    worktree: &Path,
    folder: &WorktreesFolder,
    shared: &[PathBuf],
) -> (Vec<PathBuf>, Vec<CopyFailure>) {
    let mut copied = Vec::new();
    let mut failures = Vec::new();
    let text = match std::fs::read_to_string(project.join(INCLUDE_FILE)) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return (copied, failures),
        Err(err) => {
            failures.push(CopyFailure {
                path: PathBuf::from(INCLUDE_FILE),
                error: err.to_string(),
            });
            return (copied, failures);
        }
    };
    let mut builder = ignore::gitignore::GitignoreBuilder::new(project);
    for line in text.lines() {
        if let Err(err) = builder.add_line(None, line) {
            failures.push(CopyFailure {
                path: PathBuf::from(INCLUDE_FILE),
                error: err.to_string(),
            });
        }
    }
    let include = match builder.build() {
        Ok(include) => include,
        Err(err) => {
            failures.push(CopyFailure {
                path: PathBuf::from(INCLUDE_FILE),
                error: err.to_string(),
            });
            return (copied, failures);
        }
    };
    let mut args: Vec<OsString> = [
        "--literal-pathspecs",
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if prefix.as_os_str().is_empty() {
        args.push(".".into());
    } else {
        args.push(prefix.as_os_str().to_owned());
    }
    let listed = match repo.run(&args) {
        Ok(out) => out,
        Err(err) => {
            failures.push(CopyFailure {
                path: PathBuf::from(INCLUDE_FILE),
                error: err.words(),
            });
            return (copied, failures);
        }
    };
    let worktrees_inside = folder.inside_project.as_deref();
    for rel in String::from_utf8_lossy(&listed)
        .split('\0')
        .filter(|path| !path.is_empty())
    {
        let repo_rel = PathBuf::from(rel);
        let Ok(project_rel) = repo_rel.strip_prefix(prefix) else {
            continue;
        };
        // The other worktrees are ignored files of the project too (its exclude line).
        if worktrees_inside.is_some_and(|inside| project_rel.starts_with(inside)) {
            continue;
        }
        // A shared folder's files are there through its link already.
        if shared.iter().any(|folder| repo_rel.starts_with(folder)) {
            continue;
        }
        if !include
            .matched_path_or_any_parents(project_rel, false)
            .is_ignore()
        {
            continue;
        }
        let source = repo.work_dir().join(&repo_rel);
        let target = worktree.join(&repo_rel);
        match copy_one(&source, &target) {
            Ok(true) => copied.push(project_rel.to_path_buf()),
            Ok(false) => {}
            Err(err) => failures.push(CopyFailure {
                path: project_rel.to_path_buf(),
                error: err.to_string(),
            }),
        }
    }
    (copied, failures)
}

/// Copies one regular file, never over an existing one. `Ok(false)`: a link, or the
/// target is there already.
fn copy_one(source: &Path, target: &Path) -> io::Result<bool> {
    let meta = std::fs::symlink_metadata(source)?;
    if !meta.file_type().is_file() {
        return Ok(false);
    }
    if std::fs::symlink_metadata(target).is_ok() {
        return Ok(false);
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut from = std::fs::File::open(source)?;
    let mut to = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    if let Err(err) = io::copy(&mut from, &mut to) {
        drop(to);
        if let Err(error) = std::fs::remove_file(target)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", target);
        }
        return Err(err);
    }
    Ok(true)
}

/// A linked worktree of a repository ([`Repository::linked_worktrees`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedWorktree {
    /// Its folder, as git records it.
    pub path: PathBuf,
    /// The commit it has checked out (`None` before it has one).
    pub head: Option<String>,
    /// Its branch; `None` when detached.
    pub branch: Option<String>,
    /// Glint's record: `Some` only for a worktree Glint made.
    pub record: Option<Record>,
    /// git reports its folder gone.
    pub prunable: bool,
}

impl LinkedWorktree {
    /// Whether Glint made it (it has Glint's record).
    pub fn made_by_glint(&self) -> bool {
        self.record.is_some()
    }
}

/// One block of `git worktree list --porcelain`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ListEntry {
    path: PathBuf,
    head: Option<String>,
    branch: Option<String>,
    bare: bool,
    prunable: bool,
}

/// Parses `git worktree list --porcelain`: blocks separated by an empty line, the main
/// worktree first.
fn parse_worktree_list(text: &str) -> Vec<ListEntry> {
    let mut entries = Vec::new();
    let mut current: Option<ListEntry> = None;
    for line in text.lines() {
        if line.is_empty() {
            entries.extend(current.take());
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "worktree" => {
                entries.extend(current.take());
                current = Some(ListEntry {
                    path: PathBuf::from(value),
                    ..ListEntry::default()
                });
            }
            "HEAD" => {
                if let Some(entry) = current.as_mut() {
                    entry.head = Some(value.to_owned()).filter(|oid| super::is_hex_oid(oid));
                }
            }
            "branch" => {
                if let Some(entry) = current.as_mut() {
                    entry.branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).into());
                }
            }
            "bare" => {
                if let Some(entry) = current.as_mut() {
                    entry.bare = true;
                }
            }
            "prunable" => {
                if let Some(entry) = current.as_mut() {
                    entry.prunable = true;
                }
            }
            _ => {}
        }
    }
    entries.extend(current);
    entries
}

impl Repository {
    /// The repository's linked worktrees (not the main one), whoever made them, each with
    /// its branch or detached commit and Glint's record when it has one.
    pub fn linked_worktrees(&self) -> Result<Vec<LinkedWorktree>, GitError> {
        let out = self.run(["worktree", "list", "--porcelain"])?;
        let entries = parse_worktree_list(&String::from_utf8_lossy(&out));
        Ok(entries
            .into_iter()
            .skip(1)
            .filter(|entry| !entry.bare)
            .map(|entry| {
                let record = git_dir_of(self.common_dir(), &entry.path)
                    .and_then(|dir| std::fs::read_to_string(dir.join(RECORD_FILE)).ok())
                    .and_then(|text| Record::parse(&text));
                LinkedWorktree {
                    path: entry.path,
                    head: entry.head,
                    branch: entry.branch,
                    record,
                    prunable: entry.prunable,
                }
            })
            .collect())
    }
}

/// The project (the main worktree) of the linked worktree that holds `folder`, as git's own
/// records say: the worktree's `.git` names the project's record of it, and that record
/// names the worktree back, so a folder whose `.git` only claims a project gets none. A chat's
/// worktree outside its project (`glint.agent.worktreeFolder`) is trusted as its project is.
/// `None` for a folder in no linked worktree, a project itself included. Reads files; starts
/// no git.
pub fn project_of(folder: &Path) -> Option<PathBuf> {
    let repo = Repository::discover(folder).ok()??;
    if same_path(repo.git_dir(), repo.common_dir()) {
        return None;
    }
    let record = git_dir_of(repo.common_dir(), repo.work_dir())?;
    if !same_path(&record, repo.git_dir()) {
        return None;
    }
    // A bare repository's worktrees have no project folder.
    let common = repo.common_dir();
    if !common.file_name().is_some_and(|name| name == ".git") {
        return None;
    }
    common.parent().map(Path::to_path_buf)
}

/// The git dir (`<common>/worktrees/<id>`) of the linked worktree at `worktree`, found from
/// the common dir, so also when the worktree's folder is gone.
fn git_dir_of(common_dir: &Path, worktree: &Path) -> Option<PathBuf> {
    let dirs = std::fs::read_dir(common_dir.join("worktrees")).ok()?;
    dirs.flatten().map(|entry| entry.path()).find(|dir| {
        std::fs::read_to_string(dir.join("gitdir"))
            .ok()
            .and_then(|text| {
                // `worktree.useRelativePaths` writes it relative to this folder.
                let dot_git = PathBuf::from(text.trim());
                let dot_git = if dot_git.is_absolute() {
                    dot_git
                } else {
                    super::normalize(&dir.join(dot_git))
                };
                dot_git.parent().map(|p| same_path(p, worktree))
            })
            .unwrap_or(false)
    })
}

/// Whether two spellings name the same folder (`/var` and `/private/var` on macOS, a
/// folder that is gone compared by its parent).
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let canonical = |path: &Path| -> Option<PathBuf> {
        std::fs::canonicalize(path).ok().or_else(|| {
            let parent = std::fs::canonicalize(path.parent()?).ok()?;
            Some(parent.join(path.file_name()?))
        })
    };
    match (canonical(a), canonical(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Glint's record of the worktree at `worktree`; `None` when Glint did not make it.
pub fn record_of(worktree: &Path, options: &GitOptions) -> Option<Record> {
    let repo = Repository::discover_with(worktree, options.clone()).ok()??;
    let text = std::fs::read_to_string(repo.git_dir().join(RECORD_FILE)).ok()?;
    Record::parse(&text)
}

/// What removing a worktree would lose ([`removal_loss`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    /// Its files with changes that are not committed, new files included.
    pub uncommitted: Vec<PathBuf>,
    /// Commits on its branch that the base does not have: they stay on the branch.
    pub unmerged_commits: u32,
    /// The base, as a person reads it (`main`, or a short commit).
    pub base: String,
    /// Its branch; `None` when detached.
    pub branch: Option<String>,
}

impl Loss {
    /// Nothing uncommitted and nothing unmerged: the worktree goes without a question.
    pub fn is_nothing(&self) -> bool {
        self.uncommitted.is_empty() && self.unmerged_commits == 0
    }
}

/// What removing the Glint-made worktree at `worktree` would lose: its uncommitted files
/// and the commits its branch has that the chat's base has not.
pub fn removal_loss(worktree: &Path, options: &GitOptions) -> Result<Loss, WorktreeError> {
    let repo = discover(worktree, options)?;
    let text = std::fs::read_to_string(repo.git_dir().join(RECORD_FILE))
        .map_err(|_| WorktreeError::NotMadeByGlint)?;
    let record = Record::parse(&text).ok_or(WorktreeError::NotMadeByGlint)?;
    // A shared folder's link is not the worktree's own work: removal keeps its folder.
    let shared = shared_of(repo.git_dir());
    let uncommitted = repo
        .status(StatusOptions::default())?
        .entries
        .into_iter()
        .map(|entry| entry.path)
        .filter(|path| !shared.iter().any(|folder| same_listed(path, folder)))
        .collect();
    // The base branch, or the commit the chat started from once that branch is gone.
    let unmerged_commits = match record.base_branch.as_deref() {
        Some(branch) => commits_between(&repo, branch, "HEAD")
            .or_else(|_| commits_between(&repo, &record.base_commit, "HEAD"))?,
        None => commits_between(&repo, &record.base_commit, "HEAD")?,
    };
    Ok(Loss {
        uncommitted,
        unmerged_commits,
        base: record.base_label(),
        branch: repo.head()?.branch_name().map(str::to_owned),
    })
}

/// Whether git's path of a status entry names the shared folder `folder` (a link shows as
/// a file, sometimes with a trailing `/`).
fn same_listed(path: &Path, folder: &Path) -> bool {
    let text = merge_path_text(path);
    text.trim_end_matches('/') == merge_path_text(folder)
}

/// How many commits `to` has that `from` has not (`git rev-list --count from..to`).
pub(crate) fn commits_between(repo: &Repository, from: &str, to: &str) -> Result<u32, GitError> {
    super::commit::check_rev(from)?;
    super::commit::check_rev(to)?;
    let text = repo.run_text(["rev-list", "--count", &format!("{from}..{to}"), "--"])?;
    text.parse()
        .map_err(|_| GitError::Parse(format!("rev-list count: {text}")))
}

/// Whether `branch` was made with the worktree at `path`, for a record that does not say
/// ([`Record::own_branch`]): the branch's last part is the worktree's name. A worktree made
/// again may have a number after it ([`create_on_branch`]). A branch prefix that does not end
/// in `/` is not told from a word of the person's own (`bugfix` beside `fix`): that branch is
/// kept, and nothing is lost.
fn is_its_own(path: &Path, branch: &str) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let unnumbered = name
        .rsplit_once('-')
        .filter(|(_, number)| number.parse::<usize>().is_ok())
        .map(|(name, _)| name);
    let last = branch.rsplit('/').next();
    last == Some(name) || (unnumbered.is_some() && last == unnumbered)
}

/// Whether every commit of `branch` is in the base its worktree started from, here or as last
/// fetched. Not what `git branch -d` calls merged: for it a branch that was only pushed is
/// merged into its own upstream.
fn in_base(repo: &Repository, record: &Record, branch: &str) -> bool {
    let tip = format!("refs/heads/{branch}");
    let has_all = |base: &str| commits_between(repo, base, &tip).is_ok_and(|missing| missing == 0);
    match &record.base_branch {
        Some(base) => {
            has_all(&format!("refs/heads/{base}"))
                || has_all(&format!("{base}@{{upstream}}"))
                || has_all(&record.base_commit)
        }
        None => has_all(&record.base_commit),
    }
}

/// What became of a worktree's branch when the worktree was removed ([`remove`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    /// The worktree's branch; `None` when it was detached.
    pub branch: Option<String>,
    /// The branch was merged and is deleted; `false` keeps an unmerged one.
    pub branch_deleted: bool,
}

/// Removes the Glint-made worktree at `worktree` from the project at `project`: its folder,
/// with uncommitted work and copied ignored files (`git worktree remove --force`, the person
/// has agreed), then the branch made for it, if the base it started from has all its commits;
/// another branch checked out there later is the person's, and stays. A worktree
/// Glint did not make is refused.
pub fn remove(
    project: &Path,
    worktree: &Path,
    options: &GitOptions,
) -> Result<Removed, WorktreeError> {
    let repo = discover(project, options)?;
    let entry = repo
        .linked_worktrees()?
        .into_iter()
        .find(|linked| same_path(&linked.path, worktree))
        .ok_or_else(|| WorktreeError::NotAWorktree(worktree.to_path_buf()))?;
    let Some(record) = &entry.record else {
        return Err(WorktreeError::NotMadeByGlint);
    };
    let merged = entry.branch.as_deref().is_some_and(|branch| {
        let own = match &record.own_branch {
            Some(own) => own == branch,
            None => is_its_own(&entry.path, branch),
        };
        own && in_base(&repo, record, branch)
    });
    // The shared folders' links go first, by themselves: removing the folder must never
    // reach through a link into the project's own folder.
    if let Ok(linked) = discover(&entry.path, options) {
        for folder in shared_of(linked.git_dir()) {
            let link = entry.path.join(&folder);
            if glint_platform::is_folder_link(&link) {
                glint_platform::unlink_folder(&link)?;
            }
        }
    }
    // A folder that is gone is unregistered as well, and only it: `git worktree prune`
    // would unregister every missing worktree, other people's on an unmounted drive too.
    repo.run([
        OsString::from("worktree"),
        "remove".into(),
        "--force".into(),
        entry.path.clone().into_os_string(),
    ])?;
    let branch_deleted = match &entry.branch {
        // `-D`: `-d` asks another question. It refuses a branch merged into a base that is not
        // checked out, and deletes one that is only pushed (see `in_base`).
        Some(branch) if merged => repo.run(["branch", "-D", "--", branch]).is_ok(),
        _ => false,
    };
    Ok(Removed {
        branch: entry.branch,
        branch_deleted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, commit_all, git, git_options, init_repo, repo};

    /// A repository with one commit.
    fn project(label: &str) -> TempDir {
        let tmp = init_repo(label);
        tmp.write("a.rs", "fn a() {}\n");
        commit_all(&tmp, "init");
        tmp
    }

    fn make(tmp: &TempDir, message: &str) -> Created {
        make_with(tmp, message, &WorktreeSettings::default())
    }

    fn make_with(tmp: &TempDir, message: &str, settings: &WorktreeSettings) -> Created {
        create(tmp.path(), message, settings, &git_options()).expect("create the worktree")
    }

    /// The commit `dir` is at.
    fn head_of(dir: impl AsRef<Path>) -> String {
        git(dir, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// The branch `dir` has checked out.
    fn branch_of(dir: impl AsRef<Path>) -> String {
        let name = git(dir, &["symbolic-ref", "--short", "HEAD"]);
        name.trim().to_owned()
    }

    /// Commits a new file in `dir`.
    fn work(dir: &Path, file: &str) {
        std::fs::write(dir.join(file), "work\n").expect("write");
        commit_all(dir, file);
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|err| panic!("read {path:?}: {err}"))
    }

    #[test]
    fn a_worktree_starts_from_the_projects_head() {
        let tmp = project("wt-create");
        let options = git_options();
        let head = head_of(&tmp);
        let start = |branch: Option<&str>, uncommitted| StartPoint {
            branch: branch.map(str::to_owned),
            commit: head.clone(),
            uncommitted,
        };
        let started = || start_point(tmp.path(), &options).expect("start point");
        assert_eq!(started(), start(Some("main"), 0));
        tmp.write("a.rs", "changed\n");
        tmp.write("staged.rs", "staged\n");
        git(&tmp, &["add", "staged.rs"]);
        tmp.write("untracked.rs", "new\n");
        assert_eq!(started(), start(Some("main"), 3));
        let changes = || {
            let status = git(&tmp, &["status", "--porcelain"]);
            (branch_of(&tmp), status, git(&tmp, &["diff", "HEAD"]))
        };
        let before = changes();

        let created = make(&tmp, "Fix the caret blink");
        let path = tmp.path().join(".glint/worktrees/fix-the-caret-blink");
        assert_eq!((&created.path, &created.cwd), (&path, &path));
        assert_eq!(created.name, "fix-the-caret-blink");
        assert_eq!(created.branch, "glint/fix-the-caret-blink");
        assert_eq!(branch_of(&path), created.branch);
        assert_eq!(head_of(&path), head);
        // What is not committed stays in the project and is not in the worktree.
        assert_eq!(read(&path.join("a.rs")), "fn a() {}\n");
        assert_eq!(git(&path, &["status", "--porcelain"]), "");
        assert_eq!(changes(), before);
        assert_eq!(started(), start(Some("main"), 3), "a worktree is no change");
        // Where it started is kept beside git's own notes of it.
        let record = Record {
            base_branch: Some("main".into()),
            base_commit: head.clone(),
            own_branch: Some(created.branch),
        };
        assert_eq!(created.record, record);
        assert_eq!(record_of(&path, &options), Some(record));
        let file = ".git/worktrees/fix-the-caret-blink/glint.json";
        let file = tmp.read(file).expect("the record");
        assert!(file.contains("\"madeBy\": \"glint\""), "{file}");

        // From a commit, with no branch checked out.
        git(&tmp, &["checkout", "-q", "--detach"]);
        assert_eq!(started(), start(None, 3));
        let detached = make(&tmp, "Detached work");
        assert_eq!(detached.record.base_branch, None);
        assert_eq!(detached.record.base_commit, head);
        let kept = record_of(&detached.path, &options);
        assert_eq!(kept, Some(detached.record));
    }

    #[test]
    fn names_from_the_first_message() {
        let long_word = "a".repeat(50);
        let cut = "a".repeat(32);
        for (message, expected) in [
            ("Fix the caret blink", "fix-the-caret-blink"),
            (
                "  Add a README section about install, please",
                "add-a-readme-section",
            ),
            ("Update v2 API!", "update-v2-api"),
            ("don't PANIC", "don-t-panic"),
            ("!!! ???", "chat"),
            ("", "chat"),
            ("日本語のテキスト", "chat"),
            // Cyrillic is transliterated first.
            ("Почини мигание курсора", "pochini-miganie-kursora"),
            ("Щука и ёж", "shhuka-i-yozh"),
            ("Цирк царя", "cirk-czarya"),
            ("Объект мысль эхо", "obekt-mysl-exo"),
            ("Fix ошибку 42", "fix-oshibku-42"),
            // At most 32 characters, whole words where they fit.
            (
                "Refactor the authentication middleware layer",
                "refactor-the-authentication",
            ),
            (
                "abcdefghij abcdefghij abcdefghij abcdefghij",
                "abcdefghij-abcdefghij-abcdefghij",
            ),
            ("abcdefghij abcdefghij abcdefghijk", "abcdefghij-abcdefghij"),
            (&long_word, &cut),
        ] {
            assert_eq!(name_from_message(message), expected, "{message:?}");
        }
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let tmp = project("wt-taken");
        assert_eq!(make(&tmp, "Fix it").name, "fix-it");
        assert_eq!(make(&tmp, "fix IT").name, "fix-it-2");
        // A branch of that name, without a folder.
        git(&tmp, &["branch", "glint/fix-it-3"]);
        let fourth = make(&tmp, "Fix it");
        assert_eq!(fourth.branch, "glint/fix-it-4");
        assert!(fourth.path.ends_with("fix-it-4"), "{:?}", fourth.path);
        // A folder of that name, without a branch.
        tmp.mkdir(".glint/worktrees/other");
        assert_eq!(make(&tmp, "Other").name, "other-2");
    }

    #[test]
    fn run_names_carry_the_agent() {
        for (message, agent, name) in [
            ("Fix the caret", "claude", "fix-the-caret-claude"),
            // An added agent's id is made a name's part; a long message keeps the agent.
            (
                "Rewrite the whole rendering pipeline",
                "Gemini CLI",
                "rewrite-the-whole-gemini-cli",
            ),
            ("Fix it", "агент", "fix-it-agent"),
        ] {
            assert_eq!(run_name(message, agent), name);
        }

        let tmp = project("wt-runs");
        let base = head_of(&tmp);
        // The project has moved on, and an earlier request took a name.
        work(tmp.path(), "later.rs");
        git(&tmp, &["branch", "glint/fix-it-claude-2"]);
        let run = |same_before| {
            let place = RunPlace {
                agent: "claude".into(),
                base_commit: Some(base.clone()),
                same_before,
            };
            let settings = WorktreeSettings::default();
            let run = create_run(tmp.path(), "Fix it", &place, &settings, &git_options());
            run.expect("create the run")
        };
        // The third run of the same agent is made first. A taken number is passed over, and never
        // makes `-claude-2-2`.
        let runs = [2, 0, 1].map(run);
        let names = runs.each_ref().map(|run| run.name.as_str());
        assert_eq!(
            names,
            ["fix-it-claude-3", "fix-it-claude", "fix-it-claude-4"]
        );
        for run in runs {
            assert_eq!(run.record.base_commit, base, "{}", run.name);
            assert_eq!(head_of(&run.path), base, "{}", run.name);
        }
    }

    #[test]
    fn the_worktrees_folder_stays_out_of_git() {
        let clean = |tmp: &TempDir| {
            let status = ["status", "--porcelain", "--untracked-files=all"];
            assert_eq!(git(tmp, &status), "");
        };
        // The lines about Glint's folder in the repository's own list of what to ignore.
        let excluded = |tmp: &TempDir| -> Vec<String> {
            let lines = tmp.read(".git/info/exclude").unwrap_or_default();
            let lines = lines.lines().filter(|line| line.contains(".glint"));
            lines.map(str::to_owned).collect()
        };
        let tmp = project("wt-exclude");
        tmp.write(".gitignore", "*.log\n");
        commit_all(&tmp, "ignore logs");
        make(&tmp, "One");
        let second = make(&tmp, "Two");
        std::fs::write(second.path.join("new.rs"), "new\n").expect("write");
        assert_eq!(excluded(&tmp), ["/.glint/worktrees/"], "once");
        assert_eq!(tmp.read(".gitignore").as_deref(), Some("*.log\n"));
        // Glint's folder ignores all of itself.
        let ignores = tmp.read(".glint/.gitignore");
        assert_eq!(ignores.as_deref(), Some(crate::glint_folder::GITIGNORE));
        clean(&tmp);

        // Ignored by the project already.
        let tmp = project("wt-exclude-ignored");
        tmp.write(".gitignore", ".glint/\n");
        commit_all(&tmp, "ignore glint");
        make(&tmp, "Three");
        assert_eq!(excluded(&tmp), [""; 0]);
        clean(&tmp);
    }

    #[test]
    fn folders_resolve_from_the_setting() {
        let project_folder = Path::new("/work/glint");
        let home = Path::new("/home/me");
        // Absolute on every system.
        let absolute = std::env::temp_dir();
        let inside = |rel: &str| (project_folder.join(rel), Some(PathBuf::from(rel)));
        let resolved = |setting: &str, home: Option<&Path>| {
            let folder = worktrees_folder(project_folder, setting, home);
            let folder = folder.map(|folder| (folder.path, folder.inside_project));
            folder.map_err(|err| err.to_string())
        };
        for (setting, folder) in [
            ("", Ok(inside(".glint/worktrees"))),
            (" ./trees ", Ok(inside("trees"))),
            ("~/wt", Ok((home.join("wt/glint"), None))),
            ("~", Ok((home.join("glint"), None))),
            (
                &absolute.to_string_lossy(),
                Ok((absolute.join("glint"), None)),
            ),
            (
                "a/../../b",
                Err("a/../../b is not a folder inside the project.".to_owned()),
            ),
            (
                ".",
                Err(". is the project itself, not a folder inside it.".to_owned()),
            ),
        ] {
            assert_eq!(resolved(setting, Some(home)), folder, "{setting:?}");
        }
        let homeless = "~/wt needs a home folder, and there is none.";
        assert_eq!(resolved("~/wt", None), Err(homeless.to_owned()));

        // One outside the project holds each project apart, and the project's git hears nothing.
        let tmp = project("wt-outside");
        let home = TempDir::new("wt-home");
        let settings = WorktreeSettings {
            folder: "~/trees".into(),
            home: Some(home.path().to_path_buf()),
            ..WorktreeSettings::default()
        };
        let created = make_with(&tmp, "Far away", &settings);
        let name = tmp.path().file_name().expect("a name");
        let path = home.path().join("trees").join(name).join("far-away");
        assert_eq!(created.path, path);
        assert!(path.join("a.rs").is_file());
        let exclude = tmp.read(".git/info/exclude").unwrap_or_default();
        assert!(!exclude.contains("trees"), "{exclude}");
        assert!(!tmp.path().join(".glint").exists());
    }

    /// Only files that git ignores are copied, each that fails is named, and the worktree is made
    /// all the same.
    #[test]
    fn worktreeinclude_copies_what_it_lists() {
        let tmp = project("wt-include");
        tmp.write(".gitignore", "*.env\n*.log\nconfig/local.json\n");
        tmp.write("settings.toml", "committed\n");
        tmp.write("conf", "a file in the commit\n");
        // Committed before it was ignored, then taken out of the index: ignored in the project, yet
        // checked out in a new worktree.
        tmp.write("kept.env", "from the commit\n");
        git(&tmp, &["add", "-f", "kept.env"]);
        commit_all(&tmp, "files");
        git(&tmp, &["rm", "-q", "--cached", "kept.env"]);
        tmp.write("kept.env", "from the project\n");
        tmp.write("settings.toml", "changed\n");
        tmp.write("plain.env", "SECRET=1\n");
        tmp.write("config/local.json", "{}\n");
        tmp.write("debug.log", "not listed\n");
        #[cfg(unix)]
        std::os::unix::fs::symlink(tmp.path().join("plain.env"), tmp.path().join("link.env"))
            .expect("symlink");
        // A folder in the project now: the worktree has the committed file in its place.
        std::fs::remove_file(tmp.path().join("conf")).expect("rm");
        tmp.write("conf/local.env", "local\n");
        let listed = "# copied into new worktrees\n*.env\nconfig/local.json\nsettings.toml\n";
        tmp.write(INCLUDE_FILE, listed);

        let mut created = make(&tmp, "Include");
        created.copied.sort();
        let copied: [PathBuf; 2] = ["config/local.json".into(), "plain.env".into()];
        assert_eq!(created.copied, copied);
        for (file, text) in [
            ("config/local.json", Some("{}\n")),
            ("plain.env", Some("SECRET=1\n")),
            ("settings.toml", Some("committed\n")),
            ("kept.env", Some("from the commit\n")),
            ("debug.log", None),
            ("link.env", None),
        ] {
            let there = std::fs::read_to_string(created.path.join(file)).ok();
            assert_eq!(there.as_deref(), text, "{file}");
        }
        let failed = |created: &Created| -> Vec<PathBuf> {
            let failures = created.copy_failures.iter();
            let failures = failures.inspect(|failure| assert_ne!(failure.error, ""));
            failures.map(|failure| failure.path.clone()).collect()
        };
        assert_eq!(failed(&created), [PathBuf::from("conf/local.env")]);

        // A list that is no text.
        std::fs::write(tmp.path().join(INCLUDE_FILE), [0xff, 0xfe, b'\n']).expect("write");
        let created = make(&tmp, "Unreadable");
        assert_eq!(failed(&created), [PathBuf::from(INCLUDE_FILE)]);
        assert!(created.path.join("a.rs").is_file());
    }

    #[test]
    fn a_worktree_that_cannot_be_made_says_why() {
        let refused = |tmp: &TempDir| {
            let settings = WorktreeSettings::default();
            let made = create(tmp.path(), "Blocked", &settings, &git_options());
            made.expect_err("refused").to_string()
        };
        let no_commit = init_repo("wt-no-commit");
        no_commit.write("a.rs", "uncommitted\n");
        for (tmp, said) in [
            (
                TempDir::new("wt-no-repo"),
                "The project is not a git repository.",
            ),
            (no_commit, "The repository has no commit yet."),
        ] {
            assert_eq!(refused(&tmp), said);
            let start = start_point(tmp.path(), &git_options()).expect_err("no start");
            assert_eq!(start.to_string(), said);
            assert!(!tmp.path().join(".glint").exists(), "{said}");
        }

        // A file where the folder of worktrees should be: git says so, and the branch it made
        // before it tried the folder is not left.
        let tmp = project("wt-refusal");
        tmp.write(".glint/worktrees", "in the way\n");
        let said = refused(&tmp);
        assert!(said.starts_with("fatal: "), "{said}");
        assert_eq!(git(&tmp, &["branch", "--list", "glint/*"]), "");
    }

    /// Every linked worktree is listed, whoever made it, from inside one of them too.
    #[test]
    fn lists_linked_worktrees() {
        let tmp = project("wt-list");
        let head = head_of(&tmp);
        let ours = make(&tmp, "Ours");
        let add = ["worktree", "add", "-q"];
        git(&tmp, &[&add[..], &["-b", "hand", "by-hand"]].concat());
        git(&tmp, &[&add[..], &["--detach", "away"]].concat());
        std::fs::remove_dir_all(tmp.path().join("away")).expect("deleted by hand");
        for dir in [tmp.path(), &ours.path] {
            let mut listed = Vec::new();
            for linked in repo(dir).linked_worktrees().expect("list") {
                assert_eq!(linked.head.as_ref(), Some(&head), "{linked:?}");
                let there = |path: &Path| same_path(&linked.path, path);
                let folder = ["by-hand", "away", ".glint/worktrees/ours"];
                let folder = folder.into_iter().find(|rel| there(&tmp.path().join(rel)));
                let made_by_glint = linked.made_by_glint();
                listed.push((folder, linked.branch, made_by_glint, linked.prunable));
            }
            listed.sort();
            let expected = [
                (
                    Some(".glint/worktrees/ours"),
                    Some("glint/ours"),
                    true,
                    false,
                ),
                (Some("away"), None, false, true),
                (Some("by-hand"), Some("hand"), false, false),
            ];
            let expected = expected.map(|(folder, branch, ours, gone)| {
                (folder, branch.map(str::to_owned), ours, gone)
            });
            assert_eq!(listed, expected, "from {dir:?}");
        }
    }

    #[test]
    fn the_record_reads_back_and_rejects_others() {
        for (base_branch, own_branch) in [
            (Some("feature/\"quoted\" \\ ünï"), Some("glint/fix")),
            (None, None),
        ] {
            let record = Record {
                base_branch: base_branch.map(str::to_owned),
                base_commit: "abc1234".into(),
                own_branch: own_branch.map(str::to_owned),
            };
            assert_eq!(Record::parse(&record.to_json()), Some(record));
        }
        for others in [
            "{}",
            "not json",
            r#"{"madeBy": "codex", "baseCommit": "abc"}"#,
            r#"{"madeBy": "glint", "baseCommit": ""}"#,
            r#"{"madeBy":"glint","baseCommit":"abc","baseBranch":"m"} x"#,
        ] {
            assert_eq!(Record::parse(others), None, "{others}");
        }
    }

    #[test]
    fn what_removal_would_lose() {
        let tmp = project("wt-loss");
        git(&tmp, &["switch", "-q", "-c", "feature"]);
        let created = make(&tmp, "Busy");
        let lost = |uncommitted: &[&str], unmerged_commits: u32| {
            let mut loss = removal_loss(&created.path, &git_options()).expect("loss");
            loss.uncommitted.sort();
            let nothing = uncommitted.is_empty() && unmerged_commits == 0;
            assert_eq!(loss.is_nothing(), nothing, "{loss:?}");
            let expected = Loss {
                uncommitted: uncommitted.iter().map(PathBuf::from).collect(),
                unmerged_commits,
                base: "feature".into(),
                branch: Some("glint/busy".into()),
            };
            assert_eq!(loss, expected);
        };
        lost(&[], 0);
        let change = |file: &str| std::fs::write(created.path.join(file), "1\n").expect("write");
        change("a.rs");
        change("new.rs");
        lost(&["a.rs", "new.rs"], 0);
        commit_all(&created.path, "one");
        lost(&[], 1);
        change("two.rs");
        commit_all(&created.path, "two");
        change("three.rs");
        lost(&["three.rs"], 2);
        // What the base has since is not lost. Once the base branch is gone, the count is from the
        // commit the chat started from.
        git(&tmp, &["merge", "-q", "glint/busy~1"]);
        lost(&["three.rs"], 1);
        git(&tmp, &["switch", "-q", "main"]);
        git(&tmp, &["branch", "-q", "-D", "feature"]);
        lost(&["three.rs"], 2);

        // A chat that started from a commit is told by it.
        git(&tmp, &["checkout", "-q", "--detach"]);
        let detached = make(&tmp, "Detached");
        work(&detached.path, "one.rs");
        let loss = removal_loss(&detached.path, &git_options()).expect("loss");
        assert_eq!(loss.base, head_of(&tmp)[..7]);
        assert_eq!(loss.unmerged_commits, 1);
    }

    /// The branch a worktree was made with goes with it once its base has all its commits, here or
    /// as last fetched. `git branch -d` asks another question: it deletes a branch that is only
    /// pushed, and keeps one that is merged into a base not checked out.
    #[test]
    fn remove_keeps_a_branch_that_holds_work() {
        let tmp = project("wt-remove");
        let remote = TempDir::new("wt-remove-remote");
        git(&remote, &["init", "-q", "--bare", "-b", "main"]);
        let url = remote.path().to_string_lossy();
        git(&tmp, &["remote", "add", "origin", &url]);
        git(&tmp, &["push", "-q", "-u", "origin", "main"]);
        type Change<'a> = &'a dyn Fn(&Path);
        let scratch: Change = &|dir| {
            std::fs::write(dir.join("scratch.rs"), "not committed\n").expect("write");
        };
        let unmerged: Change = &|dir| work(dir, "unmerged.rs");
        let pushed: Change = &|dir| {
            work(dir, "pushed.rs");
            git(dir, &["push", "-q", "-u", "origin", "glint/pushed"]);
        };
        let landed: Change = &|dir| {
            work(dir, "landed.rs");
            git(dir, &["push", "-q", "origin", "HEAD:main"]);
        };
        let merged: Change = &|dir| {
            work(dir, "merged.rs");
            git(&tmp, &["switch", "-q", "-c", "other"]);
            git(&tmp, &["branch", "-q", "-f", "main", "glint/merged"]);
        };
        // The person's own branches, checked out there later.
        let bugfix: Change = &|dir| drop(git(dir, &["switch", "-q", "-c", "bugfix"]));
        let feature: Change = &|dir| drop(git(dir, &["switch", "-q", "-c", "feature/fix"]));
        for (message, prefix, change, branch, branch_deleted) in [
            ("Scratch", "glint/", scratch, "glint/scratch", true),
            ("Unmerged", "glint/", unmerged, "glint/unmerged", false),
            ("Pushed", "glint/", pushed, "glint/pushed", false),
            ("Landed", "glint/", landed, "glint/landed", true),
            ("Merged", "glint/", merged, "glint/merged", true),
            ("Fix", "", bugfix, "bugfix", false),
            ("Fix", "team-", feature, "feature/fix", false),
            ("Prefix", "team-", scratch, "team-prefix", true),
        ] {
            let settings = WorktreeSettings {
                branch_prefix: prefix.into(),
                ..WorktreeSettings::default()
            };
            let created = make_with(&tmp, message, &settings);
            change(&created.path);
            let tip = head_of(&created.path);
            let removed = remove(tmp.path(), &created.path, &git_options()).expect("remove");
            let expected = Removed {
                branch: Some(branch.into()),
                branch_deleted,
            };
            assert_eq!(removed, expected);
            assert!(!created.path.exists(), "{branch}");
            let format = "--format=%(objectname)";
            let left = git(&tmp, &["branch", format, "--list", branch]);
            let tip = if branch_deleted { "" } else { &tip };
            assert_eq!(left.trim(), tip, "{branch}");
        }
        assert_eq!(repo(&tmp).linked_worktrees().expect("list"), []);
    }

    /// For a record that does not say which branch was made with the worktree.
    #[test]
    fn another_branch_is_not_the_worktrees_own() {
        for (worktree, branch, own) in [
            ("/w/fix", "glint/fix", true),
            ("/w/fix-2", "glint/fix", true),
            ("/w/fix-2", "glint/fix-2", true),
            ("/w/fix", "bugfix", false),
            ("/w/fix-it", "glint/fix", false),
        ] {
            let is_own = is_its_own(Path::new(worktree), branch);
            assert_eq!(is_own, own, "{worktree} {branch}");
        }
    }

    /// A removed worktree comes back on its branch, with its commits, Glint's record and the copies
    /// a new one gets.
    #[test]
    fn create_on_branch_brings_the_work_back() {
        let tmp = project("wt-on-branch");
        tmp.write(".gitignore", ".env\n");
        tmp.write(INCLUDE_FILE, ".env\n");
        commit_all(&tmp, "ignore env");
        tmp.write(".env", "SECRET=1\n");
        let options = git_options();
        let on_branch = |branch: &str, record: Option<Record>| {
            let settings = WorktreeSettings::default();
            create_on_branch(tmp.path(), branch, "work", record, &settings, &options)
        };
        let first = make(&tmp, "Work");
        work(&first.path, "work.rs");
        let tip = head_of(&first.path);
        let beside = first.path.with_file_name("work-2");
        // A branch that has a folder already, in git's words, or that is not there.
        for branch in ["glint/work", "main", "no-such-branch"] {
            let refused = on_branch(branch, None).expect_err(branch);
            assert!(matches!(refused, WorktreeError::Git(_)), "{refused:?}");
            assert!(!beside.exists(), "{branch}");
        }
        // Another branch gets the next number, and stays the person's own.
        git(&tmp, &["branch", "side"]);
        let side = on_branch("side", None).expect("beside");
        assert_eq!((&side.path, side.name.as_str()), (&beside, "work-2"));
        assert_eq!(
            (side.branch.as_str(), side.record.own_branch),
            ("side", None)
        );

        // The project moves on: the start is still where the branch left it.
        remove(tmp.path(), &first.path, &options).expect("remove");
        work(tmp.path(), "later.rs");
        let again = on_branch("glint/work", None).expect("again");
        assert_eq!((&again.path, &again.branch), (&first.path, &first.branch));
        assert_eq!(again.record, first.record);
        assert_eq!(record_of(&again.path, &options), Some(again.record));
        assert_eq!(head_of(&again.path), tip);
        assert_eq!(read(&again.path.join(".env")), "SECRET=1\n");

        // Someone who deleted the folder by hand to free the disk gets the work back too. A record
        // given is kept as it is, whatever the project has checked out now.
        std::fs::remove_dir_all(&again.path).expect("deleted by hand");
        git(&tmp, &["switch", "-q", "-c", "other"]);
        let kept = on_branch("glint/work", Some(first.record.clone())).expect("kept");
        assert_eq!((&kept.path, &kept.record), (&first.path, &first.record));
        assert_eq!(head_of(&kept.path), tip);
    }

    #[test]
    fn removal_touches_only_glints_own() {
        let tmp = project("wt-foreign");
        let options = git_options();
        let away = TempDir::new("wt-foreign-away");
        let theirs = away.path().join("theirs");
        let folder = theirs.to_string_lossy();
        git(&tmp, &["worktree", "add", "-q", "-b", "theirs", &folder]);
        let said = "Made outside Glint. Remove it where it was made.";
        let refused = remove(tmp.path(), &theirs, &options).expect_err("not ours");
        assert_eq!(refused.to_string(), said);
        let refused = removal_loss(&theirs, &options).expect_err("not ours");
        assert_eq!(refused.to_string(), said);
        assert!(theirs.join("a.rs").exists());
        // Nor a folder that is no worktree at all, nor the project itself.
        for dir in [tmp.mkdir("plain"), tmp.path().to_path_buf()] {
            let refused = remove(tmp.path(), &dir, &options).expect_err("no worktree");
            assert!(
                matches!(refused, WorktreeError::NotAWorktree(_)),
                "{refused:?}"
            );
            assert!(dir.exists());
        }

        // One whose folder is gone is unregistered alone: another's whose folder is away (an
        // unmounted drive) stays registered.
        std::fs::rename(&theirs, away.path().join("unmounted")).expect("move away");
        let created = make(&tmp, "Gone");
        std::fs::remove_dir_all(&created.path).expect("deleted by hand");
        remove(tmp.path(), &created.path, &options).expect("remove");
        let left = repo(&tmp).linked_worktrees().expect("list");
        let left: Vec<_> = left.iter().map(|linked| linked.branch.as_deref()).collect();
        assert_eq!(left, [Some("theirs")]);
        std::fs::rename(away.path().join("unmounted"), &theirs).expect("move back");
        assert_eq!(branch_of(&theirs), "theirs");
    }

    /// A chat's worktree may be outside its project (`glint.agent.worktreeFolder`): it is
    /// known for the project's by git's own records, read both ways, so a folder whose
    /// `.git` only claims a project is not taken for one of its worktrees.
    #[test]
    fn a_linked_worktree_names_its_project() {
        let tmp = project("wt-project-of");
        let outside = TempDir::new("wt-project-of-outside");
        let worktree = outside.path().join("fix");
        let folder = worktree.to_string_lossy();
        git(&tmp, &["worktree", "add", "-q", "-b", "fix", &folder]);
        let sub = outside.mkdir("fix/src");
        let named =
            |folder: &Path| project_of(folder).map(|p| std::fs::canonicalize(p).expect("p"));
        let project = std::fs::canonicalize(tmp.path()).expect("project");
        assert_eq!(named(&worktree), Some(project.clone()));
        assert_eq!(named(&sub), Some(project.clone()));
        // The project itself is no linked worktree, and a folder outside any repository
        // has no project.
        assert_eq!(named(tmp.path()), None);
        assert_eq!(named(outside.path()), None);

        // A downloaded folder whose `.git` points into the project's records.
        let forged = TempDir::new("wt-project-of-forged");
        let records =
            std::fs::canonicalize(tmp.path().join(".git/worktrees/fix")).expect("records");
        forged.write(".git", &format!("gitdir: {}\n", records.display()));
        assert_eq!(named(forged.path()), None);

        // One whose `.git` names a git dir of its own, whose `commondir` names the
        // project's: the project has no record of it.
        let own = TempDir::new("wt-project-of-own-git-dir");
        own.write(".own-git/HEAD", "ref: refs/heads/main\n");
        let common = std::fs::canonicalize(tmp.path().join(".git")).expect("common");
        own.write(".own-git/commondir", &format!("{}\n", common.display()));
        own.write(".git", "gitdir: .own-git\n");
        assert_eq!(repo(&own).common_dir(), common, "it reads as a worktree");
        assert_eq!(named(own.path()), None);

        // git 2.48 keeps the worktree's place relative to the record when it is asked to
        // (`worktree.useRelativePaths`). Both folders are in the same one here.
        let beside = outside.path().file_name().expect("a name");
        let relative = Path::new("../../../..").join(beside).join("fix/.git");
        let relative = format!("{}\n", relative.display());
        std::fs::write(records.join("gitdir"), relative).expect("write");
        assert_eq!(named(&worktree), Some(project));
    }

    /// A shared folder is linked and stays in the project when the worktree goes, and each that
    /// cannot be shared is named.
    #[test]
    fn shared_folders_are_linked_and_outlive_the_worktree() {
        let tmp = project("wt-shared");
        let options = git_options();
        tmp.write(".gitignore", "node_modules/\n.env\n");
        tmp.write("tracked/file.txt", "tracked\n");
        commit_all(&tmp, "files");
        let module = "node_modules/left-pad/index.js";
        tmp.write(module, "module.exports = 1;\n");
        tmp.write("loose/file.txt", "not ignored\n");
        tmp.write(".env", "SECRET=1\n");
        // Its files would be copied too, were the folder not shared.
        tmp.write(INCLUDE_FILE, ".env\nnode_modules/\n");
        // Out of the project and back into it.
        let name = tmp.path().file_name().expect("a name").to_string_lossy();
        let around = format!("../{name}/node_modules");
        let folders = [
            "node_modules",
            "node_modules/left-pad",
            "missing",
            "loose",
            "tracked",
            &around,
        ];
        let settings = WorktreeSettings {
            shared_folders: folders.map(PathBuf::from).into(),
            ..WorktreeSettings::default()
        };
        let created = make_with(&tmp, "Share it", &settings);
        assert_eq!(created.shared, [PathBuf::from("node_modules")]);
        let not_shared: Vec<_> = created.not_shared.iter().map(NotShared::text).collect();
        let around = format!("Not shared: {around} (not in the project)");
        let expected = [
            "Not shared: node_modules/left-pad (something is in its place in the worktree)",
            "Not shared: missing (not in the project)",
            "Not shared: loose (not ignored by git)",
            "Not shared: tracked (not ignored by git)",
            &around,
        ];
        assert_eq!(not_shared, expected);
        let link = created.path.join("node_modules");
        assert!(glint_platform::is_folder_link(&link), "a link, not a copy");
        assert_eq!(read(&created.path.join(module)), "module.exports = 1;\n");
        assert_eq!(created.copied, [PathBuf::from(".env")]);
        // `node_modules/` matches a folder, not a link: the link is kept out of git all the same,
        // so Merge and the agent's `git add -A` never commit it, and removal loses nothing.
        for dir in [tmp.path(), &created.path] {
            let status = git(dir, &["status", "--porcelain"]);
            assert!(!status.contains("node_modules"), "{status}");
        }
        let loss = removal_loss(&created.path, &options).expect("loss");
        assert!(loss.is_nothing(), "{loss:?}");
        remove(tmp.path(), &created.path, &options).expect("remove");
        assert!(!created.path.exists());
        let kept = tmp.read(module);
        assert_eq!(kept.as_deref(), Some("module.exports = 1;\n"));
    }
}
