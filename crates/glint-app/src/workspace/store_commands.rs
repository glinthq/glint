//! Glint's extension store in a window: Install and Update from the store with their progress in
//! the title bar, Stop, the offer to install the TypeScript extension and its Don't Show Again, Try
//! Again when the store could not be reached, and the Glint tab's look at the store.
//!
//! The store's state is app-wide ([`glint_extensions_ui::extensions_store::StoreState`]): an
//! install started in one window shows in every window's title bar and Glint tab, and its servers
//! start in every window, as after Install Extension from Location….

use gpui_kit::{App, Context};
use serde_json::Value;

use super::Workspace;
use super::extensions_window::ExtensionsWindow as _;
use glint_base::config;
use glint_base::notifications::Notification;
use glint_extensions_ui::extensions_store as shop;
pub use glint_extensions_ui::store_install::{RETRY_STORE_COMMAND, SHOW_STORE_COMMAND};

/// The settings key of the offers answered Don't Show Again.
pub const IGNORED_KEY: &str = "glint.extensions.ignoredRecommendations";

/// "Extensions: Install Extension" (VS Code's id).
pub const INSTALL_COMMAND: &str = "workbench.extensions.installExtension";
/// "Extensions: Update Extension".
pub const UPDATE_COMMAND: &str = "glint.extensions.update";
/// "Extensions: Check for Extension Updates" (VS Code's id).
pub const CHECK_UPDATES_COMMAND: &str = "workbench.extensions.action.checkForUpdates";
/// "Extensions: Update All Extensions" (VS Code's id).
pub const UPDATE_ALL_COMMAND: &str = "workbench.extensions.action.updateAllExtensions";
/// Stop, on an install under way (hidden from ⇧⌘P).
pub const STOP_INSTALL_COMMAND: &str = "glint.extensions.stopInstall";
/// Don't Show Again, on an offer (hidden from ⇧⌘P).
pub const IGNORE_RECOMMENDATION_COMMAND: &str = "glint.extensions.ignoreRecommendation";

/// Don't Show Again on the offer of `id`: written to the user's
/// `glint.extensions.ignoredRecommendations`.
pub(crate) fn write_ignored(id: &str, cx: &mut App) -> Result<(), Box<Notification>> {
    let mut ignored: Vec<String> =
        config::layer_value(glint_settings::LayerKind::User, IGNORED_KEY, cx)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
    if !ignored.iter().any(|known| known == id) {
        ignored.push(id.to_string());
    }
    config::write_user_setting(IGNORED_KEY, Value::from(ignored), cx).map_err(|error| {
        Box::new(Notification::error("Cannot write your settings").message(error.to_string()))
    })
}

impl Workspace {
    /// Follows the store: a window shows what an install has done so far in
    /// its title bar and Glint tab, and the notices of the daily check.
    pub(super) fn watch_store(&mut self, cx: &mut Context<Self>) {
        let mut seen = shop::peek(cx).map_or(0, |state| state.generation);
        let watch = cx.observe_global::<shop::StoreState>(move |this, cx| {
            let generation = cx.global::<shop::StoreState>().generation;
            if generation != seen {
                seen = generation;
                this.store_changed(cx);
            }
        });
        self._subscriptions.push(watch);
    }

    /// Whether the extension `id` would be offered for a file here: the
    /// person has not answered Don't Show Again, offers are on, it is not
    /// installed, and it was not offered in this window yet.
    pub(super) fn may_offer(&self, id: &str, cx: &App) -> bool {
        self.folder.host.read(cx).may_offer(id, cx)
    }

    /// Offers the extension `id` (once per window and session): its sentence,
    /// with Install and Don't Show Again. A server that was not found asks
    /// for it (`lsp.rs`); screenshots show it.
    pub fn offer_extension(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(text) = shop::offer_text(id) else {
            return;
        };
        if !self.may_offer(id, cx) {
            return;
        }
        self.lsp_mark_offered(id, cx);
        self.notify(
            Notification::info(text)
                .action_with("Install", INSTALL_COMMAND, id.to_string())
                .secondary_with(
                    "Don't Show Again",
                    IGNORE_RECOMMENDATION_COMMAND,
                    id.to_string(),
                ),
            cx,
        );
    }
}
