//! What the installed extensions give a folder: the tools and formatters its files use.

use std::collections::BTreeMap;
use std::path::Path;

use glint_lint::ToolProgram;
use gpui_kit::{App, Context};

use crate::project_host::{HostEvent, ProjectHost};
use glint_extensions_ui::dev_tools::{self, InstalledFormatter, TurnedOff};

/// What the installed extensions give a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Given {
    tools: BTreeMap<String, ToolProgram>,
    formatters: Vec<InstalledFormatter>,
    off: TurnedOff,
}

/// What the installed extensions give a folder is the folder's host's: every window that
/// shows the folder reads one answer, and drawing reads no files.
impl ProjectHost {
    /// What the installed extensions give the folder now.
    pub fn given_now(root: Option<&Path>, cx: &App) -> Given {
        Given {
            tools: dev_tools::tool_programs(root, cx),
            formatters: dev_tools::formatters(root, cx),
            off: dev_tools::turned_off(root, cx),
        }
    }

    /// Where `glint_lint` looks for programs besides the project, with the
    /// tools the extensions give.
    pub fn tool_places(&self, cx: &App) -> glint_lint::Places {
        dev_tools::places(self.given.tools.clone(), cx)
    }

    /// The formatters the extensions give.
    pub fn tool_formatters(&self) -> Vec<InstalledFormatter> {
        self.given.formatters.clone()
    }

    /// What the extensions turned off here would give.
    pub fn turned_off(&self) -> &TurnedOff {
        &self.given.off
    }

    /// Whether the extension of the tool `id` gives its program here.
    pub fn gives_tool(&self, id: &str) -> bool {
        self.given.tools.contains_key(id)
    }

    /// What the extensions give may have changed: the formatters and linters
    /// of the open files are looked up again when it did (`true`). Also asked
    /// before a format and a new linter look-up: a project the settings do not
    /// follow may have turned an extension off in its file, which nothing
    /// announces.
    pub fn follow_given(&mut self, cx: &mut Context<Self>) -> bool {
        let given = Self::given_now(self.root(), cx);
        if given == self.given {
            return false;
        }
        self.given = given;
        self.lint_tools_changed(cx);
        cx.emit(HostEvent::ToolsChanged);
        cx.notify();
        true
    }
}
