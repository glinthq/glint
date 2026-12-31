//! Glint's own extensions in a window: Install Extension from Location…, Uninstall, Disable and
//! Enable, and the buttons of a language server's notification (Try Again on a failed download, the
//! Node.js Install Guide). The store's commands are dispatched here too; their work is in
//! `store_commands.rs`.
//!
//! The extensions are app-wide ([`glint_base::extensions::GlintExtensions`]);
//! every window follows a change to them: its language servers, and the
//! Extensions window and tab when they are open.
//!
//! Disable writes `glint.extensions.disabled`: the user's settings for every
//! project, the project's `.glint/settings.json` for one. Enable takes the id
//! out of both.

use gpui_kit::{Action, Context, SharedString, Window};
use serde_json::Value;

use super::Workspace;
use super::extensions_window::ExtensionsWindow as _;
use super::store_commands::{
    CHECK_UPDATES_COMMAND, IGNORE_RECOMMENDATION_COMMAND, INSTALL_COMMAND, RETRY_STORE_COMMAND,
    SHOW_STORE_COMMAND, STOP_INSTALL_COMMAND, UPDATE_ALL_COMMAND, UPDATE_COMMAND,
};
use super::store_reviews::{
    DELETE_REVIEW_COMMAND, MORE_REVIEWS_COMMAND, REPORT_REVIEW_COMMAND, RETRY_REVIEW_COMMAND,
    SHOW_REVIEWS_COMMAND, SIGN_IN_COMMAND, SIGN_OUT_COMMAND, WRITE_REVIEW_COMMAND,
};
use glint_base::actions::ShowExtensions;
use glint_base::config;
use glint_base::extensions::{self, DISABLED_KEY};
use glint_base::notifications::Notification;
use glint_extensions_ui::extensions_picker::OpenVsxInstalls;

/// A store command with an extension's id (empty: none): Show Extension Store, Install, Update, and
/// the buttons Stop, Try Again and Don't Show Again.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = extensions, no_json)]
pub struct StoreCommand {
    /// The command's id (`workbench.extensions.installExtension`).
    pub command: SharedString,
    /// The extension's id (empty: none).
    pub id: SharedString,
}

/// `workbench.extensions.uninstallExtension`: uninstalls the extension `id`;
/// with none, shows the Extensions view with `@installed `.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = extensions, no_json)]
pub struct UninstallExtension {
    /// The extension's id (empty: none).
    pub id: SharedString,
}

/// `glint.extensions.disable`: turns the extension `id` off, for every
/// project (`scope` `user`, the default) or this one (`project`); with no id,
/// shows the Extensions view with `@enabled `.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = extensions, no_json)]
pub struct DisableExtension {
    /// The extension's id (empty: none).
    pub id: SharedString,
    /// `user` or `project` (empty: `user`).
    pub scope: SharedString,
}

/// `glint.extensions.enable`: turns the extension `id` on again, in both
/// lists; with none, shows the Extensions view with `@disabled `.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = extensions, no_json)]
pub struct EnableExtension {
    /// The extension's id (empty: none).
    pub id: SharedString,
}

/// `glint.extensions.retryDownload`: Try Again on the failed download of the
/// extension `id`.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = extensions, no_json)]
pub struct RetryDownload {
    /// The extension's id.
    pub id: SharedString,
}

pub use glint_base::extensions::{ENABLE_COMMAND, NODE_GUIDE_COMMAND, RETRY_COMMAND};

gpui_kit::actions!(
    extensions,
    [
        /// "Extensions: Install Extension from Location...": a folder with a
        /// `glint-extension.json`.
        InstallFromLocation,
        /// The Install Guide of "<server> needs Node.js." (a notification's
        /// button).
        NodeInstallGuide,
        /// "Extensions: Check for Extension Updates".
        CheckForUpdates,
        /// "Extensions: Update All Extensions".
        UpdateAllExtensions,
    ]
);

/// "Extensions: Install Extension from Location..." (VS Code's id).
pub const INSTALL_FROM_LOCATION_COMMAND: &str =
    "workbench.extensions.action.installExtensionFromLocation";
/// "Extensions: Uninstall Extension" (VS Code's id).
pub const UNINSTALL_COMMAND: &str = "workbench.extensions.uninstallExtension";
/// "Extensions: Disable Extension".
pub const DISABLE_COMMAND: &str = "glint.extensions.disable";
/// Where Disable writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The user's settings: every project.
    User,
    /// The project's `.glint/settings.json`: this project.
    Project,
}

impl Scope {
    /// The scope a command's argument names (`user` when it names none).
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "" | "user" => Some(Scope::User),
            "project" => Some(Scope::Project),
            _ => None,
        }
    }
}

/// The extension commands, owned by the workspace (see `command_lists.rs`).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    let actions: Vec<(&'static str, Box<dyn Action>)> = vec![
        (INSTALL_FROM_LOCATION_COMMAND, Box::new(InstallFromLocation)),
        (UNINSTALL_COMMAND, Box::new(UninstallExtension::default())),
        (DISABLE_COMMAND, Box::new(DisableExtension::default())),
        (ENABLE_COMMAND, Box::new(EnableExtension::default())),
        (RETRY_COMMAND, Box::new(RetryDownload::default())),
        (NODE_GUIDE_COMMAND, Box::new(NodeInstallGuide)),
        (CHECK_UPDATES_COMMAND, Box::new(CheckForUpdates)),
        (UPDATE_ALL_COMMAND, Box::new(UpdateAllExtensions)),
    ];
    actions
        .into_iter()
        .chain(
            [
                SHOW_STORE_COMMAND,
                INSTALL_COMMAND,
                UPDATE_COMMAND,
                STOP_INSTALL_COMMAND,
                RETRY_STORE_COMMAND,
                IGNORE_RECOMMENDATION_COMMAND,
                SIGN_IN_COMMAND,
                SIGN_OUT_COMMAND,
                WRITE_REVIEW_COMMAND,
                SHOW_REVIEWS_COMMAND,
                DELETE_REVIEW_COMMAND,
                REPORT_REVIEW_COMMAND,
                RETRY_REVIEW_COMMAND,
                MORE_REVIEWS_COMMAND,
            ]
            .map(|command| {
                (
                    command,
                    Box::new(StoreCommand {
                        command: command.into(),
                        id: SharedString::default(),
                    }) as Box<dyn Action>,
                )
            }),
        )
        .collect()
}

/// The action of the extension command `command` with `args` (a key
/// binding's: `{"id": "typescript", "scope": "project"}`). `None` for another
/// command, or without an id.
pub fn action_with(command: &str, args: &Value) -> Option<Box<dyn Action>> {
    let text = |key: &str| -> SharedString {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
            .into()
    };
    // Report is about a review, the others about an extension.
    let id = text(if command == REPORT_REVIEW_COMMAND {
        "review"
    } else {
        "id"
    });
    if id.is_empty() {
        return None;
    }
    Some(match command {
        UNINSTALL_COMMAND => Box::new(UninstallExtension { id }),
        DISABLE_COMMAND => Box::new(DisableExtension {
            id,
            scope: text("scope"),
        }),
        ENABLE_COMMAND => Box::new(EnableExtension { id }),
        RETRY_COMMAND => Box::new(RetryDownload { id }),
        SHOW_STORE_COMMAND
        | INSTALL_COMMAND
        | UPDATE_COMMAND
        | STOP_INSTALL_COMMAND
        | RETRY_STORE_COMMAND
        | IGNORE_RECOMMENDATION_COMMAND
        | WRITE_REVIEW_COMMAND
        | SHOW_REVIEWS_COMMAND
        | DELETE_REVIEW_COMMAND
        | RETRY_REVIEW_COMMAND
        | MORE_REVIEWS_COMMAND
        | REPORT_REVIEW_COMMAND => Box::new(StoreCommand {
            command: SharedString::from(command.to_string()),
            id,
        }),
        _ => return None,
    })
}

/// Disables the extension `id` in `scope` for a window of the project `root`, or enables it
/// (`None`): writes `glint.extensions.disabled`; the windows follow. What went wrong comes
/// back for the window to say.
pub(crate) fn write_disabled(
    id: &str,
    scope: Option<Scope>,
    root: Option<std::path::PathBuf>,
    cx: &mut gpui_kit::App,
) -> Result<(), Box<Notification>> {
    let installed = extensions::glint_extensions(cx)
        .iter()
        .any(|listed| listed.record.id == id);
    if !installed {
        return Err(Box::new(
            Notification::error(format!("No extension \"{id}\" is installed"))
                .message("Extensions: Show Installed Extensions lists them."),
        ));
    }
    let name = extension_name(id, cx);
    let off = extensions::disabled(cx);
    // This window's project's own list (the settings follow the project
    // opened last).
    let project_list: Vec<String> = root
        .as_deref()
        .and_then(|root| config::project_layer_value(root, DISABLED_KEY, cx))
        .and_then(|value| value.as_array().cloned())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let with = |list: &[String]| -> Value {
        let mut list: Vec<String> = list.iter().filter(|off| *off != id).cloned().collect();
        list.push(id.to_string());
        Value::from(list)
    };
    let without = |list: &[String]| -> Value {
        Value::from(
            list.iter()
                .filter(|off| *off != id)
                .cloned()
                .collect::<Vec<_>>(),
        )
    };
    let result = match scope {
        Some(Scope::User) => config::write_user_setting(DISABLED_KEY, with(&off.user), cx),
        Some(Scope::Project) => match &root {
            None => Err(anyhow::anyhow!(
                "Disabling for one project needs a folder open."
            )),
            Some(root) => {
                config::write_project_setting(root, DISABLED_KEY, with(&project_list), cx)
            }
        },
        None => {
            let mut result = Ok(());
            if off.user.iter().any(|off| off == id) {
                result = config::write_user_setting(DISABLED_KEY, without(&off.user), cx);
            }
            if result.is_ok()
                && let Some(root) = &root
                && project_list.iter().any(|off| off == id)
            {
                result =
                    config::write_project_setting(root, DISABLED_KEY, without(&project_list), cx);
            }
            result
        }
    };
    match result {
        Ok(()) => {
            extensions::follow_disabled(cx);
            // Every window on this project follows, this one included,
            // through `watch_glint_extensions`.
            extensions::disabled_changed(cx);
            Ok(())
        }
        Err(error) => {
            let verb = if scope.is_some() { "disable" } else { "enable" };
            Err(Box::new(
                Notification::error(format!("Cannot {verb} {name}")).message(error.to_string()),
            ))
        }
    }
}

impl Workspace {
    /// Follows Glint's own extensions: read at start, installed, linked or
    /// uninstalled in any window, this window's servers and Installed tab
    /// follow.
    pub(super) fn watch_glint_extensions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut seen = cx
            .try_global::<extensions::GlintExtensions>()
            .map_or(0, |state| state.generation);
        self.lsp_extensions_changed(cx);
        self.watch_store(cx);
        let observed = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let generation = cx.global::<extensions::GlintExtensions>().generation;
            if generation != seen {
                seen = generation;
                this.lsp_extensions_changed(cx);
                this.extensions_list_changed(cx);
                // What this window's project turns off may have changed.
                this.apply_editor_options(cx);
                this.file_views_changed(window, cx);
                if glint_base::panel::active(cx) {
                    this.panel_settings_changed(window, cx);
                }
            }
        };
        let watch = cx.observe_global_in::<extensions::GlintExtensions>(window, observed);
        self._subscriptions.push(watch);
        let installs =
            cx.observe_global::<OpenVsxInstalls>(|this, cx| this.openvsx_installs_changed(cx));
        self._subscriptions.push(installs);
    }

    /// Adds the extension commands' handlers to the workspace's root element.
    pub(super) fn glint_extensions_listeners(
        &self,
        root: gpui_kit::Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        use gpui_kit::InteractiveElement as _;
        let id = |id: &SharedString| Some(id.to_string()).filter(|id| !id.is_empty());
        root.on_action(cx.listener(|this, _: &InstallFromLocation, window, cx| {
            this.install_extension_from_location(window, cx)
        }))
        .on_action(cx.listener(|_, _: &NodeInstallGuide, _, cx| {
            cx.open_url(glint_extensions_ui::dev_tools::NODE_GUIDE)
        }))
        .on_action(
            cx.listener(move |this, action: &UninstallExtension, window, cx| {
                this.run_extension_command(
                    UNINSTALL_COMMAND,
                    id(&action.id).as_deref(),
                    None,
                    window,
                    cx,
                );
            }),
        )
        .on_action(
            cx.listener(move |this, action: &DisableExtension, window, cx| {
                this.run_extension_command(
                    DISABLE_COMMAND,
                    id(&action.id).as_deref(),
                    Some(&action.scope),
                    window,
                    cx,
                );
            }),
        )
        .on_action(
            cx.listener(move |this, action: &EnableExtension, window, cx| {
                this.run_extension_command(
                    ENABLE_COMMAND,
                    id(&action.id).as_deref(),
                    None,
                    window,
                    cx,
                );
            }),
        )
        .on_action(
            cx.listener(move |this, action: &RetryDownload, window, cx| {
                this.run_extension_command(
                    RETRY_COMMAND,
                    id(&action.id).as_deref(),
                    None,
                    window,
                    cx,
                );
            }),
        )
        .on_action(cx.listener(|this, _: &ShowExtensions, window, cx| {
            this.show_extensions(None, window, cx)
        }))
        .on_action(cx.listener(|this, _: &CheckForUpdates, window, cx| {
            this.run_extension_command(CHECK_UPDATES_COMMAND, None, None, window, cx);
        }))
        .on_action(cx.listener(|this, _: &UpdateAllExtensions, window, cx| {
            this.run_extension_command(UPDATE_ALL_COMMAND, None, None, window, cx);
        }))
        .on_action(cx.listener(move |this, action: &StoreCommand, window, cx| {
            this.run_extension_command(
                &action.command,
                id(&action.id).as_deref(),
                None,
                window,
                cx,
            );
        }))
    }

    /// The snippets of `language` this window offers (Insert Snippet): not those of the extensions
    /// its project turns off.
    pub fn offered_snippets(
        &self,
        language: &str,
        cx: &gpui_kit::App,
    ) -> Vec<std::sync::Arc<glint_editor::Snippet>> {
        let hidden = extensions::hidden_in(self.root(cx).as_deref(), cx);
        glint_editor::snippets_for(language, cx)
            .into_iter()
            .filter(|snippet| !snippet.is_hidden(&hidden))
            .collect()
    }

    /// The extensions' color themes this window offers in Color Theme…, by
    /// name.
    pub fn offered_color_themes(&self, cx: &mut gpui_kit::App) -> Vec<String> {
        extensions::color_themes_for(self.root(cx).as_deref(), cx)
            .into_iter()
            .map(|theme| theme.label)
            .collect()
    }
}

/// The Open VSX extensions being installed now.
pub(super) fn openvsx_installs(cx: &gpui_kit::App) -> std::collections::BTreeSet<String> {
    cx.try_global::<OpenVsxInstalls>()
        .map(|installs| installs.0.clone())
        .unwrap_or_default()
}

/// The name of the Glint extension `id`, as its manifest gives it (its id
/// for one that does not read).
pub(super) fn extension_name(id: &str, cx: &gpui_kit::App) -> String {
    extensions::glint_extensions(cx)
        .iter()
        .find(|listed| listed.record.id == id)
        .and_then(|listed| listed.extension.as_ref().ok())
        .map_or_else(
            || id.to_string(),
            |installed| installed.manifest.name.clone(),
        )
}
