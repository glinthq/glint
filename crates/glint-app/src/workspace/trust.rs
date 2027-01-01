//! Folder trust (VS Code's workspace trust, as one inline question per folder).
//!
//! A folder opens untrusted unless the user trusted it (or a folder above it) before:
//! its repository then runs git with every repository-controlled program disabled
//! (hooks, clean/smudge filters, external diff, ssh, credential and signing programs),
//! so opening a downloaded or cloned folder never executes its code. Its linters do
//! not run either (`lint.rs`): an ESLint configuration is the project's code. Nor does an
//! agent chat's Claude Code load the folder's own settings (`.claude/settings.json` hooks,
//! `.mcp.json` servers): see `project::use_agent_trust`; and an ACP agent's chat (Gemini CLI,
//! Cursor, any added agent) does not start at all, since nothing keeps those out of it: its
//! card offers Trust Folder (glint-agent-ui `agent/trust.rs`). A
//! notification offers "Trust Folder"; trusting re-opens the repository in place,
//! without touching tabs, and starts the linters. Machine-wide settings (shell,
//! terminal environment) are never taken from a folder's `.glint/settings.json`,
//! trusted or not (glint-settings drops them).

use std::path::Path;

use gpui_kit::{Context, Entity};

use super::Workspace;
use super::windows::canonical;
use glint_base::notifications::Notification;
use glint_base::persistence;
use glint_project_host::project_host::ProjectHost;
pub(crate) use glint_project_host::project_host::TRUST_COMMAND;
use glint_work::host::work_asks::WorkTasks as _;

impl Workspace {
    /// Offers to trust the open folder when its repository runs in restricted mode
    /// (the real app only: tests and screenshots keep their toasts quiet).
    pub(super) fn offer_trust(&mut self, cx: &mut Context<Self>) {
        if !self.options.persist {
            return;
        }
        let Some(project) = &self.project else { return };
        let project = project.read(cx);
        // A folder without a repository has no hooks, but may have linters.
        if persistence::is_trusted(project.root()) {
            return;
        }
        let name = project.name();
        let host = self.folder.host.clone();
        self.notify_about(
            Notification::info(format!("Do you trust the authors of {name}?"))
                .message(
                    "Restricted mode: until you trust it, Glint runs none of this folder's \
                     git hooks, filters or linters, Claude Code chats leave out its own \
                     settings, MCP servers and commands, and agents other than Claude Code \
                     and Codex do not start.",
                )
                .action("Trust Folder", TRUST_COMMAND),
            &host,
            cx,
        );
    }

    /// Shows `notification`, which `host`'s folder said: its Trust Folder button trusts that
    /// folder, whichever folder is in front when it is clicked.
    pub(crate) fn notify_about(
        &mut self,
        mut notification: Notification,
        host: &Entity<ProjectHost>,
        cx: &mut Context<Self>,
    ) {
        if let Some(root) = host.read(cx).root() {
            for button in [&mut notification.action, &mut notification.secondary]
                .into_iter()
                .flatten()
            {
                if button.command.as_ref() == TRUST_COMMAND && button.argument.is_none() {
                    button.argument = Some(root.to_string_lossy().into_owned().into());
                }
            }
        }
        self.notify(notification, cx);
    }

    /// Trusts the folder in front (remembered) and re-opens its repository with hooks and
    /// filters enabled.
    pub fn trust_workspace(&mut self, cx: &mut Context<Self>) {
        self.trust_folder(None, cx);
    }

    /// Trusts `folder`, or the folder in front without one.
    pub(crate) fn trust_folder(&mut self, folder: Option<&Path>, cx: &mut Context<Self>) {
        let own = self.folder.host.clone();
        let host = match folder {
            Some(folder) => {
                let asked = canonical(folder);
                let mut hosts = std::iter::once(own).chain(self.guest_hosts());
                let host = hosts.find(|host| {
                    let root = host.read(cx).root().map(canonical);
                    root.as_ref() == Some(&asked)
                });
                // The last tab of another folder may have closed since its notification. The
                // window's own, which nobody asked about, is not trusted in its place.
                let Some(host) = host else {
                    let name = folder
                        .file_name()
                        .map_or_else(|| folder.to_string_lossy(), |name| name.to_string_lossy());
                    self.notify(Notification::success(format!("Trusted {name}")), cx);
                    let folder = folder.to_path_buf();
                    cx.defer(move |cx| super::windows::trust_folder(&folder, cx));
                    return;
                };
                host
            }
            None => own,
        };
        let Some(project) = host.read(cx).project().cloned() else {
            return;
        };
        let root = project.read(cx).root().to_path_buf();
        if let Err(error) = persistence::trust_folder(&root) {
            log::warn!("trusted.json: {error}");
        }
        project.update(cx, |p, cx| p.reload_repository(true, cx));
        let name = project.read(cx).name();
        self.notify(Notification::success(format!("Trusted {name}")), cx);
        // Its linters and language servers may run now.
        host.update(cx, |host, cx| host.trusted_now(cx));
        self.refresh_panel_access(cx);
        self.offer_views_of_open_files(cx);
        // Its tasks may work in rounds now.
        self.read_work(cx);
        // Its chats' agents load the folder's own configuration (Claude Code's hooks, MCP
        // servers, skills) from their next message on: a running CLI is replaced then.
        for chat in self.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = chat.read(cx).tool().clone();
            view.update(cx, |view, cx| view.folder_trust_changed(cx));
        }
    }

    /// The project's repository handle changed (`git init`, trust): gutters follow it.
    pub(super) fn repository_replaced(&mut self, cx: &mut Context<Self>) {
        // Trust changes the shared repository even in a window that did
        // not run Trust Folder itself.
        self.refresh_panel_access(cx);
        let repo = self
            .project
            .as_ref()
            .and_then(|p| p.read(cx).project().repository().cloned());
        for gutter in self.folder.documents.gutters() {
            let repo = repo.clone();
            gutter.update(cx, |g, cx| g.set_repository(repo, cx));
        }
        self.refresh_diffs(None, cx);
        // A trusted folder's merges run hooks.
        self.worktree_options_changed(cx);
        cx.notify();
    }
}
