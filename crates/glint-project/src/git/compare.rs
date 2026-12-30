//! Two branches compared: what one changed since it left the other — its files
//! and their text on each side, what a "Changes" view shows (as GitHub's pull
//! request, and the Claude Code app's Changes pane).
//!
//! The base is where the newer side left it (`git merge-base`), so commits the
//! base got since do not show as changes. The newer side is a branch, or the
//! work tree: the current branch with what is not committed yet, new files
//! included.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::commit::{check_rev, parse_name_status, parse_numstat};
use super::{CommitFile, CommitFileKind, GitError, Repository};

/// The newer side of a comparison.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CompareTarget {
    /// The work tree: the current branch and what is not committed yet.
    WorkTree,
    /// A branch (or any revision git resolves), as committed.
    Rev(String),
}

impl CompareTarget {
    /// The revision its commits end at.
    fn rev(&self) -> &str {
        match self {
            CompareTarget::WorkTree => "HEAD",
            CompareTarget::Rev(rev) => rev,
        }
    }
}

/// What a branch changed since it left another ([`Repository::compare`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    /// The base as asked for ("main").
    pub base: String,
    /// The newer side.
    pub target: CompareTarget,
    /// Where the newer side left the base: the files' old text is from here.
    pub merge_base: String,
    /// The changed files, renames detected, by path.
    pub files: Vec<CommitFile>,
}

impl Comparison {
    /// Lines added and removed over all text files.
    pub fn line_totals(&self) -> (u32, u32) {
        self.files
            .iter()
            .filter_map(|file| file.lines)
            .fold((0, 0), |(a, r), (fa, fr)| (a + fa, r + fr))
    }
}

/// Untracked files longer than this are not counted line by line.
const COUNT_LIMIT: u64 = 1 << 20;

impl Repository {
    /// The branch others are compared with: the one `origin/HEAD` names (its
    /// local branch when there is one), else `main`, `master`, `trunk` or
    /// `develop`. `None`: none of them is here.
    pub fn default_base(&self) -> Result<Option<String>, GitError> {
        let branches = self.branches()?;
        let remote = self
            .run_text([
                "symbolic-ref",
                "--quiet",
                "--short",
                "refs/remotes/origin/HEAD",
            ])
            .ok()
            .filter(|name| !name.is_empty());
        if let Some(remote) = remote {
            let local = remote.strip_prefix("origin/").unwrap_or(&remote);
            if branches.iter().any(|branch| branch == local) {
                return Ok(Some(local.to_owned()));
            }
            return Ok(Some(remote));
        }
        Ok(["main", "master", "trunk", "develop"]
            .into_iter()
            .find(|name| branches.iter().any(|branch| branch == name))
            .map(str::to_owned))
    }

    /// What `target` changed since it left `base`.
    pub fn compare(&self, base: &str, target: &CompareTarget) -> Result<Comparison, GitError> {
        check_rev(base)?;
        check_rev(target.rev())?;
        let merge_base = self.run_text(["merge-base", base, target.rev()])?;
        if merge_base.is_empty() {
            return Err(GitError::Parse(format!(
                "{base} and {} have no common commit",
                target.rev()
            )));
        }
        let args = |format: &str| -> Vec<OsString> {
            let mut args: Vec<OsString> = ["diff", "-z", "-M", "--no-color", "--no-ext-diff"]
                .into_iter()
                .map(OsString::from)
                .collect();
            args.push(format.into());
            args.push(merge_base.clone().into());
            if let CompareTarget::Rev(rev) = target {
                args.push(rev.into());
            }
            args.push("--".into());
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
        if *target == CompareTarget::WorkTree {
            let out = self.run(["ls-files", "--others", "--exclude-standard", "-z"])?;
            for path in String::from_utf8_lossy(&out)
                .split('\0')
                .filter(|path| !path.is_empty())
            {
                let lines = count_lines(&self.work_dir().join(path)).map(|lines| (lines, 0));
                files.push(CommitFile {
                    path: PathBuf::from(path),
                    old_path: None,
                    kind: CommitFileKind::Added,
                    lines,
                });
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Comparison {
            base: base.to_owned(),
            target: target.clone(),
            merge_base,
            files,
        })
    }

    /// The text of `file` on each side of `comparison`: (base, newer). A side
    /// it is not on is empty.
    pub fn compare_texts(
        &self,
        comparison: &Comparison,
        file: &CommitFile,
    ) -> Result<(String, String), GitError> {
        let old = match file.kind {
            CommitFileKind::Added => String::new(),
            _ => self
                .text_at(&comparison.merge_base, file.base_path())?
                .unwrap_or_default(),
        };
        let new = match (&comparison.target, file.kind) {
            (_, CommitFileKind::Deleted) => String::new(),
            (CompareTarget::WorkTree, _) => {
                match std::fs::read(self.work_dir().join(&file.path)) {
                    Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                    // Gone since the list was made.
                    Err(_) => String::new(),
                }
            }
            (CompareTarget::Rev(rev), _) => self.text_at(rev, &file.path)?.unwrap_or_default(),
        };
        Ok((old, new))
    }
}

/// The lines of a text file (`None`: binary, too long or unreadable).
fn count_lines(path: &Path) -> Option<u32> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > COUNT_LIMIT {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    let last = usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"));
    u32::try_from(newlines + last).ok()
}
