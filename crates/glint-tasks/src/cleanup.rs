//! When a done task's worktree goes, and when it must stay.
//!
//! [`verdict`] is the one rule: the app reads what the worktree is like and asks here, for the
//! removal that follows a move to Done and for the command that clears the backlog alike.
//! [`folder_size`] measures what a removal gives back.

use std::io;
use std::path::Path;

use crate::{Error, Result};

/// Which ways to Done remove the worktree (`glint.work.removeWorktree`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemoveWhen {
    /// Any way to Done.
    #[default]
    OnDone,
    /// Only when the task's branch is merged, in Glint or elsewhere.
    OnMerge,
    /// None: the person removes worktrees.
    Never,
}

/// What still runs in a worktree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    /// An agent works there, or waits for an answer.
    Agent,
    /// The worktree's setup or cleanup commands run.
    Setup,
    /// A merge or a pull runs.
    Merge,
}

/// What a done task's worktree is like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// It has Glint's record: only such a worktree is Glint's to remove.
    pub made_by_glint: bool,
    /// The task's own live copy is in it (a legacy `task.md`): it would go with the folder.
    pub task_inside: bool,
    /// A task that is not done works in it too, or has its own file there.
    pub shared: bool,
    /// What runs in it now.
    pub busy: Option<Busy>,
    /// Its files with changes that are not committed, new files included.
    pub uncommitted: usize,
    /// Commits the base does not have while no branch is checked out: nothing would keep them.
    pub loose_commits: u32,
    /// Its cleanup commands ran and one failed.
    pub cleanup_failed: bool,
    /// The task's branch is merged into its base.
    pub merged: bool,
}

/// Why a worktree stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// The person chose it (`glint.work.removeWorktree`): nothing is said.
    Setting,
    /// Glint did not make it.
    OutsideGlint,
    /// The task's own file is in it.
    TaskInside,
    /// Another task that is not done needs it.
    Shared,
    /// This many files are not committed.
    Uncommitted(usize),
    /// This many commits are on no branch.
    LooseCommits(u32),
    /// A cleanup command failed.
    CleanupFailed,
}

/// What to do with a done task's worktree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Remove it: nothing would be lost. Commits that are not merged stay on the branch.
    Remove,
    /// Ask again when what runs in it ends.
    Wait(Busy),
    /// Leave it.
    Keep(Kept),
}

/// What to do with a done task's worktree in `state`. The person's choice comes first, then
/// what Glint may never remove, then what is only a matter of time: files that are not
/// committed while an agent works may be committed by the time it stops.
pub fn verdict(state: &State, when: RemoveWhen) -> Verdict {
    match when {
        RemoveWhen::Never => return Verdict::Keep(Kept::Setting),
        RemoveWhen::OnMerge if !state.merged => return Verdict::Keep(Kept::Setting),
        RemoveWhen::OnDone | RemoveWhen::OnMerge => {}
    }
    if !state.made_by_glint {
        return Verdict::Keep(Kept::OutsideGlint);
    }
    if state.task_inside {
        return Verdict::Keep(Kept::TaskInside);
    }
    if state.shared {
        return Verdict::Keep(Kept::Shared);
    }
    if let Some(busy) = state.busy {
        return Verdict::Wait(busy);
    }
    if state.uncommitted > 0 {
        return Verdict::Keep(Kept::Uncommitted(state.uncommitted));
    }
    if state.loose_commits > 0 {
        return Verdict::Keep(Kept::LooseCommits(state.loose_commits));
    }
    if state.cleanup_failed {
        return Verdict::Keep(Kept::CleanupFailed);
    }
    Verdict::Remove
}

/// How many bytes removing the folder at `path` gives back: the sizes of its files, links not
/// followed (a shared folder is a link, and what it points to stays). A file with several
/// names counts once, and only when all its names are inside: cargo's `target/` links one file
/// twice, and pnpm links files from a store that stays. Windows counts each name.
pub fn folder_size(path: &Path) -> Result<u64> {
    let mut total = 0u64;
    let mut linked = Linked::default();
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            // A build that has just ended may still clear its temporary folders.
            Err(err) if err.kind() == io::ErrorKind::NotFound && folder != path => continue,
            Err(err) => return Err(Error::File(folder, err)),
        };
        for entry in entries {
            let entry = entry.map_err(|err| Error::File(folder.clone(), err))?;
            // `DirEntry::metadata` is the link's own, not what it points to.
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(Error::File(entry.path(), err)),
            };
            if meta.is_dir() {
                folders.push(entry.path());
            } else if meta.is_file() && !linked.add(&meta) {
                total = total.saturating_add(meta.len());
            }
        }
    }
    Ok(total.saturating_add(linked.inside()))
}

/// Files with more than one name, by device and inode: how many of their names were seen, how
/// many there are, and the size.
#[derive(Default)]
struct Linked {
    #[cfg(unix)]
    files: std::collections::HashMap<(u64, u64), (u64, u64, u64)>,
}

impl Linked {
    /// Takes in a file with several names; `false` for one with a single name.
    #[cfg(unix)]
    fn add(&mut self, meta: &std::fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        if meta.nlink() < 2 {
            return false;
        }
        self.files
            .entry((meta.dev(), meta.ino()))
            .or_insert((0, meta.nlink(), meta.len()))
            .0 += 1;
        true
    }

    /// Windows tells a file's link count only through an open handle: each name counts there.
    #[cfg(not(unix))]
    fn add(&mut self, _: &std::fs::Metadata) -> bool {
        false
    }

    /// The size of the files all whose names were seen.
    fn inside(&self) -> u64 {
        #[cfg(unix)]
        return self
            .files
            .values()
            .filter(|(seen, names, _)| seen >= names)
            .map(|(_, _, len)| len)
            .sum();
        #[cfg(not(unix))]
        0
    }
}
