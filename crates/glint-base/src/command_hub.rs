//! The command hub: which GPUI action runs each command id, and in which key
//! context(s) it lives.
//!
//! Every UI crate exposes `command_actions() -> Vec<(&'static str, Box<dyn Action>)>`
//! plus a `KEY_CONTEXT`; glint-tools also lists each command with its own context
//! predicate (`glint_tools::commands()`, e.g. `"Files && !Input"`). The hub collects
//! them all (`glint_app::command_lists` registers the workspace, editor, terminal and
//! tools); the keymap bridge binds `keymap.json` keys to those actions in each owner
//! context, the ⌘K Actions popup lists the command registry and runs the registered
//! action, and the menu bar shows the resulting key equivalents.
//!
//! One id can have several owners: the shared `list.*` ids belong to every list
//! tool, and `workbench.action.replaceInFiles` is the popup's Search mode in the
//! workspace but "toggle replace" inside the Search tool. The first owner is the
//! *primary* one (used by the palette).

use std::collections::HashMap;

use glint_settings::CommandRegistry;
use gpui_kit::{Action, Global};

use crate::actions;

/// One registered command action.
struct Entry {
    action: Box<dyn Action>,
    context: &'static str,
}

/// A GPUI context identifier for exactly one view action. Dots in
/// command ids cannot appear in a key predicate.
pub fn view_action_context(id: &str) -> String {
    format!("ViewAction_{}", id.replace('_', "__").replace('.', "_d"))
}

/// The keys of Glint's own that do nothing for a drawing and that an editable view may take while it
/// has the keyboard. A view one of whose actions has such a key says so in its key context, and the
/// key's `when` in the default keymap names the same word.
pub const KEYS_FOR_VIEWS: [(&str, &str); 2] = [
    ("ctrl+g", "ViewTakesCtrlG"),
    ("ctrl+shift+g", "ViewTakesCtrlShiftG"),
];

/// A command an extension brings: its code runs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionCommand {
    /// Its id (`lua-tools.sortRequires`).
    pub id: String,
    /// The extension's id.
    pub extension: String,
    /// The view that handles this command through its editing session, if any.
    pub view: Option<String>,
    /// "Category: Title", in English.
    pub label: String,
    /// The same in Russian, if its manifest has it.
    pub label_ru: Option<String>,
}

/// Command ids → actions + owner key contexts. Their titles and keys are in glint-settings'
/// registry, which lists every editor, tool and shell command.
#[derive(Default)]
pub struct CommandHub {
    entries: HashMap<String, Vec<Entry>>,
    /// The commands of the extensions that are on. They come and go, so they are kept apart
    /// from Glint's own, which the registry and the tables of translations list.
    extension_commands: Vec<ExtensionCommand>,
}

impl Global for CommandHub {}

impl CommandHub {
    /// Registers actions owned by `context`.
    pub fn register(
        &mut self,
        actions: Vec<(&'static str, Box<dyn Action>)>,
        context: &'static str,
    ) {
        for (id, action) in actions {
            self.add(id, action, context);
        }
    }

    /// Registers one command action in `context` (a key context name or a GPUI
    /// predicate such as `"Files && !Input"`).
    pub fn add(&mut self, id: &'static str, action: Box<dyn Action>, context: &'static str) {
        let entries = self.entries.entry(id.to_string()).or_default();
        entries.push(Entry { action, context });
    }

    /// Takes `commands` as the extensions' from now on, and says whether that changed
    /// anything. One with the id of a command of Glint's is left out, with a line in the
    /// log: Glint's own goes on meaning what it means.
    pub fn set_extension_commands(&mut self, mut commands: Vec<ExtensionCommand>) -> bool {
        commands.retain(|command| {
            let glints = self.registry().contains(&command.id);
            if glints {
                log::warn!(
                    "extension {}: {} is a command of Glint's",
                    command.extension,
                    command.id
                );
            }
            !glints
        });
        let changed = self.extension_commands != commands;
        self.extension_commands = commands;
        changed
    }

    /// The commands of the extensions that are on, in install order.
    pub fn extension_commands(&self) -> &[ExtensionCommand] {
        &self.extension_commands
    }

    fn extension_command(&self, id: &str) -> Option<&ExtensionCommand> {
        self.extension_commands
            .iter()
            .find(|command| command.id == id)
    }

    /// The action of the extension command `id`, called with `args`; `None` for one of
    /// Glint's.
    pub fn extension_action(&self, id: &str, args: serde_json::Value) -> Option<Box<dyn Action>> {
        let command = self.extension_command(id)?;
        Some(Box::new(actions::RunExtensionCommand {
            command: command.id.clone().into(),
            args,
        }))
    }

    /// A fresh copy of the primary action for `id`.
    pub fn action(&self, id: &str) -> Option<Box<dyn Action>> {
        if let Some(action) = self.extension_action(id, serde_json::Value::Null) {
            return Some(action);
        }
        self.entries
            .get(id)
            .and_then(|e| e.first())
            .map(|e| e.action.boxed_clone())
    }

    /// A fresh copy of the action `id` runs in `context`.
    pub fn action_in(&self, id: &str, context: &str) -> Option<Box<dyn Action>> {
        if context == actions::KEY_CONTEXT
            && let Some(action) = self.extension_action(id, serde_json::Value::Null)
        {
            return Some(action);
        }
        self.entries
            .get(id)?
            .iter()
            .find(|e| e.context == context)
            .map(|e| e.action.boxed_clone())
    }

    /// The primary key context that owns `id`.
    pub fn context_of(&self, id: &str) -> Option<&'static str> {
        if self.extension_command(id).is_some() {
            return Some(actions::KEY_CONTEXT);
        }
        self.entries
            .get(id)
            .and_then(|e| e.first())
            .map(|e| e.context)
    }

    /// Every key context (or predicate) that owns `id`.
    pub fn contexts_of(&self, id: &str) -> Vec<&'static str> {
        if self.extension_command(id).is_some() {
            return vec![actions::KEY_CONTEXT];
        }
        self.entries
            .get(id)
            .map(|e| e.iter().map(|e| e.context).collect())
            .unwrap_or_default()
    }

    /// Whether `id` has an action.
    pub fn is_available(&self, id: &str) -> bool {
        self.entries.contains_key(id) || self.extension_command(id).is_some()
    }

    /// Every registered command id of Glint's own.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// The command registry (titles, categories, default keys).
    pub fn registry(&self) -> &'static CommandRegistry {
        CommandRegistry::global()
    }

    /// The command id an action instance belongs to (first match).
    pub fn command_for_action(&self, action: &dyn Action) -> Option<&str> {
        self.entries
            .iter()
            .filter(|(_, entries)| entries.iter().any(|e| e.action.partial_eq(action)))
            .map(|(id, _)| id.as_str())
            .min()
    }
}

/// The base key context of an owner predicate (`"Files && !Input"` → `"Files"`).
pub fn base_context(owner: &str) -> &str {
    owner
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .find(|s| !s.is_empty())
        .unwrap_or(owner)
}
