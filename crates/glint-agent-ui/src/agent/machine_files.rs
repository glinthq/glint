//! What is attached to a message for another machine. A picture goes with the message; any other
//! file or folder is only named in it, so it has to be in the project there. One that is not keeps
//! the message in the field, and the line under it says which.

use std::path::{Path, PathBuf};

use glint_agent::Attachment;
use glint_l10n::trn;
use glint_project::git::{GitError, GitOptions, Repository};
use gpui_kit::{App, AppContext as _, Context};

use super::AgentView;
use super::machine_chat::WhereLine;
use super::paired::Origin;

/// Which of `files` are not in the project at `project` as `rev` has it. Blocking.
fn missing(
    project: &Path,
    git: GitOptions,
    rev: &str,
    files: Vec<PathBuf>,
) -> Result<Vec<PathBuf>, GitError> {
    let Some(repo) = Repository::discover_with(project, git)? else {
        return Ok(files);
    };
    let mut missing = Vec::new();
    for file in files {
        let is_there = match repo.relative_path(&file) {
            Ok(inside) => repo.is_at(rev, &inside)?,
            Err(GitError::InvalidPath(_)) => false,
            Err(error) => return Err(error),
        };
        if !is_there {
            missing.push(file);
        }
    }
    Ok(missing)
}

impl AgentView {
    /// Looks which of the attached files the machine of this chat, or the one it is to go to, does
    /// not have.
    pub(super) fn look_for_attached(&mut self, cx: &mut Context<Self>) {
        self.machine._looking = None;
        let is_named = |file: &&Attachment| file.inline_media_type().is_none();
        let named = self.attachments.iter().filter(is_named);
        let files: Vec<PathBuf> = named.map(|file| file.path.clone()).collect();
        self.machine.missing.retain(|file| files.contains(file));
        let rev = match (self.session.there(), &self.machine.origin) {
            (Some(there), _) => match &self.machine.work {
                Some(work) => work.commit.clone(),
                None => there.start.clone(),
            },
            (None, Origin::Ready { branch, .. }) if self.goes_there() => {
                format!("refs/remotes/origin/{branch}")
            }
            _ => String::new(),
        };
        if files.is_empty() || rev.is_empty() {
            self.machine.missing.clear();
            return;
        }
        let (project, git) = (self.project_root(), self.worktree.options.git.clone());
        let read = cx.background_spawn(async move { missing(&project, git, &rev, files) });
        self.machine._looking = Some(cx.spawn(async move |this, cx| {
            let missing = read.await.unwrap_or_else(|error| {
                // The message goes: the agent there says what it does not find.
                log::debug!("agent chat: whether what is attached is there: {error}");
                Vec::new()
            });
            this.update(cx, |this, cx| {
                this.machine.missing = missing;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Whether something attached is not on the chat's machine: the field keeps its message.
    pub(super) fn lacks_attached(&self) -> bool {
        !self.machine.missing.is_empty()
    }

    /// "notes.txt is not on Home PC".
    pub(super) fn lacks_line(&self, cx: &App) -> Option<WhereLine> {
        let missing = &self.machine.missing;
        let machine = self.machine_name().or_else(|| self.wanted_name())?;
        let name = |file: &PathBuf| match file.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => file.display().to_string(),
        };
        let files: Vec<String> = missing.iter().map(name).collect();
        (!files.is_empty()).then(|| WhereLine {
            text: trn!(
                glint_ui::locale(cx),
                files.len(),
                "{files} is not on {machine}",
                "{files} are not on {machine}",
                files = files.join(", "),
                machine = machine
            ),
            refused: true,
            goes_here: false,
        })
    }
}
