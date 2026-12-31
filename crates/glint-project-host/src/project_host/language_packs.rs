//! Language extensions that a trusted folder's open files need.

use super::{Context, Document, Entity, ProjectHost};
use glint_base::{config, extensions};
use glint_extensions::glint::System;
use glint_extensions::store::languages::LanguageNeed;
use glint_extensions_ui::{
    extensions_store as shop,
    store_install::{Why, install_from_store},
};
use gpui_kit::{App, AppContext as _, WeakEntity};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Cache(std::cell::RefCell<Option<Revision>>);

struct Revision {
    settings: u64,
    extensions: u64,
    folder: std::rc::Rc<crate::language::Folder>,
}

pub(super) struct Pending {
    doc: WeakEntity<Document>,
    path: PathBuf,
    /// Checked: a file of this folder that no server here serves.
    wanted: bool,
}

/// Resolve the file and its parent off the foreground thread. A new file may not have
/// been saved yet. Never let a dangling link or a failed lookup grant trust.
fn inside_folder(root: &Path, path: &Path) -> bool {
    let Ok(root) = root.canonicalize() else {
        return false;
    };
    match path.canonicalize() {
        Ok(file) => file.starts_with(root),
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && path
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            path.parent()
                .and_then(|parent| parent.canonicalize().ok())
                .is_some_and(|dir| dir.starts_with(root))
        }
        Err(_) => false,
    }
}

fn server_configured(id: &str, settings: &glint_settings::Settings) -> bool {
    settings.glint.lsp_servers.get(id).is_some_and(|server| {
        server.enabled == Some(false) || server.path.as_ref().is_some_and(|p| !p.trim().is_empty())
    })
}

impl ProjectHost {
    pub(super) fn language_settings(&self, cx: &App) -> std::rc::Rc<crate::language::Folder> {
        let settings = cx.global::<config::AppConfig>().version;
        let extensions = cx
            .try_global::<extensions::GlintExtensions>()
            .map_or(0, |state| state.generation);
        if let Some(rev) = self.languages.0.borrow().as_ref()
            && rev.settings == settings
            && rev.extensions == extensions
        {
            return rev.folder.clone();
        }
        let folder = std::rc::Rc::new(crate::language::Folder::read(self.root(), cx));
        self.languages.0.replace(Some(Revision {
            settings,
            extensions,
            folder: folder.clone(),
        }));
        folder
    }

    pub(super) fn automatic_languages_enabled(&self, cx: &App) -> bool {
        self.attended
            && self.folder_trusted()
            && config::settings(cx).glint.extensions_auto_install_languages
            && !self.recommendations_ignored(cx)
            && shop::has_key(cx)
            && extensions::glint_extensions_dir(cx).is_some()
    }

    /// Who wants no offers wants nothing installed unasked either. The folder's own settings can
    /// ask for that too, but not take back what the person asked for.
    pub(super) fn recommendations_ignored(&self, cx: &App) -> bool {
        let key = "extensions.ignoreRecommendations";
        config::layer_value(glint_settings::LayerKind::User, key, cx)
            .is_some_and(|value| value == true)
            || self
                .language_settings(cx)
                .settings
                .extensions
                .ignore_recommendations
    }

    /// A missing parser can use a data pack. A language with a parser can still need
    /// a server. Never let a pack override a plain-text choice or a configured server.
    fn language_need(
        document: &Entity<Document>,
        settings: &glint_settings::Settings,
        cx: &App,
    ) -> Option<(LanguageNeed, String)> {
        let doc = document.read(cx);
        if !doc.is_editable() || doc.is_loading() {
            return None;
        }
        let path = doc.path()?;
        let name = path.file_name()?.to_str()?;
        let explicit = crate::language::explicit(path, settings, cx);
        if explicit == Some(crate::language::PLAIN_TEXT_ID)
            || doc
                .grammar()
                .is_some_and(|g| explicit.is_none_or(|preferred| preferred == g.id))
        {
            return None;
        }
        let kind = path
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map_or_else(|| name.to_string(), |suffix| format!(".{suffix}"));
        let native = explicit.map_or_else(|| doc.language(), glint_syntax::LanguageId::from_id);
        let Some(language) = native.filter(|l| l.has_grammar()) else {
            let need = explicit.map_or_else(
                || LanguageNeed::Grammar(name.into()),
                |id| LanguageNeed::Mode(id.into()),
            );
            return Some((need, kind));
        };
        if !settings.glint.smart_mode || !settings.glint.lsp_enabled {
            return None;
        }
        let id = language.as_str();
        // A server the person configured works offline. Do not put a catalog lookup
        // between it and the editor or offer a disabled server.
        if glint_lsp::catalog::for_language(id)
            .is_some_and(|spec| server_configured(&spec.id, settings))
        {
            return None;
        }
        let installed = extensions::glint_extensions(cx);
        if installed
            .iter()
            .filter_map(|e| e.extension.as_ref().ok())
            .any(|e| {
                e.manifest
                    .language_servers
                    .iter()
                    .any(|server| server.languages.iter().any(|s| s == id))
            })
        {
            return None;
        }
        Some((LanguageNeed::Server(id.into()), kind))
    }

    pub(super) fn language_opened(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        // This also runs before an editor view has heard Loaded. Resolve associations
        // first even on a clean installation with no packs.
        if document.read(cx).is_loading() {
            return;
        }
        let profile = self.language_settings(cx);
        crate::language::apply_with(document, &profile, cx);
        if !self.automatic_languages_enabled(cx) {
            return;
        }
        let Some(folder) = self.root.clone() else {
            return;
        };
        let Some((need, _)) = Self::language_need(document, &profile.settings, cx) else {
            return;
        };
        let Some(path) = document.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let server = match need {
            LanguageNeed::Server(language) => Some(language),
            LanguageNeed::Grammar(_) | LanguageNeed::Mode(_) => None,
        };
        let doc = document.downgrade();
        if self
            .language_pending
            .iter()
            .any(|request| request.doc == doc && request.path == path)
        {
            return;
        }
        self.language_pending.push(Pending {
            doc: doc.clone(),
            path: path.clone(),
            wanted: false,
        });
        let search = server
            .as_deref()
            .map(|language| self.look_for_server(language, &path, &folder, &profile.settings));
        let inspect = cx.background_spawn(async move {
            let inside = inside_folder(&folder, &path);
            // The project's own server is the version the project runs elsewhere: nothing to
            // install, and nothing for it to wait for.
            let found = search.filter(|_| inside).and_then(|search| search());
            (path, inside, found)
        });
        cx.spawn(async move |host, cx| {
            let (path, inside, found) = inspect.await;
            let wanted = inside && found.is_none();
            host.update(cx, |host, cx| {
                if let (Some(language), Some(file)) = (server, found) {
                    host.found_server(&language, file);
                    host.drop_served(&language, cx);
                }
                host.language_pending.retain_mut(|request| {
                    if request.doc != doc || request.path != path {
                        return true;
                    }
                    request.wanted = wanted;
                    wanted
                        && request
                            .doc
                            .upgrade()
                            .is_some_and(|d| d.read(cx).path() == Some(&path))
                });
                host.install_pending_languages(cx);
            })
            .ok();
        })
        .detach();
    }

    /// A server found for one file serves the others that were still waiting for the store.
    fn drop_served(&mut self, language: &str, cx: &App) {
        let profile = self.language_settings(cx);
        let mut pending = std::mem::take(&mut self.language_pending);
        pending.retain(|request| {
            let need = request
                .doc
                .upgrade()
                .and_then(|doc| Self::language_need(&doc, &profile.settings, cx));
            !matches!(need, Some((LanguageNeed::Server(other), _)) if self.same_server(language, &other))
        });
        self.language_pending = pending;
    }

    /// Re-read the document and the folder's choices after both asynchronous reads.
    /// Only a still-open document can start an installation.
    pub(super) fn install_pending_languages(&mut self, cx: &mut Context<Self>) {
        self.look_up_languages(cx);
        self.resume_language_servers(cx);
    }

    fn look_up_languages(&mut self, cx: &mut Context<Self>) {
        if self.language_pending.is_empty() || extensions::glint_extensions_pending(cx) {
            return;
        }
        if !self.automatic_languages_enabled(cx) {
            self.language_pending.clear();
            return;
        }
        let (Some(root), Some(system)) = (extensions::glint_extensions_dir(cx), System::native())
        else {
            return;
        };
        if !self.language_pending.iter().any(|request| request.wanted)
            || !shop::language_index_ready(&root, cx)
        {
            return;
        }
        let host = extensions::host();
        let profile = self.language_settings(cx);
        let off = &profile.disabled;
        let settings = &profile.settings;
        let pending = std::mem::take(&mut self.language_pending);
        for request in pending {
            if !request.wanted {
                self.language_pending.push(request);
                continue;
            }
            let Some(doc) = request.doc.upgrade() else {
                continue;
            };
            if doc.read(cx).path() != Some(&request.path) {
                continue;
            }
            let Some((need, kind)) = Self::language_need(&doc, settings, cx) else {
                continue;
            };
            let Some(index) = shop::peek(cx)
                .and_then(|shop| shop.lookup.as_ref())
                .filter(|lookup| lookup.can_install())
                .and_then(|lookup| lookup.index.as_ref())
            else {
                continue;
            };
            let Some(id) = index.automatic_language(&need, &host, system) else {
                continue;
            };
            // A project's list cannot erase the person's choice to remove this package.
            let declined = config::layer_value(
                glint_settings::LayerKind::User,
                "glint.extensions.ignoredRecommendations",
                cx,
            )
            .is_some_and(|items| {
                items
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(id)))
            });
            if declined
                || off.contains(id)
                || settings
                    .glint
                    .extensions_ignored_recommendations
                    .iter()
                    .any(|old| old == id)
                || extensions::glint_extensions(cx)
                    .iter()
                    .any(|listed| listed.record.id == id)
                || extensions::removing(cx).iter().any(|current| current == id)
                || shop::peek(cx).is_some_and(|shop| shop.installing.contains_key(id))
            {
                continue;
            }
            if let glint_extensions::store::Choice::Install { manifest, .. } =
                index.choose(id, &host, system)
                && manifest
                    .language_servers
                    .iter()
                    .any(|s| server_configured(&s.id, settings))
            {
                continue;
            }
            let id = id.to_string();
            let project = cx.entity().downgrade();
            let recipient: glint_extensions_ui::store_install::Asker =
                std::rc::Rc::new(move |notice, cx| {
                    // The host's foreground window gets the notice. Only a closed or untracked
                    // host hands it back to the store's general queue.
                    let Some(host) = project
                        .upgrade()
                        .filter(|h| ProjectHost::all(cx).contains(h))
                    else {
                        return Some(notice);
                    };
                    host.update(cx, |host, cx| host.notify(notice, cx));
                    None
                });
            install_from_store(
                &id,
                Why::Language { need, kind },
                root.clone(),
                system,
                Some(recipient),
                cx,
            );
        }
    }

    /// The old recommendation must not compete with an install for the same language. A file that
    /// waits for a pack asks for no server, whatever its suffix says.
    pub(super) fn language_install_in_progress(&self, id: &str, cx: &App) -> bool {
        if shop::peek(cx).is_some_and(|shop| shop.installing.contains_key(id)) {
            return true;
        }
        if self.language_pending.is_empty() {
            return false;
        }
        let profile = self.language_settings(cx);
        self.language_pending
            .iter()
            .filter_map(|request| request.doc.upgrade())
            .filter_map(|doc| Self::language_need(&doc, &profile.settings, cx))
            .any(|(need, _)| {
                matches!(need, LanguageNeed::Server(language)
                    if shop::offered_for(language.as_str()) == Some(id))
            })
    }
}

#[cfg(test)]
mod tests;
