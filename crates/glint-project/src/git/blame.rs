//! Who last changed each line of a file: `git blame --porcelain` over the text as the editor has it
//! (`--contents -`), so unsaved lines read as not committed and the rest keep their commits.
//!
//! [`Repository::blame`] answers once per file; the editor keeps the answer in line with
//! its edits through [`Blame::edit`], and asks again after a save or an outside change.

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_platform::process::Spawn as _;

use super::{GitError, Repository};

/// Files longer than this many lines get no blame.
pub const BLAME_LINE_LIMIT: usize = 50_000;

/// A blame that takes longer than this is stopped and shows nothing.
pub const BLAME_TIME_LIMIT: Duration = Duration::from_secs(5);

/// The commit that last changed a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameCommit {
    /// Full commit id.
    pub oid: String,
    /// The author's name.
    pub author_name: String,
    /// The author's e-mail, without the angle brackets.
    pub author_email: String,
    /// Author time, seconds since the Unix epoch.
    pub author_time: i64,
    /// The first line of the commit's message.
    pub summary: String,
}

impl BlameCommit {
    /// The first seven characters of the id, as git shortens it in a log.
    pub fn short_oid(&self) -> &str {
        self.oid.get(..7).unwrap_or(&self.oid)
    }
}

/// Who changed one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineBlame {
    /// The line as a commit left it.
    Committed(Arc<BlameCommit>),
    /// A line written since the last commit (in the file or only in the editor).
    Uncommitted,
}

impl LineBlame {
    /// The commit, for a committed line.
    pub fn commit(&self) -> Option<&Arc<BlameCommit>> {
        match self {
            LineBlame::Committed(commit) => Some(commit),
            LineBlame::Uncommitted => None,
        }
    }
}

/// The blame of a whole file, a line each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    lines: Vec<LineBlame>,
}

/// Why a file has no blame.
#[derive(Debug)]
#[non_exhaustive]
pub enum BlameError {
    /// The file is not inside the repository's work tree.
    OutsideRepository,
    /// git ignores the file.
    Ignored,
    /// The file has more lines than [`BLAME_LINE_LIMIT`] (its line count).
    TooLarge(usize),
    /// git took longer than the time limit and was stopped.
    TooSlow(Duration),
    /// git failed.
    Git(GitError),
}

impl std::fmt::Display for BlameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlameError::OutsideRepository => f.write_str("the file is outside the repository"),
            BlameError::Ignored => f.write_str("git ignores the file"),
            BlameError::TooLarge(lines) => write!(
                f,
                "the file has {lines} lines, over the limit of {BLAME_LINE_LIMIT}"
            ),
            BlameError::TooSlow(limit) => {
                write!(f, "git blame took longer than {} s", limit.as_secs_f32())
            }
            BlameError::Git(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for BlameError {}

impl From<GitError> for BlameError {
    fn from(err: GitError) -> Self {
        BlameError::Git(err)
    }
}

/// One edit of the editor's text, as [`Blame::edit`] takes it: where it starts, the
/// text it removed and the text it put there.
#[derive(Clone, Copy, Debug)]
pub struct LineEdit<'a> {
    /// The row the edit starts on (in the text as earlier edits left it).
    pub start_row: usize,
    /// The column (in bytes) it starts at.
    pub start_column: usize,
    /// Whether the start is at the end of its line (a newline or the end of the text
    /// follows it in the old text).
    pub at_line_end: bool,
    /// The text it removed.
    pub removed: &'a str,
    /// The text it inserted.
    pub inserted: &'a str,
}

impl Blame {
    /// A blame of `lines`, a line each (tests, and a file not yet in any commit).
    pub fn from_lines(lines: Vec<LineBlame>) -> Self {
        Self { lines }
    }

    /// Every line of a text of `count` lines as not committed (a file git tracks but
    /// whose branch has no commit yet, or one that is new).
    pub fn uncommitted(count: usize) -> Self {
        Self {
            lines: vec![LineBlame::Uncommitted; count],
        }
    }

    /// The blame of row `row` (from 0); `None` past the lines git saw (the empty line
    /// after a final newline).
    pub fn line(&self, row: usize) -> Option<&LineBlame> {
        self.lines.get(row)
    }

    /// Follows one edit of the text: the lines it rewrote, and those it inserted, read
    /// as not committed; the lines after it move with it; the lines it left as they were
    /// keep their commits (a new line typed after a line's end leaves that line alone).
    pub fn edit(&mut self, edit: LineEdit<'_>) {
        let removed_rows = edit.removed.matches('\n').count();
        let inserted_rows = edit.inserted.matches('\n').count();
        let old_end_row = edit.start_row + removed_rows;
        let new_end_row = edit.start_row + inserted_rows;
        let end_column = |text: &str| match text.rfind('\n') {
            Some(at) => text.len() - at - 1,
            None => edit.start_column + text.len(),
        };
        // The first line is untouched when the edit starts at its end and puts a line
        // break there (after removing nothing, or text from a line break on): Enter at
        // the end of a line.
        let mut keep_first = edit.at_line_end
            && (edit.removed.is_empty() || edit.removed.starts_with('\n'))
            && edit.inserted.starts_with('\n');
        // The last line is untouched when both sides end where a line starts: whole
        // lines inserted or deleted.
        let mut keep_last = end_column(edit.removed) == 0 && end_column(edit.inserted) == 0;
        if keep_first && keep_last && edit.start_row == old_end_row {
            keep_last = false;
        }
        let rows = |keep_first: bool, keep_last: bool| {
            let low = edit.start_row + usize::from(keep_first);
            let old_high = (old_end_row + 1).checked_sub(usize::from(keep_last));
            let new_high = (new_end_row + 1).checked_sub(usize::from(keep_last));
            match (old_high, new_high) {
                (Some(old), Some(new)) if old >= low && new >= low => Some((low, old, new)),
                _ => None,
            }
        };
        let (low, old_high, new_high) = match rows(keep_first, keep_last) {
            Some(rows) => rows,
            None => {
                keep_first = false;
                rows(keep_first, keep_last)
                    .or_else(|| rows(false, false))
                    .unwrap_or((edit.start_row, old_end_row + 1, new_end_row + 1))
            }
        };
        if self.lines.len() < old_high {
            // An edit on the empty line after the last one git saw.
            self.lines.resize(old_high, LineBlame::Uncommitted);
        }
        self.lines.splice(
            low..old_high,
            std::iter::repeat_n(LineBlame::Uncommitted, new_high - low),
        );
    }
}

/// The id git gives the lines it found in no commit.
fn is_uncommitted(oid: &str) -> bool {
    oid.bytes().all(|b| b == b'0')
}

/// Reads `git blame --porcelain` output into a line each.
pub fn parse_porcelain(output: &str) -> Result<Blame, GitError> {
    #[derive(Default)]
    struct Fields {
        author_name: String,
        author_email: String,
        author_time: i64,
        summary: String,
    }
    let mut fields: HashMap<String, Fields> = HashMap::new();
    let mut commits: HashMap<String, Arc<BlameCommit>> = HashMap::new();
    let mut by_line: Vec<(usize, String)> = Vec::new();
    let mut current: Option<String> = None;
    for line in output.split('\n') {
        if line.is_empty() {
            continue;
        }
        if line.starts_with('\t') {
            // The line's text: the end of this line's record.
            current = None;
            continue;
        }
        match &current {
            None => {
                // `<oid> <orig line> <final line> [<lines in group>]`
                let mut parts = line.split(' ');
                let oid = parts
                    .next()
                    .filter(|oid| oid.len() >= 40 && oid.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or_else(|| GitError::Parse(format!("blame header {line:?}")))?;
                let _original = parts.next();
                let final_line: usize = parts
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| GitError::Parse(format!("blame header {line:?}")))?;
                by_line.push((final_line - 1, oid.to_string()));
                fields.entry(oid.to_string()).or_default();
                current = Some(oid.to_string());
            }
            Some(oid) => {
                let (key, value) = line.split_once(' ').unwrap_or((line, ""));
                let Some(entry) = fields.get_mut(oid) else {
                    continue;
                };
                match key {
                    "author" => entry.author_name = value.to_string(),
                    "author-mail" => {
                        entry.author_email = value
                            .trim_start_matches('<')
                            .trim_end_matches('>')
                            .to_string()
                    }
                    "author-time" => entry.author_time = value.parse().unwrap_or(0),
                    "summary" => entry.summary = value.to_string(),
                    _ => {}
                }
            }
        }
    }
    let count = by_line.iter().map(|(row, _)| row + 1).max().unwrap_or(0);
    let mut out = vec![LineBlame::Uncommitted; count];
    for (row, oid) in by_line {
        if is_uncommitted(&oid) {
            continue;
        }
        let commit = commits
            .entry(oid.clone())
            .or_insert_with(|| {
                let f = fields.remove(&oid).unwrap_or_default();
                Arc::new(BlameCommit {
                    oid: oid.clone(),
                    author_name: f.author_name,
                    author_email: f.author_email,
                    author_time: f.author_time,
                    summary: f.summary,
                })
            })
            .clone();
        out[row] = LineBlame::Committed(commit);
    }
    Ok(Blame { lines: out })
}

impl Repository {
    /// The blame of `path` with `contents` as its text (the editor's, saved or not):
    /// each line's last commit, lines not in any commit as [`LineBlame::Uncommitted`].
    /// A file git ignores, one outside the work tree, one over [`BLAME_LINE_LIMIT`]
    /// lines or a blame over [`BLAME_TIME_LIMIT`] gives none, with the reason (also
    /// logged). Blocking: call it off the UI thread.
    pub fn blame(&self, path: &Path, contents: &str) -> Result<Blame, BlameError> {
        self.blame_within(path, contents, BLAME_LINE_LIMIT, BLAME_TIME_LIMIT)
    }

    /// [`Repository::blame`] with its limits given.
    pub fn blame_within(
        &self,
        path: &Path,
        contents: &str,
        line_limit: usize,
        time_limit: Duration,
    ) -> Result<Blame, BlameError> {
        let answer = self.blame_inner(path, contents, line_limit, time_limit);
        match &answer {
            Err(err @ (BlameError::TooLarge(_) | BlameError::TooSlow(_))) => {
                log::info!("no blame for {}: {err}", path.display())
            }
            Err(err @ BlameError::Git(_)) => {
                log::warn!("no blame for {}: {err}", path.display())
            }
            _ => {}
        }
        answer
    }

    fn blame_inner(
        &self,
        path: &Path,
        contents: &str,
        line_limit: usize,
        time_limit: Duration,
    ) -> Result<Blame, BlameError> {
        let rel = match self.relative_path(path) {
            Ok(rel) if !rel.as_os_str().is_empty() => rel,
            _ => return Err(BlameError::OutsideRepository),
        };
        let lines = contents.lines().count();
        if lines > line_limit {
            return Err(BlameError::TooLarge(lines));
        }
        // `check-ignore` exits 0 when the path is ignored, 1 when it is not.
        let ignored = self
            .run_raw([
                std::ffi::OsStr::new("check-ignore"),
                std::ffi::OsStr::new("-q"),
                std::ffi::OsStr::new("--"),
                rel.as_os_str(),
            ])
            .map_err(BlameError::Git)?;
        if ignored.status.success() {
            return Err(BlameError::Ignored);
        }
        // A file not in HEAD (new, or no commit yet) is all new lines.
        if self.head().map(|head| head.oid().is_none()).unwrap_or(true)
            || self.head_blob(&rel)?.is_none()
        {
            return Ok(Blame::uncommitted(lines));
        }
        let output = self.run_with_input(
            &[
                std::ffi::OsStr::new("blame"),
                std::ffi::OsStr::new("--porcelain"),
                std::ffi::OsStr::new("--contents"),
                std::ffi::OsStr::new("-"),
                std::ffi::OsStr::new("--"),
                rel.as_os_str(),
            ],
            contents.as_bytes(),
            time_limit,
        )?;
        Ok(parse_porcelain(&String::from_utf8_lossy(&output))?)
    }

    /// Runs `git <args>` with `input` on its standard input and returns what it printed;
    /// stops it after `limit`.
    fn run_with_input(
        &self,
        args: &[&std::ffi::OsStr],
        input: &[u8],
        limit: Duration,
    ) -> Result<Vec<u8>, BlameError> {
        let started = Instant::now();
        let mut child = self
            .command()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn_alone()
            .map_err(GitError::spawn)?;
        // Each pipe on a thread of its own: git may fill stdout before it has read all
        // of stdin, and a sequential write would then wait for good.
        let stdin = child.stdin.take();
        let input = input.to_vec();
        let writer = std::thread::spawn(move || {
            if let Some(mut stdin) = stdin {
                // git may stop reading early (an error): what it says is in stderr.
                stdin.write_all(&input).ok();
            }
        });
        let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
            std::thread::spawn(move || {
                let mut out = Vec::new();
                if let Some(mut pipe) = pipe {
                    // A pipe that breaks gives what was read; the exit status says
                    // whether git succeeded.
                    pipe.read_to_end(&mut out).ok();
                }
                out
            })
        };
        let stdout = read(
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        );
        let stderr = read(
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        );
        let status = loop {
            // Read before git is asked: one that ends on a loaded machine before the first
            // look is past its time all the same.
            let late = started.elapsed() >= limit;
            match child.try_wait() {
                Ok(_) if late => {
                    // Given up on: git may already have exited, and what the
                    // threads read is not wanted.
                    child.kill().ok();
                    child.wait().ok();
                    writer.join().ok();
                    stdout.join().ok();
                    stderr.join().ok();
                    return Err(BlameError::TooSlow(limit));
                }
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(err) => return Err(BlameError::Git(GitError::Io(err))),
            }
        };
        // The writer only writes; a panic there shows in git's output.
        writer.join().ok();
        let stdout = stdout.join().unwrap_or_default();
        let stderr = stderr.join().unwrap_or_default();
        if status.success() {
            Ok(stdout)
        } else {
            Err(BlameError::Git(GitError::Command {
                args: args
                    .iter()
                    .map(|a| a.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" "),
                code: status.code(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, commit_all, git, git_command, init_repo, repo};

    /// Commits everything as `author` with `message`, at `time` (seconds since 1970).
    fn commit_as(tmp: &TempDir, author: &str, time: i64, message: &str) -> String {
        git(tmp, &["add", "-A"]);
        let mut command = git_command(tmp);
        command
            .args(["commit", "-q", "-m", message])
            .env("GIT_AUTHOR_NAME", author)
            .env("GIT_AUTHOR_EMAIL", format!("{author}@example.invalid"))
            .env("GIT_AUTHOR_DATE", format!("{time} +0000"));
        let out = command.output_alone().expect("git commit");
        assert!(out.status.success(), "{out:?}");
        git(tmp, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// Each line's commit, by the first line of its message; `new` for a line in none.
    fn commits(blame: &Blame) -> Vec<&str> {
        let lines = (0..).map_while(|row| blame.line(row));
        let commits = lines.map(|line| line.commit().map_or("new", |c| &c.summary));
        commits.collect()
    }

    #[test]
    fn blame_names_each_lines_commit() {
        let tmp = init_repo("blame");
        let repo = repo(&tmp);
        let blame = |file: &Path, text: &str| repo.blame(file, text).expect("blame");
        let file = tmp.write("src/a.rs", "one\ntwo\n");
        assert_eq!(commits(&blame(&file, "one\ntwo\n")), ["new", "new"]);
        let first = commit_as(&tmp, "Ada", 1_700_000_000, "First");
        tmp.write("src/a.rs", "one\ntwo\nthree\n");
        let crlf = tmp.write("crlf.txt", "one\r\ntwo\r\n");
        let message = "Second\n\nWith a body.";
        let second = commit_as(&tmp, "Alan", 1_700_100_000, message);

        // The text is the editor's, saved or not.
        let answer = blame(&file, "zero\none\ntwo\nthree\n");
        assert_eq!(commits(&answer), ["new", "First", "First", "Second"]);
        let commit = |row: usize| (**answer.line(row).unwrap().commit().unwrap()).clone();
        assert_eq!(
            commit(1),
            BlameCommit {
                oid: first.clone(),
                author_name: "Ada".into(),
                author_email: "Ada@example.invalid".into(),
                author_time: 1_700_000_000,
                summary: "First".into(),
            }
        );
        assert_eq!(commit(1).short_oid(), &first[..7]);
        assert_eq!((commit(3).oid, &*commit(3).author_name), (second, "Alan"));

        // A file with CRLF is asked about with its CRLF.
        assert_eq!(commits(&blame(&crlf, "one\r\ntwo\r\n")), ["Second"; 2]);
        let fresh = tmp.write("fresh.txt", "a\nb\n");
        assert_eq!(commits(&blame(&fresh, "a\nb\n")), ["new", "new"]);
    }

    #[test]
    fn blame_says_why_there_is_none() {
        let tmp = init_repo("blame-none");
        tmp.write(".gitignore", "*.log\n");
        let file = tmp.write("a.txt", "a\nb\nc\n");
        commit_all(&tmp, "First");
        let log = tmp.write("debug.log", "x\n");
        let beside = TempDir::new("blame-beside");
        let outside = beside.write("b.txt", "b\n");
        let repo = repo(&tmp);
        let text = "a\nb\nc\n";
        let long = "x\n".repeat(BLAME_LINE_LIMIT + 1);
        let none = |answer: Result<Blame, BlameError>| answer.unwrap_err().to_string();
        assert_eq!(none(repo.blame(&log, "x\n")), "git ignores the file");
        let said = none(repo.blame(&outside, "b\n"));
        assert_eq!(said, "the file is outside the repository");
        let said = none(repo.blame(&file, &long));
        let expected = "the file has 50001 lines, over the limit of 50000";
        assert_eq!(said, expected);
        let at_the_limit = repo.blame_within(&file, text, 3, BLAME_TIME_LIMIT);
        assert_eq!(commits(&at_the_limit.expect("blame")), ["First"; 3]);
        let late = repo.blame_within(&file, text, 3, Duration::ZERO);
        assert_eq!(none(late), "git blame took longer than 0 s");
    }

    #[test]
    fn edits_move_and_mark_lines() {
        let edited = |lines: usize, row, column, at_line_end, removed, inserted| {
            let lines = (0..lines).map(|line| {
                LineBlame::Committed(Arc::new(BlameCommit {
                    oid: format!("{line:040}"),
                    author_name: String::new(),
                    author_email: String::new(),
                    author_time: 0,
                    summary: line.to_string(),
                }))
            });
            let mut blame = Blame::from_lines(lines.collect());
            blame.edit(LineEdit {
                start_row: row,
                start_column: column,
                at_line_end,
                removed,
                inserted,
            });
            commits(&blame).join(" ")
        };
        // A letter typed in line 1.
        assert_eq!(edited(3, 1, 2, false, "", "x"), "0 new 2");
        // Enter at the end of line 0: a new line after it.
        assert_eq!(edited(3, 0, 4, true, "", "\n"), "0 new 1 2");
        // A whole line pasted above line 1.
        assert_eq!(edited(3, 1, 0, false, "", "pasted\n"), "0 new 1 2");
        // Line 1 deleted whole.
        assert_eq!(edited(3, 1, 0, false, "one\n", ""), "0 2");
        // Enter in an empty line 1.
        assert_eq!(edited(3, 1, 0, true, "", "\n"), "0 1 new 2");
        // Two lines joined (the break at the end of line 0 deleted).
        assert_eq!(edited(3, 0, 3, true, "\n", ""), "new 2");
        // A line typed on the empty line after the last newline.
        assert_eq!(edited(2, 2, 0, true, "", "tail"), "0 1 new");
        // A selection over two lines replaced by one word.
        assert_eq!(edited(4, 1, 1, false, "ne\ntw", "X"), "0 new 3");
    }
}
