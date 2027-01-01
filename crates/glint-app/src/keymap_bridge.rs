//! `keymap.json` → GPUI key bindings.
//!
//! glint-settings resolves the effective keymap (VS Code preset by default plus the
//! user's `keymap.json`, with `-command` removals). This module turns every binding
//! whose command has a registered action ([`glint_base::command_hub`]) into a
//! `gpui::KeyBinding`, translating the VS Code `when` clause into a GPUI key-context
//! predicate:
//!
//! | VS Code context key | GPUI key context |
//! |---|---|
//! | `editorTextFocus`, `editorFocus` | `Editor` |
//! | `textInputFocus` | `Editor \|\| Input` |
//! | `inputFocus` | `Input` (GPUI Kit text inputs) |
//! | `terminalFocus` | `Terminal` |
//! | `filesExplorerFocus` | `Files` |
//! | `scmFocus` | `Git` |
//! | `searchViewletFocus` | `Search` |
//! | `outlineFocused` | `Structure` |
//! | `problemsViewFocus` | `Problems` |
//! | `textCompareEditorFocus` | `DiffView` |
//! | `inSettingsEditor` | `SettingsEditor` |
//! | `onboardingFocus` | `Onboarding` |
//! | `agentChatFocus` | `AgentChat` |
//! | `extensionPanelFocus` | `ExtensionPanel` |
//! | `listFocus` | always (list commands are owned by each list tool's context) |
//! | `inQuickOpen` | `GlintPicker` |
//! | `terminalTextSelected` | `terminalTextSelected` (set by the terminal while text is selected) |
//! | `isMac`, `isWindows`, `isLinux` | true or false for the keymap's platform |
//! | anything else (`editorReadonly`, `findWidgetVisible`, `editorLangId == rust`, …) | an identifier / key-value of the same name, set by the view that owns it |
//!
//! Operators `&&`, `||`, `!`, `==`, `!=` and parentheses translate directly; regex
//! matches, numeric comparisons and `in` cannot be expressed and skip the binding
//! (reported in [`InstallReport::skipped`]).
//!
//! Scoping: a binding is additionally limited to the key context of the crate that
//! owns the command (`Editor && (…)` for editor commands), so a global VS Code
//! binding such as `cmd+c` never steals the key from a text input or the terminal.
//! Workspace commands without a `when` live in `Workspace`; plain `ctrl`/`alt`
//! chords among them also get `!Terminal` (the shell owns those keys, like VS Code's
//! "commands to skip shell"), except the terminal's own toggles. On Windows and
//! Linux, where nearly every shortcut is a Ctrl key, that rule also covers workspace
//! bindings with a `when` clause, leaves `ctrl+shift+…` to the IDE (the convention of
//! terminal emulators) and lets a few more commands through ([`PC_TERMINAL_SKIP_SHELL`]).
//!
//! [`install`] rebuilds the whole keymap: the framework's base bindings (Kit inputs,
//! picker, terminal defaults, captured once by [`capture_base`]), the shell's fixed
//! bindings, then the translated `keymap.json` bindings in priority order (GPUI, like
//! VS Code, lets the later binding win).

use std::rc::Rc;

use glint_settings::{KeyBinding as GlintBinding, Keymap, Keystroke, Platform, WhenExpr};
use gpui_kit::{App, Global, KeyBinding, KeyBindingContextPredicate};

use glint_base::actions::KEY_CONTEXT as WORKSPACE;
use glint_base::command_hub::{CommandHub, KEYS_FOR_VIEWS};

/// The result of translating a `when` clause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Predicate {
    /// Always enabled.
    Always,
    /// Never enabled (e.g. `isLinux`).
    Never,
    /// A GPUI predicate source (`"Editor && !editorReadonly"`).
    Expr(String),
    /// Not expressible in GPUI's predicate language.
    Unsupported(String),
}

/// Translates a VS Code `when` clause into a GPUI key-context predicate, for a keymap
/// of `platform` (`isMac`, `isWindows` and `isLinux` fold to constants).
pub fn translate_when(expr: &WhenExpr, platform: Platform) -> Predicate {
    match expr {
        WhenExpr::True => Predicate::Always,
        WhenExpr::False => Predicate::Never,
        WhenExpr::Key(key) => translate_key(key, platform),
        WhenExpr::Not(inner) => match translate_when(inner, platform) {
            Predicate::Always => Predicate::Never,
            Predicate::Never => Predicate::Always,
            Predicate::Expr(e) => Predicate::Expr(format!("!{}", paren(&e))),
            other => other,
        },
        WhenExpr::And(operands) => {
            let mut parts = Vec::new();
            for operand in operands {
                match translate_when(operand, platform) {
                    Predicate::Always => {}
                    Predicate::Never => return Predicate::Never,
                    Predicate::Expr(e) => parts.push(paren(&e)),
                    unsupported => return unsupported,
                }
            }
            join(parts, " && ", Predicate::Always)
        }
        WhenExpr::Or(operands) => {
            let mut parts = Vec::new();
            for operand in operands {
                match translate_when(operand, platform) {
                    Predicate::Always => return Predicate::Always,
                    Predicate::Never => {}
                    Predicate::Expr(e) => parts.push(paren(&e)),
                    unsupported => return unsupported,
                }
            }
            join(parts, " || ", Predicate::Never)
        }
        WhenExpr::Equals(key, value) => compare(key, "==", value, expr, platform),
        WhenExpr::NotEquals(key, value) => compare(key, "!=", value, expr, platform),
        other => Predicate::Unsupported(other.to_string()),
    }
}

/// Whether the platform context key `key` (`isMac`, …) holds on `platform`; `None`
/// for any other key.
fn platform_key(key: &str, platform: Platform) -> Option<bool> {
    match key {
        "isMac" => Some(platform.is_mac()),
        "isWindows" => Some(platform.is_windows()),
        "isLinux" => Some(platform.is_linux()),
        "isWeb" | "isIOS" => Some(false),
        _ => None,
    }
}

fn translate_key(key: &str, platform: Platform) -> Predicate {
    if let Some(holds) = platform_key(key, platform) {
        return if holds {
            Predicate::Always
        } else {
            Predicate::Never
        };
    }
    match key {
        "editorTextFocus" | "editorFocus" => Predicate::Expr("Editor".into()),
        "textInputFocus" => Predicate::Expr("Editor || Input".into()),
        "inputFocus" => Predicate::Expr("Input".into()),
        "terminalFocus" => Predicate::Expr("Terminal".into()),
        // The terminal view adds the identifier while text is selected.
        "terminalTextSelected" => {
            Predicate::Expr(glint_terminal::actions::SELECTION_CONTEXT.into())
        }
        "filesExplorerFocus" | "explorerViewletFocus" => Predicate::Expr("Files".into()),
        "scmFocus" | "scmRepository" => Predicate::Expr("Git".into()),
        "searchViewletFocus" | "searchViewletVisible" => Predicate::Expr("Search".into()),
        "outlineFocused" => Predicate::Expr("Structure".into()),
        "problemsViewFocus" | "problemFocus" => Predicate::Expr("Problems".into()),
        "textCompareEditorFocus" | "isInDiffEditor" | "textCompareEditorActive" => {
            Predicate::Expr("DiffView".into())
        }
        "inSettingsEditor" => Predicate::Expr("SettingsEditor".into()),
        "onboardingFocus" => Predicate::Expr("Onboarding".into()),
        "agentChatFocus" => Predicate::Expr("AgentChat".into()),
        "chatsFocus" => Predicate::Expr("Chats".into()),
        "extensionPanelFocus" => {
            Predicate::Expr(glint_tabs::items::extension_panel::KEY_CONTEXT.into())
        }
        // List commands are bound in each list tool's own context.
        "listFocus" => Predicate::Always,
        "inQuickOpen" => Predicate::Expr("GlintPicker".into()),
        key if is_identifier(key) => Predicate::Expr(key.to_string()),
        key => Predicate::Unsupported(key.to_string()),
    }
}

fn compare(key: &str, op: &str, value: &str, expr: &WhenExpr, platform: Platform) -> Predicate {
    // Platform checks fold to constants.
    if let Some(on_platform) = platform_key(key, platform) {
        let truthy = match value {
            "true" => true,
            "false" => false,
            _ => return Predicate::Unsupported(expr.to_string()),
        };
        let holds = on_platform == truthy;
        let holds = if op == "==" { holds } else { !holds };
        return if holds {
            Predicate::Always
        } else {
            Predicate::Never
        };
    }
    if is_identifier(key) && is_identifier(value) {
        Predicate::Expr(format!("{key} {op} {value}"))
    } else {
        Predicate::Unsupported(expr.to_string())
    }
}

fn is_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

fn paren(expr: &str) -> String {
    if is_identifier(expr) || expr.starts_with('!') && is_identifier(&expr[1..]) {
        expr.to_string()
    } else {
        format!("({expr})")
    }
}

fn join(parts: Vec<String>, sep: &str, empty: Predicate) -> Predicate {
    match parts.len() {
        0 => empty,
        1 => {
            let only = parts.into_iter().next().unwrap_or_default();
            Predicate::Expr(strip_parens(&only).to_string())
        }
        _ => Predicate::Expr(parts.join(sep)),
    }
}

fn strip_parens(expr: &str) -> &str {
    if expr.starts_with('(') && expr.ends_with(')') {
        // Only strip when the parentheses enclose the whole expression.
        let inner = &expr[1..expr.len() - 1];
        let mut depth = 0i32;
        for ch in inner.chars() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth < 0 {
                        return expr;
                    }
                }
                _ => {}
            }
        }
        if depth == 0 {
            return inner;
        }
    }
    expr
}

/// Commands that stay with the IDE while the terminal has focus (VS Code's
/// `terminal.integrated.commandsToSkipShell` defaults, for the keys we bind).
const TERMINAL_SKIP_SHELL: &[&str] = &[
    "workbench.action.terminal.toggleTerminal",
    "workbench.action.terminal.new",
    "workbench.action.terminal.focus",
    "workbench.action.togglePanel",
    "workbench.action.quickOpen",
    "workbench.action.showCommands",
];

/// More commands that stay with the IDE in the terminal on Windows and Linux, where
/// their keys are Ctrl keys a shell does not use: back to the editor, tabs, full screen,
/// zoom.
pub const PC_TERMINAL_SKIP_SHELL: &[&str] = &[
    "workbench.action.focusActiveEditorGroup",
    "workbench.action.nextEditor",
    "workbench.action.previousEditor",
    "workbench.action.toggleFullScreen",
    "workbench.action.zoomIn",
    "workbench.action.zoomOut",
    "workbench.action.zoomReset",
    "workbench.action.openSettings",
];

/// Whether `command` keeps its key while the terminal has focus.
fn skips_shell(command: &str, platform: Platform) -> bool {
    TERMINAL_SKIP_SHELL.contains(&command)
        || (!platform.is_mac() && PC_TERMINAL_SKIP_SHELL.contains(&command))
}

/// Whether `key` belongs to the program in the terminal: a Ctrl or Alt key without
/// ⌘. On Windows and Linux `ctrl+shift+…` is left to the IDE, as terminal emulators
/// do (Ctrl+Shift+C copies; the shell never sees it).
pub fn is_shell_key(key: &Keystroke, platform: Platform) -> bool {
    let m = key.modifiers;
    let ctrl_or_alt = (m.ctrl || m.alt) && !m.cmd;
    if platform.is_mac() {
        ctrl_or_alt
    } else {
        ctrl_or_alt && !(m.ctrl && m.shift)
    }
}

fn words(predicate: &str) -> impl Iterator<Item = &str> {
    predicate.split(|c: char| !(c.is_alphanumeric() || c == '_'))
}

/// Whether a translated predicate already says something about the terminal.
fn mentions_terminal(predicate: &str) -> bool {
    words(predicate).any(|word| word == glint_terminal::KEY_CONTEXT)
}

/// Whether a translated predicate leaves the key to a view that has an action on it.
fn gives_way_to_views(predicate: &str) -> bool {
    words(predicate).any(|word| KEYS_FOR_VIEWS.iter().any(|(_, taken)| word == *taken))
}

/// Why a binding is not made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotBound {
    /// Its `when` is false whatever is open.
    #[error("never enabled")]
    Never,
    /// Its `when` asks for something Glint does not know.
    #[error("unsupported when clause: {0}")]
    Unsupported(String),
}

/// The final GPUI predicate of one binding of a keymap of `platform`: its `when`
/// clause scoped to the owner's key context. `Err` means the binding is skipped.
pub fn binding_predicate(
    binding: &GlintBinding,
    owner: &str,
    platform: Platform,
) -> Result<String, NotBound> {
    let when = match &binding.when {
        Some(expr) => translate_when(expr, platform),
        None => Predicate::Always,
    };
    let for_the_shell =
        is_shell_key(binding.keys.first(), platform) && !skips_shell(&binding.command, platform);
    let scoped = match when {
        Predicate::Never => return Err(NotBound::Never),
        Predicate::Unsupported(what) => return Err(NotBound::Unsupported(what)),
        Predicate::Always if owner == WORKSPACE => {
            if for_the_shell {
                format!("{WORKSPACE} && !Terminal")
            } else {
                WORKSPACE.to_string()
            }
        }
        Predicate::Always => owner.to_string(),
        // Off macOS a workspace binding with a condition is a Ctrl key as well
        // (Ctrl+F: find in the editor "when an editor is open"), and the terminal
        // is inside the workspace. A key that only gives way to a view is the
        // shell's on macOS too, as it is with no condition.
        Predicate::Expr(expr)
            if owner == WORKSPACE
                && (!platform.is_mac() || gives_way_to_views(&expr))
                && for_the_shell
                && !mentions_terminal(&expr) =>
        {
            format!("{} && !Terminal", paren(&expr))
        }
        Predicate::Expr(expr) if owner == WORKSPACE => expr,
        Predicate::Expr(expr) if expr == owner => expr,
        Predicate::Expr(expr) => format!("{owner} && {}", paren(&expr)),
    };
    Ok(scoped)
}

/// One planned GPUI binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedBinding {
    /// Keystrokes in GPUI syntax (`"cmd-k cmd-s"`).
    pub keys: String,
    /// Command id.
    pub command: String,
    /// GPUI context predicate.
    pub predicate: String,
    /// The owner context the action comes from (see [`CommandHub::contexts_of`]).
    pub owner: &'static str,
    /// The binding's `args` (`{"agent": "gemini"}` for `glint.agent.use`).
    pub args: Option<serde_json::Value>,
}

/// A binding that could not be installed, with the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedBinding {
    /// Keys in VS Code syntax.
    pub keys: String,
    /// Command id.
    pub command: String,
    /// Why it was skipped.
    pub reason: String,
}

/// Plans the GPUI bindings for `keymap` (pure: no GPUI state involved). A command
/// owned by several contexts (the `list.*` ids of every list tool) gets one binding
/// per owner. Bindings of commands without a registered action are silently left
/// out; bindings whose `when` clause cannot be translated are reported.
pub fn plan(keymap: &Keymap, hub: &CommandHub) -> (Vec<PlannedBinding>, Vec<SkippedBinding>) {
    let platform = keymap.platform();
    let mut planned = Vec::new();
    let mut skipped = Vec::new();
    for binding in keymap.bindings() {
        // macOS and Linux report Shift+symbol as the shifted character without Shift
        // (⇧⌘= is `cmd-+`, Ctrl+Shift+1 is `ctrl-!`), and GPUI matches exactly: bind
        // that spelling too, or VS Code keys such as ⇧⌘] (next tab) never fire on a
        // real keyboard. Windows keeps Shift; the extra spelling is harmless there.
        let spellings: Vec<String> = std::iter::once(binding.keys.to_gpui())
            .chain(binding.keys.shift_folded().map(|keys| keys.to_gpui()))
            .collect();
        for owner in hub.contexts_of(&binding.command) {
            match binding_predicate(binding, owner, platform) {
                Ok(predicate) => {
                    // A custom key for a view action must leave the same
                    // key alone in other tabs, islands and native inputs.
                    let predicate = if hub
                        .extension_commands()
                        .iter()
                        .any(|command| command.view.is_some() && command.id == binding.command)
                    {
                        let action = glint_base::command_hub::view_action_context(&binding.command);
                        format!("({predicate}) > ({action} && !Input)")
                    } else {
                        predicate
                    };
                    for keys in &spellings {
                        planned.push(PlannedBinding {
                            keys: keys.clone(),
                            command: binding.command.clone(),
                            predicate: predicate.clone(),
                            owner,
                            args: binding.args.clone(),
                        });
                    }
                }
                Err(reason) => {
                    skipped.push(SkippedBinding {
                        keys: binding.keys.to_vscode(),
                        command: binding.command.clone(),
                        reason: reason.to_string(),
                    });
                    break;
                }
            }
        }
    }
    scope_chords_away_from_the_terminal(&mut planned);
    (planned, skipped)
}

/// A workspace chord (`cmd-k cmd-w`) starting with a key the terminal binds
/// itself (`cmd-k` clears) would make GPUI wait for the second keystroke before
/// clearing, so such chords are left out of the terminal (VS Code behaves the same:
/// ⌘K clears at once in the terminal).
fn scope_chords_away_from_the_terminal(planned: &mut [PlannedBinding]) {
    let terminal = glint_terminal::KEY_CONTEXT;
    let terminal_keys: Vec<String> = planned
        .iter()
        .filter(|p| !p.keys.contains(' ') && p.predicate.split(' ').any(|w| w == terminal))
        .map(|p| p.keys.clone())
        .collect();
    for binding in planned.iter_mut() {
        let Some((first, _)) = binding.keys.split_once(' ') else {
            continue;
        };
        if binding.predicate == WORKSPACE && terminal_keys.iter().any(|k| k == first) {
            binding.predicate = format!("{WORKSPACE} && !{terminal}");
        }
    }
}

/// Bindings present before the keymap was installed (GPUI Kit inputs, picker,
/// terminal defaults). Captured once by [`capture_base`].
struct BaseBindings(Vec<KeyBinding>);

impl Global for BaseBindings {}

/// Snapshot of the last install, for diagnostics and the Actions popup.
#[derive(Clone, Debug, Default)]
pub struct InstallReport {
    /// Bindings installed from the keymap.
    pub installed: usize,
    /// Bindings that could not be installed.
    pub skipped: Vec<SkippedBinding>,
}

impl Global for InstallReport {}

/// Records the bindings the frameworks registered so far; [`install`] keeps them.
pub fn capture_base(cx: &mut App) {
    let base: Vec<KeyBinding> = cx.key_bindings().borrow().bindings().cloned().collect();
    cx.set_global(BaseBindings(base));
}

/// Fixed shell bindings that are not commands of the VS Code keymap, with the keys of
/// `platform`.
pub fn shell_bindings(platform: Platform) -> Vec<KeyBinding> {
    use glint_base::actions::*;
    let mut bindings = vec![
        // Esc in a panel returns to the editor; in the terminal Esc goes to the
        // program (fleet-ux-spec §4).
        KeyBinding::new("escape", FocusEditor, Some("Panel && !Terminal")),
        KeyBinding::new("escape", DismissOverlays, Some("Workspace")),
        // ⌥↵ in the Extensions view and window disables or enables the selected Glint extension;
        // they act on it themselves.
        KeyBinding::new(
            "alt-enter",
            glint_tabs::items::extensions::ToggleExtension,
            Some(glint_tabs::items::extensions::KEY_CONTEXT),
        ),
    ];
    // New Task: ⌘↵ (Ctrl+Enter) creates, Esc cancels, while the dialog is open.
    bindings.extend(glint_work_ui::new_task::key_bindings(platform));
    if platform.is_mac() {
        bindings.extend([
            // ⌘Esc leaves the terminal. (Elsewhere Ctrl+Esc is the Start menu; the
            // keymap's Ctrl+1 goes back to the editor instead.)
            KeyBinding::new("cmd-escape", FocusEditor, Some("Terminal")),
            // The native Edit menu's items (their key equivalents show in the menu
            // bar); the focused editor, terminal or text field binds the same keys
            // deeper in the context stack and wins, the workspace routes the rest.
            KeyBinding::new("cmd-z", Undo, Some("Workspace")),
            KeyBinding::new("shift-cmd-z", Redo, Some("Workspace")),
            KeyBinding::new("cmd-x", Cut, Some("Workspace")),
            KeyBinding::new("cmd-c", Copy, Some("Workspace")),
            KeyBinding::new("cmd-v", Paste, Some("Workspace")),
            KeyBinding::new("cmd-a", SelectAll, Some("Workspace")),
        ]);
    } else {
        // The same fallbacks with Ctrl. Not in the terminal: these keys are the
        // program's there (Ctrl+C interrupts), and a binding here would take them
        // before the terminal sees the key.
        let ctx = Some("Workspace && !Terminal");
        bindings.extend([
            KeyBinding::new("ctrl-z", Undo, ctx),
            KeyBinding::new("ctrl-y", Redo, ctx),
            KeyBinding::new("ctrl-shift-z", Redo, ctx),
            KeyBinding::new("ctrl-x", Cut, ctx),
            KeyBinding::new("ctrl-c", Copy, ctx),
            KeyBinding::new("ctrl-v", Paste, ctx),
            KeyBinding::new("ctrl-a", SelectAll, ctx),
        ]);
    }
    bindings
}

/// Keys a chord prefix (`cmd-k`) may be followed by: every key bound on its own or
/// after a prefix somewhere, plus letters and digits with and without the platform's
/// everyday modifier.
fn chord_continuations(planned: &[PlannedBinding], platform: Platform) -> Vec<String> {
    let modifier = platform.primary_modifier();
    let mut keys: Vec<String> = planned
        .iter()
        .filter_map(|p| p.keys.rsplit(' ').next())
        .map(str::to_owned)
        .collect();
    for c in ('a'..='z').chain('0'..='9') {
        keys.push(c.to_string());
        keys.push(format!("{modifier}-{c}"));
    }
    let edit: &[&str] = if platform.is_mac() {
        &["cmd-z", "shift-cmd-z", "cmd-x", "cmd-c", "cmd-v", "cmd-a"]
    } else {
        &[
            "ctrl-z",
            "ctrl-y",
            "ctrl-shift-z",
            "ctrl-x",
            "ctrl-c",
            "ctrl-v",
            "ctrl-a",
        ]
    };
    keys.extend(edit.iter().map(|key| key.to_string()));
    keys.sort();
    keys.dedup();
    keys
}

/// [`ChordNotBound`](glint_base::actions::ChordNotBound) for every continuation of a chord
/// prefix, for where no binding completes it: the binding that does, in the whole window or
/// in one view, comes after these in the keymap and wins. Without them GPUI replays the
/// second keystroke on its own (⌘K ⌘X, the editor's, would cut a file in the file list),
/// where VS Code does nothing.
pub fn unbound_chords(planned: &[PlannedBinding], platform: Platform, cx: &App) -> Vec<KeyBinding> {
    let mut prefixes: Vec<&str> = planned
        .iter()
        .filter_map(|p| p.keys.split_once(' ').map(|(first, _)| first))
        .collect();
    prefixes.sort_unstable();
    prefixes.dedup();
    let continuations = chord_continuations(planned, platform);
    // The terminal keeps its own meaning of a prefix key (⌘K clears).
    let Ok(predicate) = KeyBindingContextPredicate::parse(&format!(
        "{WORKSPACE} && !{}",
        glint_terminal::KEY_CONTEXT
    )) else {
        return Vec::new();
    };
    let predicate = Rc::new(predicate);
    let chords: std::collections::HashSet<&str> = planned.iter().map(|p| p.keys.as_str()).collect();
    let mut out = Vec::new();
    for prefix in prefixes {
        for key in &continuations {
            let keys = format!("{prefix} {key}");
            let action = Box::new(glint_base::actions::ChordNotBound {
                keys: keys.clone().into(),
                elsewhere: chords.contains(keys.as_str()),
            });
            if let Ok(binding) =
                KeyBinding::load(&keys, action, Some(predicate.clone()), false, None, cx)
            {
                out.push(binding);
            }
        }
    }
    out
}

/// The action of a binding whose command takes `args`: `glint.agent.use` and
/// `glint.agent.removeAgent` with `{"agent": "<id>"}`; `glint.tools.install`, `glint.tools.update`
/// and `glint.tools.uninstall` with `{"tool": "<id>"}`; Glint's extensions' Uninstall, Disable,
/// Enable and Try Again with `{"id": "<extension>"}`. `None` for any other (the hub's own action is
/// bound).
fn action_with_args(plan: &PlannedBinding) -> Option<Box<dyn gpui_kit::Action>> {
    // Glint's extensions' commands take `{"id": "<extension>"}`.
    if let Some(args) = plan.args.as_ref()
        && let Some(action) = crate::workspace::extension_commands::action_with(&plan.command, args)
    {
        return Some(action);
    }
    // The MCP server commands take `{"server": "<name>"}`.
    if let Some(server) = plan
        .args
        .as_ref()
        .and_then(|args| args.get("server"))
        .and_then(|server| server.as_str())
        .map(str::trim)
        .filter(|server| !server.is_empty())
    {
        return crate::workspace::mcp::server_action(&plan.command, server);
    }
    if let Some(tool) = plan
        .args
        .as_ref()
        .and_then(|args| args.get("tool"))
        .and_then(|tool| tool.as_str())
        .map(str::trim)
        .filter(|tool| !tool.is_empty())
    {
        return crate::workspace::dev_tools::action_with(&plan.command, tool);
    }
    let agent = plan
        .args
        .as_ref()?
        .get("agent")?
        .as_str()?
        .trim()
        .to_string();
    if agent.is_empty() {
        return None;
    }
    match plan.command.as_str() {
        "glint.agent.use" => Some(Box::new(glint_base::actions::UseAgent {
            agent: agent.into(),
        })),
        "glint.agent.removeAgent" => Some(Box::new(glint_base::actions::RemoveAgent {
            agent: agent.into(),
        })),
        _ => None,
    }
}

/// Rebuilds GPUI's keymap from the base bindings, the shell bindings and the
/// current `keymap.json` (call after the keymap or the command hub changed).
pub fn install(cx: &mut App) -> InstallReport {
    crate::command_lists::init(cx);
    if !cx.has_global::<BaseBindings>() {
        capture_base(cx);
    }
    let keymap = glint_base::config::keymap(cx);
    let platform = keymap.platform();
    let (planned, skipped) = plan(&keymap, cx.global::<CommandHub>());
    let mut bindings = Vec::with_capacity(planned.len());
    let mut skipped = skipped;
    for plan in &planned {
        // A command of an extension gets the binding's `args` as they are.
        let extension = plan.args.as_ref().and_then(|args| {
            cx.global::<CommandHub>()
                .extension_action(&plan.command, args.clone())
        });
        let Some(action) = extension.or_else(|| action_with_args(plan)).or_else(|| {
            cx.global::<CommandHub>()
                .action_in(&plan.command, plan.owner)
        }) else {
            continue;
        };
        let predicate = match KeyBindingContextPredicate::parse(&plan.predicate) {
            Ok(p) => Rc::new(p),
            Err(error) => {
                skipped.push(SkippedBinding {
                    keys: plan.keys.clone(),
                    command: plan.command.clone(),
                    reason: format!("bad predicate {}: {error}", plan.predicate),
                });
                continue;
            }
        };
        match KeyBinding::load(&plan.keys, action, Some(predicate), false, None, cx) {
            Ok(binding) => bindings.push(binding),
            Err(error) => skipped.push(SkippedBinding {
                keys: plan.keys.clone(),
                command: plan.command.clone(),
                reason: format!("bad keystroke: {error:?}"),
            }),
        }
    }
    let base = cx.global::<BaseBindings>().0.clone();
    let installed = bindings.len();
    let unbound = unbound_chords(&planned, platform, cx);
    cx.clear_key_bindings();
    cx.bind_keys(base);
    cx.bind_keys(shell_bindings(platform));
    // Before the real bindings: any real chord (in any context) wins over these.
    cx.bind_keys(unbound);
    cx.bind_keys(bindings);
    for skip in &skipped {
        log::debug!(
            "keymap: skipped {} → {}: {}",
            skip.keys,
            skip.command,
            skip.reason
        );
    }
    let report = InstallReport { installed, skipped };
    cx.set_global(report.clone());
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_base::actions::ChordNotBound;
    use glint_settings::keymap::BindingSource;
    use glint_settings::{KeySequence, KeymapPreset};
    use gpui_kit::{Action, KeyContext, TestAppContext};

    /// The columns of a table's rows; `-` is an empty one.
    fn rows(table: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
        table.lines().filter(|line| !line.is_empty()).map(|line| {
            let columns = line.split("  ").map(str::trim);
            columns.filter(|column| !column.is_empty()).collect()
        })
    }

    fn system(name: &str) -> Platform {
        let mut all = Platform::ALL.into_iter();
        all.find(|platform| platform.to_string() == name)
            .unwrap_or_else(|| panic!("no system {name}"))
    }

    /// The system of the keymap, a clause as VS Code has it, and the predicate it is in GPUI.
    const CLAUSES: &str = r"
macOS    editorTextFocus                              Editor
macOS    terminalFocus                                Terminal
macOS    filesExplorerFocus                           Files
macOS    inQuickOpen                                  GlintPicker
macOS    textInputFocus                               Editor || Input
macOS    listFocus                                    always
macOS    editorLangId == rust                         editorLangId == rust
macOS    editorTextFocus && !editorReadonly           Editor && !editorReadonly
macOS    editorFocus || editorIsOpen                  Editor || editorIsOpen
macOS    textInputFocus && !editorReadonly            (Editor || Input) && !editorReadonly
macOS    !(terminalFocus || inQuickOpen) && a != b    (!(Terminal || GlintPicker)) && (a != b)
macOS    resourceExtname =~ /rs$/                     cannot: resourceExtname =~ /rs$/
macOS    editorTabSize > 2                            cannot: editorTabSize > 2
macOS    isMac && terminalFocus                       Terminal
macOS    isMac && (editorFocus || inputFocus)         Editor || Input
macOS    isLinux && terminalFocus                     never
macOS    isLinux || terminalFocus                     Terminal
macOS    !isMac                                       never
Linux    isLinux && terminalFocus                     Terminal
Linux    isMac && terminalFocus                       never
Linux    isWeb                                        never
Windows  !isMac                                       always
Windows  isLinux                                      never
Windows  isWindows == true                            always
Windows  isWindows != true                            never
Windows  terminalFocus && terminalTextSelected        Terminal && terminalTextSelected
";

    #[test]
    fn when_clauses_become_key_contexts() {
        for row in rows(CLAUSES) {
            let [on, clause, want] = row[..] else {
                panic!("{row:?}")
            };
            let when = WhenExpr::parse(clause).unwrap_or_else(|e| panic!("{clause}: {e}"));
            let got = match translate_when(&when, system(on)) {
                Predicate::Always => "always".to_string(),
                Predicate::Never => "never".to_string(),
                Predicate::Unsupported(what) => format!("cannot: {what}"),
                Predicate::Expr(predicate) => {
                    KeyBindingContextPredicate::parse(&predicate)
                        .unwrap_or_else(|e| panic!("GPUI cannot read {predicate}: {e}"));
                    predicate
                }
            };
            assert_eq!(got, want, "{on}: {clause}");
        }
    }

    /// A line of keymap.json (the system, the key, the command and `when`), the view whose command
    /// it is, and where GPUI takes the key.
    const LINES: &str = r"
macOS    cmd+c         editor.action.clipboardCopyAction         -               Editor     Editor
macOS    up            cursorUp                                  textInputFocus  Editor     Editor && (Editor || Input)
macOS    cmd+p         workbench.action.quickOpen                -               Workspace  Workspace
macOS    f5            workbench.action.gotoLine                 -               Workspace  Workspace
macOS    ctrl+g        workbench.action.gotoLine                 -               Workspace  Workspace && !Terminal
macOS    alt+g         workbench.action.gotoLine                 -               Workspace  Workspace && !Terminal
macOS    ctrl+shift+g  workbench.action.gotoLine                 -               Workspace  Workspace && !Terminal
macOS    ctrl+g        workbench.action.gotoLine                 isLinux         Workspace  never enabled
macOS    ctrl+g        workbench.action.gotoLine                 !ViewTakesCtrlG  Workspace  !ViewTakesCtrlG && !Terminal
macOS    ctrl+`        workbench.action.terminal.toggleTerminal  -               Workspace  Workspace
macOS    ctrl+s        workbench.action.files.save               editorIsOpen    Workspace  editorIsOpen
Linux    ctrl+g        workbench.action.gotoLine                 -               Workspace  Workspace && !Terminal
Linux    ctrl+shift+g  workbench.action.gotoLine                 -               Workspace  Workspace
Linux    ctrl+s        workbench.action.files.save               editorIsOpen    Workspace  editorIsOpen && !Terminal
Linux    f5            workbench.action.files.save               editorIsOpen    Workspace  editorIsOpen
Linux    ctrl+shift+p  workbench.action.showCommands             editorIsOpen    Workspace  editorIsOpen
Linux    ctrl+p        workbench.action.quickOpen                editorIsOpen    Workspace  editorIsOpen
Windows  ctrl+t        workbench.action.terminal.new             terminalFocus   Workspace  Terminal
Windows  ctrl+shift+c  workbench.action.gotoLine                 -               Workspace  Workspace
";

    /// Ctrl and Alt are the shell's in the terminal, but for the commands that VS Code keeps there
    /// and, off macOS, for Ctrl+Shift.
    #[test]
    fn a_binding_stays_with_its_owner_and_leaves_the_shell_its_keys() {
        for row in rows(LINES) {
            let [on, key, command, when, owner, want] = row[..] else {
                panic!("{row:?}")
            };
            let when = Some(when).filter(|when| *when != "-");
            let binding = GlintBinding {
                keys: KeySequence::parse(key).expect(key),
                command: command.into(),
                when: when.map(|when| WhenExpr::parse(when).expect(when)),
                args: None,
                source: BindingSource::User,
            };
            let got = binding_predicate(&binding, owner, system(on));
            let got = got.unwrap_or_else(|reason| reason.to_string());
            assert_eq!(got, want, "{row:?}");
        }
    }

    /// What GPUI runs for `keys` where the focus is in `views`, the outermost first, and whether it
    /// waits for another key.
    fn pressed(views: &str, keys: &'static str, cx: &App) -> (Option<Box<dyn Action>>, bool) {
        let views: Vec<KeyContext> = views
            .split(" > ")
            .map(|view| KeyContext::parse(view).expect(view))
            .collect();
        let keys: Vec<gpui_kit::Keystroke> = keys
            .split(' ')
            .map(|key| gpui_kit::Keystroke::parse(key).expect(key))
            .collect();
        let keymap = cx.key_bindings();
        let (bindings, waits) = keymap.borrow().bindings_for_input(&keys, &views);
        let first = bindings.first();
        (first.map(|binding| binding.action().boxed_clone()), waits)
    }

    /// The system, where the focus is, the keys pressed there, and what runs: a command, or an
    /// action of the window's own. A chord of another view, or of none, says so: its second key
    /// never acts alone. In the terminal the keys of the shell run nothing here, so that the
    /// program there gets them.
    const ANSWERS: &str = r#"
macOS    Workspace > Editor                                               cmd-p          workbench.action.quickOpen
macOS    Workspace > Editor                                               cmd-/          editor.action.commentLine
macOS    Workspace > Files                                                cmd-/          nothing
macOS    Workspace > Editor                                               cmd-"          glint.maximizeIsland
macOS    Workspace > Editor                                               cmd-}          workbench.action.nextEditor
macOS    Workspace > Editor                                               cmd-{          workbench.action.previousEditor
macOS    Workspace > Editor                                               ctrl-~         workbench.action.terminal.new
macOS    Workspace > Editor                                               cmd-+          workbench.action.zoomIn
macOS    Workspace > Editor                                               cmd-_          workbench.action.zoomOut
macOS    Workspace > Editor                                               tab            tab
macOS    Workspace > Editor inSnippetMode hasNextTabstop                  tab            jumpToNextSnippetPlaceholder
macOS    Workspace > Editor findWidgetVisible                             escape         closeFindWidget
macOS    Workspace > Editor editorHasMultipleSelections                   escape         removeSecondaryCursors
macOS    Workspace > Editor editorHasSelection                            escape         cancelSelection
macOS    Workspace > Editor editorHasSelection inSnippetMode              escape         leaveSnippet
macOS    Workspace > Editor editorHasSelection LinkedEditingInputVisible  escape         cancelLinkedEditingInput
macOS    Workspace > Editor                                               cmd-k          waits
macOS    Workspace > Editor                                               cmd-k cmd-w    workbench.action.closeAllEditors
macOS    Workspace > Editor                                               cmd-k cmd-z    not a command
macOS    Workspace > Editor                                               cmd-k z        not a command
macOS    Workspace > Editor                                               cmd-k cmd-y    not a command
macOS    Workspace > Editor                                               cmd-k cmd-x    editor.action.trimTrailingWhitespace
macOS    Workspace > Files                                                cmd-k cmd-x    not a command here
macOS    Workspace > Files                                                cmd-k cmd-0    not a command here
macOS    Workspace > Editor                                               alt-cmd-c      toggleFindCaseSensitive
macOS    Workspace > Search                                               alt-cmd-c      toggleSearchCaseSensitive
macOS    Workspace > Git                                                  cmd-enter      git.commit
macOS    Workspace > Files                                                cmd-backspace  moveFileToTrash
macOS    Workspace > Files > Input                                        cmd-backspace  nothing
macOS    Workspace > Files                                                down           list.focusDown
macOS    Workspace > Git                                                  down           list.focusDown
macOS    Workspace > Search                                               down           list.focusDown
macOS    Workspace > Structure                                            down           list.focusDown
macOS    Workspace > Problems                                             down           list.focusDown
macOS    Workspace > Welcome                                              down           list.focusDown
macOS    Workspace > Work                                                 down           list.focusDown
macOS    Workspace > AgentChat                                            escape         glint.agent.stop
macOS    Workspace > AgentChat goalTextVisible                            escape         glint.agent.foldGoal
macOS    Workspace > AgentChat goalTextVisible sideQuestionVisible        escape         glint.agent.closeSideQuestion
macOS    Workspace > Panel                                                cmd-c          edit::Copy
macOS    Workspace > Panel                                                escape         glint.focusEditor
macOS    Workspace > Editor                                               ctrl-g         workbench.action.gotoLine
macOS    Workspace > Panel Terminal                                       ctrl-g         nothing
macOS    Workspace > Panel Terminal                                       ctrl-`         workbench.action.terminal.toggleTerminal
macOS    Workspace > Panel Terminal                                       cmd-k          workbench.action.terminal.clear
macOS    Workspace > Panel Terminal                                       cmd-c          workbench.action.terminal.copySelection
macOS    Workspace > Panel Terminal                                       cmd-escape     glint.focusEditor
Windows  Workspace > Editor                                               ctrl-s         workbench.action.files.save
Windows  Workspace > Editor                                               ctrl-w         workbench.action.closeActiveEditor
Windows  Workspace > Editor                                               ctrl-k ctrl-s  workbench.action.openGlobalKeybindings
Windows  Workspace > Editor                                               ctrl-f         actions.find
Windows  Workspace > Editor                                               ctrl-a         editor.action.selectAll
Windows  Workspace > Editor                                               ctrl-left      cursorWordLeft
Windows  Workspace > Editor                                               alt-c          toggleFindCaseSensitive
Windows  Workspace > Files                                                delete         moveFileToTrash
Windows  Workspace > Git                                                  ctrl-enter     git.commit
Windows  Workspace > Panel                                                ctrl-c         edit::Copy
Windows  Workspace > Panel                                                ctrl-y         edit::Redo
Windows  Workspace > Panel Terminal                                       ctrl-p         workbench.action.quickOpen
Windows  Workspace > Panel Terminal                                       ctrl-1         glint.focusEditor
Windows  Workspace > Panel Terminal                                       ctrl-=         workbench.action.zoomIn
Windows  Workspace > Panel Terminal                                       ctrl-shift-p   workbench.action.showCommands
Windows  Workspace > Panel Terminal                                       ctrl-shift-c   workbench.action.terminal.copySelection
Windows  Workspace > Panel Terminal                                       ctrl-s         nothing
Windows  Workspace > Panel Terminal                                       ctrl-w         nothing
Windows  Workspace > Panel Terminal                                       ctrl-k         nothing
Windows  Workspace > Panel Terminal                                       ctrl-c         nothing
Windows  Workspace > Panel Terminal terminalTextSelected                  ctrl-c         workbench.action.terminal.copySelection
Linux    Workspace > Editor                                               ctrl-s         workbench.action.files.save
Linux    Workspace > Editor                                               ctrl-w         workbench.action.closeActiveEditor
Linux    Workspace > Editor                                               ctrl-k ctrl-s  workbench.action.openGlobalKeybindings
Linux    Workspace > Editor                                               ctrl-k ctrl-z  not a command
Linux    Workspace > Editor                                               ctrl-k ctrl-shift-z  not a command
Linux    Workspace > Editor                                               ctrl-f         actions.find
Linux    Workspace > Editor                                               ctrl-a         editor.action.selectAll
Linux    Workspace > Editor                                               ctrl-left      cursorWordLeft
Linux    Workspace > Editor                                               alt-c          toggleFindCaseSensitive
Linux    Workspace > Files                                                delete         moveFileToTrash
Linux    Workspace > Git                                                  ctrl-enter     git.commit
Linux    Workspace > Panel                                                ctrl-c         edit::Copy
Linux    Workspace > Panel Terminal                                       ctrl-p         workbench.action.quickOpen
Linux    Workspace > Panel Terminal                                       ctrl-1         glint.focusEditor
Linux    Workspace > Panel Terminal                                       ctrl-=         workbench.action.zoomIn
Linux    Workspace > Panel Terminal                                       ctrl-shift-p   workbench.action.showCommands
Linux    Workspace > Panel Terminal                                       ctrl-shift-c   workbench.action.terminal.copySelection
Linux    Workspace > Panel Terminal                                       ctrl-s         nothing
Linux    Workspace > Panel Terminal                                       ctrl-w         nothing
Linux    Workspace > Panel Terminal                                       ctrl-k         nothing
Linux    Workspace > Panel Terminal                                       ctrl-c         nothing
Linux    Workspace > Panel Terminal terminalTextSelected                  ctrl-c         nothing
"#;

    /// With Glint's own keys. A real keyboard sends Shift and a symbol as the shifted character.
    #[gpui_kit::test]
    fn the_right_command_answers_a_key(cx: &mut TestAppContext) {
        cx.update(|cx| {
            for platform in Platform::ALL {
                glint_theme::set_platform(platform, cx);
                assert_eq!(install(cx).skipped, [], "{platform}");
                for row in rows(ANSWERS) {
                    let [on, views, keys, want] = row[..] else {
                        panic!("{row:?}")
                    };
                    if system(on) != platform {
                        continue;
                    }
                    let (action, waits) = pressed(views, keys, cx);
                    let got = action.as_ref().map(|action| {
                        let chord = action.as_any().downcast_ref::<ChordNotBound>();
                        let command = cx.global::<CommandHub>().command_for_action(&**action);
                        match chord.map(|chord| chord.elsewhere) {
                            Some(true) => "not a command here",
                            Some(false) => "not a command",
                            None => command.unwrap_or(action.name()),
                        }
                    });
                    let otherwise = if waits { "waits" } else { "nothing" };
                    assert_eq!(got.unwrap_or(otherwise), want, "{row:?}");
                    assert!(got.is_none() || !waits, "{row:?} waits for another key");
                }
            }
            // The person's own keys: a chord does not hold up the terminal's ⌘K, and a key given to
            // Commit works while they write the message.
            glint_theme::set_platform(Platform::Mac, cx);
            let own = r#"[
                { "key": "cmd+k cmd+y", "command": "workbench.action.quickOpen" },
                { "key": "alt+cmd+enter", "command": "git.commit" }
            ]"#;
            glint_base::config::set_keymap_text(own, cx);
            install(cx);
            let (clear, waits) = pressed("Workspace > Panel Terminal", "cmd-k", cx);
            assert!(clear.is_some() && !waits);
            let (commit, _) = pressed("Workspace > Git > Input", "alt-cmd-enter", cx);
            let commit = commit.expect("Commit's own key acts in the message field");
            let command = cx.global::<CommandHub>().command_for_action(&*commit);
            assert_eq!(command, Some("git.commit"));
        });
    }

    /// An editable view may take these keys, whatever keymap the person chose, and the shell keeps
    /// its Ctrl keys all the same.
    #[gpui_kit::test]
    fn every_keymap_leaves_a_view_the_keys_it_may_take(cx: &mut TestAppContext) {
        cx.update(|cx| {
            install(cx);
            let mut found = 0;
            for (preset, platform) in KeymapPreset::ALL
                .iter()
                .flat_map(|preset| Platform::ALL.iter().map(move |on| (*preset, *on)))
            {
                let (planned, _) = plan(&Keymap::new(preset, platform), cx.global::<CommandHub>());
                for (key, taken) in KEYS_FOR_VIEWS {
                    let keys = KeySequence::parse(key).expect(key);
                    let of_the_shell = is_shell_key(keys.first(), platform);
                    let keys = keys.to_gpui();
                    for binding in &planned {
                        if binding.owner == WORKSPACE && binding.keys == keys {
                            let said: Vec<&str> = words(&binding.predicate).collect();
                            assert!(said.contains(&taken), "{platform}: {binding:?}");
                            assert!(
                                !of_the_shell || mentions_terminal(&binding.predicate),
                                "{platform}: {binding:?}"
                            );
                            found += 1;
                        }
                    }
                }
            }
            assert!(
                found > KEYS_FOR_VIEWS.len() * Platform::ALL.len(),
                "{found}"
            );
        });
    }

    /// The `args` of a key name what its command acts on: a tool, an MCP server, an extension.
    /// `tests/agents.rs` presses those of an agent.
    #[gpui_kit::test]
    fn the_args_of_a_key_name_what_its_command_acts_on(cx: &mut TestAppContext) {
        use crate::workspace::dev_tools::{InstallTool, UninstallTool, UpdateTool};
        use crate::workspace::extension_commands::EnableExtension;
        use crate::workspace::mcp::McpRemoveServer;
        let tool = |id: &str| -> gpui_kit::SharedString { id.to_string().into() };
        let rows: [(&str, &str, Box<dyn Action>); 6] = [
            (
                "glint.tools.install",
                r#"{ "tool": " ruff " }"#,
                Box::new(InstallTool { tool: tool("ruff") }),
            ),
            (
                "glint.tools.update",
                r#"{ "tool": "biome" }"#,
                Box::new(UpdateTool {
                    tool: tool("biome"),
                }),
            ),
            (
                "glint.tools.uninstall",
                r#"{ "tool": "taplo" }"#,
                Box::new(UninstallTool {
                    tool: tool("taplo"),
                }),
            ),
            // The Tools tab opens, as from the palette.
            (
                "glint.tools.install",
                r#"{ "tool": "" }"#,
                Box::new(InstallTool::default()),
            ),
            (
                "glint.mcp.removeServer",
                r#"{ "server": "notes" }"#,
                Box::new(McpRemoveServer {
                    server: "notes".into(),
                }),
            ),
            (
                "glint.extensions.enable",
                r#"{ "id": "lua-tools" }"#,
                Box::new(EnableExtension {
                    id: "lua-tools".into(),
                }),
            ),
        ];
        cx.update(|cx| {
            glint_base::config::init_static(cx);
            for (command, args, want) in rows {
                let line = format!(
                    r#"[{{ "key": "ctrl+alt+y", "command": "{command}", "args": {args} }}]"#
                );
                glint_base::config::set_keymap_text(&line, cx);
                assert_eq!(install(cx).skipped, []);
                let (action, _) = pressed("Workspace", "ctrl-alt-y", cx);
                let action = action.unwrap_or_else(|| panic!("{line} runs nothing"));
                assert!(action.partial_eq(&*want), "{line} runs {action:?}");
            }
        });
    }
}
