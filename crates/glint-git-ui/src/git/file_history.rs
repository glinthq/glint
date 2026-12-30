//! History filtered to one file: the Git tool's History shows the commits that changed the file,
//! through its renames, newest first. The header reads "History of element.rs" (the full path on
//! hover) with ✕ back to the whole repository; the rows are History's without the graph (one file
//! has one line of commits), a faint "renamed from old.rs" on the commit that renamed it, and with
//! `git.timeline.showUncommitted` an "Uncommitted changes" row first. A click opens what the commit
//! did to the file; the row's menu opens the file at the commit, the commit, and copies its hash.

use std::path::PathBuf;
use std::time::SystemTime;

use glint_l10n::tr;
use glint_project::git::{FILE_HISTORY_PAGE, FileCommit, FileHistoryError};
use gpui_kit::{AppContext as _, ClipboardItem, Context, Task};

use super::{GitEvent, GitTool, Row, Section};
use glint_tools::common::format_since_unix;

/// Which date a file's history shows (`git.timeline.date`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimelineDate {
    /// The committer's (VS Code's default).
    #[default]
    Committed,
    /// The author's.
    Authored,
}

/// How a file's history draws its rows: VS Code's `git.timeline.*` settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineOptions {
    /// `git.timeline.showAuthor`.
    pub show_author: bool,
    /// `git.timeline.date`.
    pub date: TimelineDate,
    /// `git.timeline.showUncommitted`.
    pub show_uncommitted: bool,
}

impl Default for TimelineOptions {
    fn default() -> Self {
        Self {
            show_author: true,
            date: TimelineDate::Committed,
            show_uncommitted: false,
        }
    }
}

/// The file History is filtered to, and what was read of its history.
pub(super) struct FileFilter {
    /// The file, absolute.
    pub(super) path: PathBuf,
    /// Its path in the repository, with `/`.
    pub(super) rel: String,
    pub(super) commits: Vec<FileCommit>,
    /// The first commit of the file is among them.
    pub(super) complete: bool,
    /// Commits asked for (grows by a page as the list reaches its end).
    pub(super) limit: usize,
    /// A read is under way.
    pub(super) loading: bool,
    /// The first line of git's error, shown with Retry.
    pub(super) error: Option<String>,
    pub(super) task: Option<Task<()>>,
}

/// One row of a file's history as it reads (tests and the row itself).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileHistoryRow {
    /// The file differs from HEAD (`git.timeline.showUncommitted`).
    Uncommitted,
    /// A commit.
    Commit {
        /// Its id.
        oid: String,
        /// The first line of its message.
        summary: String,
        /// Who wrote it (`None` with `git.timeline.showAuthor` off).
        author: Option<String>,
        /// Its age, by the date `git.timeline.date` names ("3 days").
        age: String,
        /// The commit's time the age is of, seconds since 1970.
        time: i64,
        /// "renamed from old.rs" on the commit that renamed the file.
        renamed_from: Option<String>,
    },
    /// More commits are being read.
    Loading,
    /// git failed: the first line of what it said.
    Error(String),
    /// git tracks the file but no commit has it yet.
    Empty,
}

/// "old.rs" when the file stayed in its folder, else its whole old path.
fn renamed_label(from: &str, to: &str) -> String {
    let (from_dir, from_name) = from.rsplit_once('/').unwrap_or(("", from));
    let to_dir = to.rsplit_once('/').map_or("", |(dir, _)| dir);
    if from_dir == to_dir {
        from_name.to_owned()
    } else {
        from.to_owned()
    }
}

impl GitTool {
    /// Shows History filtered to `path` (absolute): the Git tool's History opens on the
    /// file's commits, and ✕ goes back to the whole repository.
    pub fn show_file_history(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let rel = repo
            .relative_path(&path)
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path.display().to_string());
        self.hide_card(cx);
        self.menu_commit = None;
        self.file = Some(FileFilter {
            path,
            rel,
            commits: Vec::new(),
            complete: false,
            limit: FILE_HISTORY_PAGE,
            loading: false,
            error: None,
            task: None,
        });
        self.collapsed.remove(&Section::History);
        self.selected = None;
        self.rebuild_rows();
        self.read_file_history(cx);
        self.reveal_history_header();
        cx.notify();
    }

    /// Back to the whole repository's History (the header's ✕).
    pub fn close_file_history(&mut self, cx: &mut Context<Self>) {
        if self.file.take().is_some() {
            self.menu_commit = None;
            self.selected = None;
            self.rebuild_rows();
            self.reveal_history_header();
            cx.notify();
        }
    }

    /// Reads the file's history again after an error (the error row's Retry).
    pub fn retry_file_history(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = self.file.as_mut() {
            file.error = None;
        }
        self.read_file_history(cx);
    }

    /// How the rows of a file's history read (`git.timeline.*`).
    pub fn set_timeline(&mut self, options: TimelineOptions, cx: &mut Context<Self>) {
        if self.timeline != options {
            self.timeline = options;
            self.rebuild_rows();
            cx.notify();
        }
    }

    /// The rows of the file's history, as they read (tests; empty without a filter).
    pub fn file_history_rows(&self) -> Vec<FileHistoryRow> {
        self.rows
            .iter()
            .filter_map(|row| self.file_row(*row))
            .collect()
    }

    /// The next page of the file's history (the list reached its end).
    pub fn load_more_file_history(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if file.loading || file.complete || file.error.is_some() {
            return;
        }
        file.limit = file.commits.len().max(file.limit) + FILE_HISTORY_PAGE;
        self.read_file_history(cx);
    }

    pub(super) fn read_file_history(&mut self, cx: &mut Context<Self>) {
        let (Some(repo), Some(file)) = (self.repo.clone(), self.file.as_mut()) else {
            return;
        };
        let path = file.path.clone();
        let limit = file.limit;
        file.loading = true;
        let generation = self.generation;
        let read = cx.background_spawn(async move { repo.file_history(&path, limit) });
        let reading = file.path.clone();
        file.task = Some(cx.spawn(async move |this, cx| {
            let history = read.await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let Some(file) = this.file.as_mut().filter(|file| file.path == reading) else {
                    return;
                };
                file.loading = false;
                file.task = None;
                match history {
                    Ok(history) => {
                        file.commits = history.commits;
                        file.complete = history.complete;
                        file.error = None;
                    }
                    Err(err @ FileHistoryError::NotInGit) => {
                        file.error = Some(tr!(glint_ui::locale(cx), "Not in git").to_string());
                        log::debug!("file history: {err}");
                    }
                    Err(err) => file.error = Some(err.first_line()),
                }
                let selected = this.selected.and_then(|ix| this.row_key(ix));
                this.rebuild_rows();
                this.selected = selected.and_then(|key| this.find_row(&key));
                cx.notify();
            })
            .ok();
        }));
        self.rebuild_rows();
        cx.notify();
    }

    /// The History header in view.
    fn reveal_history_header(&mut self) {
        if let Some(ix) = self
            .rows
            .iter()
            .position(|row| *row == Row::Header(Section::History))
        {
            self.scroll
                .scroll_to_item(ix, gpui_kit::ScrollStrategy::Top);
        }
    }

    /// The rows History has while it is filtered to a file.
    pub(super) fn file_rows(&self) -> Vec<Row> {
        let Some(file) = &self.file else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        if self.timeline.show_uncommitted && self.file_differs_from_head() {
            rows.push(Row::FileUncommitted);
        }
        rows.extend((0..file.commits.len()).map(Row::FileCommit));
        if file.error.is_some() {
            rows.push(Row::FileError);
        } else if file.loading {
            rows.push(Row::FileLoading);
        } else if file.commits.is_empty() && file.complete {
            rows.push(Row::FileEmpty);
        }
        rows
    }

    /// Whether the file has changes that are not committed (staged or not).
    pub(super) fn file_differs_from_head(&self) -> bool {
        let (Some(file), Some(snapshot)) = (&self.file, &self.snapshot) else {
            return false;
        };
        snapshot.status.entries.iter().any(|entry| {
            entry.path.to_string_lossy().replace('\\', "/") == file.rel
                && (entry.is_staged() || entry.has_unstaged())
        })
    }

    /// How row `row` reads, for a row of a file's history.
    pub(super) fn file_row(&self, row: Row) -> Option<FileHistoryRow> {
        let file = self.file.as_ref()?;
        Some(match row {
            Row::FileUncommitted => FileHistoryRow::Uncommitted,
            Row::FileCommit(i) => {
                let commit = file.commits.get(i)?;
                let time = match self.timeline.date {
                    TimelineDate::Committed => commit.committer_time,
                    TimelineDate::Authored => commit.commit.time,
                };
                FileHistoryRow::Commit {
                    oid: commit.commit.oid.clone(),
                    summary: commit.commit.summary.clone(),
                    author: self
                        .timeline
                        .show_author
                        .then(|| commit.commit.author_name.clone()),
                    age: format_since_unix(SystemTime::now(), time),
                    time,
                    renamed_from: commit
                        .renamed_from
                        .as_deref()
                        .map(|from| renamed_label(from, &commit.path)),
                }
            }
            Row::FileLoading => FileHistoryRow::Loading,
            Row::FileError => FileHistoryRow::Error(file.error.clone()?),
            Row::FileEmpty => FileHistoryRow::Empty,
            _ => return None,
        })
    }

    /// The `i`th commit of the file's history.
    fn file_commit(&self, i: usize) -> Option<&FileCommit> {
        self.file.as_ref()?.commits.get(i)
    }

    /// Opens what the `i`th commit did to the file (a click: the preview tab).
    pub fn open_file_commit_diff(&mut self, i: usize, preview: bool, cx: &mut Context<Self>) {
        let Some(commit) = self.file_commit(i) else {
            return;
        };
        cx.emit(GitEvent::OpenCommitFileDiff {
            oid: commit.commit.oid.clone(),
            short_oid: commit.commit.short_oid.clone(),
            path: commit.path.clone(),
            previous_path: commit
                .renamed_from
                .clone()
                .unwrap_or_else(|| commit.path.clone()),
            preview,
        });
    }

    /// Opens the file as the `i`th commit left it, read-only.
    pub fn open_file_at_commit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(commit) = self.file_commit(i) else {
            return;
        };
        cx.emit(GitEvent::OpenFileAtCommit {
            oid: commit.commit.oid.clone(),
            short_oid: commit.commit.short_oid.clone(),
            path: commit.path.clone(),
        });
    }

    /// Opens the `i`th commit's details.
    pub fn open_file_commit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(commit) = self.file_commit(i) else {
            return;
        };
        cx.emit(GitEvent::ShowCommit {
            oid: commit.commit.oid.clone(),
            preview: false,
        });
    }

    /// Copies the `i`th commit's full id.
    pub fn copy_file_commit_hash(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(commit) = self.file_commit(i) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(commit.commit.oid.clone()));
    }

    /// The uncommitted row: the file's changes against what is committed.
    pub(super) fn open_file_uncommitted(&mut self, preview: bool, cx: &mut Context<Self>) {
        let Some(file) = &self.file else {
            return;
        };
        // Unstaged changes show against the index; only staged ones, HEAD against it.
        let unstaged = self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.status.entries.iter().any(|entry| {
                entry.path.to_string_lossy().replace('\\', "/") == file.rel && entry.has_unstaged()
            })
        });
        cx.emit(GitEvent::OpenDiff {
            path: file.path.clone(),
            staged: !unstaged,
            preview,
        });
    }

    /// The commit index of the file-history row `ix`, for its menu.
    pub(super) fn file_commit_at(&self, ix: usize) -> Option<usize> {
        match self.rows.get(ix)? {
            Row::FileCommit(i) => Some(*i),
            _ => None,
        }
    }

    /// The file's name, for the header.
    pub(super) fn file_name(&self) -> Option<String> {
        let file = self.file.as_ref()?;
        Some(
            file.path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.rel.clone()),
        )
    }

    /// The file's path in the repository, for the header's tooltip.
    pub(super) fn file_rel(&self) -> Option<&str> {
        self.file.as_ref().map(|file| file.rel.as_str())
    }

    /// Selects the row of the `i`th commit of the file's history, as a right click does
    /// (its menu acts on it).
    pub fn select_file_commit(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(ix) = self.rows.iter().position(|row| *row == Row::FileCommit(i)) {
            self.menu_commit = Some(i);
            self.select_row(Some(ix), cx);
        }
    }

    /// The commit the row menu acts on: the file-history row last right-clicked (tests).
    pub fn menu_commit(&self) -> Option<usize> {
        self.menu_commit
    }
}

#[cfg(test)]
mod tests {
    use super::renamed_label;

    #[test]
    fn a_rename_reads_by_name_in_the_same_folder() {
        assert_eq!(renamed_label("src/old.rs", "src/element.rs"), "old.rs");
        assert_eq!(renamed_label("old.rs", "element.rs"), "old.rs");
        assert_eq!(renamed_label("lib/old.rs", "src/element.rs"), "lib/old.rs");
    }
}
