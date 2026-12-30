//! One file's history: `git log --follow` over the file, newest first, with the path the file had
//! at each commit, so a commit that renamed it says what it was called before.
//!
//! git's `--skip` counts the commits `--follow` drops as well, so a page is not read with
//! it: [`Repository::file_history`] reads the newest `limit` commits, and the next page
//! asks again with a limit a [`FILE_HISTORY_PAGE`] larger (as History does with the whole
//! repository's log).

use std::ffi::OsString;
use std::path::Path;

use super::{CommitInfo, GitError, Head, Repository, refs};

/// Commits read at first, and added each time the list is scrolled to its end.
pub const FILE_HISTORY_PAGE: usize = 100;

/// One commit of a file's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCommit {
    /// The commit, as History shows it (its `time` and `date` are the author's).
    pub commit: CommitInfo,
    /// Committer time, seconds since the Unix epoch.
    pub committer_time: i64,
    /// Committer time in the local zone, `YYYY-MM-DD HH:MM`.
    pub committer_date: String,
    /// The file's path in this commit, relative to the work tree, with `/` between
    /// its parts.
    pub path: String,
    /// On the commit that renamed (or copied) the file: what it was called before.
    pub renamed_from: Option<String>,
}

/// A page of a file's history ([`Repository::file_history`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileHistory {
    /// The commits, newest first.
    pub commits: Vec<FileCommit>,
    /// Whether the first commit of the file is among them (git gave fewer than asked).
    pub complete: bool,
}

/// Why a file has no history.
#[derive(Debug)]
#[non_exhaustive]
pub enum FileHistoryError {
    /// git does not track the file (untracked, ignored, or outside the work tree): the
    /// entry points read "Not in git".
    NotInGit,
    /// git failed: its message is shown in the list, with Retry.
    Git(GitError),
}

impl FileHistoryError {
    /// The first line of what went wrong, as the list shows it.
    pub fn first_line(&self) -> String {
        match self {
            FileHistoryError::NotInGit => "Not in git".to_owned(),
            FileHistoryError::Git(GitError::Command { stderr, .. })
                if !stderr.trim().is_empty() =>
            {
                stderr.trim().lines().next().unwrap_or_default().to_owned()
            }
            FileHistoryError::Git(err) => err
                .to_string()
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned(),
        }
    }
}

impl std::fmt::Display for FileHistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FileHistoryError::NotInGit => f.write_str("git does not track the file"),
            FileHistoryError::Git(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for FileHistoryError {}

impl From<GitError> for FileHistoryError {
    fn from(err: GitError) -> Self {
        FileHistoryError::Git(err)
    }
}

/// `git log` format of a file's history: History's fields, the committer's time and date,
/// and the body last, closed by a mark the name-status lines follow.
const FORMAT: &str =
    "--format=%x1e%H%x1f%h%x1f%an%x1f%ae%x1f%at%x1f%s%x1f%ad%x1f%P%x1f%D%x1f%ct%x1f%cd%x1f%b%x1d";

impl Repository {
    /// The newest `limit` commits that changed `path` (absolute, or relative to the work
    /// tree), following renames. Empty for a file git tracks that no commit has yet.
    pub fn file_history(
        &self,
        path: impl AsRef<Path>,
        limit: usize,
    ) -> Result<FileHistory, FileHistoryError> {
        let rel = match self.relative_path(path.as_ref()) {
            Ok(rel) => rel,
            Err(GitError::InvalidPath(_)) => return Err(FileHistoryError::NotInGit),
            Err(err) => return Err(err.into()),
        };
        if !self.tracks(&rel)? {
            return Err(FileHistoryError::NotInGit);
        }
        if limit == 0 || matches!(self.head()?, Head::Unborn { .. }) {
            return Ok(FileHistory {
                commits: Vec::new(),
                complete: true,
            });
        }
        let args: Vec<OsString> = vec![
            "--literal-pathspecs".into(),
            "log".into(),
            "--follow".into(),
            format!("-n{limit}").into(),
            "--no-color".into(),
            "--no-show-signature".into(),
            "--decorate=full".into(),
            "--name-status".into(),
            "-z".into(),
            "--date=format-local:%Y-%m-%d %H:%M".into(),
            FORMAT.into(),
            "HEAD".into(),
            "--".into(),
            rel.clone().into_os_string(),
        ];
        let out = self.run(&args)?;
        let start = rel.to_string_lossy().replace('\\', "/");
        let commits = parse_file_log(&String::from_utf8_lossy(&out), &start)?;
        Ok(FileHistory {
            complete: commits.len() < limit,
            commits,
        })
    }

    /// Whether git tracks `rel`: in the index, or in HEAD for a file whose removal is
    /// staged (`git rm --cached`), which still has its history.
    fn tracks(&self, rel: &Path) -> Result<bool, GitError> {
        let mut args: Vec<OsString> = vec![
            "--literal-pathspecs".into(),
            "ls-files".into(),
            "-z".into(),
            "--".into(),
        ];
        args.push(rel.as_os_str().to_owned());
        if !self.run(&args)?.is_empty() {
            return Ok(true);
        }
        if matches!(self.head()?, Head::Unborn { .. }) {
            return Ok(false);
        }
        Ok(self.blob_at("HEAD", rel)?.is_some())
    }
}

/// Parses `git log --follow --name-status -z` records written with [`FORMAT`]; `start` is
/// the file's path now.
fn parse_file_log(text: &str, start: &str) -> Result<Vec<FileCommit>, GitError> {
    let mut path = start.to_owned();
    let mut commits = Vec::new();
    for record in text
        .split('\x1e')
        .filter(|r| !r.trim_matches(['\0', '\n', '\r']).is_empty())
    {
        let (head, changes) = record
            .split_once('\x1d')
            .ok_or_else(|| GitError::Parse(format!("file log record: {record:?}")))?;
        let fields: Vec<&str> = head.splitn(12, '\x1f').collect();
        let [
            oid,
            short,
            name,
            email,
            time,
            summary,
            date,
            parents,
            decorations,
            committer_time,
            committer_date,
            body,
        ] = fields.as_slice()
        else {
            return Err(GitError::Parse(format!("file log record: {record:?}")));
        };
        // The name-status entries: a status, then one path, or two for a rename or a
        // copy (from, to).
        let mut tokens = changes
            .split('\0')
            .map(|token| token.trim_start_matches(['\n', '\r']))
            .filter(|token| !token.is_empty());
        let mut renamed_from = None;
        while let Some(status) = tokens.next() {
            if status.starts_with(['R', 'C']) {
                let (Some(from), Some(to)) = (tokens.next(), tokens.next()) else {
                    break;
                };
                if to == path || renamed_from.is_none() {
                    renamed_from = Some(from.to_owned());
                    path = to.to_owned();
                }
            } else if let Some(at) = tokens.next() {
                path = at.to_owned();
            }
        }
        commits.push(FileCommit {
            commit: CommitInfo {
                oid: (*oid).to_owned(),
                short_oid: (*short).to_owned(),
                author_name: (*name).to_owned(),
                author_email: (*email).to_owned(),
                time: time.parse().unwrap_or_default(),
                summary: (*summary).to_owned(),
                body: body.trim_matches(['\n', '\r']).to_owned(),
                date: (*date).to_owned(),
                parents: parents.split_whitespace().map(str::to_owned).collect(),
                refs: refs::parse_decorations(decorations),
            },
            committer_time: committer_time.parse().unwrap_or_default(),
            committer_date: (*committer_date).to_owned(),
            path: path.clone(),
            renamed_from: renamed_from.clone(),
        });
        // Older commits knew the file by its old name.
        if let Some(from) = renamed_from {
            path = from;
        }
    }
    Ok(commits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{commit_all, git, init_repo, repo};

    #[test]
    fn file_history_follows_renames_page_by_page() {
        let tmp = init_repo("file-history");
        let (old, now) = ("a dir/ünï code.txt", "a dir/renamed file.txt");
        let commit = |file: &str, text: &str, message: &str| {
            tmp.write(file, text);
            commit_all(&tmp, message);
        };
        commit(old, "1\n2\n3\n4\n5\n", "Add");
        commit(old, "1\n2\n3\n4\n5\n6\n", "Grow");
        git(&tmp, &["mv", old, now]);
        commit_all(&tmp, "Rename");
        commit("other.txt", "not the file\n", "Another file");
        commit(now, "1\n2\n3\n4\n5\n6\n7\n", "Grow again");
        let repo = repo(&tmp);
        // Each commit: its message, the file's name then, and the one before a rename.
        let read = |limit| {
            let path = tmp.path().join(now);
            let history = repo.file_history(path, limit).expect("history");
            let commits = history.commits.into_iter().map(|c| {
                assert_eq!(c.committer_time, c.commit.time);
                (c.commit.summary, c.path, c.renamed_from)
            });
            (commits.collect::<Vec<_>>(), history.complete)
        };
        let row = |message: &str, path: &str, from: Option<&str>| {
            (message.to_owned(), path.to_owned(), from.map(str::to_owned))
        };
        let commits = [
            row("Grow again", now, None),
            row("Rename", now, Some(old)),
            row("Grow", old, None),
            row("Add", old, None),
        ];
        // The other file's commit does not count to a page, nor does it show.
        assert_eq!(read(2), (commits[..2].to_vec(), false));
        assert_eq!(read(3), (commits[..3].to_vec(), false));
        assert_eq!(read(10), (commits.to_vec(), true));
    }

    #[test]
    fn untracked_and_errors() {
        let tmp = init_repo("file-history-untracked");
        tmp.write("kept.txt", "kept\n");
        commit_all(&tmp, "First");
        let untracked = tmp.write("new.txt", "new\n");
        tmp.write(".gitignore", "*.log\n");
        let ignored = tmp.write("debug.log", "x\n");
        let repo = repo(&tmp);
        for path in [&untracked, &ignored] {
            let err = repo.file_history(path, 100).expect_err("not in git");
            assert!(matches!(err, FileHistoryError::NotInGit), "{err:?}");
            assert_eq!(err.first_line(), "Not in git");
        }
        let outside = std::env::temp_dir().join("glint-file-history-outside.txt");
        assert!(matches!(
            repo.file_history(&outside, 100),
            Err(FileHistoryError::NotInGit)
        ));

        // A file whose removal from the index is staged still has its history.
        git(&tmp, &["rm", "-q", "--cached", "kept.txt"]);
        let history = repo
            .file_history(tmp.path().join("kept.txt"), 100)
            .expect("removed from the index, still in HEAD");
        assert_eq!(history.commits[0].commit.summary, "First");
        git(&tmp, &["add", "kept.txt"]);

        // A staged file no commit has yet: in git, with no history.
        let staged = tmp.write("staged.txt", "s\n");
        git(&tmp, &["add", "staged.txt"]);
        let history = repo.file_history(&staged, 100).expect("staged");
        assert!(history.commits.is_empty() && history.complete);

        // git's own error: its first line, for the list to show.
        let err = FileHistoryError::Git(GitError::Command {
            args: "log".into(),
            code: Some(128),
            stderr: "fatal: bad object HEAD\nmore\n".into(),
        });
        assert_eq!(err.first_line(), "fatal: bad object HEAD");
        // A broken repository makes git fail, and that comes back as Git.
        let nowhere = "0123456789012345678901234567890123456789\n";
        tmp.write(".git/refs/heads/main", nowhere);
        let err = repo.file_history(tmp.path().join("kept.txt"), 100);
        assert!(matches!(err, Err(FileHistoryError::Git(_))), "{err:?}");
    }
}
