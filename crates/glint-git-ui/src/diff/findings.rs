//! Find Issues: a chat's agent reviews the changes and names its findings in a block its reply ends
//! with. This is what a folder's findings are, how a block is read, where each finding sits and how
//! it follows its line when the diff is made again (as review comments do), and the messages Find
//! Issues, Fix and Fix All send.
//!
//! A chat asks with [`request`]. When the turn ends, [`last_block`] finds the last
//! `glint-findings` block of its replies, [`read_block`] reads it a line at a time, and
//! [`place`] keeps the findings on files the changes have. The findings of a folder (a
//! project's repository, or a chat's worktree) live in one [`Findings`], found by the
//! folder with [`findings_of`]: every diff of that folder's working tree shows the open
//! ones. The app keeps them across a restart through a [`Keeper`] ([`set_keeper`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_l10n::{Locale, tr};
use glint_project::git::{CommitFileKind, CompareTarget, GitOptions, Repository};
use gpui_kit::{AnyWeakEntity, App, AppContext as _, Context, Entity, EventEmitter, Global};
use serde::{Deserialize, Serialize};

use super::comments::{find_lines, tidy};

/// The info string of a findings block: ```` ```glint-findings ````.
pub const LANG: &str = "glint-findings";

/// The line the request shows as the block's example. A message the person sent is known
/// as a request by it, in any language ([`is_request`]).
pub const EXAMPLE: &str =
    r#"{"file": "src/main.rs", "line": 42, "severity": "bug", "title": "…", "detail": "…"}"#;

/// How much a finding matters, as the agent names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Something is wrong: drawn red.
    Bug,
    /// Something may go wrong: drawn amber.
    Risk,
    /// A small thing: drawn faint.
    Nit,
}

impl Severity {
    /// The severity a block's line names: "bug", "risk" or "nit", in any case. A name the
    /// request does not offer, or none, is a risk: the finding is kept, in the middle.
    pub fn named(name: Option<&str>) -> Self {
        match name.map(|name| name.trim().to_ascii_lowercase()).as_deref() {
            Some("bug") => Self::Bug,
            Some("nit") => Self::Nit,
            _ => Self::Risk,
        }
    }

    /// Its word, as the person reads it: "Bug", "Risk", "Nit".
    pub fn label(self, locale: Locale) -> String {
        match self {
            Self::Bug => tr!(locale, "Bug", in "finding").to_string(),
            Self::Risk => tr!(locale, "Risk", in "finding").to_string(),
            Self::Nit => tr!(locale, "Nit", in "finding").to_string(),
        }
    }

    /// The color its word is drawn in: a bug red, a risk amber, a nit faint.
    pub fn color(self, t: &glint_theme::Theme) -> gpui_kit::Hsla {
        match self {
            Self::Bug => t.status.error,
            Self::Risk => t.status.warning,
            Self::Nit => t.text.faint,
        }
    }
}

/// What became of a finding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Waiting: it shows in the diffs.
    #[default]
    Open,
    /// Fix or Fix All gave it to the chat.
    Sent,
    /// Dismissed.
    Dismissed,
}

/// One finding as a block's line says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    /// Its line in the block, counted from 0 without the blank ones: a finding of a block
    /// is known by it.
    pub index: usize,
    /// The file as the agent named it: relative to the repository's root, `/` between its
    /// parts, no `./` in front.
    pub file: PathBuf,
    /// Its line, from 1.
    pub line: u32,
    /// How much it matters.
    pub severity: Severity,
    /// What it is, in a few words.
    pub title: String,
    /// More about it (may be empty).
    pub detail: String,
}

/// What a findings block says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    /// Its id: a hash of its lines (blank ones and the spaces around a line not counted),
    /// the same each time the reply is read.
    pub id: u64,
    /// The lines that are findings, in the block's order.
    pub findings: Vec<Written>,
    /// The lines that are not: not JSON, or with no file, line or title.
    pub unreadable: usize,
}

/// FNV-1a, 64 bits: a block's id, stable across runs and builds (std's hasher is not).
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The lines of a block that count: not blank, without the spaces around them.
fn lines_of(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty())
}

/// A block's id (see [`Block::id`]).
pub fn block_id(text: &str) -> u64 {
    fnv(&lines_of(text).collect::<Vec<_>>().join("\n"))
}

/// A path as an agent wrote it, made a file of the repository: `/` between its parts, no
/// `./` in front. `None` for nothing, or a path that leaves the repository (`..`).
fn tidy_file(file: &str) -> Option<PathBuf> {
    let mut file = file.trim().replace('\\', "/");
    while let Some(rest) = file.strip_prefix("./") {
        file = rest.to_string();
    }
    if file.is_empty() || file.split('/').any(|part| part == "..") {
        return None;
    }
    Some(PathBuf::from(file))
}

/// The line number a block's line gives: a number from 1, or one written as text.
fn line_number(value: &serde_json::Value) -> Option<u32> {
    let number = match value {
        serde_json::Value::Number(number) => number.as_u64()?,
        serde_json::Value::String(text) => text.trim().parse().ok()?,
        _ => return None,
    };
    u32::try_from(number).ok().filter(|line| *line > 0)
}

/// Reads one line of a block: a finding, or `None` when it is not one.
fn read_line(index: usize, line: &str) -> Option<Written> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let object = value.as_object()?;
    let text = |key: &str| {
        object
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
    };
    let file = tidy_file(text("file").or_else(|| text("path"))?)?;
    let line = line_number(object.get("line")?)?;
    let title = text("title").filter(|title| !title.is_empty())?;
    Some(Written {
        index,
        file,
        line,
        severity: Severity::named(text("severity")),
        title: title.to_string(),
        detail: text("detail").unwrap_or_default().to_string(),
    })
}

/// Reads a block's text (its lines between the fences) a line at a time: each line that
/// is a finding is one; the rest are counted (see [`Block`]).
pub fn read_block(text: &str) -> Block {
    let mut block = Block {
        id: block_id(text),
        ..Block::default()
    };
    for (index, line) in lines_of(text).enumerate() {
        match read_line(index, line) {
            Some(finding) => block.findings.push(finding),
            None => block.unreadable += 1,
        }
    }
    block
}

/// A fence's opening or closing line: its indent, its character and its length, and what
/// follows it.
fn fence(line: &str) -> Option<(usize, char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let mark = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let length = rest.len() - rest.trim_start_matches(mark).len();
    (length >= 3).then(|| (indent, mark, length, &rest[length..]))
}

/// The text of the last `glint-findings` block of a reply's Markdown, if it has one (see
/// [`blocks`]).
pub fn last_block(markdown: &str) -> Option<String> {
    blocks(markdown).pop()
}

/// The texts of a reply's `glint-findings` blocks, in order: each one's lines between
/// the fences (a block the reply leaves open runs to its end). Fenced blocks are read as
/// CommonMark reads them at the top level: a fence inside another block's code is that
/// block's text.
pub fn blocks(markdown: &str) -> Vec<String> {
    let mut found = Vec::new();
    // The open block: its fence's indent, character and length, whether it is a findings
    // block, and its lines so far.
    let mut open: Option<(usize, char, usize, bool, Vec<&str>)> = None;
    for line in markdown.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        match &mut open {
            Some((indent, mark, length, findings, lines)) => {
                let closes = fence(line).is_some_and(|(_, closing, count, after)| {
                    closing == *mark && count >= *length && after.trim().is_empty()
                });
                if closes {
                    if *findings {
                        found.push(lines.join("\n"));
                    }
                    open = None;
                } else {
                    // A line of the block loses as much of its indent as the fence had.
                    let strip = line.len() - line.trim_start_matches(' ').len();
                    lines.push(&line[strip.min(*indent)..]);
                }
            }
            None => {
                if let Some((indent, mark, length, info)) = fence(line) {
                    // A backtick fence's info string has no backtick.
                    if mark == '`' && info.contains('`') {
                        continue;
                    }
                    let findings = info.split_whitespace().next() == Some(LANG);
                    open = Some((indent, mark, length, findings, Vec::new()));
                }
            }
        }
    }
    if let Some((_, _, _, true, lines)) = open {
        found.push(lines.join("\n"));
    }
    found
}

/// Whether a message the person sent is a Find Issues request: it shows the block's
/// example line, as [`request`] writes it in any language.
pub fn is_request(text: &str) -> bool {
    text.contains(&format!("```{LANG}\n{EXAMPLE}\n```"))
}

/// What a review is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// A worktree's branch since it left its base, with what is not committed.
    Branch {
        /// The branch ("claude/fix-login").
        branch: String,
        /// Where it started ("main", or a short commit).
        base: String,
    },
    /// What is not committed.
    Uncommitted,
}

/// The message Find Issues sends, as the person, in `locale`: what to review, how, and
/// the block to end the reply with.
pub fn request(scope: &Scope, locale: Locale) -> String {
    let what = match scope {
        Scope::Branch { branch, base } => tr!(
            locale,
            "Find issues in the changes: the branch {branch} since it left {base}, with what is not committed (git diff {base}...HEAD, git diff HEAD, and the new files git status lists).",
            branch = branch,
            base = base
        ),
        Scope::Uncommitted => tr!(
            locale,
            "Find issues in the changes: what is not committed (git diff HEAD, and the new files git status lists)."
        )
        .to_string(),
    };
    let how = tr!(
        locale,
        "Look for bugs, risks and unclear code; not style. For each, end your reply with one line in a glint-findings block:"
    );
    let rules = tr!(
        locale,
        "Severity is bug, risk or nit. Paths relative to the repository's root. No block if you find nothing."
    );
    format!("{what} {how}\n\n```{LANG}\n{EXAMPLE}\n```\n\n{rules}")
}

/// A finding where it sits now, as a message names it: "<title> (<file>:<line>). <detail>".
fn named(finding: &Finding) -> String {
    let place = format!(
        "{} ({}:{}).",
        finding.title,
        finding.path.display().to_string().replace('\\', "/"),
        finding.row + 1
    );
    if finding.detail.is_empty() {
        place
    } else {
        format!("{place} {}", finding.detail)
    }
}

/// The message Fix sends for one finding: "Fix this issue: <title> (<file>:<line>).
/// <detail>".
pub fn fix_message(finding: &Finding, locale: Locale) -> String {
    format!("{} {}", tr!(locale, "Fix this issue:"), named(finding))
}

/// The message Fix All sends: every finding given, one to a line, in the order of the
/// changes' files (by path, as Changes lists them) and of their lines. One finding is
/// asked for as Fix asks for it.
pub fn fix_all_message(findings: &[&Finding], locale: Locale) -> String {
    let mut sorted: Vec<&Finding> = findings.to_vec();
    sorted.sort_by(|a, b| (&a.path, a.row, a.id).cmp(&(&b.path, b.row, b.id)));
    match sorted.as_slice() {
        [] => String::new(),
        [one] => fix_message(one, locale),
        all => {
            let mut out = tr!(locale, "Fix these issues:").to_string();
            out.push('\n');
            for (n, finding) in all.iter().enumerate() {
                out.push_str(&format!("\n{}. {}", n + 1, named(finding)));
            }
            out
        }
    }
}

/// A finding, where it sits in its folder's changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// Its id within its folder.
    pub id: u64,
    /// Its line in its block (see [`Written::index`]).
    pub index: usize,
    /// The file, relative to the folder.
    pub path: PathBuf,
    /// Its line now, as a 0-based row of the working tree (the card sits under it).
    pub row: u32,
    /// How much it matters.
    pub severity: Severity,
    /// What it is.
    pub title: String,
    /// More about it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// The line's text when the finding was read: what it looks for when the diff is made
    /// again. `None` when the file had no such line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quoted: Option<String>,
    /// Its line was not found when the diff was made again: it stays at its old place and
    /// its card says so.
    #[serde(default)]
    pub changed: bool,
    /// What became of it.
    #[serde(default)]
    pub state: State,
}

impl Finding {
    /// Looks for its line in `lines`, the working tree's text as the diff has it now (see
    /// [`super::comments::LineComment::follow`]).
    fn follow(&mut self, lines: &[String]) {
        let Some(quoted) = &self.quoted else {
            return;
        };
        match find_lines(std::slice::from_ref(quoted), self.row, lines) {
            Some(row) => {
                self.row = row;
                self.changed = false;
            }
            None => self.changed = true,
        }
    }
}

/// One chat's last Find Issues in a folder: the block it read, and its findings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// The chat that asked: its session's id.
    pub chat: String,
    /// The chat's agent, as settings name it ([`glint_agent::Agent::as_str`]): its mark
    /// on a finding's card.
    pub agent: String,
    /// The block its reply ended with (see [`Block::id`]); `None` when it had none.
    pub block: Option<u64>,
    /// Its findings, in the block's order.
    pub findings: Vec<Finding>,
    /// The block's lines that were not findings: not readable, or on a file the changes
    /// do not have.
    pub unreadable: usize,
}

/// A finding as [`place`] found it in the changes: the line the block named, and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    /// The finding as written, its file relative to the folder.
    pub written: Written,
    /// Its line's text (see [`Finding::quoted`]).
    pub quoted: Option<String>,
}

/// Where a block's findings are in `folder`'s changes: those on a file the changes have
/// (not one they delete: it has no line to sit at), each with its line's text, and how
/// many of the block's lines were not findings. The changes are the branch's since it left
/// `base` with what is not committed, or (no base) what is not committed. Runs git: off
/// the main thread. When git cannot tell, a finding on a file that is there is kept.
pub fn place(
    folder: &Path,
    base: Option<&str>,
    block: &Block,
    git: &GitOptions,
) -> (Vec<Placed>, usize) {
    let changed: Option<Vec<PathBuf>> = Repository::discover_with(folder, git.clone())
        .ok()
        .flatten()
        .and_then(|repo| {
            repo.compare(base.unwrap_or("HEAD"), &CompareTarget::WorkTree)
                .ok()
        })
        .map(|comparison| {
            comparison
                .files
                .into_iter()
                // A finding sits at a line Changes shows: not on a deleted file, nor on one
                // it shows as binary (no lines; git may also be told not to diff it).
                .filter(|file| file.kind != CommitFileKind::Deleted && file.lines.is_some())
                .map(|file| file.path)
                .collect()
        });
    let in_changes = |file: &Path| match &changed {
        Some(changed) => changed.iter().any(|path| path == file),
        None => !file.is_absolute() && folder.join(file).is_file(),
    };
    // A path written in full names the folder's own file when it is in the folder (as the
    // agent, working there, may know it: the folder's real path too); outside it, it is no
    // file of the changes.
    let real = std::fs::canonicalize(folder).ok();
    let in_folder = |file: PathBuf| {
        if !file.is_absolute() {
            return Some(file);
        }
        [Some(folder), real.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|folder| file.strip_prefix(folder).ok())
            .filter(|rest| !rest.as_os_str().is_empty())
            .map(Path::to_path_buf)
    };
    let mut placed = Vec::new();
    let mut unreadable = block.unreadable;
    for written in &block.findings {
        // An agent that copies git's own headers writes "a/src/x.rs" or "b/src/x.rs".
        let file = [Some(written.file.clone()), git_side_stripped(&written.file)]
            .into_iter()
            .flatten()
            .filter_map(in_folder)
            .find(|file| in_changes(file));
        let Some(file) = file else {
            unreadable += 1;
            continue;
        };
        let quoted = std::fs::read(folder.join(&file)).ok().and_then(|bytes| {
            String::from_utf8_lossy(&bytes)
                .lines()
                .nth(written.line as usize - 1)
                .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        });
        placed.push(Placed {
            written: Written {
                file,
                ..written.clone()
            },
            quoted,
        });
    }
    (placed, unreadable)
}

/// `file` without the `a/` or `b/` git puts in front of a diff's paths.
fn git_side_stripped(file: &Path) -> Option<PathBuf> {
    file.strip_prefix("a")
        .or_else(|_| file.strip_prefix("b"))
        .ok()
        .filter(|rest| !rest.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

/// The findings of one folder, shared by every diff of its working tree.
pub struct Findings {
    folder: PathBuf,
    reviews: Vec<Review>,
    /// The chats asking about this folder now: their requests wait for their turns' ends.
    asking: Vec<AnyWeakEntity>,
    next_id: u64,
    keeper: Option<Rc<dyn Keeper>>,
}

/// A folder's findings changed, or a chat started or stopped asking about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindingsChanged;

impl EventEmitter<FindingsChanged> for Findings {}

impl Findings {
    /// The findings of `folder`, with what was kept of them.
    fn new(folder: PathBuf, keeper: Option<Rc<dyn Keeper>>) -> Self {
        let reviews = keeper
            .as_ref()
            .map(|keeper| keeper.load(&folder))
            .unwrap_or_default();
        let next_id = reviews
            .iter()
            .flat_map(|review| &review.findings)
            .map(|finding| finding.id + 1)
            .max()
            .unwrap_or(1);
        Self {
            folder,
            reviews,
            asking: Vec::new(),
            next_id,
            keeper,
        }
    }

    /// The folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Every chat's last review of the folder.
    pub fn reviews(&self) -> &[Review] {
        &self.reviews
    }

    /// The review `chat` made of the folder with the block `block`, while it is that
    /// chat's last one.
    pub fn review(&self, chat: &str, block: u64) -> Option<&Review> {
        self.reviews
            .iter()
            .find(|review| review.chat == chat && review.block == Some(block))
    }

    /// The last review `chat` made of the folder.
    pub fn review_of_chat(&self, chat: &str) -> Option<&Review> {
        self.reviews.iter().find(|review| review.chat == chat)
    }

    /// A finding by its id, with the review it is of.
    pub fn get(&self, id: u64) -> Option<(&Review, &Finding)> {
        self.reviews.iter().find_map(|review| {
            review
                .findings
                .iter()
                .find(|finding| finding.id == id)
                .map(|finding| (review, finding))
        })
    }

    /// The open findings, in the order of the changes' files (by path) and of their
    /// lines: the order ⌥F8 goes round them in, and Fix All sends them in.
    pub fn open(&self) -> Vec<&Finding> {
        let mut open: Vec<&Finding> = self
            .reviews
            .iter()
            .flat_map(|review| &review.findings)
            .filter(|finding| finding.state == State::Open)
            .collect();
        open.sort_by(|a, b| (&a.path, a.row, a.id).cmp(&(&b.path, b.row, b.id)));
        open
    }

    /// The open findings on `path` (relative to the folder), by line.
    pub fn open_in<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a Finding> + 'a {
        self.open()
            .into_iter()
            .filter(move |finding| finding.path == path)
    }

    /// The open findings among `ids`, as they are now.
    pub fn open_among(&self, ids: &[u64]) -> Vec<Finding> {
        ids.iter()
            .filter_map(|id| self.get(*id))
            .map(|(_, finding)| finding)
            .filter(|finding| finding.state == State::Open)
            .cloned()
            .collect()
    }

    /// How many findings are open.
    pub fn open_count(&self) -> usize {
        self.reviews
            .iter()
            .flat_map(|review| &review.findings)
            .filter(|finding| finding.state == State::Open)
            .count()
    }

    /// Whether a chat is asking about the folder: its request waits for its turn's end.
    /// A chat closed while it asked asks no more.
    pub fn is_asking(&self) -> bool {
        self.asking.iter().any(|chat| chat.upgrade().is_some())
    }

    /// `chat` asks about the folder now (`true`), or its request's turn ended.
    pub fn set_asking<Chat: 'static>(
        &mut self,
        chat: &Entity<Chat>,
        asking: bool,
        cx: &mut Context<Self>,
    ) {
        let id = chat.entity_id();
        self.asking
            .retain(|kept| kept.entity_id() != id && kept.upgrade().is_some());
        if asking {
            self.asking.push(chat.downgrade().into());
        }
        cx.emit(FindingsChanged);
        cx.notify();
    }

    /// `chat`'s review of the folder: its findings replace those of its last one (none
    /// when its reply had no block). Returns the new findings' ids.
    pub fn replace(
        &mut self,
        chat: &str,
        agent: &str,
        block: Option<u64>,
        placed: Vec<Placed>,
        unreadable: usize,
        cx: &mut Context<Self>,
    ) -> Vec<u64> {
        let mut ids = Vec::with_capacity(placed.len());
        let findings = placed
            .into_iter()
            .map(|placed| {
                let id = self.next_id;
                self.next_id += 1;
                ids.push(id);
                let written = placed.written;
                Finding {
                    id,
                    index: written.index,
                    path: written.file,
                    row: written.line - 1,
                    severity: written.severity,
                    title: written.title,
                    detail: written.detail,
                    quoted: placed.quoted,
                    changed: false,
                    state: State::Open,
                }
            })
            .collect();
        self.reviews.retain(|review| review.chat != chat);
        self.reviews.push(Review {
            chat: chat.to_string(),
            agent: agent.to_string(),
            block,
            findings,
            unreadable,
        });
        self.changed(cx);
        ids
    }

    /// Marks findings as sent or dismissed (or open again): they leave the diffs.
    pub fn mark(&mut self, ids: &[u64], state: State, cx: &mut Context<Self>) {
        let mut marked = false;
        for finding in self
            .reviews
            .iter_mut()
            .flat_map(|review| &mut review.findings)
            .filter(|finding| ids.contains(&finding.id) && finding.state != state)
        {
            finding.state = state;
            marked = true;
        }
        if marked {
            self.changed(cx);
        }
    }

    /// A diff of `path` was made again: its findings look for their lines in the working
    /// tree's text as it is now, `new`.
    pub fn follow(&mut self, path: &Path, new: &[String], cx: &mut Context<Self>) {
        let mut moved = false;
        for finding in self
            .reviews
            .iter_mut()
            .flat_map(|review| &mut review.findings)
            .filter(|finding| finding.path == path)
        {
            let before = (finding.row, finding.changed);
            finding.follow(new);
            moved |= before != (finding.row, finding.changed);
        }
        if moved {
            self.changed(cx);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if let Some(keeper) = &self.keeper {
            keeper.save(&self.folder, &self.reviews);
        }
        cx.emit(FindingsChanged);
        cx.notify();
    }
}

/// Keeps folders' findings across a restart (the app's own files).
pub trait Keeper {
    /// The reviews kept for `folder`.
    fn load(&self, folder: &Path) -> Vec<Review>;
    /// Keeps `reviews` for `folder` (none: forget them).
    fn save(&self, folder: &Path, reviews: &[Review]);
}

#[derive(Default)]
struct Registry {
    stores: HashMap<PathBuf, Entity<Findings>>,
    keeper: Option<Rc<dyn Keeper>>,
}

impl Global for Registry {}

/// Keeps every folder's findings with `keeper` from now on (the app, at start).
pub fn set_keeper(keeper: impl Keeper + 'static, cx: &mut App) {
    cx.default_global::<Registry>().keeper = Some(Rc::new(keeper));
}

/// The findings of `folder`, made (with what was kept of them) the first time.
pub fn findings_of(folder: &Path, cx: &mut App) -> Entity<Findings> {
    let folder = tidy(folder);
    if let Some(store) = cx
        .try_global::<Registry>()
        .and_then(|registry| registry.stores.get(&folder))
    {
        return store.clone();
    }
    let keeper = cx.default_global::<Registry>().keeper.clone();
    let store = cx.new(|_| Findings::new(folder.clone(), keeper));
    cx.default_global::<Registry>()
        .stores
        .insert(folder, store.clone());
    store
}

/// The findings of `folder` if they were made, without making them.
pub fn existing_findings(folder: &Path, cx: &App) -> Option<Entity<Findings>> {
    cx.try_global::<Registry>()?
        .stores
        .get(&tidy(folder))
        .cloned()
}

/// `text` as a finding's card shows it: each Markdown code span (`` `name` ``) without its
/// backticks, and where those spans are in what is shown. Backticks that open no span are
/// shown as they are. A Fix message keeps the text as the agent wrote it.
pub fn code_spans(text: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut shown = String::with_capacity(text.len());
    let mut spans = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        let run = backtick_run(&rest[open..]);
        let after = &rest[open + run..];
        let Some(close) = closing_run(after, run) else {
            shown.push_str(&rest[..open + run]);
            rest = after;
            continue;
        };
        shown.push_str(&rest[..open]);
        let mut code = &after[..close];
        // As in CommonMark: a space at both ends is padding, unless the span is only spaces.
        if code.len() >= 2
            && code.starts_with(' ')
            && code.ends_with(' ')
            && !code.trim().is_empty()
        {
            code = &code[1..code.len() - 1];
        }
        let start = shown.len();
        shown.push_str(code);
        if !code.is_empty() {
            spans.push(start..shown.len());
        }
        rest = &after[close + run..];
    }
    shown.push_str(rest);
    (shown, spans)
}

/// How many backticks `text` starts with.
fn backtick_run(text: &str) -> usize {
    text.bytes().take_while(|byte| *byte == b'`').count()
}

/// Where the first run of exactly `length` backticks in `text` starts.
fn closing_run(text: &str, length: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(found) = text[at..].find('`') {
        let start = at + found;
        let run = backtick_run(&text[start..]);
        if run == length {
            return Some(start);
        }
        at = start + run;
    }
    None
}

/// `text` drawn with its code spans as the chat's replies draw them: without backticks, in
/// the code font on the kit's code background (see [`code_spans`]).
pub fn with_code(text: &str, cx: &App) -> gpui_kit::StyledText {
    let (shown, spans) = code_spans(text);
    let background = glint_theme::theme(cx).surface.selected;
    let family = &glint_theme::theme(cx).font.code_family;
    let fonts: Vec<_> = spans.iter().map(|s| (s.clone(), family.clone())).collect();
    gpui_kit::StyledText::new(shown)
        .with_highlights(spans.into_iter().map(|span| {
            (
                span,
                gpui_kit::HighlightStyle {
                    background_color: Some(background),
                    ..Default::default()
                },
            )
        }))
        .with_font_family_overrides(fonts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A finding's title and detail are shown without the backticks of their code spans;
    /// a backtick that opens no span stays.
    #[test]
    fn code_in_a_finding() {
        // What is shown, and where its code spans are (start and end).
        let shown = |text: &str| {
            let (shown, spans) = code_spans(text);
            let spans: Vec<(usize, usize)> =
                spans.iter().map(|span| (span.start, span.end)).collect();
            (shown, spans)
        };
        assert_eq!(
            shown("`unwrap()` on `Option<T>`"),
            ("unwrap() on Option<T>".into(), vec![(0, 8), (12, 21)])
        );
        assert_eq!(
            shown("Use ``a`b`` here"),
            ("Use a`b here".into(), vec![(4, 7)])
        );
        assert_eq!(shown("`` ` ``"), ("`".into(), vec![(0, 1)]));
        assert_eq!(shown("It's `open"), ("It's `open".into(), vec![]));
        assert_eq!(shown("`a`` b"), ("`a`` b".into(), vec![]));
        assert_eq!(shown("no code"), ("no code".into(), vec![]));
        assert_eq!(shown("``"), ("``".into(), vec![]));
        assert_eq!(shown("`é` ok"), ("é ok".into(), vec![(0, 2)]));
    }

    fn finding(id: u64, path: &str, row: u32, title: &str, detail: &str) -> Finding {
        Finding {
            id,
            index: 0,
            path: PathBuf::from(path),
            row,
            severity: Severity::Risk,
            title: title.into(),
            detail: detail.into(),
            quoted: None,
            changed: false,
            state: State::Open,
        }
    }

    #[test]
    fn a_line_is_a_finding_when_it_names_a_file_a_line_and_a_title() {
        let block = read_block(
            r#"
{"file": "src/a.rs", "line": 3, "severity": "bug", "title": "Off by one", "detail": "The loop ends one early."}
  {"file": "./src\\b.rs", "line": "7", "severity": "NIT", "title": " Name "}

{"file": "src/c.rs", "line": 1, "severity": "critical", "title": "Odd severity"}
not json
{"line": 3, "title": "No file"}
{"file": "src/d.rs", "title": "No line"}
{"file": "src/d.rs", "line": 0, "title": "Line zero"}
{"file": "src/d.rs", "line": 2, "title": ""}
{"file": "../outside.rs", "line": 2, "title": "Leaves the repository"}
["an", "array"]
"#,
        );
        let shown: Vec<(usize, &str, u32, Severity, &str, &str)> = block
            .findings
            .iter()
            .map(|f| {
                (
                    f.index,
                    f.file.to_str().unwrap_or_default(),
                    f.line,
                    f.severity,
                    f.title.as_str(),
                    f.detail.as_str(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (
                    0,
                    "src/a.rs",
                    3,
                    Severity::Bug,
                    "Off by one",
                    "The loop ends one early."
                ),
                (1, "src/b.rs", 7, Severity::Nit, "Name", ""),
                (2, "src/c.rs", 1, Severity::Risk, "Odd severity", ""),
            ]
        );
        // Seven lines say something and are not findings: the text that is not JSON, the
        // four with a field missing or empty, the path that leaves the repository and the
        // array. The blank line is not counted.
        assert_eq!(block.unreadable, 7);
    }

    #[test]
    fn a_blocks_id_is_its_lines() {
        let a = read_block("{\"file\":\"a\",\"line\":1,\"title\":\"t\"}\n");
        let b = read_block("\n   {\"file\":\"a\",\"line\":1,\"title\":\"t\"}  \r\n\n");
        let c = read_block("{\"file\":\"a\",\"line\":2,\"title\":\"t\"}");
        assert_eq!(
            a.id, b.id,
            "blank lines and spaces around a line do not count"
        );
        assert_ne!(a.id, c.id);
        // The same id in every run and build: a kept review finds its block again.
        assert_eq!(block_id("x"), 0xaf63_f54c_8602_1707);
    }

    #[test]
    fn the_last_findings_block_of_a_reply() {
        let reply = "I looked.\n\n```glint-findings\n{\"a\": 1}\n```\n\nThen again:\n\n````glint-findings\n{\"b\": 2}\n```\nstill inside\n````\n\nDone.";
        assert_eq!(
            last_block(reply).as_deref(),
            Some("{\"b\": 2}\n```\nstill inside")
        );
        // Every block, in order: a reply draws each one as a card.
        assert_eq!(
            blocks(reply),
            ["{\"a\": 1}", "{\"b\": 2}\n```\nstill inside"]
        );
        // A fence inside another block's code is that block's text.
        let quoted = "```markdown\n```glint-findings\n{\"c\": 3}\n```\n```";
        assert_eq!(last_block(quoted), None);
        // Tildes, an indent, and a block left open at the end.
        assert_eq!(
            last_block("  ~~~glint-findings extra\n  {\"d\": 4}\n~~~").as_deref(),
            Some("{\"d\": 4}")
        );
        assert_eq!(
            last_block("```glint-findings\n{\"e\": 5}").as_deref(),
            Some("{\"e\": 5}")
        );
        assert_eq!(last_block("```rust\nfn main() {}\n```"), None);
        assert_eq!(last_block("No issues."), None);
    }

    #[test]
    fn the_request_says_what_to_review_and_how_to_answer() {
        let branch = Scope::Branch {
            branch: "claude/fix-login".into(),
            base: "main".into(),
        };
        let text = request(&branch, Locale::En);
        assert_eq!(
            text,
            "Find issues in the changes: the branch claude/fix-login since it left main, with \
             what is not committed (git diff main...HEAD, git diff HEAD, and the new files git \
             status lists). Look for bugs, risks and unclear code; not style. For each, end \
             your reply with one line in a glint-findings block:\n\n```glint-findings\n{\"file\": \
             \"src/main.rs\", \"line\": 42, \"severity\": \"bug\", \"title\": \"…\", \"detail\": \
             \"…\"}\n```\n\nSeverity is bug, risk or nit. Paths relative to the repository's \
             root. No block if you find nothing."
        );
        assert!(is_request(&text));
        let local = request(&Scope::Uncommitted, Locale::En);
        assert!(
            local.starts_with(
                "Find issues in the changes: what is not committed (git diff HEAD, and the new \
                 files git status lists). Look for"
            ),
            "{local}"
        );
        assert!(is_request(&local));
        // In the app's language, with the block as it is.
        let russian = request(&branch, Locale::Ru);
        assert!(
            russian.starts_with(
                "Найди проблемы в изменениях: ветка claude/fix-login с тех пор, как она \
                 отошла от main"
            ),
            "{russian}"
        );
        assert!(is_request(&russian));
        assert!(!is_request("Find issues in the changes, please"));
    }

    #[test]
    fn fix_names_the_finding_where_it_is_now() {
        let one = finding(1, "src/a.rs", 41, "Off by one", "The loop ends early.");
        assert_eq!(
            fix_message(&one, Locale::En),
            "Fix this issue: Off by one (src/a.rs:42). The loop ends early."
        );
        let bare = finding(2, "src/b.rs", 0, "Unclear name", "");
        assert_eq!(
            fix_message(&bare, Locale::En),
            "Fix this issue: Unclear name (src/b.rs:1)."
        );
        let later = finding(3, "src/a.rs", 2, "Unwrap", "Can panic.");
        assert_eq!(
            fix_all_message(&[&bare, &one, &later], Locale::En),
            "Fix these issues:\n\n1. Unwrap (src/a.rs:3). Can panic.\n2. Off by one \
             (src/a.rs:42). The loop ends early.\n3. Unclear name (src/b.rs:1)."
        );
        assert_eq!(
            fix_all_message(&[&one], Locale::En),
            fix_message(&one, Locale::En)
        );
        assert_eq!(
            fix_message(&one, Locale::Ru),
            "Исправь эту проблему: Off by one (src/a.rs:42). The loop ends early."
        );
    }
}
