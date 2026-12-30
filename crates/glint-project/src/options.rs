//! Project-wide filtering options shared by the tree, the index, search and the watcher.

use std::path::{Component, Path, PathBuf};

use ignore::WalkBuilder;
use ignore::overrides::{Override, OverrideBuilder};

use crate::error::{Error, Result};

/// Directory names that are never shown, indexed, searched or reported, whatever the options say.
pub const ALWAYS_HIDDEN: &[&str] = &[".git"];

/// The default exclude globs (VS Code's default `files.exclude`).
pub const DEFAULT_EXCLUDES: &[&str] = &[
    "**/.git",
    "**/.svn",
    "**/.hg",
    "**/CVS",
    "**/.DS_Store",
    "**/Thumbs.db",
];

/// Filtering knobs for everything that enumerates project files.
///
/// Maps onto settings keys: `files.exclude` → [`exclude`](Self::exclude),
/// `explorer.excludeGitIgnore` → `!`[`tree_show_ignored`](Self::tree_show_ignored), etc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectOptions {
    /// Honour `.gitignore`, `.ignore`, `.git/info/exclude` and the global git excludes file.
    /// Applies to the index, search and watcher always, and to the tree unless
    /// [`tree_show_ignored`](Self::tree_show_ignored) is set.
    pub respect_gitignore: bool,
    /// The tree lists git-ignored entries anyway, flagged with `ignored = true` so the UI can
    /// dim them (as VS Code's explorer does). Has no effect on the index or search, but the
    /// watcher then reports ignored paths too, apart from the rest
    /// ([`WatchBatch::ignored`](crate::WatchBatch::ignored)).
    pub tree_show_ignored: bool,
    /// The tree lists what is hidden everywhere else too, flagged with `ignored = true` so the
    /// UI dims it: `.git`, [`exclude`](Self::exclude) matches (`.DS_Store`), dotfiles when
    /// [`show_hidden`](Self::show_hidden) is off and the [`left_out`](Self::left_out)
    /// folders. The product owner wants the Files tree to hide nothing. Has no effect on the
    /// index or search; the watcher then reports changes to such paths apart, as it does for
    /// ignored ones ([`WatchBatch::ignored`](crate::WatchBatch::ignored)).
    pub tree_show_excluded: bool,
    /// Show and index dotfiles (VS Code does).
    pub show_hidden: bool,
    /// Gitignore-style globs, relative to the root, that are hidden everywhere
    /// (`**/node_modules`, `*.pyc`, `build/`). Plain names match at any depth.
    pub exclude: Vec<String>,
    /// Follow symbolic links while indexing and searching.
    pub follow_links: bool,
    /// Folders, relative to the root, left out of the tree, the index, search and the watcher on
    /// their own, as `.git` is, whatever [`exclude`](Self::exclude) says: the folder of agent
    /// worktrees inside the project, whose files are other checkouts of the project and not its
    /// own. Folders that leave the root are skipped.
    pub left_out: Vec<PathBuf>,
}

impl Default for ProjectOptions {
    fn default() -> Self {
        Self {
            respect_gitignore: true,
            tree_show_ignored: false,
            tree_show_excluded: false,
            show_hidden: true,
            exclude: DEFAULT_EXCLUDES.iter().map(|s| (*s).to_owned()).collect(),
            follow_links: false,
            left_out: vec![PathBuf::from(crate::git::worktree::DEFAULT_FOLDER)],
        }
    }
}

/// A root-relative folder as an anchored glob with its special characters escaped, or
/// `None` for a folder that is not inside the root.
fn left_out_glob(folder: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in folder.components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_str()?;
                let mut escaped = String::with_capacity(part.len());
                for c in part.chars() {
                    if matches!(c, '*' | '?' | '[' | ']' | '{' | '}' | '\\' | '!') {
                        escaped.push('\\');
                    }
                    escaped.push(c);
                }
                parts.push(escaped);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| format!("/{}", parts.join("/")))
}

impl ProjectOptions {
    /// Whether the globs compile for the folder at `root`: an [`Error::InvalidPattern`]
    /// names the first that does not (a mistyped `files.exclude`).
    pub fn check(&self, root: &Path) -> Result<()> {
        self.overrides(root, &[], &[]).map(|_| ())
    }

    /// Compiles [`exclude`](Self::exclude) (plus `extra_excludes`, plus `includes` as a whitelist)
    /// into an [`Override`] rooted at `root`.
    ///
    /// Include globs also match everything below a matching directory (`src` → `src/**`).
    /// Excludes always win over includes.
    pub(crate) fn overrides(
        &self,
        root: &Path,
        includes: &[String],
        extra_excludes: &[String],
    ) -> Result<Override> {
        let mut builder = OverrideBuilder::new(root);
        let mut add = |glob: &str| -> Result<()> {
            builder
                .add(glob)
                .map(|_| ())
                .map_err(|err| Error::InvalidPattern {
                    pattern: glob.to_owned(),
                    message: err.to_string(),
                })
        };
        for include in includes.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let include = include.trim_start_matches("./");
            add(include)?;
            if !include.ends_with("/**") {
                add(&format!("{}/**", include.trim_end_matches('/')))?;
            }
        }
        for exclude in self.exclude.iter().chain(extra_excludes) {
            let exclude = exclude.trim();
            if exclude.is_empty() {
                continue;
            }
            add(&format!("!{}", exclude.trim_start_matches("./")))?;
        }
        for glob in self
            .left_out
            .iter()
            .filter_map(|folder| left_out_glob(folder))
        {
            add(&format!("!{glob}"))?;
        }
        builder.build().map_err(|err| Error::InvalidPattern {
            pattern: self.exclude.join(", "),
            message: err.to_string(),
        })
    }

    /// A [`WalkBuilder`] for `walk_root` configured from these options. `project_root` anchors
    /// the exclude globs. `.git` directories are always skipped.
    pub(crate) fn walk_builder(
        &self,
        project_root: &Path,
        walk_root: &Path,
        includes: &[String],
        extra_excludes: &[String],
    ) -> Result<WalkBuilder> {
        let overrides = self.overrides(project_root, includes, extra_excludes)?;
        let mut builder = WalkBuilder::new(walk_root);
        builder
            .standard_filters(false)
            .hidden(!self.show_hidden)
            .parents(true)
            .ignore(self.respect_gitignore)
            .git_ignore(self.respect_gitignore)
            .git_global(self.respect_gitignore)
            .git_exclude(self.respect_gitignore)
            .require_git(false)
            .follow_links(self.follow_links)
            .overrides(overrides)
            .filter_entry(|entry| !is_always_hidden(entry.file_name()));
        Ok(builder)
    }

    /// Builds an incremental matcher for gitignore rules only (no excludes, no hidden-file
    /// filtering) — used to classify single paths (tree listing, watcher events) without
    /// walking. `None` when [`respect_gitignore`](Self::respect_gitignore) is off.
    pub(crate) fn gitignore_matcher(&self, root: &Path) -> Option<ignore::IncrementalIgnore> {
        if !self.respect_gitignore {
            return None;
        }
        let mut builder = WalkBuilder::new(root);
        builder
            .standard_filters(false)
            .hidden(false)
            .parents(true)
            .ignore(true)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .require_git(false);
        builder.build_matchers().pop()
    }
}

/// How a single path relates to the project filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Shown, indexed and searched.
    Visible,
    /// Git-ignored: hidden unless the tree shows ignored entries dimmed.
    Ignored,
    /// Hidden everywhere (`.git`, excludes, dotfiles when hidden files are off).
    Excluded,
}

/// Classifies individual root-relative paths against [`ProjectOptions`] without walking.
///
/// Caches compiled ignore files per directory; call [`PathFilter::reload`] after an ignore
/// file changed.
pub(crate) struct PathFilter {
    root: std::path::PathBuf,
    options: ProjectOptions,
    excludes: Override,
    gitignore: Option<ignore::IncrementalIgnore>,
}

impl PathFilter {
    pub(crate) fn new(root: &Path, options: &ProjectOptions) -> Result<Self> {
        Ok(Self {
            root: root.to_path_buf(),
            excludes: options.overrides(root, &[], &[])?,
            gitignore: options.gitignore_matcher(root),
            options: options.clone(),
        })
    }

    /// Drops cached ignore rules so edited `.gitignore` files are picked up.
    pub(crate) fn reload(&mut self) {
        self.gitignore = self.options.gitignore_matcher(&self.root);
    }

    /// Classifies `rel` (relative to the root, no `..`). Ancestors are checked too.
    pub(crate) fn classify(&mut self, rel: &Path, is_dir: bool) -> Verdict {
        if rel.as_os_str().is_empty() {
            return Verdict::Visible;
        }
        let components: Vec<_> = rel.components().collect();
        let mut prefix = self.root.clone();
        for (i, component) in components.iter().enumerate() {
            let name = component.as_os_str();
            if is_always_hidden(name) || (!self.options.show_hidden && is_hidden_name(name)) {
                return Verdict::Excluded;
            }
            prefix.push(name);
            let last = i + 1 == components.len();
            if self
                .excludes
                .matched(&prefix, if last { is_dir } else { true })
                .is_ignore()
            {
                return Verdict::Excluded;
            }
        }
        let ignored = self
            .gitignore
            .as_mut()
            .is_some_and(|matcher| matcher.matched(rel, is_dir).is_ignore());
        if ignored {
            Verdict::Ignored
        } else {
            Verdict::Visible
        }
    }
}

/// True for names that are hidden unconditionally ([`ALWAYS_HIDDEN`]).
pub fn is_always_hidden(name: &std::ffi::OsStr) -> bool {
    ALWAYS_HIDDEN.iter().any(|hidden| name == *hidden)
}

/// True when `name` is a dotfile.
pub(crate) fn is_hidden_name(name: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes().first() == Some(&b'.')
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignore::Match;

    #[test]
    fn a_glob_that_does_not_compile_is_named() {
        let root = Path::new("/project");
        ProjectOptions::default().check(root).unwrap();
        let mistyped = ProjectOptions {
            exclude: vec!["**/*.tmp".into(), "a[".into()],
            ..ProjectOptions::default()
        };
        match mistyped.check(root) {
            Err(Error::InvalidPattern { pattern, .. }) => {
                assert!(pattern.contains("a["), "{pattern}")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn excludes_and_includes_compile() {
        let options = ProjectOptions {
            exclude: vec!["**/node_modules".into(), "*.log".into()],
            ..ProjectOptions::default()
        };
        let root = Path::new("/project");
        let ov = options
            .overrides(root, &["src".into()], &["target".into()])
            .expect("valid globs");
        assert!(matches!(
            ov.matched("/project/src/main.rs", false),
            Match::Whitelist(_)
        ));
        assert!(ov.matched("/project/README.md", false).is_ignore());
        assert!(ov.matched("/project/src/debug.log", false).is_ignore());
        assert!(ov.matched("/project/node_modules", true).is_ignore());
        assert!(ov.matched("/project/target", true).is_ignore());
    }
}
