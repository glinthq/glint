//! A folder's links in code: the host finds the links of the folder's open documents, whichever
//! window shows them, and keeps where each leads. A window hands them to its editors and follows
//! them (`workspace/links.rs`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use glint_editor::{Document, EditorLink};
use glint_lsp::links::{ReferenceKind, Resolver};
use glint_syntax::{LinkKind, LinkSpan, SyntaxTree};
use glint_text::Rope;
use gpui_kit::{AppContext as _, Context, Entity, EntityId, Task, WeakEntity};

use super::{HostEvent, ProjectHost};
use crate::markdown::links::{Base, LinkTarget, resolve_link};
use glint_base::config;

/// How long typing must stop before a document's links are found again.
pub const LINKS_DELAY: Duration = Duration::from_millis(500);

/// Files larger than this have no links, as they are not linted.
pub const MAX_LINKED_FILE: usize = 2 * 1024 * 1024;

/// Where a link leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkPlace {
    /// A file, at a 0-based line when the link names one.
    File {
        /// The file.
        path: PathBuf,
        /// 0-based line.
        line: Option<u32>,
    },
    /// A web address, for the browser.
    Web(String),
}

/// A link found in a text: its bytes, where it leads, what the card calls that, and
/// whether it is underlined before ⌘ is held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundLink {
    /// Bytes of the path or address.
    pub range: Range<usize>,
    /// Where it leads.
    pub place: LinkPlace,
    /// What the hover card names.
    pub label: String,
    /// VS Code's document links are underlined; an import's path is not.
    pub underlined: bool,
}

/// The links of `text` (the file `file` in the workspace `root`): its spans resolved on
/// disk; a path that names no file is none. Blocks on the disk.
pub fn find_links(
    text: &Rope,
    tree: Option<&SyntaxTree>,
    file: Option<&Path>,
    root: Option<&Path>,
) -> Vec<FoundLink> {
    let spans = match tree {
        Some(tree) => tree.links(text, 0..text.len()),
        None => glint_syntax::web_addresses(text, 0..text.len()),
    };
    let mut resolver = Resolver::new(root);
    let home = dirs::home_dir();
    let own = text.to_string();
    spans
        .into_iter()
        .filter_map(|span| {
            let (place, underlined) = resolve(&mut resolver, &span, file, root, &own)?;
            let label = match &place {
                LinkPlace::File { path, line } if Some(path.as_path()) == file => {
                    match (line, &span.target) {
                        // A heading of the same file is named as written (`#install`).
                        (Some(_), target) if target.starts_with('#') => target.clone(),
                        _ => display_path(path, root, home.as_deref()),
                    }
                }
                LinkPlace::File { path, .. } => display_path(path, root, home.as_deref()),
                LinkPlace::Web(address) => address.clone(),
            };
            Some(FoundLink {
                range: span.range,
                place,
                label,
                underlined,
            })
        })
        .collect()
}

/// Where `span` leads, and whether it is underlined before ⌘. `own` is the text of
/// `file` (its headings, for a `#heading` link).
pub fn resolve(
    resolver: &mut Resolver,
    span: &LinkSpan,
    file: Option<&Path>,
    root: Option<&Path>,
    own: &str,
) -> Option<(LinkPlace, bool)> {
    let file_place = |path: PathBuf| LinkPlace::File { path, line: None };
    match span.kind {
        LinkKind::Web => Some((LinkPlace::Web(span.target.clone()), true)),
        LinkKind::Module => resolver
            .resolve(ReferenceKind::Module, &span.target, file?)
            .map(|path| (file_place(path), false)),
        LinkKind::Css => resolver
            .resolve(ReferenceKind::Css, &span.target, file?)
            .map(|path| (file_place(path), true)),
        LinkKind::Html => resolver
            .resolve(ReferenceKind::Html, &span.target, file?)
            .map(|path| (file_place(path), true)),
        LinkKind::Markdown => {
            let base = Base {
                dir: file?.parent()?.to_path_buf(),
                root: root.map(Path::to_path_buf),
            };
            let is_markdown = |path: &Path| {
                glint_syntax::detect(path) == Some(glint_syntax::LanguageId::Markdown)
            };
            let place = match resolve_link(&span.target, &base, Path::exists, is_markdown) {
                LinkTarget::File { path, line } => LinkPlace::File { path, line },
                // Another Markdown file, at its heading when the link names one that is
                // there (else at its top, as the preview opens it).
                LinkTarget::Markdown { path, anchor } => {
                    let line = anchor.and_then(|anchor| {
                        let text = std::fs::read_to_string(&path).ok()?;
                        heading_line(&text, &anchor)
                    });
                    LinkPlace::File { path, line }
                }
                // A heading of this file is a link only when the file has it.
                LinkTarget::Anchor(anchor) => LinkPlace::File {
                    path: file?.to_path_buf(),
                    line: Some(heading_line(own, &anchor)?),
                },
                LinkTarget::Web(address) => LinkPlace::Web(address),
                LinkTarget::Nothing => return None,
            };
            Some((place, true))
        }
    }
    .filter(|(place, _)| match place {
        LinkPlace::File { path, .. } => path.is_file(),
        _ => true,
    })
}

/// The 0-based line of the heading of Markdown `text` whose anchor is `anchor`, by the
/// preview's rules (GitHub's anchors, compared without case; front matter and code are
/// no headings).
pub fn heading_line(text: &str, anchor: &str) -> Option<u32> {
    let prepared = crate::markdown::source::prepare(text, true);
    let block = prepared.block_of_slug(anchor)?;
    Some(prepared.blocks.get(block)?.lines.start)
}

/// `editor.links` for `document`'s language (a `"[markdown]"` block may turn it off
/// there alone), as its editors have it.
pub fn links_enabled(document: &Entity<Document>, cx: &gpui_kit::App) -> bool {
    let language = document.read(cx).language().map(|l| l.as_str());
    config::language_settings(language, cx).editor.links
}

/// How the card names a file: relative to the workspace (`src/lib/api.ts`), else with
/// `~` for the home folder, else in full.
fn display_path(path: &Path, root: Option<&Path>, home: Option<&Path>) -> String {
    if let Some(root) = root.filter(|root| path.starts_with(root)) {
        // With `/` on every system, as Glint names a file of the workspace elsewhere.
        return glint_base::item::display_path(path, Some(root));
    }
    if let Some(relative) = home.and_then(|home| path.strip_prefix(home).ok()) {
        return Path::new("~").join(relative).display().to_string();
    }
    path.display().to_string()
}

/// Where each link handed to an editor leads, by its id: the host's, read by every window
/// (a ⌘-click follows it).
pub type LinkPlaces = Rc<RefCell<HashMap<u64, LinkPlace>>>;

/// A folder's links.
#[derive(Default)]
pub struct HostLinks {
    /// Where each link handed to an editor leads, by its id.
    pub places: LinkPlaces,
    next_id: u64,
    documents: HashMap<EntityId, DocumentLinks>,
}

#[derive(Default)]
struct DocumentLinks {
    /// The ids handed out for its last links.
    ids: Vec<u64>,
    /// The pass waiting or running.
    task: Option<Task<()>>,
    /// The tree was behind the text: the next reparse finds the links.
    waiting_for_syntax: bool,
    /// The last pass had no tree (plain text, a language not picked yet): a tree that
    /// comes later finds the rest.
    ran_without_tree: bool,
    /// `editor.links` for the document's language at the last pass.
    enabled: Option<bool>,
}

impl ProjectHost {
    /// A document changed: its links are found again (at once after it was read, 500 ms
    /// after typing stops).
    pub fn links_document_event(
        &mut self,
        document: &Entity<Document>,
        event: &glint_editor::DocumentEvent,
        cx: &mut Context<Self>,
    ) {
        use glint_editor::DocumentEvent as E;
        match event {
            E::Loaded | E::Reloaded | E::PathChanged => {
                self.links_schedule(document, Duration::ZERO, cx)
            }
            E::Edited { .. } => self.links_schedule(document, LINKS_DELAY, cx),
            E::SyntaxChanged => {
                let waiting = self
                    .links
                    .documents
                    .get(&document.entity_id())
                    .is_some_and(|state| state.waiting_for_syntax || state.ran_without_tree);
                if waiting {
                    self.links_schedule(document, Duration::ZERO, cx);
                }
            }
            _ => {}
        }
    }

    /// Files appeared or went in the project: a missing import may name one now. A pass
    /// already running is started again, since it may have looked before the file came.
    pub fn links_files_changed(&mut self, cx: &mut Context<Self>) {
        let documents: Vec<Entity<Document>> = self
            .documents
            .all()
            .into_iter()
            .map(|(_, document)| document)
            .collect();
        for document in documents {
            self.links_schedule(&document, Duration::ZERO, cx);
        }
    }

    /// The settings changed: a document whose `editor.links` turned on (its language's
    /// value) finds its links.
    pub fn links_settings_changed(&mut self, cx: &mut Context<Self>) {
        let documents: Vec<Entity<Document>> = self
            .documents
            .all()
            .into_iter()
            .map(|(_, document)| document)
            .collect();
        for document in documents {
            let enabled = links_enabled(&document, cx);
            let Some(state) = self.links.documents.get_mut(&document.entity_id()) else {
                continue;
            };
            let before = state.enabled.replace(enabled);
            if enabled && before == Some(false) {
                self.links_schedule(&document, Duration::ZERO, cx);
            }
        }
    }

    /// The state of `document`'s links. The first time, the host watches for the
    /// document to go (its last tab closed, the preview too): its links go with it.
    fn links_state(
        &mut self,
        document: &Entity<Document>,
        cx: &mut Context<Self>,
    ) -> &mut DocumentLinks {
        let id = document.entity_id();
        if !self.links.documents.contains_key(&id) {
            cx.observe_release(document, move |this, _, _| this.links_forget(id))
                .detach();
        }
        self.links.documents.entry(id).or_default()
    }

    /// `id`'s document went: its links' places go.
    fn links_forget(&mut self, id: EntityId) {
        if let Some(state) = self.links.documents.remove(&id) {
            let mut places = self.links.places.borrow_mut();
            for link in state.ids {
                places.remove(&link);
            }
        }
    }

    /// Finds `document`'s links after `delay` (a newer call replaces the waiting one).
    pub fn links_schedule(
        &mut self,
        document: &Entity<Document>,
        delay: Duration,
        cx: &mut Context<Self>,
    ) {
        let weak = document.downgrade();
        let executor = cx.background_executor().clone();
        let task = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                executor.timer(delay).await;
            }
            this.update(cx, |this, cx| this.links_run(weak, cx)).ok();
        });
        let state = self.links_state(document, cx);
        state.task = Some(task);
    }

    /// Takes a snapshot of the document and finds its links off the main thread.
    fn links_run(&mut self, document: WeakEntity<Document>, cx: &mut Context<Self>) {
        let Some(document) = document.upgrade() else {
            return;
        };
        let id = document.entity_id();
        let enabled = links_enabled(&document, cx);
        let (text, tree, file, version, expects_tree) = {
            let doc = document.read(cx);
            (
                doc.text().clone(),
                doc.syntax_tree().cloned(),
                doc.path().map(Path::to_path_buf),
                doc.version(),
                doc.language().is_some_and(|l| l.has_grammar()) && !doc.exceeds_syntax_limit(),
            )
        };
        let state = self.links.documents.entry(id).or_default();
        if tree.as_ref().is_some_and(SyntaxTree::is_stale) {
            // The tree has not caught up with the text: its reparse finds them.
            state.waiting_for_syntax = true;
            state.task = None;
            return;
        }
        // A language with a grammar and no tree yet (picked after the file opened, a
        // reload that recovered): web addresses now, the rest when the parse is done.
        state.waiting_for_syntax = tree.is_none() && expects_tree;
        state.ran_without_tree = tree.is_none();
        state.enabled = Some(enabled);
        if !enabled || text.len() > MAX_LINKED_FILE {
            state.task = None;
            self.links_found(&document, version, Vec::new(), cx);
            return;
        }
        let root = self.root.clone();
        let found = cx.background_spawn(async move {
            find_links(&text, tree.as_ref(), file.as_deref(), root.as_deref())
        });
        let weak = document.downgrade();
        let task = cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                if let Some(document) = weak.upgrade() {
                    if let Some(state) = this.links.documents.get_mut(&document.entity_id()) {
                        state.task = None;
                    }
                    this.links_found(&document, version, found, cx);
                }
            })
            .ok();
        });
        let state = self.links.documents.entry(id).or_default();
        state.task = Some(task);
    }

    /// Keeps where `found` (links of `document`'s text of `version`) lead, and has every
    /// window hand them to its editors of the document.
    fn links_found(
        &mut self,
        document: &Entity<Document>,
        version: u64,
        found: Vec<FoundLink>,
        cx: &mut Context<Self>,
    ) {
        let state = self
            .links
            .documents
            .entry(document.entity_id())
            .or_default();
        let mut places = self.links.places.borrow_mut();
        for id in std::mem::take(&mut state.ids) {
            places.remove(&id);
        }
        let mut links = Vec::with_capacity(found.len());
        let mut ids = Vec::with_capacity(found.len());
        for link in found {
            self.links.next_id += 1;
            let id = self.links.next_id;
            places.insert(id, link.place);
            ids.push(id);
            links.push(EditorLink {
                range: link.range,
                label: link.label.into(),
                underlined: link.underlined,
                id,
            });
        }
        drop(places);
        if let Some(state) = self.links.documents.get_mut(&document.entity_id()) {
            state.ids = ids;
        }
        // Every window hands them to its editors of the document.
        cx.emit(HostEvent::Links {
            document: document.clone(),
            version,
            links,
        });
    }
}

#[cfg(test)]
mod tests {
    use glint_tools::test_support::TempDir;

    use super::*;

    /// The links of each kind of file, as the card names them, and the file and line each opens.
    /// What names nothing is no link. Only an import's path waits for ⌘ to be underlined.
    #[test]
    fn every_kind_of_path_leads_to_its_file_and_line() {
        let dir = TempDir::new("links").expect("a folder");
        for (path, text) in [
            ("src/foo.ts", ""),
            ("src/b.css", ""),
            ("docs/b.md", "# B\n\n## Install\n"),
            // Front matter is no heading, whatever GitHub makes of it.
            ("docs/c.md", "---\ntitle: Hello\n---\n\n# C\n"),
        ] {
            glint_tools::test_support::write(dir.path(), path, text).expect("written");
        }
        for (file, text, links) in [
            (
                "src/a.ts",
                "import \"./foo\"; import \"./nope\"; // https://tryglint.dev",
                "src/foo.ts => src/foo.ts\n_https://tryglint.dev_ => https://tryglint.dev",
            ),
            (
                "src/a.vue",
                "<script lang=\"ts\">\nimport \"./foo\";\n</script>\n",
                "src/foo.ts => src/foo.ts",
            ),
            (
                "src/a.css",
                "@import \"./b.css\";",
                "_src/b.css_ => src/b.css",
            ),
            (
                "index.html",
                "<script src=\"/src/foo.ts\"></script>",
                "_src/foo.ts_ => src/foo.ts",
            ),
            (
                "docs/a.md",
                "# Title\n\n[1](../src/foo.ts#L3) [2](b.md#install) [3](#TITLE)\n\
                 [4](c.md#title-hello) [5](#nope) [6](nope.md) [7](https://tryglint.dev)\n",
                "_src/foo.ts_ => src/foo.ts:3\n_docs/b.md_ => docs/b.md:3\n\
                 _#TITLE_ => docs/a.md:1\n_docs/c.md_ => docs/c.md\n\
                 _https://tryglint.dev_ => https://tryglint.dev",
            ),
            (
                "a.txt",
                "./src/foo.ts https://tryglint.dev",
                "_https://tryglint.dev_ => https://tryglint.dev",
            ),
        ] {
            let path = dir.path().join(file);
            glint_tools::test_support::write(dir.path(), file, text).expect("written");
            let rope = Rope::from_str(text);
            let tree = glint_syntax::detect(&path)
                .map(|language| SyntaxTree::parse(language, &rope).expect("parsed"));
            let found = find_links(&rope, tree.as_ref(), Some(&path), Some(dir.path()));
            let shown = found.into_iter().map(|link| {
                let name = match link.underlined {
                    true => format!("_{}_", link.label),
                    false => link.label,
                };
                let place = match link.place {
                    LinkPlace::Web(address) => address,
                    LinkPlace::File { path, line } => {
                        let line = line.map(|line| format!(":{}", line + 1));
                        glint_base::item::display_path(&path, Some(dir.path()))
                            + &line.unwrap_or_default()
                    }
                };
                format!("{name} => {place}")
            });
            assert_eq!(shown.collect::<Vec<_>>().join("\n"), links, "{file}");
        }
    }
}
