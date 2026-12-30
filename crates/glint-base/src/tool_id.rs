//! What a tool is called ([`ToolId`]) and which panel it lives in ([`Dock`]): plain values that
//! tabs, layouts, commands and the registry of [`crate::tools`] share.

use glint_settings::settings::Tool as SettingsTool;
use glint_ui::IconName;

/// Stable tool ids (`"files"`, `"git"`, …), used in layout files and commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ToolId {
    /// File tree.
    Files,
    /// Git changes.
    Git,
    /// Project text search results.
    Search,
    /// Outline of the active file.
    Structure,
    /// Diagnostics.
    Problems,
    /// Integrated terminal.
    Terminal,
    /// Run configurations and output.
    Run,
    /// The agent chat (Claude Code).
    Agent,
    /// A branch compared with the one it left.
    Changes,
    /// GitHub Actions: the workflow runs of the project's repository.
    Actions,
    /// Extensions: installed ones, Glint's store and Open VSX.
    Extensions,
    /// The project's tasks with their documents and chats.
    Work,
    /// The task of the tab in front.
    Task,
    /// Every project's chats, open and past.
    Chats,
}

impl ToolId {
    /// Every tool, in catalogue order.
    pub const ALL: [ToolId; 14] = [
        ToolId::Files,
        ToolId::Git,
        ToolId::Search,
        ToolId::Structure,
        ToolId::Problems,
        ToolId::Terminal,
        ToolId::Run,
        ToolId::Agent,
        ToolId::Changes,
        ToolId::Actions,
        ToolId::Extensions,
        ToolId::Work,
        ToolId::Task,
        ToolId::Chats,
    ];

    /// The id string.
    pub fn as_str(self) -> &'static str {
        match self {
            ToolId::Files => "files",
            ToolId::Git => "git",
            ToolId::Search => "search",
            ToolId::Structure => "structure",
            ToolId::Problems => "problems",
            ToolId::Terminal => "terminal",
            ToolId::Run => "run",
            ToolId::Agent => "agent",
            ToolId::Changes => "changes",
            ToolId::Actions => "actions",
            ToolId::Extensions => "extensions",
            ToolId::Work => "work",
            ToolId::Task => "task",
            ToolId::Chats => "chats",
        }
    }

    /// Parses an id string.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == id)
    }

    /// The tool's name in `locale`, wherever a name is drawn: the Tools tab, an island's tab, the
    /// View menu. [`title`](Self::title) stays English: it is also a key context.
    pub fn name(self, locale: glint_l10n::Locale) -> &'static str {
        use glint_l10n::tr;
        match self {
            ToolId::Files => tr!(locale, "Files"),
            // Names, the same in every language.
            ToolId::Git => "Git",
            ToolId::Actions => glint_tools::actions::TITLE,
            ToolId::Search => tr!(locale, "Search"),
            ToolId::Structure => tr!(locale, "Structure"),
            ToolId::Problems => tr!(locale, "Problems"),
            ToolId::Terminal => tr!(locale, "Terminal"),
            ToolId::Run => tr!(locale, "Run"),
            ToolId::Agent => tr!(locale, "Agent"),
            ToolId::Changes => tr!(locale, "Changes"),
            ToolId::Extensions => tr!(locale, "Extensions"),
            ToolId::Work => tr!(locale, "Work", in "tool"),
            ToolId::Task => tr!(locale, "Task", in "tool"),
            ToolId::Chats => tr!(locale, "Chats"),
        }
    }

    /// The English name; also the key context of a tool not built yet.
    pub fn title(self) -> &'static str {
        match self {
            ToolId::Files => "Files",
            ToolId::Git => "Git",
            ToolId::Search => "Search",
            ToolId::Structure => "Structure",
            ToolId::Problems => "Problems",
            ToolId::Terminal => "Terminal",
            ToolId::Run => "Run",
            ToolId::Agent => "Agent",
            ToolId::Changes => "Changes",
            ToolId::Actions => glint_tools::actions::TITLE,
            ToolId::Extensions => "Extensions",
            ToolId::Work => "Work",
            ToolId::Task => "Task",
            ToolId::Chats => "Chats",
        }
    }

    /// Lucide icon.
    pub fn icon(self) -> IconName {
        match self {
            ToolId::Files => IconName::Files,
            ToolId::Git => IconName::GitBranch,
            ToolId::Search => IconName::TextSearch,
            ToolId::Structure => IconName::ListTree,
            ToolId::Problems => IconName::CircleAlert,
            ToolId::Terminal => IconName::Terminal,
            ToolId::Run => IconName::Play,
            ToolId::Agent => IconName::Sparkles,
            ToolId::Changes => IconName::GitCompare,
            ToolId::Actions => IconName::Workflow,
            ToolId::Extensions => IconName::Blocks,
            ToolId::Work => IconName::ListTodo,
            ToolId::Task => IconName::SquareKanban,
            ToolId::Chats => IconName::Sparkles,
        }
    }

    /// The panel a new instance opens in (fleet-ux-spec §2.2).
    pub fn default_dock(self) -> Dock {
        match self {
            // GitHub Actions beside Files and Git.
            ToolId::Files
            | ToolId::Git
            | ToolId::Search
            | ToolId::Actions
            // The side bar, as VS Code's Extensions view.
            | ToolId::Extensions
            // Beside Files and Git.
            | ToolId::Work
            // After Work.
            | ToolId::Chats => Dock::Left,
            // Changes beside the chat, as in the Claude Code app.
            ToolId::Structure | ToolId::Agent | ToolId::Changes | ToolId::Task => Dock::Right,
            ToolId::Problems | ToolId::Terminal | ToolId::Run => Dock::Bottom,
        }
    }

    /// The glint-settings `glint.layout.*` tool, if it maps to one.
    pub fn from_settings(tool: SettingsTool) -> Option<Self> {
        Some(match tool {
            SettingsTool::Files => ToolId::Files,
            SettingsTool::Search => ToolId::Search,
            SettingsTool::Git => ToolId::Git,
            SettingsTool::Outline => ToolId::Structure,
            SettingsTool::Terminal => ToolId::Terminal,
            SettingsTool::Problems => ToolId::Problems,
            SettingsTool::Run => ToolId::Run,
            SettingsTool::Work => ToolId::Work,
            SettingsTool::Task => ToolId::Task,
            SettingsTool::Chats => ToolId::Chats,
            SettingsTool::Debug => return None,
        })
    }
}

/// A panel position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dock {
    /// Left panel.
    Left,
    /// Bottom panel (under the editor area).
    Bottom,
    /// Right panel.
    Right,
}

impl Dock {
    /// All docks.
    pub const ALL: [Dock; 3] = [Dock::Left, Dock::Bottom, Dock::Right];

    /// Index into per-dock arrays.
    pub fn index(self) -> usize {
        match self {
            Dock::Left => 0,
            Dock::Bottom => 1,
            Dock::Right => 2,
        }
    }

    /// `"left"`, `"bottom"`, `"right"`.
    pub fn name(self) -> &'static str {
        match self {
            Dock::Left => "left",
            Dock::Bottom => "bottom",
            Dock::Right => "right",
        }
    }

    /// The glint-ui panel side.
    pub fn side(self) -> glint_ui::PanelSide {
        match self {
            Dock::Left => glint_ui::PanelSide::Left,
            Dock::Bottom => glint_ui::PanelSide::Bottom,
            Dock::Right => glint_ui::PanelSide::Right,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool's name is drawn in the interface's language; its key context, id and settings name
    /// stay English.
    #[test]
    fn tool_names_in_russian_contexts_in_english() {
        use glint_l10n::Locale;
        for tool in ToolId::ALL {
            let english = tool.title();
            assert!(english.is_ascii(), "{english}");
            assert_eq!(tool.name(Locale::En), english, "{tool:?}");
            // The id round-trips, whatever the language.
            assert_eq!(ToolId::from_id(tool.as_str()), Some(tool));
            assert!(tool.as_str().is_ascii(), "{}", tool.as_str());
            let russian = tool.name(Locale::Ru);
            match tool {
                // Names, the same in every language.
                ToolId::Git | ToolId::Actions => assert_eq!(russian, english),
                _ => {
                    assert_ne!(russian, english, "{tool:?}");
                    assert!(!russian.is_ascii(), "{russian}");
                }
            }
        }
        assert_eq!(ToolId::Run.name(Locale::Ru), "Запуск");
        assert_eq!(ToolId::Terminal.name(Locale::Ru), "Терминал");
        assert_eq!(ToolId::Work.name(Locale::Ru), "Работа");
        assert_eq!(ToolId::Task.name(Locale::Ru), "Задача");
    }
}
