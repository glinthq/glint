//! Which view of an extension a file opens in (`contributes.views` in its manifest).
//!
//! `workbench.editorAssociations` works as in VS Code: `{"*.excalidraw": "default"}` opens the text,
//! and a view's id opens that view, also for files its extension does not name. The longest pattern
//! that fits wins, a pattern with a `/` is matched with the whole path, and capitals do not matter.
//! Without a pattern that fits, a file opens in the view of the extension installed first.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glint_base::{config, extensions};
use glint_extensions::glint::installed::Installed;
use glint_l10n::Locale;
use gpui_kit::App;

use crate::extension_host;
use crate::language::glob_match;

/// The value of `workbench.editorAssociations` that means the text editor.
const TEXT: &str = "default";

/// A view of an extension that is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileView {
    /// Its extension's id.
    pub extension: String,
    /// Its extension's name, as people read it.
    pub extension_name: String,
    /// The version of the extension: another one may draw the file otherwise.
    pub version: String,
    /// Its id: `excalidraw.drawing`.
    pub id: String,
    /// What a file is in it, in English: "Drawing".
    title: String,
    /// The same in Russian, if its manifest has it.
    title_ru: Option<String>,
    /// The commands of an editing view. A plain picture has none.
    pub actions: Option<Vec<glint_extensions::glint::manifest::ViewAction>>,
    /// The fonts its pictures are drawn with.
    pub fonts: Vec<PathBuf>,
}

impl FileView {
    /// What a file is in it: "Drawing".
    pub fn title(&self, locale: Locale) -> &str {
        match (&self.title_ru, locale) {
            (Some(ru), Locale::Ru) => ru,
            _ => &self.title,
        }
    }
}

/// What `workbench.editorAssociations` says of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Association<'a> {
    /// The text editor.
    Text,
    /// The view with this id.
    View(&'a str),
}

/// What `associations` says of `path`; `None` when no pattern fits.
pub fn association<'a>(
    path: &Path,
    associations: &'a BTreeMap<String, String>,
) -> Option<Association<'a>> {
    let full = path.to_string_lossy().replace('\\', "/").to_lowercase();
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let (_, id) = associations
        .iter()
        .filter(|(pattern, _)| {
            let pattern = pattern.to_lowercase();
            if pattern.contains('/') {
                glob_match(&pattern, &full) || glob_match(&format!("**/{pattern}"), &full)
            } else {
                glob_match(&pattern, &name)
            }
        })
        .max_by_key(|(pattern, _)| pattern.len())?;
    Some(if id == TEXT {
        Association::Text
    } else {
        Association::View(id)
    })
}

/// Whether the setting opens `path` as text, whatever could show it.
pub fn opens_as_text(path: &Path, cx: &App) -> bool {
    let settings = config::settings(cx);
    association(path, &settings.workbench.editor_associations) == Some(Association::Text)
}

/// The view `path` has in the project at `root`, whether it opens in it or as text: the first of
/// [`views_of`].
pub fn view_of(path: &Path, root: Option<&Path>, cx: &App) -> Option<FileView> {
    views_of(path, root, cx).into_iter().next()
}

/// The views `path` has in the project at `root`: the one the setting names, then those of its
/// extensions in the order they were installed. None of an extension that is off, and none at all
/// where no code of extensions runs (`glint.smartMode`).
pub fn views_of(path: &Path, root: Option<&Path>, cx: &App) -> Vec<FileView> {
    let Some(name) = path.file_name().map(|name| name.to_string_lossy()) else {
        return Vec::new();
    };
    let listed = extensions::glint_extensions(cx);
    let on = extensions::switched_on(&listed, cx);
    // Most people have no such extension: nothing more is asked for each file.
    if on
        .iter()
        .all(|extension| extension.manifest.views.is_empty())
    {
        return Vec::new();
    }
    let settings = config::settings(cx);
    if !settings.glint.smart_mode {
        return Vec::new();
    }
    let named = match association(path, &settings.workbench.editor_associations) {
        Some(Association::View(id)) => Some(id),
        _ => None,
    };
    let mut fitting: Vec<_> = on
        .iter()
        .flat_map(|extension| {
            let views = extension.manifest.views.iter();
            views.map(move |view| (*extension, view))
        })
        .filter(|(_, view)| named == Some(view.id.as_str()) || view.fits(&name))
        .collect();
    if fitting.is_empty() {
        return Vec::new();
    }
    // Asked last: a project's own list may be read from its settings file.
    let off = extensions::disabled_for(root, cx);
    fitting.retain(|(extension, _)| {
        let id = &extension.manifest.id;
        !off.contains(id) && !extension_host::is_off(id, cx)
    });
    // The sort keeps the order of the others.
    fitting.sort_by_key(|(_, view)| named != Some(view.id.as_str()));
    fitting
        .into_iter()
        .map(|(extension, view)| file_view(extension, view, &name))
        .collect()
}

/// The view `path` opens in; `None` when it opens as it would without extensions.
pub fn opens_in(path: &Path, root: Option<&Path>, cx: &App) -> Option<FileView> {
    view_of(path, root, cx).filter(|_| !opens_as_text(path, cx))
}

fn file_view(
    extension: &Installed,
    view: &glint_extensions::glint::manifest::ViewContribution,
    name: &str,
) -> FileView {
    let manifest = &extension.manifest;
    FileView {
        extension: manifest.id.clone(),
        extension_name: manifest.name.clone(),
        version: manifest.version.clone(),
        id: view.id.clone(),
        title: view.title.clone(),
        title_ru: view.ru.clone(),
        // An association can offer a preview of another kind of file.
        // Only patterns covered by the permission can grant edits.
        actions: manifest
            .editable_views
            .get(&view.id)
            .filter(|_| view.fits(name))
            .cloned(),
        fonts: view.fonts.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_pattern_that_fits_says_what_a_file_opens_in() {
        let associations: BTreeMap<String, String> = [
            ("*.json", "tables.table"),
            ("*.Excalidraw.json", "excalidraw.drawing"),
            ("notes/*.excalidraw.json", "default"),
            ("*.excalidraw", "default"),
        ]
        .map(|(pattern, id)| (pattern.to_string(), id.to_string()))
        .into();
        let says = |path: &str| association(Path::new(path), &associations);
        assert_eq!(says("/p/a.json"), Some(Association::View("tables.table")));
        assert_eq!(
            says("/p/a.excalidraw.JSON"),
            Some(Association::View("excalidraw.drawing"))
        );
        assert_eq!(says("/p/notes/a.excalidraw.json"), Some(Association::Text));
        assert_eq!(says("/p/a.EXCALIDRAW"), Some(Association::Text));
        assert_eq!(says("/p/json"), None);
    }
}
