//! The tools Glint's code drives, which come as extensions, in a window: the commands and
//! notification buttons that install, update and uninstall a tool's extension, what waited for one
//! (a Format Document), looking for Node.js, and following what the installed extensions give: the
//! tools' programs and the formatters.
//!
//! A format that says a tool is missing offers to install it. Only that
//! notification's button makes the format wait for the install, and it runs
//! then only if the text is still the one it was asked for: an install from
//! the Glint tab, ⇧⌘P or a key binding formats nothing. A format that says an
//! extension is turned off offers to enable it, and runs the same way.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

use glint_editor::Document;
use glint_extensions::tools::Tool;
use glint_platform::Platform;
use gpui_kit::{
    Action, App, AppContext as _, Context, Entity, SharedString, Subscription, WeakEntity, Window,
};

use super::Workspace;
use super::extension_commands::ENABLE_COMMAND;
use super::extensions_window::ExtensionsWindow as _;
use glint_base::extensions;
use glint_base::formatters::Formatter;
use glint_extensions_ui::dev_tools::DevTools;
pub use glint_extensions_ui::dev_tools::{INSTALL_COMMAND, SHOW_TOOLS_COMMAND};
use glint_extensions_ui::extensions_store as shop;
use glint_project_host::project_host::ProjectHost;
use glint_tabs::items::editor::EditorItem;

gpui_kit::actions!(
    dev_tools,
    [
        /// "Extensions: Show Tools": the Glint tab.
        ShowTools,
    ]
);

/// `glint.tools.install`: installs the extension of the tool `tool` (its id:
/// `prettier`, `biome`, `ruff`); with none, the view with `@store`.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = dev_tools, no_json)]
pub struct InstallTool {
    /// The tool's id (empty: none).
    pub tool: SharedString,
}

/// `glint.tools.update`: updates the extension of the tool `tool`; with none,
/// the view with `@updates`.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = dev_tools, no_json)]
pub struct UpdateTool {
    /// The tool's id (empty: none).
    pub tool: SharedString,
}

/// `glint.tools.uninstall`: uninstalls the extension of the tool `tool`; with
/// none, the view with `@installed`.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = dev_tools, no_json)]
pub struct UninstallTool {
    /// The tool's id (empty: none).
    pub tool: SharedString,
}

/// "Tools: Update Tool".
pub const UPDATE_COMMAND: &str = "glint.tools.update";

/// "Tools: Uninstall Tool".
pub const UNINSTALL_COMMAND: &str = "glint.tools.uninstall";

/// The tool commands, owned by the workspace (see `command_lists.rs`).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        (SHOW_TOOLS_COMMAND, Box::new(ShowTools)),
        (INSTALL_COMMAND, Box::new(InstallTool::default())),
        (UPDATE_COMMAND, Box::new(UpdateTool::default())),
        (UNINSTALL_COMMAND, Box::new(UninstallTool::default())),
    ]
}

/// The action of the tool command `command` for the tool `id` (a key
/// binding's `args`: `{ "tool": "prettier" }`). `None` for another command.
pub fn action_with(command: &str, id: &str) -> Option<Box<dyn Action>> {
    let tool: SharedString = id.to_string().into();
    Some(match command {
        INSTALL_COMMAND => Box::new(InstallTool { tool }),
        UPDATE_COMMAND => Box::new(UpdateTool { tool }),
        UNINSTALL_COMMAND => Box::new(UninstallTool { tool }),
        _ => return None,
    })
}

/// A format that said a tool is missing: its text's version, and what it
/// formats.
struct Waiting {
    document: WeakEntity<Document>,
    range: Option<Range<usize>>,
    version: u64,
}

/// The workspace's part of the tools.
#[derive(Default)]
pub(super) struct DevToolsState {
    /// The last format that offered to install each tool.
    offered: HashMap<Tool, Waiting>,
    /// Formats whose notification's Install button was clicked: each runs
    /// once its tool is in place.
    waiting: HashMap<Tool, Waiting>,
    /// The formats that said an extension is turned off, by the number their
    /// notice's Enable button carries, with the formatter picked for each.
    off_offered: HashMap<u64, (Waiting, Option<Formatter>)>,
    /// The next such number.
    next_off_offer: u64,
    _watch: Vec<Subscription>,
}

/// The formatter a tool is.
pub(crate) fn formatter_of(tool: Tool) -> Formatter {
    match tool {
        Tool::Prettier => Formatter::Prettier,
        Tool::Biome => Formatter::Biome,
        Tool::Ruff => Formatter::Ruff,
    }
}

impl Workspace {
    /// Where `glint_lint` looks for programs besides the project, with the
    /// tools the extensions give this window's folder.
    pub(super) fn tool_places(&self, cx: &App) -> glint_lint::Places {
        self.folder.host.read(cx).tool_places(cx)
    }

    /// Another project is open: its own settings may turn extensions off
    /// (`Workspace::set_project`, before its files are looked up).
    pub(super) fn tools_project_changed(&mut self, cx: &mut Context<Self>) {
        self.follow_given(cx);
    }

    /// Looks for Node.js, which a program that runs with it needs (the Glint
    /// tab, its Check Again).
    pub fn check_node(&mut self, cx: &mut Context<Self>) {
        let places = self.tool_places(cx);
        look_for_node(places, cx);
    }

    /// Follows what the extensions give from now on (`Workspace::new`): an
    /// install, update, uninstall or Disable in any window has the files here
    /// looked up again, and what waited for a tool runs once it is there.
    pub(super) fn watch_tools(&mut self, cx: &mut Context<Self>) {
        self.tooling.dev_tools._watch = vec![
            cx.observe_global::<extensions::GlintExtensions>(|this, cx| {
                this.follow_given(cx);
                this.follow_waiting(cx);
            }),
            // An install that failed or was stopped.
            cx.observe_global::<shop::StoreState>(|this, cx| this.follow_waiting(cx)),
            cx.observe_global::<DevTools>(|this, cx| this.store_view_changed(cx)),
        ];
    }

    /// What the extensions give may have changed: the folder's host looks again
    /// ([`ProjectHost::follow_given`]), and what the tooltip knows goes with it.
    pub(super) fn follow_given(&mut self, cx: &mut Context<Self>) {
        let host = self.folder.host.clone();
        self.follow_given_of(&host, cx);
    }

    /// `host` takes what the extensions give its folder now.
    pub(super) fn follow_given_of(&mut self, host: &Entity<ProjectHost>, cx: &mut Context<Self>) {
        if host.update(cx, |host, cx| host.follow_given(cx)) {
            self.format_settings_changed();
            cx.notify();
        }
    }

    /// The host of the folder `waiting`'s file is in (a guest folder's file is formatted with its
    /// own folder's tools); the window's own when the file is gone.
    fn host_of_waiting(&self, waiting: &Waiting, cx: &App) -> Entity<ProjectHost> {
        match waiting.document.upgrade() {
            Some(document) => self.host_of_document(&document, cx),
            None => self.folder.host.clone(),
        }
    }

    /// What waited for a tool runs once its extension gives it; it is
    /// dropped when the install ended without it.
    fn follow_waiting(&mut self, cx: &mut Context<Self>) {
        let waiting: Vec<Tool> = self.tooling.dev_tools.waiting.keys().copied().collect();
        for tool in waiting {
            let installing =
                shop::peek(cx).is_some_and(|state| state.installing.contains_key(tool.id()));
            if installing {
                continue;
            }
            // The install ended, which this may hear before the extensions'
            // list does.
            let Some(host) = self
                .tooling
                .dev_tools
                .waiting
                .get(&tool)
                .map(|waiting| self.host_of_waiting(waiting, cx))
            else {
                continue;
            };
            self.follow_given_of(&host, cx);
            if host.read(cx).gives_tool(tool.id()) {
                self.run_waiting(tool, cx);
            } else {
                self.tooling.dev_tools.waiting.remove(&tool);
            }
        }
    }

    /// Notes that the format of `document` (its `range`, at `version`) said
    /// `tool` is missing and offered to install it: the offer's button makes
    /// it wait for the install.
    pub(super) fn offer_tool(
        &mut self,
        tool: Tool,
        document: WeakEntity<Document>,
        range: Option<Range<usize>>,
        version: u64,
    ) {
        self.tooling.dev_tools.offered.insert(
            tool,
            Waiting {
                document,
                range,
                version,
            },
        );
    }

    /// Notes that the format of `document` (its `range`, at `version`, with
    /// `chosen` picked for it) said an extension is turned off: the number its
    /// notice's Enable button carries.
    pub(super) fn offer_enable(
        &mut self,
        document: WeakEntity<Document>,
        range: Option<Range<usize>>,
        version: u64,
        chosen: Option<Formatter>,
    ) -> u64 {
        let waiting = Waiting {
            document,
            range,
            version,
        };
        self.tooling.dev_tools.next_off_offer += 1;
        let offer = self.tooling.dev_tools.next_off_offer;
        self.tooling
            .dev_tools
            .off_offered
            .insert(offer, (waiting, chosen));
        offer
    }

    /// A notification's Enable button: `extension` is turned on, and the format that said it is off
    /// runs, as after Install.
    fn enable_offered(
        &mut self,
        extension: &str,
        waiting: Waiting,
        chosen: Option<Formatter>,
        cx: &mut Context<Self>,
    ) {
        // Turned on for the folder of the file that was formatted, which a guest file's window does
        // not have as its own.
        let host = self.host_of_waiting(&waiting, cx);
        let root = host
            .read(cx)
            .root()
            .map(Path::to_path_buf)
            .or_else(|| self.root(cx));
        if let Err(notification) =
            super::extension_commands::write_disabled(extension, None, root.clone(), cx)
        {
            self.notify(*notification, cx);
        }
        // Still off (a setting could not be written): that was said.
        let off = extensions::disabled_for(root.as_deref(), cx);
        if !off.contains(extension) {
            self.run_format(waiting, chosen, cx);
        }
    }

    /// A notification's Install button for `tool`: the format that offered it
    /// waits for the install, which starts; with the tool already there (from
    /// the Glint tab meanwhile), the format runs at once.
    fn install_offered(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let host = match self.tooling.dev_tools.offered.remove(&tool) {
            Some(offered) => {
                let host = self.host_of_waiting(&offered, cx);
                self.tooling.dev_tools.waiting.insert(tool, offered);
                host
            }
            None => self.folder.host.clone(),
        };
        self.follow_given_of(&host, cx);
        if host.read(cx).gives_tool(tool.id()) {
            self.run_waiting(tool, cx);
        } else {
            self.install_from_store(tool.id(), true, cx);
        }
    }

    /// Runs the format that waited for `tool`, with it.
    fn run_waiting(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if let Some(waiting) = self.tooling.dev_tools.waiting.remove(&tool) {
            self.run_format(waiting, Some(formatter_of(tool)), cx);
        }
    }

    /// Runs `waiting`'s format with `chosen`, if its text is still the one it
    /// was asked for.
    fn run_format(&mut self, waiting: Waiting, chosen: Option<Formatter>, cx: &mut Context<Self>) {
        let Some(document) = waiting.document.upgrade() else {
            return;
        };
        // Typed meanwhile: the person has moved on from that format.
        if document.read(cx).version() != waiting.version {
            return;
        }
        let editor = self
            .items_of::<EditorItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).document(cx) == document)
            .map(|item| item.read(cx).editor().clone());
        if let Some(editor) = editor {
            self.format_asked(&editor, waiting.range, chosen, cx);
        }
    }

    /// "Extensions: Show Tools": the view on Glint's store, the whole list,
    /// with `tool`'s extension selected and its page
    /// opened when one is given.
    pub fn show_tools(&mut self, tool: Option<Tool>, window: &mut Window, cx: &mut Context<Self>) {
        self.show_store(tool.map(Tool::id), window, cx);
        self.check_node(cx);
    }

    /// A notification's button with a tool command: an Install button runs
    /// the format that offered it once the tool is in place, and so does the
    /// Enable button of a turned-off extension.
    pub fn run_tool_button(
        &mut self,
        command: &str,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // An Enable button of a format's notice: "<extension>#<offer>" (an
        // extension's id has no `#`).
        if command == ENABLE_COMMAND
            && let Some((extension, offer)) = id.and_then(|id| id.split_once('#'))
        {
            match offer
                .parse()
                .ok()
                .and_then(|offer| self.tooling.dev_tools.off_offered.remove(&offer))
            {
                Some((waiting, chosen)) => self.enable_offered(extension, waiting, chosen, cx),
                // Its format ran already: only enabled.
                None => self.set_extension_disabled(extension, None, cx),
            }
            return true;
        }
        match (command, id.and_then(Tool::from_id)) {
            (INSTALL_COMMAND, Some(tool)) => {
                self.install_offered(tool, cx);
                true
            }
            _ => self.run_tool_command(command, id, window, cx),
        }
    }

    /// Runs a tool command with the tool `id` (a key binding's `args`): the
    /// tool's extension is installed, updated or uninstalled; with none or an
    /// unknown one, the view with the filter of what the command acts on.
    pub fn run_tool_command(
        &mut self,
        command: &str,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tool = id.and_then(Tool::from_id);
        match (command, tool) {
            (SHOW_TOOLS_COMMAND, tool) => self.show_tools(tool, window, cx),
            (INSTALL_COMMAND | UPDATE_COMMAND, Some(tool)) => {
                self.install_from_store(tool.id(), true, cx)
            }
            (UNINSTALL_COMMAND, Some(tool)) => {
                self.uninstall_glint_extension(tool.id().to_string(), cx)
            }
            (INSTALL_COMMAND, None) => self.show_tools(None, window, cx),
            (UPDATE_COMMAND, None) => self.show_extensions(Some("@updates "), window, cx),
            (UNINSTALL_COMMAND, None) => self.show_extensions(Some("@installed "), window, cx),
            _ => return false,
        }
        true
    }

    /// Adds the tool commands' handlers to the workspace's root element.
    pub(super) fn dev_tools_listeners(
        &self,
        root: gpui_kit::Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        use gpui_kit::InteractiveElement as _;
        let id = |tool: &SharedString| Some(tool.to_string()).filter(|id| !id.is_empty());
        root.on_action(
            cx.listener(|this, _: &ShowTools, window, cx| this.show_tools(None, window, cx)),
        )
        .on_action(cx.listener(move |this, action: &InstallTool, window, cx| {
            this.run_tool_command(INSTALL_COMMAND, id(&action.tool).as_deref(), window, cx);
        }))
        .on_action(cx.listener(move |this, action: &UpdateTool, window, cx| {
            this.run_tool_command(UPDATE_COMMAND, id(&action.tool).as_deref(), window, cx);
        }))
        .on_action(
            cx.listener(move |this, action: &UninstallTool, window, cx| {
                this.run_tool_command(UNINSTALL_COMMAND, id(&action.tool).as_deref(), window, cx);
            }),
        )
    }
}

/// Looks for Node.js in `places` and the PATH, in the background (the Glint tab, its Check
/// Again), in any window.
pub(crate) fn look_for_node(places: glint_lint::Places, cx: &mut App) {
    if cx.try_global::<DevTools>().is_some_and(|state| state.fixed) {
        return;
    }
    let task = cx.background_spawn(async move {
        glint_lint::prettier::find_node(&places.path(), Platform::native()).is_some()
    });
    cx.spawn(async move |cx| {
        let found = task.await;
        cx.update(|cx| cx.default_global::<DevTools>().node = Some(found));
    })
    .detach();
}
