//! Reading a project's tasks from disk and git, and making a new one. Both run off the main thread;
//! the workspace calls them and hands the result to the views.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use glint_project::git::{CompareTarget, Repository};
use glint_tasks::{Config, Index, Place};

use super::{BranchInfo, ChangedFile, Snapshot, TaskEntry};

/// The tasks of `project`, with what git says of each one's branch.
pub fn read_snapshot(project: &Path, config: Config) -> Snapshot {
    let folder = config.folder.clone();
    let lessons = config.lessons.clone();
    let git = config.git.clone();
    let repo = Repository::discover_with(project, config.git.clone())
        .ok()
        .flatten();
    let mut snapshot = Snapshot {
        project: Some(project.to_path_buf()),
        folder: folder.clone(),
        ..Snapshot::default()
    };
    let index = match Index::load(project, config) {
        Ok(index) => index,
        Err(err) => {
            snapshot.problem = Some(err.to_string());
            return snapshot;
        }
    };
    let base = repo
        .as_ref()
        .and_then(|repo| repo.default_base().ok().flatten());
    let worktrees = repo
        .as_ref()
        .and_then(|repo| repo.linked_worktrees().ok())
        .unwrap_or_default();
    for task in index.tasks() {
        let folder_on_disk = index.folder_of(task);
        // The checkout the live copy is in: the folder minus `<tasks>/<name>`.
        let checkout = folder_on_disk.as_ref().and_then(|f| {
            let mut checkout = f.clone();
            for _ in 0..(folder.components().count() + 1) {
                checkout = checkout.parent()?.to_path_buf();
            }
            Some(checkout)
        });
        let branch_name = task
            .file
            .fields
            .branch
            .clone()
            .or_else(|| match &task.live {
                Place::Worktree { branch, .. } => branch.clone(),
                Place::Branch { name, .. } => Some(name.clone()),
                Place::Machine { branch, .. } => Some(branch.clone()),
                Place::Main => None,
            });
        let mut branch = match (&repo, branch_name) {
            (Some(repo), Some(name)) => Some(branch_info(repo, &name, base.as_deref(), &worktrees)),
            _ => None,
        };
        if let Some(info) = branch.as_mut() {
            info.project = index
                .mirror(task)
                .filter(|_| task.file.document.is_some())
                .map(Path::to_path_buf)
                .or_else(|| info.worktree.as_ref().map(|tree| index.project_in(tree)));
        }
        if let Some(info) = branch.as_mut().filter(|info| info.worktree.is_none()) {
            // Glint names a task's worktree after its folder.
            info.switched = worktrees
                .iter()
                .find(|w| {
                    w.made_by_glint()
                        && !w.prunable
                        && w.path.file_name().is_some_and(|name| *name == *task.name)
                })
                .map(|w| w.path.clone());
        }
        if let (Some(info), Some(doc)) = (&mut branch, &task.file.document) {
            info.checks = serde_json::from_value(doc["pull_request"]["checks"].clone()).ok();
        }
        // The lessons the branch adds, which the review shows before the merge.
        if task.file.fields.stage == glint_tasks::Stage::Review
            && let (Some(info), Some(checkout)) = (branch.as_mut(), checkout.as_ref())
            && let Some(base) = info.base.clone()
        {
            info.lessons = glint_tasks::roles::lessons_added(checkout, &lessons, &base, &git)
                .unwrap_or_default();
        }
        let updated = folder_on_disk
            .as_ref()
            .and_then(|f| {
                std::fs::metadata(f.join(glint_tasks::json::FILE))
                    .or_else(|_| std::fs::metadata(f.join(glint_tasks::TASK_FILE)))
                    .ok()
            })
            .and_then(|m| m.modified().ok());
        snapshot.tasks.push(TaskEntry {
            task: task.clone(),
            updated,
            folder: folder_on_disk,
            checkout,
            branch,
        });
    }
    snapshot
}

/// What git says of the branch `name`: its changes against `base`, how far behind it is,
/// and the worktree that has it.
fn branch_info(
    repo: &Repository,
    name: &str,
    base: Option<&str>,
    worktrees: &[glint_project::git::worktree::LinkedWorktree],
) -> BranchInfo {
    let worktree = worktrees
        .iter()
        .find(|w| w.branch.as_deref() == Some(name) && !w.prunable)
        .map(|w| w.path.clone());
    let mut info = BranchInfo {
        name: name.to_owned(),
        base: base.map(str::to_owned),
        worktree,
        project: None,
        switched: None,
        files: Vec::new(),
        behind: None,
        checks: None,
        lessons: Vec::new(),
    };
    let Some(base) = base else {
        return info;
    };
    if let Ok(comparison) = repo.compare(base, &CompareTarget::Rev(name.to_owned())) {
        info.files = comparison
            .files
            .into_iter()
            .map(|file| ChangedFile {
                path: file.path,
                kind: file.kind,
                lines: file.lines,
            })
            .collect();
    }
    info.behind = repo
        .run(["rev-list", "--count", &format!("{name}..{base}")])
        .ok()
        .and_then(|out| String::from_utf8_lossy(&out).trim().parse().ok());
    info
}

/// What a new task is made with: New Task's fields, or a chat's title and first message (Make Task
/// from Chat).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTask {
    /// Its title, the `# ` line.
    pub title: String,
    /// Its description, Markdown under the title.
    pub description: String,
    /// Its stage.
    pub stage: glint_tasks::Stage,
    /// The planner (`planner:`), by its id in Glint; `None`: the project's choice, no key.
    pub planner: Option<String>,
    /// The builder (`builder:`); `None`: the project's choice.
    pub builder: Option<String>,
    /// The reviewer (`reviewer:`); `None`: the project's choice.
    pub reviewer: Option<String>,
    /// `autostart:`; written only when off, since a missing key reads as on.
    pub autostart: bool,
    /// Files and pictures dropped or pasted into New Task: copied next to `task.md` and
    /// linked under the description ([`make_task_with`]).
    pub attachments: Vec<PathBuf>,
    /// Where it runs (`machine:`): `local` or a machine's id; `None`: Auto, no key.
    pub machine: Option<String>,
}

impl NewTask {
    /// A task in the inbox with `title` and `description`, no agent, autostart on.
    pub fn inbox(title: &str, description: &str) -> Self {
        NewTask {
            title: title.to_owned(),
            description: description.to_owned(),
            stage: glint_tasks::Stage::Inbox,
            planner: None,
            builder: None,
            reviewer: None,
            autostart: true,
            attachments: Vec::new(),
            machine: None,
        }
    }
}

/// A new task's `task.md`: in the inbox, created today.
pub fn new_task_text(title: &str, description: &str) -> String {
    task_text(&NewTask::inbox(title, description))
}

/// The `task.md` of `new`, created today.
pub fn task_text(new: &NewTask) -> String {
    task_text_with(new, &[])
}

/// [`task_text`] with the task's saved attachments linked under the description, in an
/// `Attachments:` list: a picture as an image, so a Markdown preview shows it.
pub fn task_text_with(new: &NewTask, attachments: &[SavedAttachment]) -> String {
    use glint_tasks::format::FieldValue;
    let mut front = format!("stage: {}\n", new.stage.as_str());
    if !new.autostart {
        front.push_str("autostart: false\n");
    }
    let mut text = format!(
        "---\n{front}created: {}\n---\n# {}\n",
        glint_tasks::format::today(),
        new.title.trim()
    );
    let description = new.description.trim();
    if !description.is_empty() {
        text.push('\n');
        text.push_str(description);
        text.push('\n');
    }
    push_attachments(&mut text, attachments);
    // An agent's id is quoted as YAML needs it: `set_field` writes it. A role left at the project's
    // choice writes no key.
    let roles = [
        ("planner", &new.planner),
        ("builder", &new.builder),
        ("reviewer", &new.reviewer),
    ];
    // Where it runs: Auto writes no key.
    let machine = new
        .machine
        .clone()
        .filter(|m| !m.trim().is_empty() && m.trim() != "auto");
    let roles = roles.into_iter().chain([("machine", &machine)]);
    for (key, agent) in roles {
        if let Some(agent) = agent.as_deref().filter(|a| !a.trim().is_empty()) {
            text = glint_tasks::format::set_field(
                &text,
                key,
                &FieldValue::Text(agent.trim().to_owned()),
            );
        }
    }
    text
}

/// Adds the `Attachments:` list under a task's description.
fn push_attachments(text: &mut String, attachments: &[SavedAttachment]) {
    if attachments.is_empty() {
        return;
    }
    text.push_str("\nAttachments:\n");
    for saved in attachments {
        text.push_str("- ");
        text.push_str(&saved.markdown());
        text.push('\n');
    }
}

/// The path New Task shows for a task titled `title` numbered `number`, from the project:
/// `tasks/067-the-board/task.json`. Before a title is typed the slug is `…`.
pub fn new_task_path(config: &Config, number: Option<u32>, title: &str) -> String {
    let number = number.map_or_else(|| "…".to_owned(), glint_tasks::format_number);
    let slug = if title.trim().is_empty() {
        "…".to_owned()
    } else {
        glint_project::git::worktree::name_from_message(title)
    };
    let mut path = config
        .folder
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    path.push(format!("{number}-{slug}"));
    path.push(glint_tasks::json::FILE.to_owned());
    path.join("/")
}

/// Whether the task folder at `folder` has a task already.
fn has_tasks(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.path().join(glint_tasks::TASK_FILE).is_file()
                || entry.path().join(glint_tasks::json::FILE).is_file()
        })
    })
}

/// Makes a task in the inbox of `project`'s main checkout with the next number; writes the
/// task folder's README when it is the project's first task. Returns its number and its
/// `task.json`.
///
/// Two tasks made at once (two quick clicks on "+") get different numbers: a number whose
/// folder appeared meanwhile is passed over, and the folder is made only if it is not there,
/// so a task is never written over.
pub fn make_task(
    project: &Path,
    config: &Config,
    title: &str,
    description: &str,
) -> Result<(u32, PathBuf), NotMade> {
    make_task_with(project, config, &NewTask::inbox(title, description))
}

/// [`make_task`] with every field of New Task.
pub fn make_task_with(
    project: &Path,
    config: &Config,
    new: &NewTask,
) -> Result<(u32, PathBuf), NotMade> {
    make_task_of(project, config, new, None)
}

/// Why New Task made no task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotMade {
    /// The issue it is made from is another task's.
    InWork {
        /// The issue's id.
        issue: String,
        /// The task that has it.
        number: u32,
    },
    /// The task could not be written.
    Failed(String),
}

impl std::fmt::Display for NotMade {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotMade::InWork { issue, number } => write!(
                f,
                "{issue} is in Work already as {}.",
                glint_tasks::format_number(*number)
            ),
            NotMade::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for NotMade {}

/// [`make_task_with`] of an issue when `issue` is its copy: the task has the copy, its files and
/// the link too, all or nothing. An issue that is in Work already is refused.
pub fn make_task_of(
    project: &Path,
    config: &Config,
    new: &NewTask,
    issue: Option<&glint_tasks::issue::Copy>,
) -> Result<(u32, PathBuf), NotMade> {
    let failed = |error: &dyn std::error::Error| NotMade::Failed(error.to_string());
    if let Some(copy) = issue {
        let bare = NewTask {
            description: String::new(),
            ..new.clone()
        };
        let front = task_text(&bare);
        let mut description = |folder: &Path| {
            let saved = save_attachments(folder, &new.attachments);
            let mut text = new.description.trim().to_owned();
            text.push('\n');
            push_attachments(&mut text, &saved);
            text
        };
        let title = new.title.trim();
        return match glint_tasks::issue::create(
            project,
            config,
            copy,
            &front,
            title,
            &mut description,
        ) {
            Ok(glint_tasks::issue::Taken::Made(number, folder)) => {
                Ok((number, folder.join(glint_tasks::json::FILE)))
            }
            Ok(glint_tasks::issue::Taken::Already(number)) => Err(NotMade::InWork {
                issue: copy.link().id.clone(),
                number,
            }),
            Err(error) => Err(failed(&error)),
        };
    }
    let title = new.title.as_str();
    let tasks = project.join(&config.folder);
    let first = !has_tasks(&tasks);
    let (number, folder) =
        glint_tasks::numbers::claim(project, config, title).map_err(|e| failed(&e))?;
    if first {
        glint_tasks::ensure_readme(project, config).map_err(|e| failed(&e))?;
    }
    let saved = save_attachments(&folder, &new.attachments);
    let file = folder.join(glint_tasks::json::FILE);
    glint_tasks::json::create(&folder, number, &task_text_with(new, &saved), None)
        .map_err(|e| failed(&e))?;
    Ok((number, file))
}

/// The largest file New Task copies into the task's folder, in bytes; a larger one (a
/// screen recording) is linked where it is, so the repository does not grow by it.
pub const MAX_COPIED_ATTACHMENT: u64 = 10 * 1024 * 1024;

/// An attachment of a new task as `task.md` links it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedAttachment {
    /// The name shown: the file's.
    pub name: String,
    /// The link: a name in the task's folder when it was copied there, else the full path.
    pub target: String,
    /// A picture: linked as an image.
    pub image: bool,
}

impl SavedAttachment {
    /// The Markdown link: `![shot.png](shot.png)`, `[log.txt](log.txt)`; a target with a
    /// space or a parenthesis goes in angle brackets, as CommonMark reads it.
    pub fn markdown(&self) -> String {
        let target = if self
            .target
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>'))
        {
            format!("<{}>", self.target.replace('<', "%3C").replace('>', "%3E"))
        } else {
            self.target.clone()
        };
        let name = self.name.replace('[', "\\[").replace(']', "\\]");
        format!("{}[{name}]({target})", if self.image { "!" } else { "" })
    }
}

/// Copies `paths` into the task's `folder`, next to `task.md`, under their own names (a
/// name taken gets `-2`, `-3`; `task.md` is never overwritten). A folder, a file over
/// [`MAX_COPIED_ATTACHMENT`] or one that cannot be copied is linked by its full path instead,
/// so the task never loses it.
pub fn save_attachments(folder: &Path, paths: &[PathBuf]) -> Vec<SavedAttachment> {
    let mut saved: Vec<SavedAttachment> = Vec::new();
    for path in paths {
        let attachment = glint_agent::Attachment::from_path(path);
        let name = attachment.name();
        let image = attachment.kind == glint_agent::AttachmentKind::Image;
        let copy = attachment.kind != glint_agent::AttachmentKind::Folder
            && std::fs::metadata(path)
                .is_ok_and(|m| m.is_file() && m.len() <= MAX_COPIED_ATTACHMENT);
        let copied = copy
            .then(|| {
                let target = free_name(folder, &name);
                std::fs::copy(path, folder.join(&target))
                    .ok()
                    .map(|_| target)
            })
            .flatten();
        let target = copied.unwrap_or_else(|| path.display().to_string());
        saved.push(SavedAttachment {
            name,
            target,
            image,
        });
    }
    saved
}

/// `name`, or `name-2`, `name-3`… before its extension, whichever is free in `folder`.
fn free_name(folder: &Path, name: &str) -> String {
    let taken = |candidate: &str| {
        [
            "task.md",
            "task.json",
            "notes.md",
            "description.md",
            "task.json.lock",
        ]
        .iter()
        .any(|n| candidate.eq_ignore_ascii_case(n))
            || folder.join(candidate).exists()
    };
    if !taken(name) {
        return name.to_owned();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (2..)
        .map(|n| format!("{stem}-{n}{extension}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| name.to_owned())
}

/// The GitHub repository of `project`'s `origin` (or its first GitHub remote).
pub fn github_repo(project: &Path, config: &Config) -> Option<glint_github::Repo> {
    let repo = Repository::discover_with(project, config.git.clone()).ok()??;
    let remotes: Vec<(String, String)> = repo
        .remotes()
        .ok()?
        .into_iter()
        .map(|remote| (remote.name, remote.url))
        .collect();
    glint_github::choose_remote(&remotes, "origin").map(|(_, repo)| repo)
}

/// GitHub's latest answer for a branch, including a pull merged outside Glint.
pub struct BranchReview {
    /// The local branch name.
    pub branch: String,
    /// The latest pull request including closed and merged requests.
    pub pull: Option<glint_github::pulls::PullRequest>,
    /// A failed request leaves the result unknown.
    pub checks: Option<super::TaskChecks>,
}

/// The checks of each branch's pull request, by branch: `None` for a branch whose read failed (the
/// network, the sign-in), so it stays unknown.
pub fn read_checks(
    client: &glint_github::Client,
    repo: &glint_github::Repo,
    branches: &[String],
) -> Vec<BranchReview> {
    branches
        .iter()
        .map(|branch| {
            let result = client.branch_pull_request(repo, branch);
            let checks = match &result {
                Ok(Some(pull)) if pull.state.is_open() => client
                    .checks(repo, &pull.head_sha)
                    .ok()
                    .map(|checks| super::TaskChecks::of(&checks)),
                Ok(_) => Some(super::TaskChecks::None),
                Err(_) => None,
            };
            BranchReview {
                branch: branch.clone(),
                checks,
                pull: result.ok().flatten(),
            }
        })
        .collect()
}

/// Moves the open finding `finding` of task `number` (one only the owner can close) to a task of
/// its own: a new Inbox task holding the finding, with autostart off, and the finding's line in
/// `## Review` marked `moved:`. The task itself stays in review. Returns the new task's number.
pub fn finding_to_task(
    project: &Path,
    config: &Config,
    number: u32,
    title: &str,
    finding: &str,
) -> anyhow::Result<u32> {
    // One move at a time, and only of a finding still waiting for the owner: a second click,
    // or another window, would otherwise make a second QA task for the same finding.
    static MOVING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _alone = MOVING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let finding = finding.trim();
    let index = glint_tasks::Index::load(project, config.clone())?;
    let file = index
        .tasks()
        .iter()
        .find(|t| t.number == number)
        .with_context(|| format!("Task {} is gone.", glint_tasks::format_number(number)))?;
    let waiting = glint_tasks::roles::findings(&file.file).iter().any(|f| {
        f.text.trim() == finding
            && matches!(
                f.state,
                glint_tasks::roles::FindingState::OwnerOnly
                    | glint_tasks::roles::FindingState::Open
            )
    });
    if !waiting {
        bail!("The finding is no longer open: it was moved or fixed.");
    }
    let new = NewTask {
        title: finding_title(finding),
        description: format!(
            "From the review of task {} ({title}): {finding}\n\nThe reviewer marked it as one only the owner can close: it needs a token, a test stand or QA.\n",
            glint_tasks::format_number(number)
        ),
        stage: glint_tasks::Stage::Inbox,
        planner: None,
        builder: None,
        reviewer: None,
        autostart: false,
        attachments: Vec::new(),
        machine: None,
    };
    drop(index);
    let (made, _) = make_task_with(project, config, &new)?;
    let mut index = glint_tasks::Index::load(project, config.clone())?;
    index.write(
        number,
        &glint_tasks::Change::MoveFinding(finding.to_owned(), made),
    )?;
    Ok(made)
}

/// The title of a task made from a finding: "QA: " and the finding's first words, at most
/// about sixty characters, cut at a word.
fn finding_title(finding: &str) -> String {
    const MOST: usize = 60;
    let first = finding.split(['.', '\n']).next().unwrap_or(finding).trim();
    let mut title = String::new();
    for word in first.split_whitespace() {
        if !title.is_empty() && title.chars().count() + word.chars().count() + 1 > MOST {
            title.push('…');
            break;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
    }
    format!("QA: {title}")
}
