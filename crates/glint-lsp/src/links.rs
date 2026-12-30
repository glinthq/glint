//! Links in code without a server: the file a reference in a file names.
//!
//! Glint ships no language server, and a project often has none installed (a TypeScript
//! project has `tsc` but not `typescript-language-server`). So the paths in code are
//! resolved here, from the files on disk alone, as the tools that read them do:
//!
//! - a **module specifier** as TypeScript resolves it, types first: the path with
//!   TypeScript's extensions (a `.js` path names its `.ts` first), a folder's
//!   `package.json` or `index`, `compilerOptions.paths` and `baseUrl` of the nearest
//!   `tsconfig.json` or `jsconfig.json` (with `extends` and `references`), packages in
//!   `node_modules` from the file's folder up (`exports`, `types`, `@types/…`, `main`),
//!   and Node's own modules (`node:fs`) in `@types/node`;
//! - a **CSS path** as VS Code's CSS server does: relative to the file, `/` from the
//!   project root, SCSS partials (`_x.scss`, `x/_index.scss`), `~pkg` in `node_modules`;
//! - an **HTML path**: relative to the file, `/` from the project root.
//!
//! Only a file that exists is an answer: a folder or a path that names nothing is `None`.
//! Nothing is run and nothing is written; a [`Resolver`] reads each configuration and
//! `package.json` once, so one resolver serves one pass over a document.
//!
//! ```
//! use glint_lsp::links::{ReferenceKind, Resolver};
//! let dir = glint_platform::temp::run_dir("glint-links-doc");
//! std::fs::create_dir_all(dir.join("src")).unwrap();
//! std::fs::write(dir.join("src/foo.ts"), "").unwrap();
//! let mut resolver = Resolver::new(Some(&dir));
//! let found = resolver.resolve(ReferenceKind::Module, "./foo", &dir.join("src/main.ts"));
//! assert_eq!(found, Some(dir.join("src/foo.ts")));
//! # std::fs::remove_dir_all(&dir).unwrap();
//! ```

mod module;
mod package;
mod styles;
mod tsconfig;

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

/// What a reference is, which decides how it resolves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReferenceKind {
    /// A JavaScript or TypeScript module specifier.
    Module,
    /// A path in CSS, SCSS or Less.
    Css,
    /// An HTML `src` or `href` value.
    Html,
}

/// Resolves the references of one pass, reading each configuration once.
pub struct Resolver {
    root: Option<PathBuf>,
    /// Parsed JSON files (`package.json`, configurations), by path; `None` for one that
    /// is missing or broken.
    json: HashMap<PathBuf, Option<Arc<Value>>>,
    /// The configuration that governs the files of a folder, by folder.
    configs: HashMap<PathBuf, Option<Arc<tsconfig::Config>>>,
}

impl Resolver {
    /// A resolver for files of the project at `root` (the workspace folder): `/` paths of
    /// CSS and HTML start there, and configurations are looked for up to it.
    pub fn new(root: Option<&Path>) -> Self {
        Self {
            root: root.map(Path::to_path_buf),
            json: HashMap::new(),
            configs: HashMap::new(),
        }
    }

    /// The file `target`, a reference of `kind` written in the file `from`, names.
    /// `None` when it names no file that exists.
    pub fn resolve(&mut self, kind: ReferenceKind, target: &str, from: &Path) -> Option<PathBuf> {
        let target = strip_query(target.trim(), kind);
        if target.is_empty() {
            return None;
        }
        let dir = from.parent()?;
        let found = match kind {
            ReferenceKind::Module => self.module(target, from, dir),
            ReferenceKind::Css => self.css(target, from, dir),
            ReferenceKind::Html => self.html(target, dir),
        }?;
        Some(normalize(&found))
    }

    /// The parsed JSON of `path`, read once.
    fn json(&mut self, path: &Path) -> Option<Arc<Value>> {
        if let Some(known) = self.json.get(path) {
            return known.clone();
        }
        let value = glint_lint::read_jsonc(path).map(Arc::new);
        self.json.insert(path.to_path_buf(), value.clone());
        value
    }
}

/// `target` without a query or a fragment (`./a.svg?raw`, `./b.css#x`), which name
/// nothing on disk. A module specifier keeps its `#`: `#app/*` is a name (a package's
/// `imports`, a `paths` alias).
fn strip_query(target: &str, kind: ReferenceKind) -> &str {
    let end = match kind {
        ReferenceKind::Module => target.find('?'),
        ReferenceKind::Css | ReferenceKind::Html => target.find(['?', '#']),
    };
    &target[..end.unwrap_or(target.len())]
}

/// `path` with `.` and `..` taken out by its text (no link is followed).
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// `path` with `suffix` appended to its last part (`foo` + `.ts` = `foo.ts`; unlike
/// `with_extension`, `vite.config` + `.ts` keeps `.config`).
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// `path` when it is a file.
fn file(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}

/// The folders from `dir` up to the filesystem's root, nearest first.
fn ancestors(dir: &Path) -> impl Iterator<Item = &Path> {
    dir.ancestors()
}
