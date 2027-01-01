//! The Extensions view, its pages and the extension commands, for any window. What a window does
//! with them is the same in a project window and in the Agents window: one implementation,
//! [`ExtensionsWindow`]. A window gives where its lists and pages are, how it shows the view and a
//! page, and what it tells.

use std::path::PathBuf;
use std::rc::Rc;

use glint_extensions::glint::System;
use glint_extensions::glint::manifest::FormatterProgram;
use glint_extensions::store::{self, Time};
use gpui_kit::{App, AppContext as _, Context, Entity, WeakEntity, Window};

use super::extension_commands::{
    self, DISABLE_COMMAND, ENABLE_COMMAND, INSTALL_FROM_LOCATION_COMMAND, NODE_GUIDE_COMMAND,
    RETRY_COMMAND, Scope, UNINSTALL_COMMAND, extension_name, openvsx_installs, write_disabled,
};
use super::store_commands::{
    CHECK_UPDATES_COMMAND, IGNORE_RECOMMENDATION_COMMAND, INSTALL_COMMAND, RETRY_STORE_COMMAND,
    SHOW_STORE_COMMAND, STOP_INSTALL_COMMAND, UPDATE_ALL_COMMAND, UPDATE_COMMAND, write_ignored,
};
use glint_base::extensions;
use glint_base::notifications::Notification;
use glint_extensions_ui::extensions_picker::{ExtensionRef, ExtensionsHost, ExtensionsOutcome};
use glint_extensions_ui::extensions_store as shop;
use glint_extensions_ui::extensions_store::{LOOK_EVERY, select_in_store};
use glint_extensions_ui::store_install::{Asker, Why, install_from_store};
use glint_tabs::items::extension_page::ExtensionPage;
use glint_tabs::items::extensions::ExtensionsList;

/// A window that shows the Extensions view and pages and runs the extension commands.
pub(crate) trait ExtensionsWindow: Sized + 'static {
    /// Says `notification` in this window.
    fn ext_notify(&mut self, notification: Notification, cx: &mut Context<Self>);

    /// The project whose settings turn extensions off, when there is one.
    fn ext_root(&self, cx: &App) -> Option<PathBuf>;

    /// Every Extensions list this window shows (its view, its window).
    fn ext_lists(&self, cx: &App) -> Vec<Entity<ExtensionsList>>;

    /// The extension pages this window has open.
    fn ext_pages(&self, cx: &App) -> Vec<Entity<ExtensionPage>>;

    /// The Extensions view, when it is open.
    fn ext_view(&self, cx: &App) -> Option<Entity<ExtensionsList>>;

    /// The Extensions window over this window, when it is open.
    fn ext_window_list(&self) -> Option<&Entity<ExtensionsList>>;

    /// Opens the Extensions window with `text` in its field (or closes it when open).
    fn ext_open_window(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>);

    /// Shows the Extensions view, the keyboard in its field, which takes `text` when given.
    fn ext_show_view(&mut self, text: Option<&str>, window: &mut Window, cx: &mut Context<Self>);

    /// Opens `extension`'s page, as a preview or to stay.
    fn ext_open_page(
        &mut self,
        extension: ExtensionRef,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// Looks for Node.js (the Glint tab, its Check Again).
    fn ext_check_node(&mut self, cx: &mut Context<Self>);

    /// Downloads again what the extension `id`'s servers need.
    fn ext_retry_download(&mut self, id: &str, cx: &mut Context<Self>);

    /// What an install from the store is doing, for the title bar (`None`: nothing).
    fn ext_store_activity(&mut self, activity: Option<String>, cx: &mut Context<Self>);

    /// Removes the notices titled `title` (an offer answered).
    fn ext_dismiss_titled(&mut self, title: &str, cx: &mut Context<Self>);

    /// The theme picker at `list`, with `name` typed.
    fn ext_choose_theme(
        &mut self,
        list: glint_pickers::theme_picker::ThemeList,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// Insert Snippet in the editor in front.
    fn ext_insert_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// Insert Snippet in the editor used last.
    fn ext_insert_snippet_in_last_editor(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// The extensions changed: this window's servers follow. Returns whether they changed.
    fn ext_servers_changed(&mut self, cx: &mut Context<Self>) -> bool;

    /// Restarts the servers of the extension `id` (its folder was read again).
    fn ext_restart_extension(&mut self, id: &str, cx: &mut Context<Self>);
    /// A connector's Install: its settings' form first when it has any.
    fn ext_install_connector(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>);
    /// Opens the token dialog for `server` in this window (a token-only connector was
    /// just installed).
    fn ext_ask_token(&mut self, server: &str, cx: &mut Context<Self>);
    /// MCP Servers with `server` selected (an installed connector's gear).
    fn ext_show_mcp_server(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>);
    /// A registry server's review, before it is installed.
    fn ext_review_registry_server(
        &mut self,
        server: glint_agent::mcp::registry::RegistryServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    /// Removes the person's server `name` (an installed registry server's gear).
    fn ext_remove_mcp_server(&mut self, name: &str, cx: &mut Context<Self>);
    /// Runs a command of the store's sign-in and reviews with the extension or, for Report, the
    /// review `id`. Returns whether `command` is one.
    fn ext_review_command(
        &mut self,
        command: &str,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool;

    /// The store's state changed: the title bar, an open Glint tab and the
    /// notices waiting follow.
    fn store_changed(&mut self, cx: &mut Context<Self>) {
        let activity = shop::peek(cx).and_then(|state| {
            state
                .installing
                .values()
                .find(|installing| installing.asked)
                .map(|installing| {
                    format!(
                        "{} · Downloading {}",
                        installing.title,
                        shop::progress_text(installing.received, installing.total)
                    )
                })
        });
        self.ext_store_activity(activity, cx);
        let notices = std::mem::take(&mut shop::state(cx).notices);
        for notice in notices {
            self.ext_notify(notice, cx);
        }
        self.store_view_changed(cx);
        cx.notify();
    }

    /// The Glint tab opened: the store is asked for its index, at most once
    /// an hour (`force`: Try Again). With an index already kept, that one is
    /// shown at once.
    fn store_tab_opened(&mut self, force: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(root) = extensions::glint_extensions_dir(cx) else {
            return;
        };
        let state = shop::state(cx);
        if state.loading {
            return;
        }
        let fresh = state
            .looked_at
            .is_some_and(|at| now.saturating_duration_since(at) < LOOK_EVERY);
        if fresh && !force && state.lookup.is_some() {
            shop::read_stats(cx);
            return;
        }
        let store_source = state.store.clone();
        state.loading = true;
        if state.lookup.is_none() {
            state.lookup = store::kept(&store_source, &root, Time::now());
        }
        shop::changed(cx);
        let task = cx.background_spawn(async move {
            let lookup = store::refresh(&store_source, &root, Time::now());
            let stats = shop::stats_after(&store_source, &lookup);
            (lookup, stats)
        });
        cx.spawn(async move |_, cx| {
            let (lookup, stats) = task.await;
            cx.update(|cx| {
                let now = cx.background_executor().now();
                let state = shop::state(cx);
                state.loading = false;
                state.looked_at = Some(now);
                state.lookup = Some(lookup);
                shop::keep_stats(stats, cx);
                shop::changed(cx);
                glint_extensions_ui::extension_updates::index_changed(cx);
            });
        })
        .detach();
    }

    /// "Extensions: Show Extension Store", Show Tools, a notification's Review: the Extensions view
    /// with `@store`; with an id (Review, a tool's Show Tools), its row selected and its page
    /// opened.
    fn show_store(
        &mut self,
        id: Option<&str>,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        select_in_store(id, cx);
        self.ext_show_view(Some("@store "), window, cx);
        if let Some(id) = id {
            if let Some(view) = self.ext_view(cx) {
                view.update(cx, |view, cx| view.show_store_row(id, cx));
            }
            self.ext_open_page(
                glint_extensions_ui::extensions_picker::ExtensionRef::Glint(id.to_string()),
                false,
                window,
                cx,
            );
        }
        self.store_tab_opened(false, cx);
        self.store_view_changed(cx);
    }

    /// `glint.mcp.showStore` (MCP: Browse Connectors, Browse Connectors… in MCP Servers): the
    /// Extensions view with `@mcp `.
    fn show_connectors(&mut self, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        self.ext_show_view(Some("@mcp "), window, cx);
        self.store_tab_opened(false, cx);
        self.store_view_changed(cx);
    }

    /// `glint.mcp.showRegistry` (MCP: Browse the MCP Registry): the Extensions view with
    /// `@registry `.
    fn show_registry(&mut self, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        self.ext_show_view(Some("@registry "), window, cx);
    }

    /// `glint.mcp.retryRegistry`: the Extensions view and window ask the MCP Registry
    /// again, as its group's Try Again does.
    fn retry_registry(&mut self, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        use glint_extensions_ui::extensions_picker::ContentHost as _;
        for view in self.ext_lists(cx) {
            view.update(cx, |view, cx| view.ask_registry(true, window, cx));
        }
    }

    /// The Extensions window on the store, on `id` when one is given: what its
    /// own Open VSX row leads to.
    fn show_store_in_window(
        &mut self,
        id: Option<&str>,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        select_in_store(id, cx);
        if self.ext_window_list().is_none() {
            self.ext_open_window("@store ", window, cx);
        }
        if let Some(view) = self.ext_window_list().cloned() {
            view.update(cx, |view, cx| {
                view.set_text("@store ", window, cx);
                if let Some(id) = id {
                    view.show_store_row(id, cx);
                }
            });
        }
        self.store_tab_opened(false, cx);
        self.store_view_changed(cx);
    }

    /// What the store shows changed: the open Extensions window and view show
    /// it, on the extension Review asked for.
    fn store_view_changed(&mut self, cx: &mut Context<Self>) {
        let views = self.ext_lists(cx);
        let pages = self.ext_pages(cx);
        if views.is_empty() && pages.is_empty() {
            return;
        }
        let store = glint_extensions_ui::extensions_picker::store_view(cx);
        for page in pages {
            let store = store.clone();
            page.update(cx, |page, cx| page.set_store(store, cx));
        }
        let select = shop::peek(cx).and_then(|state| state.select.clone());
        let mut selected = false;
        for view in views {
            let store = store.clone();
            selected |= view.update(cx, |view, cx| {
                view.set_store(store, select.as_deref(), cx);
                select.as_deref().is_some_and(|id| {
                    view.content()
                        .selected_store()
                        .is_some_and(|row| row.id == id)
                })
            });
        }
        if selected {
            shop::state(cx).select = None;
        }
    }

    /// Reads the index kept from the last look at the store, without going
    /// online, when none is shown yet (Open VSX's pointers use it).
    fn load_kept_index(&mut self, cx: &mut Context<Self>) {
        let Some(root) = extensions::glint_extensions_dir(cx) else {
            return;
        };
        let state = shop::state(cx);
        if state.lookup.is_some() {
            return;
        }
        let store_source = state.store.clone();
        let task =
            cx.background_spawn(async move { store::kept(&store_source, &root, Time::now()) });
        cx.spawn(async move |_, cx| {
            let kept = task.await;
            cx.update(|cx| {
                let state = shop::state(cx);
                if state.lookup.is_none() && kept.is_some() {
                    state.lookup = kept;
                    shop::changed(cx);
                }
            });
        })
        .detach();
    }

    /// Installs the extension `id` from the store, or updates it to the
    /// newest version this Glint runs (its permission sentences then
    /// accepted). `asked`: the person asked (a notification says how it
    /// ended); an auto-update is silent.
    fn install_from_store(&mut self, id: &str, asked: bool, cx: &mut Context<Self>) {
        let why = if asked { Why::Asked } else { Why::AutoUpdate };
        self.install_for(id, why, cx);
    }

    fn install_for(&mut self, id: &str, why: Why, cx: &mut Context<Self>) {
        let Some(root) = extensions::glint_extensions_dir(cx) else {
            self.ext_notify(
                Notification::info("Extensions need a data folder")
                    .message("Glint runs without one, so it cannot install extensions."),
                cx,
            );
            return;
        };
        let Some(system) = System::native() else {
            self.ext_notify(
                Notification::info(format!(
                    "No build for this system ({})",
                    std::env::consts::ARCH
                )),
                cx,
            );
            return;
        };
        install_from_store(id, why, root, system, Some(asker(cx)), cx);
    }

    /// Stops the install of `id` under way; it leaves nothing.
    fn stop_store_install(&mut self, id: &str, cx: &mut Context<Self>) {
        let state = shop::state(cx);
        if let Some(installing) = state.installing.remove(id) {
            installing.cancel.stop();
        }
        shop::changed(cx);
    }

    /// Don't Show Again on the offer of `id`: written to the user's
    /// `glint.extensions.ignoredRecommendations`.
    fn ignore_recommendation(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(notification) = write_ignored(id, cx) {
            self.ext_notify(*notification, cx);
        }
        self.dismiss_offer(id, cx);
    }

    /// Closes the offer of `id`, answered.
    fn dismiss_offer(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(text) = shop::offer_text(id) {
            self.ext_dismiss_titled(text, cx);
        }
    }

    /// Runs an extension command with the extension `id` (a key binding's `args`, a notification's
    /// button); with none, the Extensions view with the filter that lists what it acts on. Returns
    /// whether `command` is one of them.
    fn run_extension_command(
        &mut self,
        command: &str,
        id: Option<&str>,
        scope: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match (command, id) {
            (INSTALL_FROM_LOCATION_COMMAND, _) => self.install_extension_from_location(window, cx),
            (NODE_GUIDE_COMMAND, _) => cx.open_url(glint_extensions_ui::dev_tools::NODE_GUIDE),
            (UNINSTALL_COMMAND, None) => self.ext_show_view(Some("@installed "), window, cx),
            (DISABLE_COMMAND, None) => self.ext_show_view(Some("@enabled "), window, cx),
            (ENABLE_COMMAND, None) => self.ext_show_view(Some("@disabled "), window, cx),
            (UNINSTALL_COMMAND, Some(id)) => self.uninstall_glint_extension(id.to_string(), cx),
            (DISABLE_COMMAND, Some(id)) => match Scope::named(scope.unwrap_or_default()) {
                Some(scope) => self.set_extension_disabled(id, Some(scope), cx),
                None => self.ext_notify(
                    Notification::error(format!("Cannot disable {id}")).message(
                        "\"scope\" is \"user\" (every project) or \"project\" (this one).",
                    ),
                    cx,
                ),
            },
            (ENABLE_COMMAND, Some(id)) => self.set_extension_disabled(id, None, cx),
            (RETRY_COMMAND, Some(id)) => self.ext_retry_download(id, cx),
            (RETRY_COMMAND, None) => {}
            // The store.
            (SHOW_STORE_COMMAND, id) => self.show_store(id, window, cx),
            (INSTALL_COMMAND, None) => self.show_store(None, window, cx),
            (UPDATE_COMMAND, None) => self.ext_show_view(Some("@updates "), window, cx),
            // A connector's Install asks for its settings first.
            (INSTALL_COMMAND, Some(id))
                if glint_extensions_ui::connectors::store_connector(id, cx).is_some()
                    && !glint_extensions_ui::connectors::is_installed(id, cx) =>
            {
                self.ext_install_connector(id, window, cx)
            }
            (INSTALL_COMMAND | UPDATE_COMMAND, Some(id)) => self.install_from_store(id, true, cx),
            // As VS Code: the view opens on the updates a look finds.
            (CHECK_UPDATES_COMMAND, _) => {
                let handle = window.window_handle();
                let workspace = cx.entity().downgrade();
                glint_extensions_ui::extension_updates::check_then(
                    true,
                    move |found, cx| {
                        if found > 0 {
                            handle
                                .update(cx, |_, window, cx| {
                                    workspace
                                        .update(cx, |workspace, cx| {
                                            workspace.ext_show_view(Some("@updates "), window, cx)
                                        })
                                        .ok();
                                })
                                .ok();
                        }
                    },
                    cx,
                )
            }
            (UPDATE_ALL_COMMAND, _) => {
                if glint_extensions_ui::extension_updates::update_all(cx) == 0 {
                    self.ext_notify(Notification::info("No extension update waits."), cx);
                }
            }
            (STOP_INSTALL_COMMAND, Some(id)) => self.stop_store_install(id, cx),
            (RETRY_STORE_COMMAND, Some(id)) => self.install_from_store(id, true, cx),
            (RETRY_STORE_COMMAND, None) => self.store_tab_opened(true, cx),
            (IGNORE_RECOMMENDATION_COMMAND, Some(id)) => self.ignore_recommendation(id, cx),
            (STOP_INSTALL_COMMAND | IGNORE_RECOMMENDATION_COMMAND, None) => {}
            _ => return self.ext_review_command(command, id, window, cx),
        }
        true
    }

    /// "Install Extension from Location…": asks for a folder with a
    /// `glint-extension.json`, then links it.
    fn install_extension_from_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = crate::open_panel::prompt_for_paths(
            gpui_kit::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Install".into()),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| this.link_extension_folder(folder, cx))
                .ok();
        })
        .detach();
    }

    /// Installs the extension in `folder` as linked from it (not copied):
    /// checked, recorded, read again by every window, and its servers start
    /// again. A wrong manifest is said with its first error's line and
    /// column, and nothing changes.
    fn link_extension_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let Some(root) = extensions::glint_extensions_dir(cx) else {
            self.ext_notify(
                Notification::info("Extensions need a data folder")
                    .message("Glint runs without one, so it cannot install extensions."),
                cx,
            );
            return;
        };
        let host = extensions::host();
        // Checked, recorded and the list read again, off the UI thread.
        let task = cx.background_spawn(async move {
            glint_extensions::glint::link_folder(&folder, &root, &host)
                .map(|installed| (installed, extensions::read_installed(&root, &host)))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok((installed, listed)) => {
                    extensions::glint_extensions_read(listed, cx);
                    // The folder was read again: its servers start again,
                    // whether or not their entry changed.
                    if !this.ext_servers_changed(cx) {
                        this.ext_restart_extension(&installed.manifest.id, cx);
                    }
                    this.extensions_list_changed(cx);
                    this.ext_notify(
                        Notification::success(format!(
                            "Installed {} {}",
                            installed.manifest.name, installed.manifest.version
                        ))
                        .message(format!(
                            "From {}, read where it is: run this again after an edit.",
                            glint_base::item::tilde_path(&installed.dir)
                        )),
                        cx,
                    );
                    this.fetch_linked_programs(installed, cx);
                }
                Err(error) => this.ext_notify(
                    Notification::error("Cannot install the extension").message(error.to_string()),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

    /// Fetches what a linked extension's tools and formatters download. A server's download waits
    /// for the server's first start, but a tool or a formatter is only found once its program is
    /// there.
    fn fetch_linked_programs(
        &mut self,
        installed: glint_extensions::glint::Installed,
        cx: &mut Context<Self>,
    ) {
        let manifest = &installed.manifest;
        let wanted: Vec<_> = manifest
            .downloads
            .iter()
            .filter(|download| {
                manifest
                    .tools
                    .iter()
                    .any(|tool| tool.download == download.name)
                    || manifest.formatters.iter().any(|formatter| {
                        formatter.program == FormatterProgram::Download(download.name.clone())
                    })
            })
            .cloned()
            .collect();
        if wanted.is_empty() {
            return;
        }
        let (Some(system), Some(root)) = (System::native(), extensions::glint_extensions_dir(cx))
        else {
            return;
        };
        let sources = extensions::download_sources(cx);
        let host = extensions::host();
        let task = cx.background_spawn(async move {
            let result = wanted.iter().try_for_each(|download| {
                glint_extensions::glint::download::fetch(
                    download,
                    system,
                    &installed.downloads,
                    &sources,
                    &mut |_| {},
                    &Default::default(),
                )
                .map(|_| ())
                .map_err(|error| {
                    format!(
                        "Could not download {} {} for {}: {error}.",
                        download.name,
                        download.version(),
                        installed.manifest.name
                    )
                })
            });
            (result, extensions::read_installed(&root, &host))
        });
        cx.spawn(async move |this, cx| {
            let (result, listed) = task.await;
            cx.update(|cx| extensions::glint_extensions_read(listed, cx));
            if let Err(why) = result {
                this.update(cx, |this, cx| {
                    this.ext_notify(Notification::warning(why), cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Uninstalls the Glint extension `id`: its servers stop, its themes,
    /// icon themes and snippets go (a theme in use falls back).
    fn uninstall_glint_extension(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(root) = extensions::glint_extensions_dir(cx) else {
            return;
        };
        let name = extension_name(&id, cx);
        // Removing an optional language is a choice, even when its files stay open.
        let language = extensions::glint_extensions(cx).iter().any(|item| {
            let record = &item.record;
            record.id == id
                && record.origin == glint_extensions::glint::Origin::Store
                && record.accepted.iter().any(|permission| {
                    permission == "grammars" || permission.ends_with(" as a language server")
                })
        });
        // Its servers stop first, in every window: Windows cannot delete a
        // running program. A server takes up to two seconds to leave, so
        // what is still in use is tried again for a few seconds; what is left
        // then goes at the next start.
        extensions::mark_removing(&id, cx);
        // A connector's servers leave the list at once; the secrets kept for them and the person's
        // changes go once the uninstall has worked.
        let connector = glint_extensions_ui::connectors::installed_extension(&id, cx)
            .filter(|installed| installed.manifest.is_connector());
        glint_extensions_ui::mcp_servers::sync(cx);
        let host = extensions::host();
        let executor = cx.background_executor().clone();
        let task = cx.background_spawn({
            let id = id.clone();
            async move {
                let mut result = glint_extensions::glint::uninstall(&id, &root);
                for _ in 0..12 {
                    let Ok(removed) = result.as_mut() else { break };
                    if removed.left.is_empty() {
                        break;
                    }
                    executor.timer(std::time::Duration::from_millis(250)).await;
                    removed
                        .left
                        .retain(|left| std::fs::remove_dir_all(left).is_err() && left.exists());
                }
                if let Ok(removed) = &result
                    && removed.left.is_empty()
                {
                    // Its folder, emptied of what was in use.
                    if let Err(error) = std::fs::remove_dir(root.join(&id))
                        && error.kind() != std::io::ErrorKind::NotFound
                    {
                        log::warn!("could not remove {:?}: {error}", root.join(&id));
                    }
                }
                (result, extensions::read_installed(&root, &host))
            }
        });
        cx.spawn(async move |this, cx| {
            let (result, listed) = task.await;
            // The app's part, whether or not this window is still open.
            let removed = result.is_ok();
            cx.update(|cx| {
                if removed
                    && language
                    && let Err(error) = write_ignored(&id, cx)
                {
                    shop::state(cx).notices.push(*error);
                    shop::changed(cx);
                }
                extensions::unmark_removing(&id, cx);
                if removed && let Some(connector) = &connector {
                    glint_extensions_ui::connectors::forget(connector, cx);
                }
                extensions::glint_extensions_read(listed, cx);
            });
            this.update(cx, |this, cx| {
                this.ext_servers_changed(cx);
                this.extensions_list_changed(cx);
                let notification = match result {
                    Ok(removed) if removed.left.is_empty() => {
                        Notification::success(format!("Uninstalled {name}"))
                    }
                    Ok(_) => Notification::success(format!("Uninstalled {name}")).message(
                        "Some of its files are still in use; they go when Glint starts next.",
                    ),
                    Err(error) => Notification::error(format!("Cannot uninstall {name}"))
                        .message(error.to_string()),
                };
                this.ext_notify(notification, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Disables the extension `id` in `scope`, or enables it (`None`): writes
    /// `glint.extensions.disabled`, and the windows follow.
    fn set_extension_disabled(&mut self, id: &str, scope: Option<Scope>, cx: &mut Context<Self>) {
        let root = self.ext_root(cx);
        if let Err(notification) = write_disabled(id, scope, root, cx) {
            self.ext_notify(*notification, cx);
        }
    }

    /// The Glint extensions or the ones turned off changed: the Extensions
    /// view and window list them again.
    fn extensions_list_changed(&mut self, cx: &mut Context<Self>) {
        let rows =
            glint_extensions_ui::extensions_picker::glint_rows(self.ext_root(cx).as_deref(), cx);
        let pending = extensions::glint_extensions_pending(cx);
        for view in self.ext_lists(cx) {
            let rows = rows.clone();
            view.update(cx, |view, cx| view.set_glint(rows, pending, cx));
        }
        for page in self.ext_pages(cx) {
            let rows = rows.clone();
            page.update(cx, |page, cx| page.set_glint(rows, pending, cx));
        }
        // The MCP Registry's settings, and which of its servers are installed.
        let registry = glint_extensions_ui::mcp_registry::settings(cx);
        for page in self.ext_pages(cx) {
            let registry = registry.clone();
            page.update(cx, |page, cx| page.set_registry(registry, cx));
        }
        for view in self.ext_lists(cx) {
            let registry = registry.clone();
            view.update(cx, |view, cx| view.set_registry(registry, cx));
        }
        // The store's rows say what is installed too.
        self.store_view_changed(cx);
    }

    /// An Open VSX install started or ended, in any window.
    fn openvsx_installs_changed(&mut self, cx: &mut Context<Self>) {
        let installing = openvsx_installs(cx);
        for view in self.ext_lists(cx) {
            let installing = installing.clone();
            view.update(cx, |view, cx| view.set_installing(installing, cx));
        }
        for page in self.ext_pages(cx) {
            let installing = installing.clone();
            page.update(cx, |page, cx| page.set_installing(installing, cx));
        }
    }

    /// What the Extensions view and window show: the extensions Glint sees,
    /// Glint's own and the store as this window has them.
    fn extensions_content(
        &self,
        cx: &mut Context<Self>,
    ) -> glint_extensions_ui::extensions_picker::ExtensionsPicker {
        use glint_extensions_ui::extensions_picker::{
            ExtensionsPicker, SearchOverride, open_vsx_search,
        };
        glint_base::extensions::rescan_if_stale(cx);
        let extensions = glint_base::extensions::extensions(cx);
        let search = cx
            .try_global::<SearchOverride>()
            .map(|search| search.0.clone())
            .unwrap_or_else(open_vsx_search);
        let mut content =
            ExtensionsPicker::new(Some(host_of(cx.entity().downgrade())), &extensions, search)
                .with_glint(glint_extensions_ui::extensions_picker::glint_rows(
                    self.ext_root(cx).as_deref(),
                    cx,
                ))
                .with_store(glint_extensions_ui::extensions_picker::store_view(cx));
        content.set_installing(extension_commands::openvsx_installs(cx));
        content.set_registry(
            glint_extensions_ui::mcp_registry::settings(cx),
            glint_extensions_ui::mcp_registry::search(cx),
        );
        content.set_awaiting_glint(glint_base::extensions::glint_extensions_pending(cx));
        content
    }

    /// Does what the extensions picker chose.
    fn apply_extensions_outcome(
        &mut self,
        outcome: glint_extensions_ui::extensions_picker::ExtensionsOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_extensions_ui::extensions_picker::ExtensionsOutcome;
        use glint_pickers::theme_picker::ThemeList;
        match outcome {
            ExtensionsOutcome::Store(action) => {
                use glint_extensions_ui::extensions_picker::StoreAction;
                match action {
                    // A connector's Install asks for its settings first.
                    StoreAction::Install(id)
                        if glint_extensions_ui::connectors::store_connector(&id, cx).is_some()
                            && !glint_extensions_ui::connectors::is_installed(&id, cx) =>
                    {
                        self.ext_install_connector(&id, window, cx)
                    }
                    StoreAction::ReviewedUpdate { id, archive } => {
                        self.install_for(&id, Why::Reviewed { archive }, cx)
                    }
                    StoreAction::Install(id) | StoreAction::Update(id) => {
                        self.install_from_store(&id, true, cx)
                    }
                    StoreAction::Stop(id) => self.stop_store_install(&id, cx),
                    StoreAction::TryAgain => self.store_tab_opened(true, cx),
                    StoreAction::CheckNode => self.ext_check_node(cx),
                }
            }
            ExtensionsOutcome::ShowInMcpServers(server) => {
                self.ext_show_mcp_server(&server, window, cx)
            }
            ExtensionsOutcome::UseToken(server) => self.ext_ask_token(&server, cx),
            ExtensionsOutcome::InstallFromRegistry(server) => {
                self.ext_review_registry_server(*server, window, cx)
            }
            ExtensionsOutcome::RemoveMcpServer(name) => self.ext_remove_mcp_server(&name, cx),
            ExtensionsOutcome::Review { command, id } => {
                self.ext_review_command(command, id.as_deref(), window, cx);
            }
            // From the window, its own Glint tab; from the tab, its Glint
            // section.
            ExtensionsOutcome::ShowStore(id) => {
                if self.ext_window_list().is_some() {
                    self.show_store_in_window(Some(&id), window, cx)
                } else {
                    // A page's, or a panel row's: Glint's extension's own page.
                    self.ext_open_page(
                        glint_extensions_ui::extensions_picker::ExtensionRef::Glint(id),
                        false,
                        window,
                        cx,
                    )
                }
            }
            ExtensionsOutcome::NodeGuide => cx.open_url(glint_extensions_ui::dev_tools::NODE_GUIDE),
            ExtensionsOutcome::Install(listing) => self.install_from_open_vsx(listing, cx),
            ExtensionsOutcome::InstallVsix => self.prompt_install_vsix(window, cx),
            ExtensionsOutcome::Uninstall { id, name } => self.uninstall_extension(id, name, cx),
            ExtensionsOutcome::UninstallGlint(id) => self.uninstall_glint_extension(id, cx),
            ExtensionsOutcome::SetDisabled { id, disabled } => self.set_extension_disabled(
                &id,
                disabled.then_some(extension_commands::Scope::User),
                cx,
            ),
            ExtensionsOutcome::ChooseTheme(name) => {
                self.ext_choose_theme(ThemeList::Themes, &name, window, cx)
            }
            ExtensionsOutcome::ChooseIconTheme(name) => {
                self.ext_choose_theme(ThemeList::IconThemes, &name, window, cx)
            }
            ExtensionsOutcome::InsertSnippet => self.ext_insert_snippet(window, cx),
            ExtensionsOutcome::InsertSnippetInLastEditor => {
                self.ext_insert_snippet_in_last_editor(window, cx)
            }
            ExtensionsOutcome::Unused {
                name,
                has_code,
                source,
            } => {
                let message = match (source, has_code) {
                    (Some(source), _) => format!(
                        "It is installed in {source}: uninstall it there."
                    ),
                    (None, true) => "It runs code (language support, commands …), which Glint does not run yet. Glint uses the color themes and file icon themes extensions declare.".to_string(),
                    (None, false) => "It declares nothing Glint uses yet: Glint uses the color themes and file icon themes extensions declare.".to_string(),
                };
                self.ext_notify(Notification::info(name).message(message), cx);
            }
        }
    }

    /// Downloads `listing` from Open VSX and installs it in Glint's
    /// extensions folder (in the background), then says what Glint takes
    /// from it.
    fn install_from_open_vsx(
        &mut self,
        listing: glint_extensions::openvsx::Listing,
        cx: &mut Context<Self>,
    ) {
        let id = listing.id();
        // One install of it at a time, whichever window asks.
        if extension_commands::openvsx_installs(cx).contains(&id) {
            return;
        }
        let name = listing.display_name.clone();
        let over = cx
            .try_global::<glint_extensions_ui::extensions_picker::DownloadOverride>()
            .cloned();
        let (into, download) = match over {
            Some(over) => (Some(over.into), Some(over.download)),
            None => (None, None),
        };
        self.install_extension(
            name,
            move || match download {
                Some(download) => download(&listing),
                None => glint_extensions::openvsx::download(&listing.namespace, &listing.name)
                    .map_err(anyhow::Error::from),
            },
            into,
            Some(id),
            cx,
        );
    }

    /// Asks for a `.vsix` file and installs it.
    fn prompt_install_vsix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = crate::open_panel::prompt_for_paths(
            gpui_kit::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Install".into()),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                this.install_extension(
                    name,
                    move || std::fs::read(&path).map_err(anyhow::Error::from),
                    None,
                    None,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /// Installs the `.vsix` `archive` gives (read or downloaded off the main
    /// thread) into `into` (the extensions folder) and reports it; an extension
    /// Glint can use nothing of is removed again. `openvsx` is its Open VSX id,
    /// whose row says it is installing meanwhile.
    fn install_extension(
        &mut self,
        name: String,
        archive: impl FnOnce() -> anyhow::Result<Vec<u8>> + Send + 'static,
        into: Option<PathBuf>,
        openvsx: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = into.or_else(|| glint_base::extensions::extensions_dir(cx)) else {
            self.ext_notify(
                Notification::info("Extensions need a configuration folder")
                    .message("Glint runs without one, so it cannot install extensions."),
                cx,
            );
            return;
        };
        self.ext_notify(Notification::info(format!("Installing {name}…")), cx);
        if let Some(id) = &openvsx {
            cx.default_global::<glint_extensions_ui::extensions_picker::OpenVsxInstalls>()
                .0
                .insert(id.clone());
        }
        let task = cx.background_spawn(async move {
            let archive = archive()?;
            let extension = glint_extensions::install(&archive, &dir)?;
            let m = &extension.manifest;
            let usable =
                !m.themes.is_empty() || !m.icon_themes.is_empty() || !m.snippets.is_empty();
            if !usable {
                glint_extensions::uninstall(&m.id, &dir)?;
            }
            anyhow::Ok((extension.manifest, usable))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            // Also when the window that asked has closed: the others hear that
            // it ended, and list what it installed.
            cx.update(|cx| {
                if let Some(id) = openvsx {
                    cx.default_global::<glint_extensions_ui::extensions_picker::OpenVsxInstalls>()
                        .0
                        .remove(&id);
                }
                if matches!(result, Ok((_, true))) {
                    glint_base::extensions::rescan(cx);
                    glint_extensions_ui::snippets::reload(cx);
                }
            });
            this.update(cx, |this, cx| this.extension_installed(name, result, cx))
                .ok();
        })
        .detach();
    }

    fn extension_installed(
        &mut self,
        name: String,
        result: anyhow::Result<(glint_extensions::Manifest, bool)>,
        cx: &mut Context<Self>,
    ) {
        let notification = match result {
            Err(error) => Notification::error(format!("Cannot install {name}")).message(error.to_string()),
            Ok((manifest, false)) => Notification::warning(format!(
                "{} has nothing Glint can use yet",
                manifest.display_name
            ))
            .message(if manifest.has_code {
                "It runs code (language support, commands …), which Glint does not run yet, so it was not kept. Color themes, file icon themes and snippets work."
            } else {
                "It declares no color theme, file icon theme or snippets, so it was not kept."
            }),
            // The extensions and their snippets were read again where the
            // install ended (`install_extension`).
            Ok((manifest, true)) => {
                let mut parts = Vec::new();
                let count = |n: usize, one: &str| match n {
                    1 => format!("1 {one}"),
                    n => format!("{n} {one}s"),
                };
                if !manifest.themes.is_empty() {
                    parts.push(count(manifest.themes.len(), "color theme"));
                }
                if !manifest.icon_themes.is_empty() {
                    parts.push(count(manifest.icon_themes.len(), "file icon theme"));
                }
                if !manifest.snippets.is_empty() {
                    parts.push("snippets (Tab after a prefix)".to_string());
                }
                let notification = Notification::success(format!(
                    "Installed {} {}",
                    manifest.display_name, manifest.version
                ))
                .message(parts.join(" · "));
                if !manifest.themes.is_empty() {
                    notification.action("Choose Theme", "workbench.action.selectTheme")
                } else if !manifest.icon_themes.is_empty() {
                    notification.action("Choose Icons", "workbench.action.selectIconTheme")
                } else {
                    notification.action("Insert Snippet", "editor.action.insertSnippet")
                }
            }
        };
        self.ext_notify(notification, cx);
    }

    /// Removes an extension Glint installed; a theme of it in use gives way
    /// to the default one.
    fn uninstall_extension(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(dir) = glint_base::extensions::extensions_dir(cx) else {
            return;
        };
        let task = cx.background_spawn(async move { glint_extensions::uninstall(&id, &dir) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                glint_base::extensions::rescan(cx);
                glint_extensions_ui::snippets::reload(cx);
                glint_extensions_ui::themes::apply_theme(cx);
                let notification = match result {
                    Ok(()) => Notification::success(format!("Uninstalled {name}")),
                    Err(error) => Notification::error(format!("Cannot uninstall {name}"))
                        .message(error.to_string()),
                };
                this.ext_notify(notification, cx);
            })
            .ok();
        })
        .detach();
    }
}

/// What says, in the window of `cx`, how an install it asked for ended.
fn asker<W: ExtensionsWindow>(cx: &mut Context<W>) -> Asker {
    let this = cx.entity().downgrade();
    Rc::new(move |notice, cx: &mut App| match this.upgrade() {
        Some(this) => {
            this.update(cx, |this, cx| {
                this.ext_notify(notice, cx);
                // A token-only connector: the token dialog opens.
                if let Some(server) = glint_extensions_ui::connectors::take_token_ask(cx) {
                    this.ext_ask_token(&server, cx);
                }
            });
            None
        }
        None => Some(notice),
    })
}

/// What the Extensions view and pages of the window `this` ask of it.
pub(crate) fn host_of<W: ExtensionsWindow>(this: WeakEntity<W>) -> ExtensionsHost {
    let opened = this.clone();
    let page = this.clone();
    ExtensionsHost {
        opened: Rc::new(move |cx| {
            opened
                .update(cx, |this, cx| {
                    this.store_tab_opened(false, cx);
                    this.ext_check_node(cx);
                })
                .ok();
        }),
        open_page: Rc::new(move |extension, preview, window, cx| {
            page.update(cx, |this, cx| {
                this.ext_open_page(extension, preview, window, cx)
            })
            .ok();
        }),
        act: Rc::new(move |outcome, window, cx| {
            this.update(cx, |this, cx| {
                this.apply_extensions_outcome(outcome, window, cx)
            })
            .ok();
        }),
    }
}

impl ExtensionsWindow for super::Workspace {
    fn ext_notify(&mut self, notification: Notification, cx: &mut Context<Self>) {
        self.notify(notification, cx);
    }

    fn ext_root(&self, cx: &App) -> Option<PathBuf> {
        self.root(cx)
    }

    fn ext_lists(&self, cx: &App) -> Vec<Entity<ExtensionsList>> {
        self.extensions_lists(cx)
    }

    fn ext_pages(&self, cx: &App) -> Vec<Entity<ExtensionPage>> {
        self.extension_pages(cx)
    }

    fn ext_view(&self, cx: &App) -> Option<Entity<ExtensionsList>> {
        self.extensions_view(cx)
    }

    fn ext_window_list(&self) -> Option<&Entity<ExtensionsList>> {
        self.extensions_picker()
    }

    fn ext_open_window(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_extensions_picker(text, window, cx);
    }

    fn ext_show_view(&mut self, text: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.show_extensions(text, window, cx);
    }

    fn ext_open_page(
        &mut self,
        extension: ExtensionRef,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_extension_page(extension, preview, window, cx);
    }

    fn ext_check_node(&mut self, cx: &mut Context<Self>) {
        self.check_node(cx);
    }

    fn ext_retry_download(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lsp_retry_download(id, cx);
    }

    fn ext_store_activity(&mut self, activity: Option<String>, cx: &mut Context<Self>) {
        self.lsp_set_store_activity(activity, cx);
    }

    fn ext_dismiss_titled(&mut self, title: &str, cx: &mut Context<Self>) {
        let answered: Vec<u64> = self
            .notifications()
            .entries()
            .iter()
            .filter(|entry| entry.notification.title.as_ref() == title)
            .map(|entry| entry.id)
            .collect();
        for entry in answered {
            self.notifications_mut().remove(entry);
        }
        cx.notify();
    }

    fn ext_choose_theme(
        &mut self,
        list: glint_pickers::theme_picker::ThemeList,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_theme_picker_at(list, name, window, cx);
    }

    fn ext_insert_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_snippet_picker(window, cx);
    }

    fn ext_insert_snippet_in_last_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_snippet_in_last_editor(window, cx);
    }

    fn ext_servers_changed(&mut self, cx: &mut Context<Self>) -> bool {
        self.lsp_extensions_changed(cx)
    }

    fn ext_restart_extension(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lsp_restart_extension(id, cx);
    }

    fn ext_install_connector(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.install_connector(id, window, cx);
    }

    fn ext_show_mcp_server(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_mcp_server(server, window, cx);
    }

    fn ext_review_registry_server(
        &mut self,
        server: glint_agent::mcp::registry::RegistryServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        super::mcp::McpWindow::open_registry_review(self, server, window, cx);
    }

    fn ext_remove_mcp_server(&mut self, name: &str, cx: &mut Context<Self>) {
        super::mcp::McpWindow::remove_mcp_server(self, name, cx);
    }

    fn ext_review_command(
        &mut self,
        command: &str,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.run_review_command(command, id, window, cx)
    }

    fn ext_ask_token(&mut self, server: &str, cx: &mut Context<Self>) {
        let Some(handle) = self.work.window() else {
            return;
        };
        let this = cx.entity().downgrade();
        let server = server.to_owned();
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.open_mcp_dialog(
                            glint_extensions_ui::mcp_form::McpDialogMode::UseToken { server },
                            window,
                            cx,
                        )
                    })
                })
                .ok();
        });
    }
}

/// A project window's extension commands, which live in [`ExtensionsWindow`] (screenshots, tests
/// and the rest of the app call them).
impl super::Workspace {
    /// The Glint tab opened: the store is asked for its index, at most once an hour
    /// (`force`: Try Again).
    pub fn store_tab_opened(&mut self, force: bool, cx: &mut Context<Self>) {
        ExtensionsWindow::store_tab_opened(self, force, cx);
    }

    /// "Extensions: Show Extension Store": the view with `@store`, on `id` when given.
    pub fn show_store(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        ExtensionsWindow::show_store(self, id, window, cx);
    }

    /// The Extensions window on the store, on `id` when one is given.
    pub fn show_store_in_window(
        &mut self,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        ExtensionsWindow::show_store_in_window(self, id, window, cx);
    }

    /// Installs the extension `id` from the store, or updates it.
    pub fn install_from_store(&mut self, id: &str, asked: bool, cx: &mut Context<Self>) {
        ExtensionsWindow::install_from_store(self, id, asked, cx);
    }

    /// `glint.mcp.showStore`: the Extensions view with `@mcp `.
    pub fn show_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ExtensionsWindow::show_connectors(self, window, cx);
    }

    /// Stops the install of `id` under way.
    pub fn stop_store_install(&mut self, id: &str, cx: &mut Context<Self>) {
        ExtensionsWindow::stop_store_install(self, id, cx);
    }

    /// Don't Show Again on the offer of `id`.
    pub fn ignore_recommendation(&mut self, id: &str, cx: &mut Context<Self>) {
        ExtensionsWindow::ignore_recommendation(self, id, cx);
    }

    /// Runs an extension command with the extension `id`; returns whether `command` is one.
    pub fn run_extension_command(
        &mut self,
        command: &str,
        id: Option<&str>,
        scope: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        ExtensionsWindow::run_extension_command(self, command, id, scope, window, cx)
    }

    /// "Install Extension from Location…".
    pub fn install_extension_from_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ExtensionsWindow::install_extension_from_location(self, window, cx);
    }

    /// Installs the extension in `folder` as linked from it.
    pub fn link_extension_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        ExtensionsWindow::link_extension_folder(self, folder, cx);
    }

    /// Uninstalls the Glint extension `id`.
    pub fn uninstall_glint_extension(&mut self, id: String, cx: &mut Context<Self>) {
        ExtensionsWindow::uninstall_glint_extension(self, id, cx);
    }

    /// Disables the extension `id` in `scope`, or enables it (`None`).
    pub fn set_extension_disabled(
        &mut self,
        id: &str,
        scope: Option<Scope>,
        cx: &mut Context<Self>,
    ) {
        ExtensionsWindow::set_extension_disabled(self, id, scope, cx);
    }

    /// Does what the Extensions view or a page asks.
    pub fn apply_extensions_outcome(
        &mut self,
        outcome: ExtensionsOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        ExtensionsWindow::apply_extensions_outcome(self, outcome, window, cx);
    }

    /// Asks for a `.vsix` file and installs it.
    pub fn prompt_install_vsix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ExtensionsWindow::prompt_install_vsix(self, window, cx);
    }
}
