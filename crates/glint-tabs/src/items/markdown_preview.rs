//! The Markdown preview: a read-only tab that renders a Markdown file as it is
//! edited (VS Code's "Markdown: Open Preview").
//!
//! The tab holds the file's [`Document`], the same one its editors show, and hands
//! its text to gpui-kit's `TextView` at most once every [`THROTTLE`] while it is
//! being edited; `TextView` parses in the background. The workspace decides which
//! file a preview shows (it keeps its own, unless it follows the Markdown editor that
//! was active last) and which editor it scrolls with.
//! The design is `docs/design/mockups/MarkdownPreview*.dc.html`.

pub use glint_project_host::markdown::{links, source};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glint_editor::{Document, DocumentEvent, Editor, EditorEvent};
use glint_platform::num::saturate;
use glint_ui::{IconName, icon};
use gpui_kit::base::text::{MarkdownExtensions, MarkdownNode, markdown_ast as mdast};
use gpui_kit::base::{TextView, TextViewState, TextViewStyle};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, HighlightStyle, Hsla, Image, ImageSource, InteractiveElement, IntoElement,
    ListOffset, MouseButton, MouseDownEvent, ParentElement, Render, Resource, SharedString,
    SharedUri, StyleRefinement, Styled, Subscription, Task, WeakEntity, Window, canvas, div, fill,
    point, prelude::FluentBuilder as _, px, relative, size,
};

pub use links::{Base, ImageTarget, LinkTarget};
pub use source::{Block, Heading, Prepared};

use glint_base::item::{ItemEvent, ItemStatus, Request, TabIcon, TabItem};
use glint_base::persistence::SerializedItem;

/// The preview takes the document's text at most this often while it changes.
pub const THROTTLE: Duration = Duration::from_millis(100);

/// The custom block that stands for an image that cannot be shown.
const PLACEHOLDER: &str = "glint-image-placeholder";

/// GitHub's alerts (`> [!NOTE]`): the name, the title shown, and the icon.
const ALERTS: [(&str, &str, IconName); 5] = [
    ("note", "Note", IconName::Info),
    ("tip", "Tip", IconName::Lightbulb),
    ("important", "Important", IconName::MessageSquareWarning),
    ("warning", "Warning", IconName::TriangleAlert),
    ("caution", "Caution", IconName::OctagonAlert),
];

/// What an image placeholder says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placeholder {
    /// The image's alt text.
    pub alt: String,
    /// Why there is no image: "images/a.png was not found".
    pub reason: String,
}

impl Placeholder {
    /// The placeholder for an image Glint does not show, `None` for one it does.
    pub fn for_image(url: &str, alt: &str, base: &Base) -> Option<Self> {
        let reason = match links::resolve_image(url, base, Path::exists) {
            ImageTarget::Missing(path) => format!("{path} was not found"),
            ImageTarget::Blocked(_) => "Only https images are loaded".to_string(),
            ImageTarget::File(_) | ImageTarget::Web(_) | ImageTarget::Data => return None,
        };
        Some(Self {
            alt: alt.to_string(),
            reason,
        })
    }
}

/// The image of a top-level block that is only an image (`![alt](url)` on its own
/// line, or an HTML `<img>`): its url and alt text.
fn lone_image(node: &mdast::Node) -> Option<(String, String)> {
    match node {
        mdast::Node::Paragraph(p) => match p.children.as_slice() {
            [mdast::Node::Image(image)] => Some((image.url.clone(), image.alt.clone())),
            _ => None,
        },
        mdast::Node::Html(html) => {
            let value = html.value.trim();
            let lower = value.to_ascii_lowercase();
            if !lower.starts_with("<img") || lower[4..].contains('<') {
                return None;
            }
            let src = source::attribute_value(value, "src")?;
            let alt = source::attribute_value(value, "alt").unwrap_or_default();
            Some((src, alt))
        }
        _ => None,
    }
}

/// The Markdown preview tab.
pub struct MarkdownPreview {
    document: Entity<Document>,
    follows: bool,
    root: Option<PathBuf>,
    state: Entity<TextViewState>,
    prepared: Arc<Prepared>,
    /// The theme the text was prepared for (`<picture>` picks by it).
    dark: bool,
    /// The pending hand-over of the document's text.
    update: Option<Task<()>>,
    /// When the text was last handed over.
    handed_at: Option<Instant>,
    /// How many times it was.
    handed: usize,
    /// The editor it scrolls with.
    editor: Option<WeakEntity<Editor>>,
    /// The block of that editor's caret line.
    caret_block: Option<usize>,
    /// The editor top row a sync from the preview asked for: its echo is ignored.
    expected_top: Option<f32>,
    /// Where the list was scrolled to last, by this preview or seen by it: a
    /// frame that finds it elsewhere saw the person scroll.
    last_top: Option<ListOffset>,
    /// Decoded `data:` images, so each is decoded once.
    images: Arc<Mutex<HashMap<SharedUri, Arc<Image>>>>,
    /// Bumped when the file changes, so the text is parsed again for its folder.
    parser_revision: u64,
    /// The document changed after the text being prepared was read: it goes
    /// again once that one is in.
    stale: bool,
    /// The hand-over the view's position was last set for (see
    /// [`Self::frame_drawn`]).
    positioned: usize,
    /// A heading to show once the text of a file just switched to is laid out.
    pending_anchor: Option<String>,
    /// The list was moved by this preview, not by the person, since the last frame.
    programmatic: bool,
    /// What the workspace opened with the document and only tabs hold (its git
    /// gutter), kept alive while this preview shows it.
    held: Option<gpui_kit::AnyEntity>,
    _document: Subscription,
    _editor: Vec<Subscription>,
}

impl EventEmitter<ItemEvent> for MarkdownPreview {}

impl Focusable for MarkdownPreview {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        // The text view's own, which its copy and select-all listen on.
        self.state.read(cx).focus_handle().clone()
    }
}

impl MarkdownPreview {
    /// A preview of `document`, which it keeps; `root` is the workspace root (`/` paths).
    pub fn new(document: Entity<Document>, root: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| TextViewState::markdown("", cx).selectable(true));
        let subscription = Self::subscribe(&document, cx);
        let dark = is_dark(cx);
        let mut preview = Self {
            document,
            follows: false,
            root,
            state,
            prepared: Arc::default(),
            dark,
            update: None,
            handed_at: None,
            handed: 0,
            editor: None,
            caret_block: None,
            expected_top: None,
            last_top: None,
            images: Arc::default(),
            parser_revision: 0,
            stale: false,
            positioned: 0,
            pending_anchor: None,
            programmatic: false,
            held: None,
            _document: subscription,
            _editor: Vec::new(),
        };
        preview.hand_over(Duration::ZERO, cx);
        preview
    }

    fn subscribe(document: &Entity<Document>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(document, |this, _, event: &DocumentEvent, cx| match event {
            DocumentEvent::Edited { .. } | DocumentEvent::Loaded | DocumentEvent::Reloaded => {
                this.schedule(cx)
            }
            DocumentEvent::PathChanged => {
                this.parser_revision += 1;
                this.schedule(cx);
                cx.emit(ItemEvent::Changed);
                cx.emit(ItemEvent::StatusChanged);
            }
            _ => {}
        })
    }

    /// The document shown.
    pub fn document(&self) -> &Entity<Document> {
        &self.document
    }

    /// The file shown.
    pub fn path(&self, cx: &App) -> Option<PathBuf> {
        self.document.read(cx).path().map(Path::to_path_buf)
    }

    /// Whether the preview follows the Markdown editor that was active last (otherwise it
    /// keeps its file).
    pub fn follows(&self) -> bool {
        self.follows
    }

    /// Lets the preview follow, or locks it to its file.
    pub fn set_follows(&mut self, follows: bool, cx: &mut Context<Self>) {
        if self.follows != follows {
            self.follows = follows;
            cx.emit(ItemEvent::Changed);
            cx.notify();
        }
    }

    /// The folder of the file shown: where its "/" links and images resolve and its shown path
    /// starts. It moves between folders when the preview follows a file of another folder.
    pub fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.root == root {
            return;
        }
        self.root = root;
        // Images are resolved as the text is parsed: it is parsed again.
        self.parser_revision += 1;
        self.schedule(cx);
        cx.emit(ItemEvent::Changed);
        cx.emit(ItemEvent::StatusChanged);
        cx.notify();
    }

    /// Shows another file: the following preview switching, or a link opened in
    /// the preview.
    pub fn set_document(&mut self, document: Entity<Document>, cx: &mut Context<Self>) {
        if document.entity_id() == self.document.entity_id() {
            return;
        }
        self._document = Self::subscribe(&document, cx);
        self.document = document;
        self.held = None;
        self.parser_revision += 1;
        self.caret_block = None;
        self.editor = None;
        self._editor.clear();
        self.pending_anchor = None;
        self.state
            .read(cx)
            .list_state()
            .scroll_to(ListOffset::default());
        self.last_top = Some(ListOffset::default());
        self.programmatic = true;
        self.hand_over(Duration::ZERO, cx);
        cx.emit(ItemEvent::Changed);
        cx.emit(ItemEvent::StatusChanged);
    }

    /// Keeps `entity` alive while the preview shows its document (the document's git
    /// gutter, which only tabs hold).
    pub fn hold(&mut self, entity: Option<gpui_kit::AnyEntity>) {
        self.held = entity;
    }

    /// What the preview shows, as last handed to the view.
    pub fn prepared(&self) -> &Arc<Prepared> {
        &self.prepared
    }

    /// The text view's state (selection, the list it scrolls).
    pub fn text_state(&self) -> &Entity<TextViewState> {
        &self.state
    }

    /// The folder and root links and images are resolved against.
    pub fn base(&self, cx: &App) -> Base {
        let dir = self
            .path(cx)
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| self.root.clone())
            .unwrap_or_default();
        Base {
            dir,
            root: self.root.clone(),
        }
    }

    /// An edit: the text goes to the view now, or once [`THROTTLE`] has passed
    /// since it last went.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        if self.update.is_some() {
            // The one under way may have read the text already: this edit goes
            // after it.
            self.stale = true;
            return;
        }
        let since = self
            .handed_at
            .map_or(THROTTLE, |at| cx.background_executor().now() - at);
        self.hand_over(THROTTLE.saturating_sub(since), cx);
    }

    /// Hands the document's text to the view after `delay`, prepared off the main
    /// thread.
    fn hand_over(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let dark = is_dark(cx);
        self.update = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok(Some(text)) = this.update(cx, |this, cx| {
                if this.document.read(cx).is_loading() {
                    // Not read yet: its `Loaded` hands it over.
                    this.update = None;
                    return None;
                }
                this.handed_at = Some(cx.background_executor().now());
                this.stale = false;
                Some(this.document.read(cx).text().to_string())
            }) else {
                return;
            };
            let prepared = cx
                .background_spawn(async move { source::prepare(&text, dark) })
                .await;
            this.update(cx, |this, cx| {
                this.update = None;
                this.dark = dark;
                this.handed += 1;
                let prepared = Arc::new(prepared);
                this.state
                    .update(cx, |state, cx| state.set_text(&prepared.text, cx));
                this.prepared = prepared;
                this.refresh_caret(cx);
                cx.emit(ItemEvent::StatusChanged);
                cx.notify();
                if std::mem::take(&mut this.stale) {
                    this.schedule(cx);
                }
            })
            .ok();
        }));
    }

    // ----- scrolling with the editor -----

    /// Scrolls with `editor` (the file's editor that was active last), or with
    /// none.
    pub fn set_editor(&mut self, editor: Option<&Entity<Editor>>, cx: &mut Context<Self>) {
        if self.editor.as_ref().map(|e| e.entity_id()) == editor.map(Entity::entity_id) {
            return;
        }
        self._editor.clear();
        self.editor = editor.map(Entity::downgrade);
        if let Some(editor) = editor {
            self._editor.push(
                cx.subscribe(
                    editor,
                    |this, editor, event: &EditorEvent, cx| match event {
                        EditorEvent::Scrolled => this.editor_scrolled(&editor, cx),
                        EditorEvent::SelectionsChanged => this.refresh_caret(cx),
                        _ => {}
                    },
                ),
            );
            self.refresh_caret(cx);
        }
    }

    /// The editor it scrolls with.
    pub fn editor(&self) -> Option<Entity<Editor>> {
        self.editor.as_ref().and_then(WeakEntity::upgrade)
    }

    /// The block the bar marks: the caret's, unless
    /// `markdown.preview.markEditorSelection` is off.
    pub fn marked_block(&self, cx: &App) -> Option<usize> {
        glint_base::config::settings(cx)
            .markdown
            .mark_editor_selection
            .then_some(self.caret_block)
            .flatten()
    }

    fn refresh_caret(&mut self, cx: &mut Context<Self>) {
        let block = self.editor().and_then(|editor| {
            // 1-based.
            let (line, _) = editor.read(cx).cursor_position(cx);
            self.prepared
                .block_at_line(saturate::<u32>(line.saturating_sub(1)))
        });
        if block != self.caret_block {
            self.caret_block = block;
            cx.notify();
        }
    }

    /// Puts the preview where `editor` is: the block of its top row at the top.
    pub fn scroll_to_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor() {
            let top = editor.read(cx).top_row();
            self.scroll_to_row(top, cx);
        }
    }

    fn editor_scrolled(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let top = editor.read(cx).top_row();
        if let Some(expected) = self.expected_top.take()
            && (expected - top).abs() < 0.01
        {
            // The scroll this preview asked for.
            return;
        }
        if glint_base::config::settings(cx)
            .markdown
            .scroll_preview_with_editor
        {
            self.scroll_to_row(top, cx);
        }
    }

    /// Scrolls the preview so the block of file row `row` (with its fraction) is
    /// at the top, as far into the block as the row is into its lines.
    pub fn scroll_to_row(&mut self, row: f32, cx: &mut Context<Self>) {
        let Some(offset) = self.offset_for_row(row, cx) else {
            return;
        };
        self.move_list(offset, cx);
    }

    /// Moves the list (not the person's doing: no sync goes back to the editor).
    fn move_list(&mut self, offset: ListOffset, cx: &mut Context<Self>) {
        self.state.read(cx).list_state().scroll_to(offset);
        self.last_top = Some(offset);
        self.programmatic = true;
        cx.notify();
    }

    /// Whether the view has parsed and laid out the text last handed to it: only
    /// then do its rows match [`Self::prepared`]'s blocks.
    pub fn is_laid_out(&self, cx: &App) -> bool {
        let state = self.state.read(cx);
        state.list_state().item_count() == self.prepared.blocks.len()
            && state.rendered_text().source() == self.prepared.text
    }

    /// The list offset that shows file row `row` at the top.
    fn offset_for_row(&self, row: f32, cx: &App) -> Option<ListOffset> {
        if !self.is_laid_out(cx) {
            // The view's parse of this text has not landed yet.
            return None;
        }
        let list = self.state.read(cx).list_state();
        let ix = self
            .prepared
            .block_at_line(saturate::<u32>(row.max(0.).floor()))?;
        let block = &self.prepared.blocks[ix];
        let span = block.lines.len().max(1) as f32;
        let fraction = ((row - block.lines.start as f32) / span).clamp(0., 1.);
        let height = list
            .bounds_for_item(ix)
            .map_or(px(0.), |bounds| bounds.size.height);
        Some(ListOffset {
            item_ix: ix,
            offset_in_item: height * fraction,
        })
    }

    /// The file row at the top of the preview (the inverse of
    /// [`Self::scroll_to_row`]), once the view has laid this text out.
    pub fn top_row(&self, cx: &App) -> Option<f32> {
        if !self.is_laid_out(cx) {
            return None;
        }
        let list = self.state.read(cx).list_state();
        let top = list.logical_scroll_top();
        let block = self.prepared.blocks.get(top.item_ix)?;
        let height = list
            .bounds_for_item(top.item_ix)
            .map_or(px(0.), |bounds| bounds.size.height);
        let fraction = if height > px(0.) {
            (top.offset_in_item / height).clamp(0., 1.)
        } else {
            0.
        };
        Some(block.lines.start as f32 + fraction * block.lines.len().max(1) as f32)
    }

    /// A frame was drawn. Three things can have moved the list since the last one:
    /// - the view laid out a new text (and may have reset the list to the top):
    ///   once it has, the preview puts itself where its editor is, or at the heading
    ///   a link asked for;
    /// - this preview (a sync, an anchor): the list may have been clamped, nothing
    ///   goes back to the editor;
    /// - the person (the view's own wheel handling moves the list, so the list's
    ///   scroll handler never runs): the editor follows.
    fn frame_drawn(&mut self, cx: &mut Context<Self>) {
        let top = self.state.read(cx).list_state().logical_scroll_top();
        if self.positioned != self.handed || self.update.is_some() {
            if self.update.is_some() || !self.is_laid_out(cx) {
                // Not in yet: whatever moves the list now is the view's doing.
                self.last_top = Some(top);
                return;
            }
            self.positioned = self.handed;
            let follow = glint_base::config::settings(cx)
                .markdown
                .scroll_preview_with_editor;
            if let Some(anchor) = self.pending_anchor.take() {
                self.reveal_anchor(&anchor, cx);
            } else if follow && self.editor().is_some() {
                self.scroll_to_editor(cx);
            } else if let Some(previous) = self.last_top {
                // Where it was before the view laid the text out again.
                self.move_list(previous, cx);
            }
            cx.emit(ItemEvent::StatusChanged);
            return;
        }
        if std::mem::take(&mut self.programmatic) {
            self.last_top = Some(top);
            return;
        }
        if self.last_top == Some(top) {
            return;
        }
        self.last_top = Some(top);
        self.preview_scrolled(cx);
        cx.emit(ItemEvent::StatusChanged);
    }

    /// The preview scrolled (a wheel or a trackpad): the editor follows.
    fn preview_scrolled(&mut self, cx: &mut Context<Self>) {
        if !glint_base::config::settings(cx)
            .markdown
            .scroll_editor_with_preview
        {
            return;
        }
        let (Some(editor), Some(row)) = (self.editor(), self.top_row(cx)) else {
            return;
        };
        self.expected_top = Some(row);
        editor.update(cx, |editor, cx| editor.scroll_to_row(row, cx));
    }

    // ----- clicks -----

    /// The block under window position `y`, among those on screen.
    fn block_at(&self, y: gpui_kit::Pixels, cx: &App) -> Option<usize> {
        let list = self.state.read(cx).list_state();
        let first = list.logical_scroll_top().item_ix;
        (first..self.prepared.blocks.len())
            .map_while(|ix| list.bounds_for_item(ix).map(|b| (ix, b)))
            .find(|(_, bounds)| bounds.top() <= y && y < bounds.bottom())
            .map(|(ix, _)| ix)
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if event.click_count != 2
            || !glint_base::config::settings(cx)
                .markdown
                .double_click_to_switch_to_editor
        {
            return;
        }
        let Some(ix) = self.block_at(event.position.y, cx) else {
            return;
        };
        let line = self.prepared.blocks[ix].lines.start;
        self.state.update(cx, |state, cx| state.clear_selection(cx));
        cx.emit(ItemEvent::Request(Request::ShowSource { line: Some(line) }));
    }

    /// A click on a link: `https` opens in the browser, a heading of this file
    /// scrolls to it, a file opens (a Markdown one as the settings say).
    pub fn follow_link(&mut self, url: &str, cx: &mut Context<Self>) {
        let target = links::resolve_link(url, &self.base(cx), Path::exists, is_markdown);
        match target {
            LinkTarget::Web(url) => cx.open_url(&url),
            LinkTarget::Anchor(anchor) => self.reveal_anchor(&anchor, cx),
            LinkTarget::Markdown { path, anchor } => {
                cx.emit(ItemEvent::Request(Request::OpenMarkdownLink {
                    path,
                    anchor,
                }))
            }
            LinkTarget::File { path, line } => cx.emit(ItemEvent::OpenPath {
                path,
                mode: glint_base::item::OpenMode::Permanent,
                position: line.map(|line| (line, 0)),
            }),
            LinkTarget::Nothing => log::info!("markdown preview: not following {url}"),
        }
    }

    /// Scrolls to the heading whose anchor is `anchor`, if there is one.
    /// While a text is on its way (a file just switched to), it waits for it.
    pub fn reveal_anchor(&mut self, anchor: &str, cx: &mut Context<Self>) {
        if self.update.is_some() || !self.is_laid_out(cx) || self.positioned != self.handed {
            self.pending_anchor = Some(anchor.to_string());
            cx.notify();
            return;
        }
        let Some(ix) = self.prepared.block_of_slug(anchor) else {
            return;
        };
        self.move_list(
            ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            },
            cx,
        );
    }

    // ----- drawing -----

    fn extensions(&self, cx: &App) -> MarkdownExtensions {
        let base = self.base(cx);
        let mut extensions = MarkdownExtensions::default()
            .parser_revision(self.parser_revision)
            .block_parser(move |node, _| {
                let (url, alt) = lone_image(node)?;
                let placeholder = Placeholder::for_image(&url, &alt, &base)?;
                Some(MarkdownNode::new(PLACEHOLDER, placeholder).text(alt))
            })
            .block_renderer(PLACEHOLDER, |node, _, cx| {
                render_placeholder(node.data::<Placeholder>(), cx)
            });
        for (name, title, glyph) in ALERTS {
            extensions = extensions.block_surface(name, move |_, cx| alert(name, title, glyph, cx));
        }
        extensions
    }

    fn image_source(&self, cx: &App) -> impl Fn(&SharedUri) -> ImageSource + Send + Sync + 'static {
        let base = self.base(cx);
        let images = self.images.clone();
        move |uri| match links::resolve_image(uri, &base, |_| true) {
            ImageTarget::File(path) => ImageSource::Resource(Resource::Path(path.into())),
            ImageTarget::Web(_) => ImageSource::Resource(Resource::Uri(uri.clone())),
            ImageTarget::Data => {
                let mut images = images.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(image) = images.get(uri) {
                    return ImageSource::Image(image.clone());
                }
                match links::decode_data_url(uri) {
                    Some((format, bytes)) => {
                        let image = Arc::new(Image::from_bytes(format, bytes));
                        images.insert(uri.clone(), image.clone());
                        ImageSource::Image(image)
                    }
                    None => ImageSource::Resource(Resource::Path(Path::new("").into())),
                }
            }
            // An image inline with text that cannot be shown: nothing is drawn
            // (one on its own line has the placeholder instead).
            ImageTarget::Missing(_) | ImageTarget::Blocked(_) => {
                ImageSource::Resource(Resource::Path(Path::new("").into()))
            }
        }
    }

    /// What is drawn over the view: the bar beside the caret's block, and the
    /// frame check that sees the person scroll.
    fn render_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let marked = self.marked_block(cx);
        let list = self.state.read(cx).list_state().clone();
        let color = glint_theme::theme(cx).accent.primary;
        let this = cx.entity().downgrade();
        canvas(
            move |_, window, cx| {
                let this = this;
                window.defer(cx, move |_, cx| {
                    if let Some(this) = this.upgrade() {
                        this.update(cx, |this, cx| this.frame_drawn(cx));
                    }
                });
            },
            move |bounds, _, window, _| {
                let Some(block) = marked.and_then(|ix| list.bounds_for_item(ix)) else {
                    return;
                };
                let top = block.top().max(bounds.top()) + px(4.);
                let bottom = block.bottom().min(bounds.bottom()) - px(4.);
                if bottom <= top {
                    return;
                }
                let left = block.left() - px(17.);
                window.paint_quad(
                    fill(
                        gpui_kit::Bounds::new(point(left, top), size(px(2.), bottom - top)),
                        color,
                    )
                    .corner_radii(px(1.)),
                );
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

/// Whether the window's theme is dark (`<picture>` picks its source by it).
fn is_dark(cx: &App) -> bool {
    glint_theme::theme(cx).appearance == glint_theme::Appearance::Dark
}

/// For Markdown that is no document of this machine's (an extension's README):
/// only https images are loaded; one on a line of its own that is not says so.
pub fn web_images_only() -> MarkdownExtensions {
    MarkdownExtensions::default()
        .block_parser(|node, _| {
            let (url, alt) = lone_image(node)?;
            if links::scheme(&url).as_deref() == Some("https") {
                return None;
            }
            let placeholder = Placeholder {
                alt: alt.clone(),
                reason: "Only https images are loaded".into(),
            };
            Some(MarkdownNode::new(PLACEHOLDER, placeholder).text(alt))
        })
        .block_renderer(PLACEHOLDER, |node, _, cx| {
            render_placeholder(node.data::<Placeholder>(), cx)
        })
}

/// The images of such Markdown: https ones from the web, nothing else.
pub fn web_image(uri: &SharedUri) -> ImageSource {
    if links::scheme(uri).as_deref() == Some("https") {
        ImageSource::Resource(Resource::Uri(uri.clone()))
    } else {
        ImageSource::Resource(Resource::Path(Path::new("").into()))
    }
}

/// Whether `path` is a Markdown file by its name (as the editor would open it).
pub fn is_markdown(path: &Path) -> bool {
    glint_syntax::detect(path) == Some(glint_syntax::LanguageId::Markdown)
}

/// Whether `document` is Markdown (by its name, `files.associations` or the
/// language chosen for it).
pub fn is_markdown_document(document: &Entity<Document>, cx: &App) -> bool {
    let document = document.read(cx);
    match document.language() {
        Some(language) => language == glint_syntax::LanguageId::Markdown,
        // Until the file is read its language is not set: its name decides.
        None if document.is_loading() => document.path().is_some_and(is_markdown),
        None => false,
    }
}

/// The text style: the theme's colors, the preview's font size and line height.
pub fn text_style(cx: &App) -> TextViewStyle {
    let t = glint_theme::theme(cx);
    let primary = t.text.primary;
    let radius = t.radius.lg;
    let mut round = StyleRefinement::default();
    round.corner_radii.top_left = Some(radius.into());
    round.corner_radii.top_right = Some(radius.into());
    round.corner_radii.bottom_left = Some(radius.into());
    round.corner_radii.bottom_right = Some(radius.into());
    let base = glint_base::config::settings(cx).markdown.font_size;
    let rule = t.border.subtle;
    TextViewStyle::default()
        .with_foreground(t.text.secondary)
        .with_muted_foreground(t.text.muted)
        .with_link(t.accent.primary)
        .with_selection(t.editor.selection)
        .with_border(t.border.subtle)
        .with_paragraph_gap(gpui_kit::rems(0.9))
        .with_heading(move |level| {
            let (factor, weight) = match level {
                1 => (1.85, FontWeight::BOLD),
                2 => (1.43, FontWeight::SEMIBOLD),
                3 => (1.15, FontWeight::BOLD),
                _ => (1.0, FontWeight::BOLD),
            };
            let mut style = StyleRefinement::default()
                .text_size(px(base * factor))
                .font_weight(weight)
                .text_color(primary);
            if level <= 2 {
                // H1 and H2 have a hairline under them, as on GitHub.
                style = style.pb(px(8.)).border_b_1().border_color(rule);
            }
            style
        })
        .with_table(round.border_1().border_color(t.border.subtle))
        .with_table_head(
            StyleRefinement::default()
                .bg(t.surface.selected)
                .text_color(t.text.muted)
                .font_weight(FontWeight::MEDIUM),
        )
        .with_inline_code(HighlightStyle {
            background_color: Some(t.surface.selected),
            ..Default::default()
        })
        .with_blockquote_style(
            StyleRefinement::default()
                .border_l(px(3.))
                .border_color(t.border.strong)
                .text_color(t.text.muted),
        )
        .with_dark(t.appearance == glint_theme::Appearance::Dark)
}

/// The card of a GitHub alert: a hairline, the kind's icon and name.
fn alert(name: &str, title: &'static str, glyph: IconName, cx: &mut App) -> gpui_kit::Div {
    let t = glint_theme::theme(cx);
    let color: Hsla = match name {
        "note" => t.status.info,
        "tip" => t.status.success,
        "important" => t.syntax.r#type,
        "warning" => t.status.warning,
        _ => t.status.error,
    };
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(14.))
        .py(px(12.))
        .rounded(t.radius.lg)
        .border_1()
        .border_color(t.border.subtle)
        .text_color(t.text.muted)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_color(t.text.primary)
                .font_weight(FontWeight::SEMIBOLD)
                .child(icon(glyph, px(15.), color))
                .child(title),
        )
}

/// The dashed box that stands for an image that cannot be shown.
fn render_placeholder(placeholder: Option<&Placeholder>, cx: &mut App) -> AnyElement {
    let t = glint_theme::theme(cx);
    let (alt, reason) = placeholder.map_or((String::new(), String::new()), |p| {
        (p.alt.clone(), p.reason.clone())
    });
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(150.))
        .rounded(t.radius.md)
        .border_1()
        .border_dashed()
        .border_color(t.border.strong)
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.muted)
        .child(icon(IconName::ImageOff, px(18.), t.text.muted))
        .when(!alt.is_empty(), |this| {
            this.child(
                div()
                    .text_color(t.text.secondary)
                    .font_weight(FontWeight::MEDIUM)
                    .child(alt),
            )
        })
        .child(
            div()
                .text_size(t.font.ui_size_xs)
                .text_color(t.text.muted)
                .child(reason),
        )
        .into_any_element()
}

impl Render for MarkdownPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.dark != is_dark(cx) && self.update.is_none() {
            // A theme change: `<picture>` picks again.
            self.hand_over(Duration::ZERO, cx);
        }
        let t = glint_theme::theme(cx).clone();
        let settings = glint_base::config::settings(cx);
        let this = cx.entity().downgrade();
        let link_target = cx.entity().downgrade();
        let base = self.base(cx);
        let root = self.root.clone();
        #[expect(
            clippy::disallowed_methods,
            reason = "a document the person opened: its pictures load, by the rule in image_source"
        )]
        let view = TextView::new(&self.state)
            .scrollable(true)
            .selectable(true)
            .markdown_extensions(self.extensions(cx))
            .image_source(self.image_source(cx))
            .code_block_highlighter(glint_editor::code_highlighter(t.syntax.clone()))
            .on_link_click(move |url, _, _, cx| {
                if let Some(this) = link_target.upgrade() {
                    this.update(cx, |this, cx| this.follow_link(url, cx));
                }
            })
            .link_tooltip(move |url, window, cx| {
                let text = link_tooltip(url, &base, root.as_deref());
                glint_ui::tooltip(text).build(window, cx)
            });
        let view = glint_ui::markdown::with_code_blocks(
            view,
            text_style(cx),
            "markdown-preview-copy-code",
            |_, _, _| Vec::new(),
            cx,
        );
        let empty = self.prepared.text.trim().is_empty()
            && self.update.is_none()
            && !self.document.read(cx).is_loading();
        let name = self
            .path(cx)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "The file".into());
        div()
            .id("markdown-preview")
            .key_context("MarkdownPreview")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.surface.panel)
            // It fills its island's body down to the island's rounded bottom.
            .rounded_b(glint_ui::island_inner_radius(cx))
            .font_family(t.font.ui_family.clone())
            .text_size(px(settings.markdown.font_size))
            .line_height(relative(settings.markdown.line_height))
            .text_color(t.text.secondary)
            .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                if let Some(this) = this.upgrade() {
                    this.update(cx, |this, cx| this.on_mouse_down(event, cx));
                }
            })
            .child(
                div().size_full().flex().justify_center().child(
                    div()
                        .h_full()
                        .w_full()
                        .max_w(px(924.))
                        .child(view.size_full().px(px(32.)).pt(px(26.))),
                ),
            )
            .child(self.render_overlay(cx))
            .when(empty, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .text_size(t.font.ui_size)
                        .child(
                            div()
                                .text_color(t.text.primary)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{name} is empty")),
                        )
                        .child(
                            div()
                                .text_color(t.text.muted)
                                .child("Type in the editor and the preview follows."),
                        ),
                )
            })
    }
}

/// What the tooltip of a link names: the file relative to the workspace, or the
/// address.
pub fn link_tooltip(url: &str, base: &Base, root: Option<&Path>) -> String {
    match links::resolve_link(url, base, Path::exists, is_markdown) {
        LinkTarget::Web(url) => url,
        LinkTarget::Anchor(anchor) => format!("#{anchor}"),
        LinkTarget::Markdown { path, .. } | LinkTarget::File { path, .. } => {
            glint_base::item::display_path(&path, root)
        }
        LinkTarget::Nothing => url.to_string(),
    }
}

impl TabItem for MarkdownPreview {
    fn tab_title(&self, cx: &App) -> SharedString {
        let name = self
            .path(cx)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Untitled".into());
        format!("Preview {name}").into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        // The crosshair is what following looks like in Glint: the agent's button has it too.
        let name = if self.follows {
            IconName::Crosshair
        } else {
            IconName::BookOpenText
        };
        TabIcon::LucideAs(name, "preview.md".into())
    }

    fn status_path(&self, cx: &App) -> Option<PathBuf> {
        self.path(cx)
    }

    fn tab_tooltip(&self, cx: &App) -> Option<SharedString> {
        self.path(cx)
            .map(|p| glint_base::item::display_path(&p, self.root.as_deref()).into())
    }

    fn status(&self, cx: &App) -> ItemStatus {
        let top = self
            .state
            .read(cx)
            .list_state()
            .logical_scroll_top()
            .item_ix;
        ItemStatus {
            symbols: self
                .prepared
                .heading_above(top)
                .map(|h| vec![SharedString::from(h.text.clone())])
                .unwrap_or_default(),
            ..ItemStatus::default()
        }
    }

    fn header_actions(&self, _: &App) -> Vec<glint_base::item::HeaderAction> {
        vec![glint_base::item::HeaderAction {
            command: "markdown.showSource",
            icon: IconName::FileCode,
            label: "Show Source".into(),
        }]
    }

    fn serialize(&self, cx: &App) -> Option<SerializedItem> {
        let path = self.path(cx)?;
        let path = match self.root.as_deref().and_then(|r| path.strip_prefix(r).ok()) {
            Some(rel) => rel.to_string_lossy().into_owned(),
            None => path.to_string_lossy().into_owned(),
        };
        Some(SerializedItem::MarkdownPreview {
            path,
            follows: self.follows,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_tools::test_support::TempDir;
    use gpui_kit::TestAppContext;
    use gpui_kit::base::text::CodeBlock;
    use gpui_kit::test::TestWindowExt as _;

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            glint_theme::init(cx);
            let mut theme = glint_theme::Theme::dark();
            theme.motion.animations = false;
            glint_theme::set_theme(theme, cx);
            glint_ui::init(cx);
        });
    }

    fn preview(text: &str, cx: &mut TestAppContext) -> (Entity<Document>, Entity<MarkdownPreview>) {
        setup(cx);
        let text = text.to_string();
        let document = cx.new(|cx| Document::new(&text, None, cx));
        let doc = document.clone();
        let preview = cx.new(|cx| MarkdownPreview::new(doc, None, cx));
        cx.run_until_parked();
        (document, preview)
    }

    fn shown(preview: &Entity<MarkdownPreview>, cx: &mut TestAppContext) -> String {
        preview.read_with(cx, |p, _| p.prepared().text.clone())
    }

    #[gpui_kit::test]
    fn an_edit_shows_within_150_ms_and_at_most_once_per_100(cx: &mut TestAppContext) {
        let (document, preview) = preview("# Title\n", cx);
        let edit = |text: &str, cx: &mut TestAppContext| {
            document.update(cx, |d, cx| d.set_text(text, cx));
            cx.run_until_parked();
            shown(&preview, cx)
        };
        let wait = |ms: u64, cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
            shown(&preview, cx)
        };
        // The first edit after a quiet spell goes at once, the next one with the throttle.
        assert_eq!(wait(500, cx), "# Title\n");
        assert_eq!(edit("One.\n", cx), "One.\n");
        assert_eq!(edit("Two.\n", cx), "One.\n");
        assert_eq!(wait(150, cx), "Two.\n");

        // Half a second of typing.
        let mut texts = vec![shown(&preview, cx)];
        for i in 0..50 {
            texts.push(edit(&format!("Edit {i}\n"), cx));
            texts.push(wait(10, cx));
        }
        texts.push(wait(150, cx));
        texts.dedup();
        assert!((5..=7).contains(&texts.len()), "{texts:?}");
        assert_eq!(texts.last().map(String::as_str), Some("Edit 49\n"));
    }

    #[test]
    fn each_image_address_is_read_shown_or_refused_with_why() {
        let root = TempDir::new("md-images").expect("a folder");
        let docs = root.path().join("docs");
        let file = docs.join("images/a.png");
        std::fs::create_dir_all(docs.join("images")).expect("folders");
        std::fs::write(&file, b"png").expect("a picture");
        let base = Base {
            dir: docs,
            root: Some(root.path().into()),
        };
        let badge = "https://img.shields.io/badge/x.svg";
        for (url, target, reason) in [
            ("images/a.png", ImageTarget::File(file.clone()), None),
            // From the root of the project; a query means nothing on disk.
            ("/docs/images/a.png?raw=true", ImageTarget::File(file), None),
            (badge, ImageTarget::Web(badge.into()), None),
            ("data:image/png;base64,AAAA", ImageTarget::Data, None),
            (
                "images/flow.png",
                ImageTarget::Missing("images/flow.png".into()),
                Some("images/flow.png was not found"),
            ),
            (
                "http://example.com/a.png",
                ImageTarget::Blocked("http://example.com/a.png".into()),
                Some("Only https images are loaded"),
            ),
            (
                "file:///etc/a.png",
                ImageTarget::Blocked("file:///etc/a.png".into()),
                Some("Only https images are loaded"),
            ),
        ] {
            assert_eq!(links::resolve_image(url, &base, Path::exists), target);
            let said = Placeholder::for_image(url, "The flow", &base);
            let wanted = reason.map(|reason| Placeholder {
                alt: "The flow".into(),
                reason: reason.into(),
            });
            assert_eq!(said, wanted, "{url}");
        }

        // The box stands for a picture that is alone in its block.
        for (text, picture) in [
            ("![Flow](images/f.png)", Some(("images/f.png", "Flow"))),
            ("<img src=\"a.png\" alt=\"Logo\">", Some(("a.png", "Logo"))),
            ("Text ![x](y.png) here.", None),
        ] {
            let options = markdown::ParseOptions::gfm();
            let Ok(mdast::Node::Root(root)) = markdown::to_mdast(text, &options) else {
                panic!("{text}");
            };
            let wanted = picture.map(|(url, alt)| (url.to_string(), alt.to_string()));
            assert_eq!(lone_image(&root.children[0]), wanted, "{text}");
        }
    }

    #[gpui_kit::test]
    fn a_code_block_is_colored_and_its_button_copies_it(cx: &mut TestAppContext) {
        setup(cx);
        let colors = cx.update(|cx| glint_theme::theme(cx).syntax.clone());
        let highlight = glint_editor::code_highlighter(colors.clone());
        let code = "fn main() { \"é\" }";
        let color_at = |lang: Option<&str>, at: usize| {
            let spans = highlight(&CodeBlock::from_code(code, lang)).into_iter();
            let mut spans = spans.filter(|(range, _)| range.contains(&at));
            spans.next().and_then(|(_, style)| style.color)
        };
        assert_eq!(color_at(Some("rust"), 0), Some(colors.keyword));
        assert_eq!(color_at(Some("rust"), 12), Some(colors.string));
        assert_eq!(color_at(Some("no-language"), 0), None);
        assert_eq!(color_at(None, 0), None);

        let text = format!("# Notes\n\n```rust\n{code}\n```\n");
        let document = cx.new(|cx| Document::new(&text, None, cx));
        let (_, cx) = cx.add_window_view(|_, cx| MarkdownPreview::new(document, None, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.click("markdown-preview-copy-code", cx));
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some(code));
    }

    #[gpui_kit::test]
    fn an_edit_during_the_prepare_is_not_lost(cx: &mut TestAppContext) {
        let (document, preview) = preview("# A\n", cx);
        cx.executor().advance_clock(Duration::from_millis(500));
        let read_before = preview.read_with(cx, |p, _| p.handed_at);
        document.update(cx, |d, cx| d.set_text("# A\n\nB.\n", cx));
        // Step until the text has been read but the prepared text has not landed.
        let mut steps = 0;
        loop {
            let (read, pending) = preview.read_with(cx, |p, _| (p.handed_at, p.update.is_some()));
            if read != read_before && pending {
                break;
            }
            assert!(cx.executor().tick(), "ran out of work before the read");
            steps += 1;
            assert!(steps < 1000);
        }
        // An edit while the background prepare of the previous text runs.
        document.update(cx, |d, cx| d.set_text("# A\n\nC.\n", cx));
        for _ in 0..5 {
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(200));
        }
        cx.run_until_parked();
        assert_eq!(shown(&preview, cx), "# A\n\nC.\n");
    }

    #[gpui_kit::test]
    fn a_loading_file_is_not_handed_over(cx: &mut TestAppContext) {
        setup(cx);
        let dir = glint_platform::temp::run_dir("glint-md-loading");
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("NOTES.md");
        std::fs::write(&path, "# Notes\n\nText.\n").expect("write");
        let open = path;
        let document = cx.new(|cx| Document::open(open, cx));
        let doc = document.clone();
        let preview = cx.new(|cx| MarkdownPreview::new(doc, None, cx));
        // Until the file is read nothing goes to the view (no "empty" page).
        let mut steps = 0;
        while document.read_with(cx, |d, _| d.is_loading()) && steps < 10_000 {
            assert_eq!(preview.read_with(cx, |p, _| p.handed), 0);
            cx.executor().tick();
            steps += 1;
        }
        cx.run_until_parked();
        assert_eq!(shown(&preview, cx), "# Notes\n\nText.\n");
        assert_eq!(preview.read_with(cx, |p, _| p.handed), 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_extensions_markdown_loads_only_https_images() {
        let https = SharedUri::from("https://open-vsx.org/icon.png");
        assert!(matches!(
            web_image(&https),
            ImageSource::Resource(Resource::Uri(uri)) if uri == https
        ));
        for url in [
            "http://example.com/a.png",
            "file:///etc/hosts",
            "images/a.png",
            "//example.com/a.png",
            "data:image/png;base64,AAAA",
        ] {
            assert!(
                matches!(
                    web_image(&url.into()),
                    ImageSource::Resource(Resource::Path(path)) if path.as_os_str().is_empty()
                ),
                "{url}"
            );
        }
    }
}
