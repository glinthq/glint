//! Paths in CSS, SCSS and Less, as VS Code's CSS server resolves them, and in HTML.

use std::path::{Path, PathBuf};

use super::{Resolver, ancestors, file, with_suffix};

impl Resolver {
    /// A CSS path: relative to the file, `/` from the project root, `~pkg/x` in
    /// `node_modules`; SCSS partials and Less's own extension. A bare SCSS path that names
    /// nothing next to the file is looked for in `node_modules` too.
    pub(super) fn css(&mut self, target: &str, from: &Path, dir: &Path) -> Option<PathBuf> {
        let flavor = from.extension().and_then(|e| e.to_str()).unwrap_or("css");
        if let Some(package) = target.strip_prefix('~') {
            return in_node_modules(dir, package, flavor);
        }
        if let Some(rooted) = target.strip_prefix('/') {
            return styled(&self.root.as_ref()?.join(rooted), flavor);
        }
        styled(&dir.join(target), flavor).or_else(|| {
            let bare = !target.starts_with('.');
            bare.then(|| in_node_modules(dir, target, flavor)).flatten()
        })
    }

    /// An HTML path: relative to the file, `/` from the project root. A `//host` path is
    /// another site's.
    pub(super) fn html(&mut self, target: &str, dir: &Path) -> Option<PathBuf> {
        if target.starts_with("//") {
            return None;
        }
        let path = match target.strip_prefix('/') {
            Some(rooted) => self.root.as_ref()?.join(rooted),
            None => dir.join(target),
        };
        file(path)
    }
}

/// `path` as a stylesheet of `flavor` (`css`, `scss`, `sass`, `less`) names it.
fn styled(path: &Path, flavor: &str) -> Option<PathBuf> {
    if let Some(found) = file(path.to_path_buf()) {
        return Some(found);
    }
    match flavor {
        "scss" | "sass" => {
            let name = path.file_name()?.to_str()?;
            let partial = path.with_file_name(format!("_{name}"));
            [
                with_suffix(path, ".scss"),
                with_suffix(&partial, ".scss"),
                with_suffix(path, ".sass"),
                with_suffix(&partial, ".sass"),
                path.join("_index.scss"),
                path.join("index.scss"),
                with_suffix(path, ".css"),
            ]
            .into_iter()
            .find_map(file)
        }
        "less" => file(with_suffix(path, ".less")),
        _ => None,
    }
}

fn in_node_modules(dir: &Path, path: &str, flavor: &str) -> Option<PathBuf> {
    ancestors(dir).find_map(|up| styled(&up.join("node_modules").join(path), flavor))
}
