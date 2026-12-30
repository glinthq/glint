//! Parsing of `git status --porcelain=v2 --branch -z` and a path-indexed status map for the
//! project tree (with directory roll-up).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use super::GitError;

/// State of one side (index or worktree) of a status entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileState {
    /// No change on this side.
    Unmodified,
    /// Contents changed.
    Modified,
    /// Newly added (index side).
    Added,
    /// Deleted.
    Deleted,
    /// Renamed (index side; worktree side with `git add -N` + rename detection).
    Renamed,
    /// Copied.
    Copied,
    /// File type changed (file ↔ symlink).
    TypeChanged,
    /// Not tracked by git.
    Untracked,
    /// Ignored by `.gitignore` (only reported when asked for).
    Ignored,
    /// Unmerged (merge conflict).
    Conflicted,
}

impl FileState {
    fn from_code(code: u8) -> Self {
        match code {
            b'.' => FileState::Unmodified,
            b'M' => FileState::Modified,
            b'A' => FileState::Added,
            b'D' => FileState::Deleted,
            b'R' => FileState::Renamed,
            b'C' => FileState::Copied,
            b'T' => FileState::TypeChanged,
            b'U' => FileState::Conflicted,
            _ => FileState::Modified,
        }
    }
}

/// Which sides of a merge conflict touched the file (the `XY` of an unmerged record).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConflictKind {
    /// `DD`: deleted on both sides.
    BothDeleted,
    /// `AU`: added by us.
    AddedByUs,
    /// `UD`: deleted by them.
    DeletedByThem,
    /// `UA`: added by them.
    AddedByThem,
    /// `DU`: deleted by us.
    DeletedByUs,
    /// `AA`: added on both sides.
    BothAdded,
    /// `UU`: modified on both sides.
    BothModified,
}

impl ConflictKind {
    fn from_xy(x: u8, y: u8) -> Self {
        match (x, y) {
            (b'D', b'D') => ConflictKind::BothDeleted,
            (b'A', b'U') => ConflictKind::AddedByUs,
            (b'U', b'D') => ConflictKind::DeletedByThem,
            (b'U', b'A') => ConflictKind::AddedByThem,
            (b'D', b'U') => ConflictKind::DeletedByUs,
            (b'A', b'A') => ConflictKind::BothAdded,
            _ => ConflictKind::BothModified,
        }
    }
}

/// The single badge shown for a file (or rolled up for a directory) in the tree.
/// Ordered by severity: a directory shows its most severe descendant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChangeKind {
    /// Ignored (dimmed).
    Ignored,
    /// Untracked (new, not added).
    Untracked,
    /// Added to the index.
    Added,
    /// Renamed or copied.
    Renamed,
    /// Type changed.
    TypeChanged,
    /// Modified.
    Modified,
    /// Deleted.
    Deleted,
    /// Merge conflict.
    Conflicted,
}

/// One path reported by `git status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEntry {
    /// Repository-relative path (`/` separators).
    pub path: PathBuf,
    /// Source path of a rename/copy.
    pub orig_path: Option<PathBuf>,
    /// Staged state (HEAD vs index).
    pub index: FileState,
    /// Unstaged state (index vs worktree).
    pub worktree: FileState,
    /// Set for unmerged paths.
    pub conflict: Option<ConflictKind>,
    /// The path is a submodule.
    pub submodule: bool,
}

impl StatusEntry {
    /// The badge for this entry.
    pub fn kind(&self) -> ChangeKind {
        if self.conflict.is_some() {
            return ChangeKind::Conflicted;
        }
        let pick = |state: FileState| match state {
            FileState::Unmodified => None,
            FileState::Modified => Some(ChangeKind::Modified),
            FileState::Added => Some(ChangeKind::Added),
            FileState::Deleted => Some(ChangeKind::Deleted),
            FileState::Renamed | FileState::Copied => Some(ChangeKind::Renamed),
            FileState::TypeChanged => Some(ChangeKind::TypeChanged),
            FileState::Untracked => Some(ChangeKind::Untracked),
            FileState::Ignored => Some(ChangeKind::Ignored),
            FileState::Conflicted => Some(ChangeKind::Conflicted),
        };
        // The worktree side wins (it is what the user sees on disk), except that an added
        // file that was then modified is still "added".
        match (pick(self.index), pick(self.worktree)) {
            (Some(ChangeKind::Added), Some(ChangeKind::Modified)) => ChangeKind::Added,
            (_, Some(worktree)) => worktree,
            (Some(index), None) => index,
            (None, None) => ChangeKind::Modified,
        }
    }

    /// True when the entry has staged changes.
    pub fn is_staged(&self) -> bool {
        self.conflict.is_none()
            && !matches!(
                self.index,
                FileState::Unmodified | FileState::Untracked | FileState::Ignored
            )
    }

    /// True when the entry has unstaged changes (including untracked files).
    pub fn has_unstaged(&self) -> bool {
        self.conflict.is_some()
            || !matches!(self.worktree, FileState::Unmodified | FileState::Ignored)
    }
}

/// Branch information from the `# branch.*` headers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchInfo {
    /// Commit id of HEAD (`None` before the first commit).
    pub oid: Option<String>,
    /// Branch name (`None` when detached).
    pub head: Option<String>,
    /// Upstream branch, e.g. `origin/main`.
    pub upstream: Option<String>,
    /// Commits on HEAD not on upstream.
    pub ahead: u32,
    /// Commits on upstream not on HEAD.
    pub behind: u32,
}

/// Result of one `git status` call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusReport {
    /// Branch headers.
    pub branch: BranchInfo,
    /// Changed, untracked (and optionally ignored) paths in git's order.
    pub entries: Vec<StatusEntry>,
}

fn bytes_to_path(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// The `n`-th space-separated field and everything after the following `skip` spaces, i.e.
/// the remainder of `record` after `n` fields (paths may contain spaces).
fn rest_after_fields(record: &[u8], n: usize) -> Option<&[u8]> {
    let mut start = 0;
    for _ in 0..n {
        let space = record[start..].iter().position(|&b| b == b' ')?;
        start += space + 1;
    }
    Some(&record[start..])
}

fn field(record: &[u8], n: usize) -> Option<&[u8]> {
    record.split(|&b| b == b' ').nth(n)
}

fn xy(record: &[u8]) -> Result<(u8, u8), GitError> {
    match field(record, 1) {
        Some(&[x, y]) => Ok((x, y)),
        _ => Err(parse_error(record)),
    }
}

fn parse_error(record: &[u8]) -> GitError {
    GitError::Parse(format!(
        "unexpected status record: {:?}",
        String::from_utf8_lossy(record)
    ))
}

fn is_submodule(record: &[u8]) -> bool {
    field(record, 2).is_some_and(|sub| sub.first() == Some(&b'S'))
}

/// Parses the output of `git status --porcelain=v2 --branch -z`.
pub fn parse_porcelain_v2(output: &[u8]) -> Result<StatusReport, GitError> {
    let mut report = StatusReport::default();
    let mut records = output.split(|&b| b == 0);
    while let Some(record) = records.next() {
        let Some(&kind) = record.first() else {
            continue;
        };
        match kind {
            b'#' => parse_header(record, &mut report.branch),
            b'1' => {
                let (x, y) = xy(record)?;
                let path = rest_after_fields(record, 8).ok_or_else(|| parse_error(record))?;
                report.entries.push(StatusEntry {
                    path: bytes_to_path(path),
                    orig_path: None,
                    index: FileState::from_code(x),
                    worktree: FileState::from_code(y),
                    conflict: None,
                    submodule: is_submodule(record),
                });
            }
            b'2' => {
                let (x, y) = xy(record)?;
                let path = rest_after_fields(record, 9).ok_or_else(|| parse_error(record))?;
                let orig = records.next().ok_or_else(|| parse_error(record))?;
                report.entries.push(StatusEntry {
                    path: bytes_to_path(path),
                    orig_path: Some(bytes_to_path(orig)),
                    index: FileState::from_code(x),
                    worktree: FileState::from_code(y),
                    conflict: None,
                    submodule: is_submodule(record),
                });
            }
            b'u' => {
                let (x, y) = xy(record)?;
                let path = rest_after_fields(record, 10).ok_or_else(|| parse_error(record))?;
                report.entries.push(StatusEntry {
                    path: bytes_to_path(path),
                    orig_path: None,
                    index: FileState::Conflicted,
                    worktree: FileState::Conflicted,
                    conflict: Some(ConflictKind::from_xy(x, y)),
                    submodule: is_submodule(record),
                });
            }
            b'?' | b'!' => {
                let path = record.get(2..).ok_or_else(|| parse_error(record))?;
                // Collapsed directories are reported with a trailing slash.
                let path = path.strip_suffix(b"/").unwrap_or(path);
                report.entries.push(StatusEntry {
                    path: bytes_to_path(path),
                    orig_path: None,
                    index: FileState::Unmodified,
                    worktree: if kind == b'?' {
                        FileState::Untracked
                    } else {
                        FileState::Ignored
                    },
                    conflict: None,
                    submodule: false,
                });
            }
            _ => return Err(parse_error(record)),
        }
    }
    Ok(report)
}

fn parse_header(record: &[u8], branch: &mut BranchInfo) {
    let line = String::from_utf8_lossy(record);
    let Some(rest) = line.strip_prefix("# ") else {
        return;
    };
    let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
    match key {
        "branch.oid" if value != "(initial)" => branch.oid = Some(value.to_owned()),
        "branch.head" if value != "(detached)" => branch.head = Some(value.to_owned()),
        "branch.upstream" => branch.upstream = Some(value.to_owned()),
        "branch.ab" => {
            for part in value.split(' ') {
                if let Some(n) = part.strip_prefix('+') {
                    branch.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    branch.behind = n.parse().unwrap_or(0);
                }
            }
        }
        _ => {}
    }
}

/// Status entries keyed by repository-relative path, with directory roll-up for the tree.
///
/// Paths are relative to the repository work tree ([`super::Repository::work_dir`]); when the
/// project root is a subdirectory of the repository, convert tree paths with
/// [`super::Repository::relative_path`]. Directory badges are precomputed, so
/// [`kind_for`](Self::kind_for) is cheap enough to call for every visible tree row.
#[derive(Clone, Debug, Default)]
pub struct StatusMap {
    entries: BTreeMap<PathBuf, StatusEntry>,
    /// Most severe non-ignored badge below each directory (the empty path is the root).
    dirs: HashMap<PathBuf, ChangeKind>,
}

impl StatusMap {
    /// Builds the map from a status report.
    pub fn new(report: &StatusReport) -> Self {
        Self::from_entries(report.entries.iter().cloned())
    }

    /// Builds the map from entries.
    pub fn from_entries(entries: impl IntoIterator<Item = StatusEntry>) -> Self {
        let entries: BTreeMap<PathBuf, StatusEntry> = entries
            .into_iter()
            .map(|entry| (entry.path.clone(), entry))
            .collect();
        let mut dirs: HashMap<PathBuf, ChangeKind> = HashMap::new();
        for (path, entry) in &entries {
            let kind = entry.kind();
            if kind == ChangeKind::Ignored {
                continue;
            }
            for dir in path.ancestors().skip(1) {
                match dirs.get_mut(dir) {
                    // Ancestors further up already hold at least this severity.
                    Some(slot) if *slot >= kind => break,
                    Some(slot) => *slot = kind,
                    None => {
                        dirs.insert(dir.to_path_buf(), kind);
                    }
                }
            }
        }
        Self { entries, dirs }
    }

    /// Badge for a file, or for a directory: the most severe badge among its descendants
    /// (ignored descendants do not mark a directory, but an ignored directory is ignored).
    /// The empty path is the repository root.
    pub fn kind_for(&self, path: &Path) -> Option<ChangeKind> {
        if let Some(entry) = self.entries.get(path) {
            return Some(entry.kind());
        }
        if let Some(kind) = self.dirs.get(path) {
            return Some(*kind);
        }
        self.is_ignored(path).then_some(ChangeKind::Ignored)
    }

    /// True when `path` or one of its ancestors is reported as ignored.
    pub fn is_ignored(&self, path: &Path) -> bool {
        path.ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .any(|p| {
                self.entries
                    .get(p)
                    .is_some_and(|e| e.worktree == FileState::Ignored)
            })
    }

    /// All entries in path order.
    pub fn iter(&self) -> impl Iterator<Item = &StatusEntry> {
        self.entries.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::changed;

    const SAMPLE: &[u8] = b"# branch.oid a0be5a00900b95d5826b5dfef99afbaed2a1a6b8\0\
# branch.head main\0\
# branch.upstream origin/main\0\
# branch.ab +2 -1\0\
1 M. N... 100644 100644 100644 c0d0fb45c382919737f8d0c20aaf57cf89b74af8 e3e165e3972f65de192c21ffa64f4146fdc042aa b.txt\0\
1 .M N... 100644 100644 100644 c0d0fb45c382919737f8d0c20aaf57cf89b74af8 c0d0fb45c382919737f8d0c20aaf57cf89b74af8 dir/with space.rs\0\
1 AM N... 000000 100644 100644 0000000000000000000000000000000000000000 78981922613b2afb6025042ff6bd878ac1994e85 new.rs\0\
2 R. N... 100644 100644 100644 78981922613b2afb6025042ff6bd878ac1994e85 78981922613b2afb6025042ff6bd878ac1994e85 R100 renamed.txt\0a.txt\0\
u UU N... 100644 100644 100644 100644 587be6b4c3f93f93c489c0111bba5596147a26cb 2e00f34449d43c8e4def0c801b8ff7055fa0a0f6 b6dc5f08e755f0634bf4daeab437d8974b27cc51 sp ace.txt\0\
1 .M S.M. 160000 160000 160000 1111111111111111111111111111111111111111 1111111111111111111111111111111111111111 vendor/sub\0\
1 .D N... 100644 100644 000000 c0d0fb45c382919737f8d0c20aaf57cf89b74af8 c0d0fb45c382919737f8d0c20aaf57cf89b74af8 dir/gone.rs\0\
? .gitignore\0\
? d/q.txt\0\
! target/\0\
! x.log\0";

    #[test]
    fn status_output_parses() {
        let report = parse_porcelain_v2(SAMPLE).expect("parse");
        let branch = BranchInfo {
            oid: Some("a0be5a00900b95d5826b5dfef99afbaed2a1a6b8".into()),
            head: Some("main".into()),
            upstream: Some("origin/main".into()),
            ahead: 2,
            behind: 1,
        };
        assert_eq!(report.branch, branch);
        let badges = report.entries.iter().map(StatusEntry::kind);
        let sides = report.entries.iter().map(|e| match e.is_staged() {
            true if e.has_unstaged() => "both",
            true => "staged",
            false if e.has_unstaged() => "unstaged",
            false => "neither",
        });
        let shown = changed(&report);
        let shown: Vec<_> = shown
            .iter()
            .map(String::as_str)
            .zip(badges)
            .zip(sides)
            .collect();
        assert_eq!(
            shown,
            [
                (("M. b.txt", ChangeKind::Modified), "staged"),
                ((".M dir/with space.rs", ChangeKind::Modified), "unstaged"),
                (("AM new.rs", ChangeKind::Added), "both"),
                (("R. renamed.txt < a.txt", ChangeKind::Renamed), "staged"),
                (("UU sp ace.txt", ChangeKind::Conflicted), "unstaged"),
                ((".M vendor/sub", ChangeKind::Modified), "unstaged"),
                ((".D dir/gone.rs", ChangeKind::Deleted), "unstaged"),
                ((".? .gitignore", ChangeKind::Untracked), "unstaged"),
                ((".? d/q.txt", ChangeKind::Untracked), "unstaged"),
                ((".! target", ChangeKind::Ignored), "neither"),
                ((".! x.log", ChangeKind::Ignored), "neither"),
            ]
        );
        let submodules = report.entries.iter().filter(|e| e.submodule);
        let submodules: Vec<_> = submodules.map(|e| e.path.as_path()).collect();
        assert_eq!(submodules, [Path::new("vendor/sub")]);
        let conflicts = report.entries.iter().filter_map(|e| e.conflict);
        assert!(conflicts.eq([ConflictKind::BothModified]));

        // Before the first commit, and on no branch.
        let branch = |output: &[u8]| {
            let branch = parse_porcelain_v2(output).expect("parse").branch;
            (branch.oid, branch.head)
        };
        let unborn = branch(b"# branch.oid (initial)\0# branch.head main\0");
        assert_eq!(unborn, (None, Some("main".into())));
        let detached = branch(b"# branch.oid abc\0# branch.head (detached)\0");
        assert_eq!(detached, (Some("abc".into()), None));

        assert_eq!(parse_porcelain_v2(b"").expect("clean").entries, []);
        for cut_off in [
            &b"1 M\0"[..],
            b"2 R. N... 1 2 3 4 5 R100 only-one-path",
            b"zzz\0",
        ] {
            parse_porcelain_v2(cut_off).unwrap_err();
        }
    }

    #[test]
    fn status_map_rolls_up_directories() {
        let map = StatusMap::new(&parse_porcelain_v2(SAMPLE).expect("parse"));
        for (path, badge) in [
            ("dir", Some(ChangeKind::Deleted)),
            ("d", Some(ChangeKind::Untracked)),
            ("vendor", Some(ChangeKind::Modified)),
            ("", Some(ChangeKind::Conflicted)),
            ("new.rs", Some(ChangeKind::Added)),
            // `dir` is not in `di`.
            ("di", None),
            ("nothing", None),
            ("x.log", Some(ChangeKind::Ignored)),
            ("target/debug", Some(ChangeKind::Ignored)),
        ] {
            assert_eq!(map.kind_for(Path::new(path)), badge, "{path:?}");
        }
        let ignored = |path: &str| map.is_ignored(Path::new(path));
        assert!(ignored("target/debug/app") && ignored("x.log"));
        assert!(!ignored("b.txt"));
    }

    #[test]
    fn roll_up_matches_brute_force() {
        // Random entry sets: the precomputed roll-up equals a scan over all descendants.
        use proptest::prelude::*;
        let kinds = [
            FileState::Modified,
            FileState::Added,
            FileState::Deleted,
            FileState::Untracked,
            FileState::Ignored,
            FileState::Renamed,
        ];
        let strategy = prop::collection::vec(
            (
                prop::collection::vec(prop::sample::select(vec!["a", "b", "ab", "c"]), 1..4),
                0..kinds.len(),
                any::<bool>(),
            ),
            0..20,
        );
        let mut runner = proptest::test_runner::TestRunner::default();
        runner
            .run(&strategy, |raw| {
                let entries: Vec<StatusEntry> = raw
                    .iter()
                    .map(|(parts, k, conflict)| StatusEntry {
                        path: parts.iter().collect(),
                        orig_path: None,
                        index: FileState::Unmodified,
                        worktree: kinds[*k],
                        conflict: conflict.then_some(ConflictKind::BothModified),
                        submodule: false,
                    })
                    .collect();
                let map = StatusMap::from_entries(entries);
                for dir in ["", "a", "b", "ab", "c", "a/b", "a/ab", "b/c", "a/b/c"] {
                    let dir = Path::new(dir);
                    if map.iter().any(|e| e.path == dir) {
                        continue;
                    }
                    let brute = map
                        .iter()
                        .filter(|e| dir.as_os_str().is_empty() || e.path.starts_with(dir))
                        .filter(|e| e.path != dir)
                        .map(StatusEntry::kind)
                        .filter(|k| *k != ChangeKind::Ignored)
                        .max();
                    let expected =
                        brute.or_else(|| map.is_ignored(dir).then_some(ChangeKind::Ignored));
                    prop_assert_eq!(map.kind_for(dir), expected, "dir {:?}", dir);
                }
                Ok(())
            })
            .expect("roll-up matches brute force");
    }
}
