//! The window's side of crash reports (`crate::crash_notice`): the folder's command and a
//! notice's Report on GitHub.

use std::path::Path;

use glint_l10n::tr;
use gpui_kit::Context;

use super::Workspace;
use crate::crash_notice::{issue_url, this_folder};
use glint_base::notifications::Notification;

/// The command's listener on the workspace's root.
pub(crate) fn listeners(
    root: gpui_kit::Stateful<gpui_kit::Div>,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    use gpui_kit::InteractiveElement as _;
    root.on_action(cx.listener(
        |this, _: &glint_base::actions::OpenCrashReportsFolder, _, cx| {
            this.open_crash_reports_folder(cx)
        },
    ))
}

impl Workspace {
    /// **Help: Open Crash Reports Folder**: the folder in the system's file manager, made
    /// first when no report has been written yet.
    // Making one folder, once, on a command.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub fn open_crash_reports_folder(&mut self, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let cannot = tr!(locale, "Cannot open the crash reports folder").to_string();
        let Some(dir) = this_folder() else {
            self.notify(
                Notification::error(cannot)
                    .message(tr!(locale, "Glint runs without a data folder.").to_string()),
                cx,
            );
            return;
        };
        if let Err(error) = std::fs::create_dir_all(&dir) {
            self.notify(Notification::error(cannot).message(error.to_string()), cx);
            return;
        }
        cx.open_with_system(&dir);
    }

    /// A crash notice's Report on GitHub: the browser on a new issue about `report`.
    // One small text file, read on a click.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub(crate) fn report_crash_on_github(&mut self, report: &Path, cx: &mut Context<Self>) {
        match std::fs::read_to_string(report) {
            Ok(text) => cx.open_url(&issue_url(&text, report)),
            Err(error) => {
                let locale = glint_ui::locale(cx);
                self.notify(
                    Notification::error(tr!(locale, "Cannot read the crash report").to_string())
                        .message(format!("{}: {error}", report.display())),
                    cx,
                );
            }
        }
    }
}
