//! A task made from an issue of a tracker: the issue's copy in the task's folder and the link in
//! `task.json`.
//!
//! The crate knows no tracker's API. The caller reads the issue, gives it here as an
//! [`Issue`] and downloads its files through the function it passes.
//!
//! - [`take`] makes an Inbox task of an issue, or says which task has it already.
//! - [`copy`] and [`create`] are its two halves, for New Task, whose fields the person fills.
//! - [`update`] replaces the copy (`youtrack.md`, `youtrack/`) and nothing else.
//! - [`record`] keeps what the tracker says of an issue now, without touching the copy.
//!
//! An issue's text is written by other people. Here it only becomes text in files, and the
//! names of its files are made safe before they become paths ([`safe_name`]).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Config, Error, Result, json as document};

/// The only tracker so far, as `issue.tracker` names it.
pub const YOUTRACK: &str = "youtrack";

/// The issue's copy in the task's folder.
pub const COPY: &str = "youtrack.md";

/// The folder of the issue's files in the task's folder.
pub const FILES: &str = "youtrack";

/// The start of the name of a folder a copy is put together in, beside the tasks. It has no
/// number, so nothing reads it as a task.
const STAGING: &str = ".taking-";

/// The longest name of a file, in bytes: the systems allow 255, and the number a second file
/// of the same name gets has to fit too.
const MAX_NAME: usize = 180;

/// A task's link to its issue, the `issue` object of `task.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// The tracker ([`YOUTRACK`]).
    pub tracker: String,
    /// The server's address, without a trailing slash.
    pub server: String,
    /// The id people use (`ADM-12`). It changes when the issue moves to another project.
    pub id: String,
    /// The id that never changes (`2-1734`).
    pub entity: String,
    /// The issue's page.
    pub url: String,
    /// The state as the tracker names it.
    #[serde(default)]
    pub state: Option<String>,
    /// Whether the tracker holds it for resolved.
    #[serde(default)]
    pub resolved: bool,
    /// When it last changed, as last heard, in Unix milliseconds.
    #[serde(default)]
    pub updated: i64,
    /// When its copy was made, in Unix milliseconds.
    #[serde(default)]
    pub taken: i64,
    /// [`Link::updated`] of the version that was copied.
    #[serde(default)]
    pub seen: i64,
    /// The tracker does not show it any more: deleted, or closed to the person.
    #[serde(default)]
    pub gone: bool,
}

impl Link {
    /// The link in a `task.json`, if the task has one that can be read.
    pub fn of(document: &Value) -> Option<Link> {
        serde_json::from_value(document.get("issue")?.clone()).ok()
    }

    /// Whether the issue changed after it was copied.
    pub fn changed(&self) -> bool {
        self.updated > self.seen
    }

    /// Writes the link into `document`; keys of `issue` this version does not know stay.
    fn write(&self, document: &mut Value) {
        if !document["issue"].is_object() {
            document["issue"] = json!({});
        }
        let issue = &mut document["issue"];
        issue["tracker"] = json!(self.tracker);
        issue["server"] = json!(self.server);
        issue["id"] = json!(self.id);
        issue["entity"] = json!(self.entity);
        issue["url"] = json!(self.url);
        issue["state"] = json!(self.state);
        issue["resolved"] = json!(self.resolved);
        issue["updated"] = json!(self.updated);
        issue["taken"] = json!(self.taken);
        issue["seen"] = json!(self.seen);
        if self.gone {
            issue["gone"] = json!(true);
        } else if let Some(keys) = issue.as_object_mut() {
            keys.remove("gone");
        }
    }
}

/// An issue as the tracker gave it, whole.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Issue {
    /// The server's address, without a trailing slash.
    pub server: String,
    /// The id people use.
    pub id: String,
    /// The id that never changes.
    pub entity: String,
    /// The issue's page.
    pub url: String,
    /// The title.
    pub title: String,
    /// The description, Markdown.
    pub description: String,
    /// The state as the tracker names it.
    pub state: Option<String>,
    /// Whether it is resolved.
    pub resolved: bool,
    /// Who reported it.
    pub reporter: String,
    /// When it was made, in Unix milliseconds.
    pub created: i64,
    /// When it last changed, in Unix milliseconds.
    pub updated: i64,
    /// When it was resolved, in Unix milliseconds.
    pub resolved_at: Option<i64>,
    /// The fields that have a value, with their names.
    pub fields: Vec<(String, String)>,
    /// The comments, oldest first.
    pub comments: Vec<Comment>,
    /// The files.
    pub files: Vec<Attached>,
}

/// A comment of an [`Issue`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comment {
    /// Who wrote it.
    pub author: String,
    /// When, in Unix milliseconds.
    pub created: i64,
    /// Its text, Markdown.
    pub text: String,
    /// Only some people may see it: it is counted, not copied.
    pub limited: bool,
}

/// A file of an [`Issue`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attached {
    /// Its name in the tracker, not safe as a path.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// Where it can be opened.
    pub url: String,
    /// Only some people may see it: it is counted, not copied.
    pub limited: bool,
}

/// Why a file of an issue was not copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotCopied {
    /// It is larger than this many bytes, the most that is copied.
    TooLarge(u64),
    /// The download failed; the text says why.
    Failed(String),
}

/// Downloads a file of an issue: its index in [`Issue::files`], and where to write it.
pub type Fetch<'a> = dyn FnMut(usize, &mut dyn Write) -> std::result::Result<(), NotCopied> + 'a;

/// What [`take`] and [`create`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Made a task: its number and its folder.
    Made(u32, PathBuf),
    /// The issue is in Work already, as this task.
    Already(u32),
}

impl Taken {
    /// The task that has the issue.
    pub fn number(&self) -> u32 {
        match self {
            Taken::Made(number, _) | Taken::Already(number) => *number,
        }
    }
}

/// What the tracker says of an issue now, for [`record`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Now {
    /// The id people use, which may have changed.
    pub id: String,
    /// The issue's page.
    pub url: String,
    /// The state as the tracker names it.
    pub state: Option<String>,
    /// Whether it is resolved.
    pub resolved: bool,
    /// When it last changed, in Unix milliseconds.
    pub updated: i64,
}

/// An issue's copy, whole, in a folder of its own until a task takes it. Dropped, it goes.
#[derive(Debug)]
pub struct Copy {
    staging: PathBuf,
    link: Link,
    title: String,
    description: String,
    failed: usize,
}

impl Drop for Copy {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.staging).ok();
    }
}

impl Copy {
    /// The link a task with this copy gets.
    pub fn link(&self) -> &Link {
        &self.link
    }

    /// Puts the copy into a task's `folder` in place of the one there. The files there are
    /// moved aside first and come back when the new ones cannot be put in their place.
    fn put(&self, folder: &Path) -> Result<()> {
        let at = |path: &Path| {
            let path = path.to_path_buf();
            move |error| Error::File(path, error)
        };
        let (new, old) = (self.staging.join(FILES), self.staging.join("old"));
        let files = folder.join(FILES);
        let had = files.symlink_metadata().is_ok();
        if had {
            fs::rename(&files, &old).map_err(at(&files))?;
        }
        let placed = (|| {
            if new.is_dir() {
                fs::rename(&new, &files).map_err(at(&files))?;
            }
            let staged = self.staging.join(COPY);
            let text = fs::read(&staged).map_err(at(&staged))?;
            document::atomic(&folder.join(COPY), &text)
        })();
        if placed.is_err() {
            fs::rename(&files, &new).ok();
            if had {
                fs::rename(&old, &files).ok();
            }
        }
        placed
    }

    /// Writes the link and the copy's path into a task's document.
    fn write(&self, document: &mut Value) {
        document["docs"][YOUTRACK] = json!(COPY);
        self.link.write(document);
    }
}

/// Puts `issue`'s copy together beside the tasks in the folder `tasks`, downloading its files
/// with `fetch`. A file that cannot be downloaded is named in the copy with the reason; an
/// error means the copy itself could not be written, and leaves nothing.
pub fn copy(tasks: &Path, issue: &Issue, fetch: &mut Fetch<'_>) -> Result<Copy> {
    copy_over(tasks, issue, None, fetch)
}

/// [`copy`]; a file whose download fails is taken from `before`, the files of the copy this
/// one replaces, when it is there.
fn copy_over(
    tasks: &Path,
    issue: &Issue,
    before: Option<&Path>,
    fetch: &mut Fetch<'_>,
) -> Result<Copy> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(tasks).map_err(|e| Error::File(tasks.into(), e))?;
    sweep(tasks);
    let staging = tasks.join(format!(
        "{STAGING}{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&staging).map_err(|e| Error::File(staging.clone(), e))?;
    // From here the folder goes with `copy`, also when a step below fails.
    let mut copy = Copy {
        staging,
        link: Link {
            tracker: YOUTRACK.into(),
            server: issue.server.clone(),
            id: issue.id.clone(),
            entity: issue.entity.clone(),
            url: issue.url.clone(),
            state: issue.state.clone(),
            resolved: issue.resolved,
            updated: issue.updated,
            taken: now(),
            seen: issue.updated,
            gone: false,
        },
        title: one_line(&issue.title),
        description: issue.description.clone(),
        failed: 0,
    };
    let mut files = Vec::new();
    for (index, file) in issue.files.iter().enumerate() {
        if !file.limited {
            let mut came = match download(&copy.staging, index, file, fetch)? {
                Ok(name) => Came::Copied(name),
                Err(why) => Came::Not(why),
            };
            if let Came::Not(NotCopied::Failed(why)) = &came {
                copy.failed += 1;
                if let Some(old) = before.and_then(|folder| kept_file(folder, issue, index)) {
                    let mut again = |_: usize, out: &mut dyn Write| {
                        File::open(&old)
                            .and_then(|mut old| std::io::copy(&mut old, out))
                            .map(|_| ())
                            .map_err(|e| NotCopied::Failed(e.to_string()))
                    };
                    if let Ok(name) = download(&copy.staging, index, file, &mut again)? {
                        came = Came::Kept(name, why.clone());
                    }
                }
            }
            files.push((file, came));
        }
    }
    let path = copy.staging.join(COPY);
    fs::write(&path, text_of(issue, &files)).map_err(|e| Error::File(path, e))?;
    Ok(copy)
}

/// What became of a file of an issue.
enum Came {
    /// It was downloaded, under this name.
    Copied(String),
    /// The download failed for this reason; the file of the copy before is there, under this
    /// name.
    Kept(String, String),
    Not(NotCopied),
}

/// The file of `issue` at `index` as an earlier copy has it in `folder`. Of files with one
/// name the order tells them apart, and one of another size is another file.
fn kept_file(folder: &Path, issue: &Issue, index: usize) -> Option<PathBuf> {
    let file = issue.files.get(index)?;
    let wanted = safe_name(&file.name);
    let same = issue.files[..index]
        .iter()
        .filter(|other| !other.limited && safe_name(&other.name) == wanted)
        .count();
    let name = match u32::try_from(same).ok()? {
        0 => wanted,
        same => numbered(&wanted, same + 1),
    };
    let path = folder.join(name);
    let known = path.symlink_metadata().ok()?;
    (known.is_file() && known.len() == file.size).then_some(path)
}

/// Downloads one file into the staging folder and gives the name it got there.
fn download(
    staging: &Path,
    index: usize,
    file: &Attached,
    fetch: &mut Fetch<'_>,
) -> Result<std::result::Result<String, NotCopied>> {
    let folder = staging.join(FILES);
    fs::create_dir_all(&folder).map_err(|e| Error::File(folder.clone(), e))?;
    let wanted = safe_name(&file.name);
    let mut name = wanted.clone();
    let mut number = 1;
    // The file system itself says whether a name is taken: some hold `A.png` and `a.png`, or
    // two spellings of `é`, for one name.
    let mut out = loop {
        let path = folder.join(&name);
        match File::create_new(&path) {
            Ok(out) => break out,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                number += 1;
                name = numbered(&wanted, number);
            }
            Err(e) => return Err(Error::File(path, e)),
        }
    };
    let fetched = fetch(index, &mut out);
    drop(out);
    Ok(match fetched {
        Ok(()) => Ok(name),
        Err(why) => {
            fs::remove_file(folder.join(&name)).ok();
            // Leaves the folder when it holds other files.
            fs::remove_dir(&folder).ok();
            Err(why)
        }
    })
}

/// Makes a task of `copy` in `project`: `front` is its front matter (`---`, `stage: …`, `---`),
/// `title` its title. `description` gets the task's new folder, may put files there, and gives
/// the description's text. An issue that is in Work already makes no second task.
///
/// The folder is written whole or not at all: a step that fails takes it away.
pub fn create(
    project: &Path,
    config: &Config,
    copy: &Copy,
    front: &str,
    title: &str,
    description: &mut dyn FnMut(&Path) -> String,
) -> Result<Taken> {
    // Two windows of one project can take the same issue at once.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let tasks = project.join(&config.folder);
    if let Some(number) = find(&tasks, &copy.link.server, &copy.link.entity) {
        return Ok(Taken::Already(number));
    }
    if document::directories(&tasks).is_empty() {
        crate::ensure_readme(project, config)?;
    }
    let (number, folder) = crate::numbers::claim(project, config, title)?;
    let made = (|| {
        let description = description(&folder);
        copy.put(&folder)?;
        document::create_with(
            &folder,
            number,
            front,
            document::Prose {
                title,
                description: &description,
                edit: &|document| copy.write(document),
            },
        )
    })();
    if let Err(error) = made {
        fs::remove_dir_all(&folder).ok();
        return Err(error);
    }
    Ok(Taken::Made(number, folder))
}

/// Makes an Inbox task of `issue` in `project`, with its copy and its files.
pub fn take(
    project: &Path,
    config: &Config,
    issue: &Issue,
    fetch: &mut Fetch<'_>,
) -> Result<Taken> {
    let tasks = project.join(&config.folder);
    if let Some(number) = find(&tasks, &issue.server, &issue.entity) {
        return Ok(Taken::Already(number));
    }
    let copy = copy(&tasks, issue, fetch)?;
    let front = format!(
        "---\nstage: inbox\ncreated: {}\n---\n",
        crate::format::today()
    );
    let title = if copy.title.is_empty() {
        copy.link.id.clone()
    } else {
        copy.title.clone()
    };
    create(project, config, &copy, &front, &title, &mut |_| {
        with_context(&copy.description, &copy.link.url)
    })
}

/// `description` with the `Context:` list a task of an issue has: the issue's link and its copy.
pub fn with_context(description: &str, url: &str) -> String {
    let description = description.trim();
    let gap = if description.is_empty() { "" } else { "\n\n" };
    format!("{description}{gap}Context:\n- {url}\n- {COPY}\n")
}

/// Replaces the copy of `issue` in the task's `folder` with a new one. The description, the
/// title, the notes and the stage are the person's and stay as they are.
///
/// Gives how many files could not be downloaded. The copy names them, and keeps those it had.
pub fn update(folder: &Path, issue: &Issue, fetch: &mut Fetch<'_>) -> Result<usize> {
    let linked = |document: &Value| {
        Link::of(document).is_some_and(|l| l.server == issue.server && l.entity == issue.entity)
    };
    let refused = || Error::Refused(format!("The task is not linked to {}.", issue.id));
    if !linked(&document::read(folder)?) {
        return Err(refused());
    }
    let tasks = folder.parent().ok_or_else(refused)?;
    let copy = copy_over(tasks, issue, Some(&folder.join(FILES)), fetch)?;
    document::update(folder, |document| {
        if !linked(document) {
            return Err(refused());
        }
        copy.put(folder)?;
        copy.write(document);
        Ok(())
    })?;
    Ok(copy.failed)
}

/// Keeps what the tracker says of the task's issue now: `None` when it does not show the issue
/// any more. The copy and the task's stage are not touched. A task linked to another issue
/// meanwhile, or to none, is left alone.
pub fn record(folder: &Path, server: &str, entity: &str, now: Option<&Now>) -> Result<()> {
    document::update(folder, |document| {
        let Some(mut link) =
            Link::of(document).filter(|l| l.server == server && l.entity == entity)
        else {
            return Ok(());
        };
        match now {
            None => link.gone = true,
            Some(now) => {
                link.id.clone_from(&now.id);
                link.url.clone_from(&now.url);
                link.state.clone_from(&now.state);
                link.resolved = now.resolved;
                // An answer that was on its way during an Update is older than the copy.
                link.updated = now.updated.max(link.seen);
                link.gone = false;
            }
        }
        link.write(document);
        Ok(())
    })
}

/// The task in the folder `tasks` that has the issue `entity` of `server`.
pub fn find(tasks: &Path, server: &str, entity: &str) -> Option<u32> {
    document::directories(tasks)
        .into_iter()
        .find(|(_, folder)| {
            document::read(folder)
                .ok()
                .and_then(|document| Link::of(&document))
                .is_some_and(|link| link.server == server && link.entity == entity)
        })
        .map(|(number, _)| number)
}

/// Removes what a Glint that stopped in the middle left: folders no copy is put together in
/// for a day.
fn sweep(tasks: &Path) {
    for entry in fs::read_dir(tasks).into_iter().flatten().flatten() {
        let old = || {
            let modified = entry.metadata().ok()?.modified().ok()?;
            SystemTime::now().duration_since(modified).ok()
        };
        if entry.file_name().to_string_lossy().starts_with(STAGING)
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && old().is_some_and(|age| age > Duration::from_secs(24 * 60 * 60))
        {
            fs::remove_dir_all(entry.path()).ok();
        }
    }
}

/// `name` as the name of a file on all three systems, whatever people called it: no path, no
/// character Windows refuses, none of its device names, no name that hides the file.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut safe: String = last
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    if safe.len() > MAX_NAME {
        let (stem, extension) = split(&safe);
        // An "extension" this long is a sentence with a dot in it.
        let extension = if extension.len() > 20 { "" } else { extension };
        let mut end = MAX_NAME - extension.len();
        while !stem.is_char_boundary(end.min(stem.len())) {
            end -= 1;
        }
        safe = format!("{}{extension}", &stem[..end.min(stem.len())]);
    }
    // Windows drops dots and spaces at the end; a dot at the start hides the file.
    let safe = safe
        .trim_end_matches(['.', ' '])
        .trim_start_matches(['.', ' ']);
    if safe.is_empty() {
        return "file".into();
    }
    let stem = safe.split('.').next().unwrap_or_default().trim_end();
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|d| stem.eq_ignore_ascii_case(d))
        || ["COM", "LPT"].iter().any(|port| {
            stem.get(..3).is_some_and(|s| s.eq_ignore_ascii_case(port))
                && stem.chars().count() == 4
                && stem.ends_with(|c: char| c.is_ascii_digit() || "¹²³".contains(c))
        });
    if device {
        format!("_{safe}")
    } else {
        safe.to_owned()
    }
}

/// `shot.png` as `shot-2.png`.
fn numbered(name: &str, number: u32) -> String {
    let (stem, extension) = split(name);
    format!("{stem}-{number}{extension}")
}

/// A name's stem and its extension with the dot, which may be empty.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// A name or a title of other people's in one line.
fn one_line(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A moment in Unix milliseconds, to the minute. In UTC: a task's folder is read on more
/// than one machine.
fn moment(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at).map_or_else(
        || "unknown".to_owned(),
        |at| at.format("%Y-%m-%d %H:%M UTC").to_string(),
    )
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
}

fn size(bytes: u64) -> String {
    const KB: u64 = 1024;
    match bytes {
        0..KB => format!("{bytes} B"),
        KB..1_048_576 => format!("{} KB", bytes / KB),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// The text of [`COPY`]. Plain English: an agent reads it, as it reads the tasks' README.
fn text_of(issue: &Issue, files: &[(&Attached, Came)]) -> String {
    let mut text = format!(
        "A copy of {} from YouTrack, taken {}. Glint replaces this file on Update; write in \
         notes.md.\n\n# {} {}\n\n- Link: {}\n- Reporter: {}\n- Created: {}\n- Updated: {}\n",
        issue.id,
        crate::format::today(),
        issue.id,
        one_line(&issue.title),
        issue.url,
        one_line(&issue.reporter),
        moment(issue.created),
        moment(issue.updated),
    );
    if let Some(at) = issue.resolved_at {
        text.push_str(&format!("- Resolved: {}\n", moment(at)));
    }
    for (name, value) in &issue.fields {
        // A text field may have paragraphs: they stay in its list item.
        let value = value.trim().replace("\r\n", "\n").replace('\n', "\n  ");
        text.push_str(&format!("- {}: {value}\n", one_line(name)));
    }
    let description = issue.description.trim();
    if !description.is_empty() {
        text.push_str(&format!("\n## Description\n\n{description}\n"));
    }

    let hidden = issue.comments.iter().filter(|c| c.limited).count();
    if !issue.comments.is_empty() {
        text.push_str("\n## Comments\n");
        for comment in issue.comments.iter().filter(|c| !c.limited) {
            text.push_str(&format!(
                "\n### {}, {}\n\n{}\n",
                one_line(&comment.author),
                moment(comment.created),
                comment.text.trim()
            ));
        }
        text.push_str(&not_copied(hidden, "comment"));
    }

    let hidden = issue.files.iter().filter(|f| f.limited).count();
    if !issue.files.is_empty() {
        text.push_str("\n## Files\n");
        if !files.is_empty() {
            text.push('\n');
        }
        for (file, copied) in files {
            let shown = one_line(&file.name).replace('[', "\\[").replace(']', "\\]");
            let size = size(file.size);
            text.push_str(&match copied {
                Came::Copied(name) => format!("- [{shown}](<{FILES}/{name}>), {size}\n"),
                Came::Kept(name, why) => format!(
                    "- [{shown}](<{FILES}/{name}>), {size}, from the copy before: the download \
                     failed now ({})\n",
                    one_line(why)
                ),
                Came::Not(NotCopied::TooLarge(most)) => format!(
                    "- {shown}, {size}: not copied, it is over {} MB. {}\n",
                    most / 1_048_576,
                    file.url
                ),
                Came::Not(NotCopied::Failed(why)) => format!(
                    "- {shown}, {size}: not copied, the download failed ({}). {}\n",
                    one_line(why),
                    file.url
                ),
            });
        }
        text.push_str(&not_copied(hidden, "file"));
    }
    text
}

fn not_copied(count: usize, what: &str) -> String {
    match count {
        0 => String::new(),
        1 => format!("\n1 {what} with limited visibility was not copied.\n"),
        _ => format!("\n{count} {what}s with limited visibility were not copied.\n"),
    }
}
