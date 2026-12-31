//! One commit in full: message, people, parents and the files it changed (against its
//! first parent), plus file text at any revision — what a "commit details" view shows.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::{CommitInfo, GitError, Repository};

/// How a file changed in a commit (`git diff-tree --name-status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommitFileKind {
    /// New file.
    Added,
    /// Contents changed.
    Modified,
    /// Removed.
    Deleted,
    /// Moved (maybe edited too); see [`CommitFile::old_path`].
    Renamed,
    /// Copied from [`CommitFile::old_path`].
    Copied,
    /// File ↔ symlink (or submodule).
    TypeChanged,
}

impl CommitFileKind {
    fn from_status(status: &str) -> Option<Self> {
        Some(match status.as_bytes().first()? {
            b'A' => Self::Added,
            b'M' => Self::Modified,
            b'D' => Self::Deleted,
            b'R' => Self::Renamed,
            b'C' => Self::Copied,
            b'T' => Self::TypeChanged,
            _ => return None,
        })
    }

    /// The one-letter code git uses.
    pub fn letter(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Copied => "C",
            Self::TypeChanged => "T",
        }
    }
}

/// One file of [`CommitDetails::files`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitFile {
    /// Repository-relative path after the commit.
    pub path: PathBuf,
    /// Where a renamed or copied file came from.
    pub old_path: Option<PathBuf>,
    /// How it changed.
    pub kind: CommitFileKind,
    /// Lines added and removed; `None` for a binary file.
    pub lines: Option<(u32, u32)>,
}

impl CommitFile {
    /// The path on the parent's side.
    pub fn base_path(&self) -> &Path {
        self.old_path.as_deref().unwrap_or(&self.path)
    }
}

/// Everything about one commit ([`Repository::commit_details`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetails {
    /// Ids, author, time and summary (as in the log).
    pub info: CommitInfo,
    /// The whole message (summary, blank line, body), trailing newlines trimmed.
    pub message: String,
    /// Author time in the local zone, `YYYY-MM-DD HH:MM`.
    pub date: String,
    /// Committer name (often the author).
    pub committer_name: String,
    /// Committer e-mail.
    pub committer_email: String,
    /// Parent ids (none for a root commit, two or more for a merge).
    pub parents: Vec<String>,
    /// Changed files against the first parent (everything for a root commit), renames
    /// detected, in git's order (by path).
    pub files: Vec<CommitFile>,
}

impl CommitDetails {
    /// The message after the summary line (empty when there is none).
    pub fn body(&self) -> &str {
        self.message
            .split_once('\n')
            .map(|(_, rest)| rest.trim_matches('\n'))
            .unwrap_or("")
    }

    /// Lines added and removed over all text files.
    pub fn line_totals(&self) -> (u32, u32) {
        self.files
            .iter()
            .filter_map(|f| f.lines)
            .fold((0, 0), |(a, r), (fa, fr)| (a + fa, r + fr))
    }

    /// The revision the files are compared with (`None` for a root commit).
    pub fn base(&self) -> Option<&str> {
        self.parents.first().map(String::as_str)
    }
}

/// Rejects revisions git could read as an option (or a cat-file spec could not carry).
pub(super) fn check_rev(rev: &str) -> Result<(), GitError> {
    if rev.is_empty() || rev.starts_with('-') || rev.contains(['\n', '\r', ' ', ':']) {
        return Err(GitError::InvalidArgument("not a revision"));
    }
    Ok(())
}

/// Parses `git diff-tree -z --name-status` (`M\0path\0`, `R100\0old\0new\0`).
pub(super) fn parse_name_status(output: &[u8]) -> Result<Vec<CommitFile>, GitError> {
    let text = String::from_utf8_lossy(output);
    let mut fields = text.split('\0').filter(|f| !f.is_empty());
    let mut files = Vec::new();
    while let Some(status) = fields.next() {
        let kind = CommitFileKind::from_status(status)
            .ok_or_else(|| GitError::Parse(format!("diff-tree status {status:?}")))?;
        let first = fields
            .next()
            .ok_or_else(|| GitError::Parse("diff-tree: a status without a path".into()))?;
        let (path, old_path) = if matches!(kind, CommitFileKind::Renamed | CommitFileKind::Copied) {
            let new = fields
                .next()
                .ok_or_else(|| GitError::Parse("diff-tree: a rename without a target".into()))?;
            (PathBuf::from(new), Some(PathBuf::from(first)))
        } else {
            (PathBuf::from(first), None)
        };
        files.push(CommitFile {
            path,
            old_path,
            kind,
            lines: None,
        });
    }
    Ok(files)
}

/// Parses `git diff-tree -z --numstat` into `(path, lines)` (`-\t-\t` = binary; a rename
/// is `a\tr\t\0old\0new\0`).
pub(super) fn parse_numstat(output: &[u8]) -> Vec<(PathBuf, Option<(u32, u32)>)> {
    let text = String::from_utf8_lossy(output);
    let mut fields = text.split('\0');
    let mut stats = Vec::new();
    while let Some(record) = fields.next() {
        if record.is_empty() {
            continue;
        }
        let mut parts = record.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let lines = added.parse().ok().zip(removed.parse().ok());
        let path = if path.is_empty() {
            // A rename: the old path, then the new one, follow as their own fields.
            let _old = fields.next();
            fields.next().unwrap_or_default()
        } else {
            path
        };
        stats.push((PathBuf::from(path), lines));
    }
    stats
}

impl Repository {
    /// The full commit `rev` (an id or any revision git resolves), with the files it
    /// changed against its first parent.
    pub fn commit_details(&self, rev: &str) -> Result<CommitDetails, GitError> {
        check_rev(rev)?;
        let out = self.run([
            "log",
            "-n1",
            "--no-color",
            "--no-show-signature",
            "--date=format-local:%Y-%m-%d %H:%M",
            "--format=%H%x1f%h%x1f%an%x1f%ae%x1f%at%x1f%ad%x1f%cn%x1f%ce%x1f%P%x1f%B",
            rev,
            "--",
        ])?;
        let text = String::from_utf8_lossy(&out);
        let fields: Vec<&str> = text.splitn(10, '\x1f').collect();
        let [
            oid,
            short,
            name,
            email,
            time,
            date,
            c_name,
            c_email,
            parents,
            message,
        ] = fields.as_slice()
        else {
            return Err(GitError::Parse(format!("commit record: {text:?}")));
        };
        let message = message.trim_end_matches(['\n', '\r']).to_owned();
        let parents: Vec<String> = parents.split_whitespace().map(str::to_owned).collect();
        let files = self.commit_files(oid, parents.first().map(String::as_str))?;
        let body = message
            .split_once('\n')
            .map(|(_, rest)| rest.trim_matches('\n').to_owned())
            .unwrap_or_default();
        Ok(CommitDetails {
            info: CommitInfo {
                oid: (*oid).to_owned(),
                short_oid: (*short).to_owned(),
                author_name: (*name).to_owned(),
                author_email: (*email).to_owned(),
                time: time.parse().unwrap_or_default(),
                summary: message.lines().next().unwrap_or_default().to_owned(),
                body,
                date: (*date).to_owned(),
                parents: parents.clone(),
                refs: Vec::new(),
            },
            message,
            date: (*date).to_owned(),
            committer_name: (*c_name).to_owned(),
            committer_email: (*c_email).to_owned(),
            parents,
            files,
        })
    }

    /// Files changed by `oid` against `base` (its first parent; `None` = root commit).
    fn commit_files(&self, oid: &str, base: Option<&str>) -> Result<Vec<CommitFile>, GitError> {
        let args = |format: &str| -> Vec<OsString> {
            let mut args: Vec<OsString> = ["diff-tree", "-r", "-z", "-M", "--no-commit-id"]
                .into_iter()
                .map(OsString::from)
                .collect();
            args.push(format.into());
            match base {
                // Two trees: a merge shows what it brought in over its first parent.
                Some(base) => args.extend([OsString::from(base), OsString::from(oid)]),
                None => args.extend([OsString::from("--root"), OsString::from(oid)]),
            }
            args
        };
        let mut files = parse_name_status(&self.run(args("--name-status"))?)?;
        let stats = parse_numstat(&self.run(args("--numstat"))?);
        for file in &mut files {
            file.lines = stats
                .iter()
                .find(|(path, _)| *path == file.path)
                .and_then(|(_, lines)| *lines);
        }
        Ok(files)
    }

    /// Whether the repository-relative `path`, a file or a folder, exists at revision `rev`.
    pub fn is_at(&self, rev: &str, path: &Path) -> Result<bool, GitError> {
        check_rev(rev)?;
        let text = path
            .to_str()
            .ok_or_else(|| GitError::InvalidPath(path.to_path_buf()))?;
        if text.is_empty() {
            return Ok(true);
        }
        let text = super::git_path_text(glint_platform::Platform::native(), text);
        let found = self.run(["ls-tree", "--name-only", "-z", rev, "--", &text])?;
        Ok(!found.is_empty())
    }

    /// Raw bytes of the repository-relative `path` at revision `rev` (`None` when the
    /// file does not exist there).
    pub fn blob_at(&self, rev: &str, path: &Path) -> Result<Option<Vec<u8>>, GitError> {
        check_rev(rev)?;
        let text = path
            .to_str()
            .ok_or_else(|| GitError::InvalidPath(path.to_path_buf()))?;
        if text.is_empty() || text.contains('\n') || path.is_absolute() {
            return Err(GitError::InvalidPath(path.to_path_buf()));
        }
        let text = super::git_path_text(glint_platform::Platform::native(), text);
        self.read_blob(&format!("{rev}:{text}"), false)
    }

    /// Text of `path` at `rev` (lossy UTF-8; `None` when it does not exist there).
    pub fn text_at(&self, rev: &str, path: &Path) -> Result<Option<String>, GitError> {
        Ok(self
            .blob_at(rev, path)?
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }
}
