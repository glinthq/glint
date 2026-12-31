//! Native tools from optional extensions. The registry exists only when a
//! manifest contributes panels. Opening one never creates an agent or task.

mod session;
mod sources;

use super::{Dock, Workspace, pane};
use glint_base::extensions;
use glint_base::panel::SourcesChanged;
use glint_extensions::glint::manifest::PanelContribution;
use glint_extensions::glint::panel::Tone;
use glint_kit::tokens::rem;
use glint_tabs::items::extension_panel::{Content, PanelItem, title};
use glint_ui::{InfoBar, InfoItem, Says as _};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Global, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use session::Session;

/// Entries in extension installation order. The controller drops its timers
/// and subscriptions when the registration disappears.
struct Entry {
    extension: String,
    descriptor: PanelContribution,
    content: Entity<Content>,
    session: Entity<Session>,
}

struct Panels(Vec<Entry>);
impl Global for Panels {}

/// A single status update need not rebuild the extension list.
struct StatusChanged;
impl Global for StatusChanged {}

fn panels(cx: &App) -> &[Entry] {
    cx.try_global::<Panels>()
        .map_or(&[], |list| list.0.as_slice())
}

pub(super) fn registered(id: &str, cx: &App) -> bool {
    panels(cx).iter().any(|p| p.descriptor.id == id)
}

/// Called after a load, disable or removal. No guest is compiled here.
pub(crate) fn sync(cx: &mut App) {
    glint_project_host::extension_host::sync(cx);
    let listed = extensions::glint_extensions(cx);
    let installed = extensions::switched_on(&listed, cx);
    if !cx.has_global::<Panels>() && installed.iter().all(|e| e.manifest.panels.is_empty()) {
        return;
    }
    let mut items = Vec::new();
    let mut previous = if cx.has_global::<Panels>() {
        cx.remove_global::<Panels>().0
    } else {
        Vec::new()
    };
    for ext in installed {
        let manifest = &ext.manifest;
        for panel in &manifest.panels {
            // CommandHub rejects the same collision. Otherwise a click on
            // this status item could invoke Glint's command instead.
            if glint_settings::CommandRegistry::global().contains(&panel.id) {
                continue;
            }
            if let Some(index) = previous.iter().position(|it| {
                it.extension == manifest.id
                    && it.descriptor == *panel
                    && it.session.read(cx).same_install(ext)
            }) {
                items.push(previous.remove(index));
                continue;
            }
            let content = cx.new(|_| Content {
                permissions: panel.access.clone(),
                ..Content::default()
            });
            let session = cx.new(|cx| Session::new(ext, panel.clone(), content.clone(), cx));
            items.push(Entry {
                extension: manifest.id.clone(),
                descriptor: panel.clone(),
                content,
                session,
            });
        }
    }
    for old in previous {
        old.session.update(cx, |session, cx| session.stop(cx));
    }
    if items.is_empty() {
        if cx.has_global::<SourcesChanged>() {
            cx.remove_global::<SourcesChanged>();
        }
    } else {
        cx.set_global(SourcesChanged);
    }
    // Observers also need the transition from one panel to none.
    cx.set_global(Panels(items));
}

pub(super) fn watch(window: &mut Window, cx: &mut Context<Workspace>) -> Subscription {
    cx.observe_global::<StatusChanged>(|_, cx| cx.notify())
        .detach();
    cx.observe_global_in::<Panels>(window, |this, window, cx| {
        this.follow_worktree_files(cx);
        this.panel_settings_changed(window, cx)
    })
}

impl Workspace {
    /// The panel that a panel command from the palette is about.
    pub(super) fn panel_in_front(&self, cx: &App) -> Option<Entity<PanelItem>> {
        self.island_pane(self.last_island)
            .and_then(|pane| {
                let item = pane.read(cx).active_item()?;
                item.to_any_entity().downcast::<PanelItem>().ok()
            })
            .filter(|tab| self.is_in_sight(tab.entity_id(), cx))
    }

    pub(super) fn keep_panel_commands(
        &self,
        entries: &mut Vec<glint_pickers::popup::CommandEntry>,
        cx: &App,
    ) {
        let focused = self.panel_in_front(cx);
        entries.retain(|entry| {
            !matches!(
                entry.id.as_ref(),
                "glint.extensions.refreshPanel"
                    | "glint.extensions.undoPanelReply"
                    | "glint.extensions.openPanelSource"
            ) || focused
                .as_ref()
                .is_some_and(|tab| tab.read(cx).offers(&entry.id, cx))
        });
    }

    pub(super) fn check_panel_settings_files(
        &mut self,
        events: &[glint_project::ProjectEvent],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if glint_base::panel::active(cx)
            && events.iter().any(|event| {
                matches!(event, glint_project::ProjectEvent::Rescan { .. })
                    || event.paths().iter().any(|path| {
                        path.ends_with(".glint/settings.json") || path.ends_with(".glint")
                    })
            })
        {
            self.panel_settings_changed(window, cx);
        }
    }

    pub(super) fn refresh_panel_access(&mut self, cx: &mut Context<Self>) {
        if panels(cx).is_empty() && self.tooling.panel_extensions.is_empty() {
            return;
        }
        let mut allowed = std::collections::HashSet::new();
        if let Some(root) = self.root(cx)
            && self.host().read(cx).folder_trusted()
            && let Some(disabled) = glint_base::config::panel_exclusions(&root, cx)
        {
            let global = extensions::disabled(cx);
            for panel in panels(cx) {
                if !disabled.contains(&panel.extension) && !global.user.contains(&panel.extension) {
                    allowed.insert(panel.extension.clone());
                }
            }
        }
        if self.tooling.panel_extensions != allowed {
            if allowed.is_empty() {
                self.work.clear_panel_snapshot();
            }
            self.tooling.panel_extensions = allowed;
            glint_base::panel::sources_changed(cx);
            cx.notify();
        }
    }

    /// A removed or disabled panel may have been moved into an editor island.
    pub(super) fn panel_settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_panel_access(cx);
        for item in self.items_of::<PanelItem>(cx) {
            let view = item.read(cx);
            if !panels(cx).iter().any(|p| {
                view.content() == &p.content && self.tooling.panel_extensions.contains(&p.extension)
            }) {
                self.close_item(item.entity_id(), window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn open_extension_panel(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = panels(cx).iter().find(|p| p.descriptor.id == id) else {
            return false;
        };
        if !sources::allowed(self, &entry.extension, cx) {
            if let Some(root) = self.root(cx)
                && !glint_base::config::settings_for_project(&root, cx)
                    .glint
                    .smart_mode
            {
                self.notify(
                    glint_base::notifications::Notification::info(
                        "Extensions' commands do not run in this mode",
                    )
                    .message("glint.smartMode is off in your settings."),
                    cx,
                );
                return true;
            }
            let message = if self.root(cx).is_none() {
                glint_l10n::tr!(glint_ui::locale(cx), "Open a folder to use this panel.")
            } else {
                glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "This panel is unavailable in this project."
                )
            };
            self.notify(glint_base::notifications::Notification::info(message), cx);
            return true;
        }
        let panel = entry.descriptor.clone();
        let content = entry.content.clone();
        let session = entry.session.clone();
        if let Some(tab) = self
            .items_of::<PanelItem>(cx)
            .into_iter()
            .find(|tab| tab.read(cx).content() == &content)
        {
            self.focus_item(tab.entity_id(), window, cx);
        } else {
            let tab = cx.new(|cx| PanelItem::new(panel, content, window, cx));
            self.uncover(super::IslandRef::Dock(Dock::Right), cx);
            self.docks[Dock::Right.index()].open = true;
            self.populate_dock(Dock::Right, window, cx);
            let pane = self.docks[Dock::Right.index()].pane.clone();
            pane.update(cx, |pane, cx| {
                pane.add_item(Box::new(tab), false, None, true, window, cx)
            });
            pane::focus(&pane, window, cx);
            self.schedule_save(cx);
        }
        session.update(cx, |session, cx| session.open(cx));
        cx.notify();
        true
    }

    /// Only guest-supplied text is shown. The destination is the panel's
    /// own registered command, irrespective of the guest's return value.
    pub(super) fn panel_status_items(
        &self,
        bar: InfoBar,
        window: &Window,
        cx: &Context<Self>,
    ) -> InfoBar {
        let mut items = Vec::new();
        for entry in panels(cx) {
            if !entry.descriptor.status_bar
                || entry.content.read(cx).stopped
                || !self.tooling.panel_extensions.contains(&entry.extension)
            {
                continue;
            }
            let view = &entry.content.read(cx).view;
            let status = view.as_ref().and_then(|v| v.status.as_ref());
            let label = status.map_or_else(
                || title(&entry.descriptor, cx).to_owned(),
                |s| s.text.clone(),
            );
            let id = entry.descriptor.id.clone();
            let tip = status
                .map(|s| s.tooltip.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&label)
                .to_owned();
            let tooltip = format!("{tip} · {}", entry.extension);
            let text = if label.chars().count() > 24 {
                format!("{}…", label.chars().take(23).collect::<String>())
            } else {
                label
            };
            let mut item = InfoItem::new(text);
            if let Some(status) = status {
                item = match status.tone {
                    Tone::Neutral => item,
                    Tone::Warning => item.dot(glint_ui::Tone::Warning),
                    Tone::Danger => item.dot(glint_ui::Tone::Error),
                    Tone::Success => item.dot(glint_ui::Tone::Success),
                };
            }
            let target = SharedString::from(format!("extension-status-tip-{id}"));
            let item = item.on_click(
                SharedString::from(format!("extension-status-{id}")),
                cx.listener(move |this, _, window, cx| this.run_command(&id, window, cx)),
            );
            items.push(div().id(target).flex_none().says(tooltip).child(item));
        }
        if items.is_empty() {
            return bar;
        }
        // Several panels, or a long translation, must leave the editor's
        // position, language and version reachable in a small window.
        bar.item(
            div()
                .id("extension-status-items")
                .flex()
                .gap(rem(0.5))
                .max_w(window.viewport_size().width * 0.2)
                .overflow_x_scroll()
                .children(items),
        )
    }
}
