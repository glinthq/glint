//! An extension's page, a tab of its own as in VS Code: the head with what it is and the buttons
//! that act, then Details (what the Extensions window says under its list), the README and the
//! changelog.
//!
//! The head, the details and the buttons come from the same content the
//! Extensions view draws ([`ExtensionsPicker`]), holding this extension's row.

use std::path::Path;
use std::sync::Arc;

use glint_extensions::openvsx;
use glint_extensions::store::reviews::{Review, You};
use glint_kit::avatar::AvatarSize;
use glint_kit::button::Button;
use glint_kit::tabs::{TabsList, TabsTrigger, TabsVariant};
use glint_l10n::tr;
use glint_ui::{IconName, Rating};
use gpui_kit::base::{TextView, TextViewState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Global, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div, px, relative,
};

use crate::items::markdown_preview::{
    self,
    links::{self, Base, LinkTarget},
    source,
};
use glint_base::item::{ItemEvent, TabIcon, TabItem};
use glint_base::persistence::{SavedListing, SerializedItem};
use glint_extensions_ui::dev_tools;
use glint_extensions_ui::extensions_picker::{
    ActionKind, ContentHost, DocumentsFrom, ExtensionRef, ExtensionsOutcome, ExtensionsPicker,
    GlintRow, Head, RowRef, StoreView, Unlisted,
};
use glint_extensions_ui::extensions_store as shop;
use glint_extensions_ui::store_reviews::{
    self, DELETE_REVIEW_COMMAND, MORE_REVIEWS_COMMAND, REPORT_REVIEW_COMMAND, RETRY_REVIEW_COMMAND,
    SIGN_IN_COMMAND, WRITE_REVIEW_COMMAND,
};

/// The least a page's body is drawn at before the page itself scrolls.
const BODY_MIN: Pixels = px(240.);

/// The widest a page's text goes, as Markdown preview.
const WIDTH: gpui_kit::Pixels = px(860.);

/// The longest README or changelog read from a folder.
const MAX_DOCUMENT: u64 = 2 * 1024 * 1024;

/// A README and a changelog, each if there is one, and what the registry says
/// of the extension now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Documents {
    /// The README's text.
    pub readme: Option<String>,
    /// The changelog's.
    pub changelog: Option<String>,
    /// Why the README could not be fetched.
    pub readme_error: Option<String>,
    /// Why the changelog could not be fetched.
    pub changelog_error: Option<String>,
    /// Its newest version on Open VSX.
    pub version: Option<String>,
    /// How many downloaded it there.
    pub downloads: Option<u64>,
}

/// Reads Open VSX's README and changelog of `namespace.name`.
pub type ReadDocuments = Arc<dyn Fn(&str, &str) -> anyhow::Result<Documents> + Send + Sync>;

/// Replaces Open VSX's documents (a GPUI global: tests and screenshots, which
/// never ask the network).
pub struct DocumentsOverride(pub ReadDocuments);

impl Global for DocumentsOverride {}

/// A document as the view draws it.
fn prepare(text: &Option<String>, dark: bool) -> String {
    text.as_deref()
        .map(|text| source::prepare(text, dark).text)
        .unwrap_or_default()
}

fn open_vsx_documents() -> ReadDocuments {
    Arc::new(|namespace, name| {
        let at = openvsx::documents(namespace, name)?;
        // One that fails does not take the other with it.
        let read = |url: Option<String>| match url.map(|url| openvsx::document(&url)) {
            Some(Ok(text)) => (Some(text), None),
            Some(Err(why)) => (None, Some(why.to_string())),
            None => (None, None),
        };
        let (readme, readme_error) = read(at.readme);
        let (changelog, changelog_error) = read(at.changelog);
        Ok(Documents {
            readme,
            changelog,
            readme_error,
            changelog_error,
            version: at.version,
            downloads: at.downloads,
        })
    })
}

/// The README and changelog in `folder`, whatever the case of their names.
fn folder_documents(folder: &Path) -> Documents {
    let read = |wanted: &str| {
        let found = std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .find(|entry| entry.file_name().eq_ignore_ascii_case(wanted))?
            .path();
        let meta = std::fs::metadata(&found).ok()?;
        if !meta.is_file() || meta.len() > MAX_DOCUMENT {
            return None;
        }
        std::fs::read(&found)
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    };
    Documents {
        readme: read("README.md"),
        changelog: read("CHANGELOG.md"),
        ..Documents::default()
    }
}

/// The page's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageTab {
    /// What the window says under its list.
    Details,
    /// The README.
    Readme,
    /// The changelog.
    Changelog,
    /// What people wrote of it in the store.
    Reviews,
}

/// Where the documents are.
#[derive(Clone, Debug)]
enum Read {
    /// Not asked yet, or being read.
    Reading,
    Done(Documents),
    /// Open VSX did not answer.
    Failed(String),
}

/// An extension's page.
pub struct ExtensionPage {
    extension: ExtensionRef,
    content: ExtensionsPicker,
    /// Whether the extension is listed now.
    listed: bool,
    /// Whether it ever was: one that goes after was uninstalled.
    was_listed: bool,
    /// The head as last listed.
    head: Option<Head>,
    tab: PageTab,
    documents: Read,
    /// The README and the changelog as drawn, parsed once.
    readme_state: Entity<TextViewState>,
    changelog_state: Entity<TextViewState>,
    /// Whether they were prepared for a dark theme (`<picture>`).
    dark: bool,
    /// Where [`Self::documents`] were read from.
    from: Option<DocumentsFrom>,
    /// Whether the page was drawn: only then does it go online.
    asked: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    reading: Option<Task<()>>,
    /// Whether the reviews were asked for since their tab came to the front.
    reviews_read: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ItemEvent> for ExtensionPage {}

impl Focusable for ExtensionPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ContentHost for ExtensionPage {
    fn content(&self) -> &ExtensionsPicker {
        &self.content
    }

    fn content_mut(&mut self) -> &mut ExtensionsPicker {
        &mut self.content
    }

    fn press_row(
        &mut self,
        _: RowRef,
        action: ActionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.press(action, window, cx);
    }
}

/// Which extension a page is of: one tab for each.
pub fn page_key(extension: &ExtensionRef) -> String {
    use glint_extensions::Source;
    match extension {
        ExtensionRef::Glint(id) => format!("glint:{id}"),
        // One installed from Open VSX is the one listed there.
        ExtensionRef::Installed {
            source: Source::Glint,
            id,
        } => format!("openVsx:{id}"),
        ExtensionRef::Installed { source, id } => format!("{}:{id}", source.label()),
        ExtensionRef::OpenVsx(listing) => format!("openVsx:{}", listing.id()),
        ExtensionRef::Registry(server) => format!("mcpRegistry:{}", server.name),
    }
}

/// Lists a registry server's page's own server in `content`: the page shows what it was opened on,
/// and asks the registry nothing.
fn list_registry_server(content: &mut ExtensionsPicker, extension: &ExtensionRef) {
    if let ExtensionRef::Registry(server) = extension {
        content.take_registry_page(
            "",
            false,
            Ok(glint_agent::mcp::registry::Page {
                servers: vec![(**server).clone()],
                next: None,
                synced_at: None,
                complete: true,
            }),
        );
    }
}

impl ExtensionPage {
    /// The page of `extension`, whose row `content` lists.
    pub fn new(
        extension: ExtensionRef,
        mut content: ExtensionsPicker,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        content.set_text(ExtensionsPicker::page_text(&extension));
        if let ExtensionRef::OpenVsx(listing) = &extension {
            content.set_listings("", Ok(vec![listing.clone()]));
        }
        list_registry_server(&mut content, &extension);
        let subscriptions = vec![
            cx.observe_global::<glint_base::extensions::Extensions>(|this, cx| {
                let installed = glint_base::extensions::extensions(cx);
                this.content.set_installed(&installed);
                this.updated(cx);
            }),
            cx.observe_global::<store_reviews::ReviewsState>(|this, cx| {
                if this.tab == PageTab::Reviews {
                    cx.notify();
                }
            }),
        ];
        let state =
            |cx: &mut Context<Self>| cx.new(|cx| TextViewState::markdown("", cx).selectable(true));
        let readme_state = state(cx);
        let changelog_state = state(cx);
        let mut page = Self {
            extension,
            content,
            listed: false,
            was_listed: false,
            readme_state,
            changelog_state,
            dark: false,
            head: None,
            tab: PageTab::Details,
            documents: Read::Reading,
            from: None,
            asked: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            reading: None,
            reviews_read: false,
            _subscriptions: subscriptions,
        };
        page.updated(cx);
        page
    }

    /// Which extension it is of.
    pub fn extension(&self) -> &ExtensionRef {
        &self.extension
    }

    /// What its head says.
    pub fn head(&self) -> Option<&Head> {
        self.head.as_ref()
    }

    /// Whether the extension is still listed.
    pub fn is_listed(&self) -> bool {
        self.listed
    }

    /// The content holding its row (tests).
    pub fn content(&self) -> &ExtensionsPicker {
        &self.content
    }

    /// The tab shown.
    pub fn tab(&self) -> PageTab {
        self.tab
    }

    /// The store's extension whose reviews the page has, when the store shows any or takes
    /// them.
    fn reviewed(&self) -> Option<&str> {
        match &self.extension {
            ExtensionRef::Glint(id) if self.content.has_reviews(id) => Some(id),
            _ => None,
        }
    }

    /// The tab drawn: Reviews only while the store has them.
    fn shown_tab(&self) -> PageTab {
        match self.tab {
            PageTab::Reviews if self.reviewed().is_none() => PageTab::Details,
            tab => tab,
        }
    }

    /// Reviews is in front: they are read, once for each time it is opened.
    fn read_reviews(&mut self, cx: &mut Context<Self>) {
        if self.reviews_read || self.shown_tab() != PageTab::Reviews {
            return;
        }
        if let Some(id) = self.reviewed().map(str::to_owned) {
            self.reviews_read = true;
            store_reviews::load(&id, |_, _| {}, cx);
        }
    }

    /// Shows `tab`.
    pub fn set_tab(&mut self, tab: PageTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.reviews_read = false;
            self.scroll.set_offset(Default::default());
            cx.notify();
        }
    }

    /// The README or changelog the tab shown draws, once read.
    pub fn document(&self) -> Option<&str> {
        let Read::Done(documents) = &self.documents else {
            return None;
        };
        match self.tab {
            PageTab::Details | PageTab::Reviews => None,
            PageTab::Readme => documents.readme.as_deref(),
            PageTab::Changelog => documents.changelog.as_deref(),
        }
    }

    /// The Glint extensions or the ones turned off changed.
    pub fn set_glint(&mut self, rows: Vec<GlintRow>, pending: bool, cx: &mut Context<Self>) {
        self.content.set_glint(rows);
        self.content.set_awaiting_glint(pending);
        self.updated(cx);
    }

    /// The MCP Registry's settings or the person's servers changed: whether the page's server is
    /// installed follows.
    pub fn set_registry(
        &mut self,
        settings: glint_extensions_ui::mcp_registry::RegistrySettings,
        cx: &mut Context<Self>,
    ) {
        let search = glint_extensions_ui::mcp_registry::search(cx);
        self.content.set_registry(settings, search);
        list_registry_server(&mut self.content, &self.extension);
        self.updated(cx);
    }

    /// The store changed.
    pub fn set_store(&mut self, view: StoreView, cx: &mut Context<Self>) {
        self.content.set_store(view);
        self.updated(cx);
    }

    /// The Open VSX extensions being installed changed.
    pub fn set_installing(
        &mut self,
        ids: std::collections::BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        self.content.set_installing(ids);
        self.updated(cx);
    }

    /// Shows `extension` instead, which has the same page: the Open VSX
    /// listing of one uninstalled, say.
    pub fn retarget(&mut self, extension: ExtensionRef, cx: &mut Context<Self>) {
        self.content
            .set_text(ExtensionsPicker::page_text(&extension));
        if let ExtensionRef::OpenVsx(listing) = &extension {
            self.content.set_listings("", Ok(vec![listing.clone()]));
        }
        list_registry_server(&mut self.content, &extension);
        self.extension = extension;
        self.was_listed = false;
        self.from = None;
        self.updated(cx);
    }

    /// What it is listed as changed: its row is selected again, and its
    /// documents read again from where they are now.
    fn updated(&mut self, cx: &mut Context<Self>) {
        self.listed = self.content.select_ref(&self.extension);
        self.was_listed |= self.listed;
        if self.listed {
            let head = self.content.head();
            let title_changed =
                head.as_ref().map(|head| &head.name) != self.head.as_ref().map(|head| &head.name);
            self.head = head;
            if title_changed {
                cx.emit(ItemEvent::Changed);
            }
        }
        // Uninstalled from a folder: what was read stays; installed: the
        // folder's own is read.
        let from = self.head.as_ref().map(|head| head.documents.clone());
        if self.asked && self.listed && from != self.from {
            self.read(cx);
        }
        cx.notify();
    }

    /// The first time the page is drawn: it asks what opening it asks.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked {
            return;
        }
        self.asked = true;
        self.content.opened(window, cx);
        self.read(cx);
    }

    /// Reads the README and the changelog, and parses them off the UI thread.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let from = self.head.as_ref().map(|head| head.documents.clone());
        self.from = from.clone();
        self.documents = Read::Reading;
        let dark = glint_theme::theme(cx).appearance == glint_theme::Appearance::Dark;
        self.dark = dark;
        let open_vsx = cx
            .try_global::<DocumentsOverride>()
            .map(|read| read.0.clone())
            .unwrap_or_else(open_vsx_documents);
        let read = cx.background_spawn(async move {
            let documents = match from {
                Some(DocumentsFrom::Folder(folder)) => Ok(folder_documents(&folder)),
                Some(DocumentsFrom::OpenVsx { namespace, name }) => open_vsx(&namespace, &name),
                Some(DocumentsFrom::Nowhere) | None => Ok(Documents::default()),
            };
            documents.map(|documents| {
                let shown = (
                    prepare(&documents.readme, dark),
                    prepare(&documents.changelog, dark),
                );
                (documents, shown)
            })
        });
        self.reading = Some(cx.spawn(async move |page, cx| {
            let read = read.await;
            page.update(cx, |page, cx| {
                match read {
                    Ok((documents, (readme, changelog))) => {
                        page.readme_state
                            .update(cx, |state, cx| state.set_text(&readme, cx));
                        page.changelog_state
                            .update(cx, |state, cx| state.set_text(&changelog, cx));
                        page.registry_says(&documents, cx);
                        page.documents = Read::Done(documents);
                    }
                    Err(error) => page.documents = Read::Failed(error.to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// A theme change: what was read is drawn again (`<picture>` picks another
    /// source) without reading it again, which offline or after an uninstall
    /// would lose it.
    fn prepare_again(&mut self, cx: &mut Context<Self>) {
        let Read::Done(documents) = &self.documents else {
            return;
        };
        let (readme, changelog) = (documents.readme.clone(), documents.changelog.clone());
        let dark = glint_theme::theme(cx).appearance == glint_theme::Appearance::Dark;
        self.dark = dark;
        let prepared =
            cx.background_spawn(async move { (prepare(&readme, dark), prepare(&changelog, dark)) });
        self.reading = Some(cx.spawn(async move |page, cx| {
            let (readme, changelog) = prepared.await;
            page.update(cx, |page, cx| {
                page.readme_state
                    .update(cx, |state, cx| state.set_text(&readme, cx));
                page.changelog_state
                    .update(cx, |state, cx| state.set_text(&changelog, cx));
                cx.notify();
            })
            .ok();
        }));
    }

    /// Takes Open VSX's version and downloads of now: a saved page's are
    /// older.
    fn registry_says(&mut self, documents: &Documents, cx: &mut Context<Self>) {
        let ExtensionRef::OpenVsx(listing) = &mut self.extension else {
            return;
        };
        let mut now = listing.clone();
        if let Some(version) = &documents.version {
            now.version = version.clone();
        }
        if let Some(downloads) = documents.downloads {
            now.downloads = downloads;
        }
        if now != *listing {
            *listing = now.clone();
            self.content.set_listings("", Ok(vec![now]));
            self.listed = self.content.select_ref(&self.extension);
            self.head = self.content.head().or(self.head.take());
            cx.emit(ItemEvent::Changed);
        }
    }

    /// What `action`'s button does.
    fn press(&mut self, action: ActionKind, window: &mut Window, cx: &mut Context<Self>) {
        match self.content.outcome_for(action) {
            None => {}
            Some(ExtensionsOutcome::NodeGuide) => cx.open_url(dev_tools::NODE_GUIDE),
            // The page is in front of the editor: the one active last comes to
            // it.
            Some(ExtensionsOutcome::InsertSnippet) => {
                self.content
                    .act(ExtensionsOutcome::InsertSnippetInLastEditor, window, cx)
            }
            Some(outcome) => self.content.act(outcome, window, cx),
        }
    }

    /// Why there is no extension to show: still being read, the store's own
    /// line, no such extension, or uninstalled.
    fn render_unlisted(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let said = |color, text: &'static str, name: &'static str| {
            div()
                .text_color(color)
                .debug_selector(move || name.into())
                .child(text)
                .into_any_element()
        };
        let why = if self.was_listed {
            Unlisted::Gone
        } else {
            self.content.unlisted(&self.extension)
        };
        match why {
            Unlisted::Loading => said(
                t.text.muted,
                tr!(locale, "Loading…"),
                "extension-page-loading",
            ),
            Unlisted::Unreachable => self.content.render_store_line(cx).unwrap_or_else(|| {
                said(
                    t.text.muted,
                    tr!(locale, "Loading…"),
                    "extension-page-loading",
                )
            }),
            Unlisted::Unknown => said(
                t.status.warning,
                tr!(locale, "The extension store lists no such extension."),
                "extension-page-unknown",
            ),
            Unlisted::Gone => said(
                t.status.warning,
                tr!(locale, "This extension is no longer installed."),
                "extension-page-gone",
            ),
        }
    }

    fn render_head(&self, head: &Head, cx: &App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let mut facts = vec![head.publisher.clone()];
        facts.push(head.version.clone());
        facts.push(head.from.clone());
        if let Some(downloads) = &head.downloads {
            facts.push(format!("↓ {downloads}"));
        }
        if let ExtensionRef::Glint(id) = &self.extension
            && let Some(stats) = self.content.stats_of(id)
        {
            let locale = glint_ui::locale(cx);
            facts.extend(stats.rating.map(|rating| shop::rating_text(rating, locale)));
            facts.extend(shop::installs_text(stats.installs, locale));
        }
        facts.retain(|fact| !fact.is_empty());
        div()
            .flex()
            .gap(px(16.))
            .debug_selector(|| "extension-page-head".into())
            .child(glint_ui::avatar(&head.name).size(AvatarSize::Default))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text.primary)
                            .child(head.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(facts.join(" · ")),
                    )
                    .when(!head.description.is_empty(), |this| {
                        this.child(div().child(head.description.clone()))
                    }),
            )
    }

    /// The buttons that act, or what keeps there from being any.
    fn render_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        if !self.listed {
            return self.render_unlisted(cx);
        }
        let installing = matches!(&self.extension, ExtensionRef::OpenVsx(listing)
            if self.content.is_installing(&listing.id()));
        let update = self
            .content
            .selected_store()
            .and_then(|row| row.state.action());
        let buttons = self.content.detail_actions().into_iter().map(|action| {
            let label: SharedString = match (action.kind, &update) {
                (ActionKind::Update, Some(update)) => update.clone().into(),
                (kind, _) => kind.label(locale).into(),
            };
            let name = format!("extension-page-{:?}", action.kind).to_lowercase();
            // No keys: the page has none of its own.
            let button = Button::new(SharedString::from(name.clone()))
                .outline()
                .small()
                .label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.press(action.kind, window, cx);
                }));
            let button = if matches!(
                action.kind,
                ActionKind::Install
                    | ActionKind::Update
                    | ActionKind::ChooseTheme
                    | ActionKind::InstallGuide
                    | ActionKind::ShowGlintExtension
            ) {
                button.primary()
            } else {
                button.outline()
            };
            div().debug_selector(move || name).child(button)
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .when(installing, |this| {
                this.child(
                    div()
                        .text_color(t.text.faint)
                        .child(tr!(locale, "Installing…")),
                )
            })
            .children(buttons)
            .into_any_element()
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = glint_ui::locale(cx);
        let mut tabs = vec![
            (PageTab::Details, tr!(locale, "Details")),
            (PageTab::Readme, "README"),
            (PageTab::Changelog, tr!(locale, "Changelog")),
        ];
        if self.reviewed().is_some() {
            tabs.push((PageTab::Reviews, tr!(locale, "Reviews")));
        }
        let shown = self.shown_tab();
        TabsList::new("extension-page-tabs")
            .variant(TabsVariant::Line)
            .children(tabs.into_iter().enumerate().map(|(ix, (tab, label))| {
                TabsTrigger::new(("extension-page-tab", ix))
                    .active(tab == shown)
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
            }))
    }

    /// The Details tab's body.
    fn render_details(&self, head: &Head, cx: &mut Context<Self>) -> AnyElement {
        let detail = self
            .listed
            .then(|| self.content.detail_element(None, cx))
            .flatten();
        // A gone one's folder and what it gave are not there any more.
        let uses = head.uses.clone().filter(|_| self.listed);
        let folder = match &head.documents {
            DocumentsFrom::Folder(folder) if detail.is_none() && self.listed => {
                Some(glint_base::item::tilde_path(folder))
            }
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .debug_selector(|| "extension-page-details".into())
            // The details' own margin is the window's.
            .map(|this| match detail {
                Some(detail) => this.child(div().mx(px(-12.)).child(detail)),
                None => this
                    .when_some(uses, |this, uses| {
                        this.child(
                            div()
                                .debug_selector(|| "extension-page-uses".into())
                                .child(uses),
                        )
                    })
                    .when_some(folder, |this, folder| {
                        this.child(
                            div()
                                .debug_selector(|| "extension-page-folder".into())
                                .child(format!("In {folder}")),
                        )
                    })
                    .when(
                        matches!(head.documents, DocumentsFrom::OpenVsx { .. }),
                        |this| {
                            this.child(
                                // Of this extension only: Glint's own store extensions
                                // do run code (UX audit 8-H1).
                                "From this extension Glint takes only themes and icons",
                            )
                        },
                    ),
            })
            .into_any_element()
    }

    /// The README or changelog tab's body.
    fn render_document(&self, head: &Head, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let said = |text: SharedString, name: &'static str| {
            div()
                .debug_selector(move || name.into())
                .text_color(t.text.muted)
                .child(text)
                .into_any_element()
        };
        let documents = match &self.documents {
            Read::Reading => return said(tr!(locale, "Loading…").into(), "extension-page-reading"),
            Read::Failed(error) => {
                return self.render_failed(error.clone(), cx);
            }
            Read::Done(documents) => documents,
        };
        let readme = self.tab == PageTab::Readme;
        let (text, error) = if readme {
            (&documents.readme, &documents.readme_error)
        } else {
            (&documents.changelog, &documents.changelog_error)
        };
        match (text, error) {
            (None, Some(error)) => self.render_failed(error.clone(), cx),
            (None, None) if readme => {
                said(tr!(locale, "No README").into(), "extension-page-no-readme")
            }
            (None, None) => said(
                tr!(locale, "No changelog").into(),
                "extension-page-no-changelog",
            ),
            (Some(_), _) => {
                let state = if readme {
                    &self.readme_state
                } else {
                    &self.changelog_state
                };
                // Relative links of an installed one open its files.
                let folder = match &head.documents {
                    DocumentsFrom::Folder(folder) => Some(folder.clone()),
                    _ => None,
                };
                let page = cx.entity().downgrade();
                // As the Markdown preview draws it.
                let markdown = glint_base::config::settings(cx).markdown.clone();
                #[expect(
                    clippy::disallowed_methods,
                    reason = "a page the person opened: its https pictures load, by web_image"
                )]
                let document = TextView::new(state).image_source(markdown_preview::web_image);
                let document = glint_ui::markdown::with_code_blocks(
                    document,
                    markdown_preview::text_style(cx),
                    "extension-page-copy-code",
                    |_, _, _| Vec::new(),
                    cx,
                );
                div()
                    .size_full()
                    .text_size(px(markdown.font_size))
                    .line_height(relative(markdown.line_height))
                    .debug_selector(|| "extension-page-markdown".into())
                    .child(
                        document
                            .scrollable(true)
                            .selectable(true)
                            .markdown_extensions(markdown_preview::web_images_only())
                            .code_block_highlighter(glint_editor::code_highlighter(
                                t.syntax.clone(),
                            ))
                            .on_link_click(move |url, _, _, cx| {
                                let base = Base {
                                    dir: folder.clone().unwrap_or_default(),
                                    root: folder.clone(),
                                };
                                let target = links::resolve_link(
                                    url,
                                    &base,
                                    |path| folder.is_some() && path.exists(),
                                    markdown_preview::is_markdown,
                                );
                                match target {
                                    LinkTarget::Web(url) => cx.open_url(&url),
                                    LinkTarget::File { path, .. }
                                    | LinkTarget::Markdown { path, .. } => {
                                        page.update(cx, |_, cx| {
                                            cx.emit(ItemEvent::OpenPath {
                                                path,
                                                mode: glint_base::item::OpenMode::Permanent,
                                                position: None,
                                            })
                                        })
                                        .ok();
                                    }
                                    LinkTarget::Anchor(_) | LinkTarget::Nothing => {}
                                }
                            }),
                    )
                    .into_any_element()
            }
        }
    }

    /// Has the window run the review command `command` about `id`.
    fn review(
        &mut self,
        command: &'static str,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.content
            .act(ExtensionsOutcome::Review { command, id }, window, cx);
    }

    /// A button of the Reviews tab, which tests find by `name`.
    fn named(name: &'static str, button: Button) -> AnyElement {
        div()
            .debug_selector(move || name.into())
            .child(button)
            .into_any_element()
    }

    /// The Reviews tab's body: the average, what the reader may do, and the reviews, newest
    /// first.
    fn render_reviews(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let Some(id) = self.reviewed().map(str::to_owned) else {
            return div().into_any_element();
        };
        let read = store_reviews::read_of(&id, cx);
        let page = read.and_then(|read| read.page.clone());
        let loading = read.is_none_or(|read| read.loading);
        let error = read
            .and_then(|read| read.error.as_ref())
            .map(|error| store_reviews::error_text(error, locale));
        let muted = |text: SharedString, name: &'static str| {
            div()
                .debug_selector(move || name.into())
                .text_color(t.text.muted)
                .child(text)
        };
        let failed = error.map(|error| {
            let again = id.clone();
            div()
                .debug_selector(|| "store-reviews-failed".into())
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(div().text_color(t.text.muted).child(error))
                .child(
                    Button::new("store-reviews-retry")
                        .outline()
                        .small()
                        .label(tr!(locale, "Try Again"))
                        .loading(loading)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.review(RETRY_REVIEW_COMMAND, Some(again.clone()), window, cx)
                        })),
                )
        });
        let Some(page) = page else {
            return match failed {
                Some(failed) => failed.into_any_element(),
                None => muted(tr!(locale, "Loading…").into(), "store-reviews-loading")
                    .into_any_element(),
            };
        };
        let summary = match page.rating {
            Some(rating) => div()
                .debug_selector(|| "store-reviews-rating".into())
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text.primary)
                .child(shop::rating_text(rating, locale)),
            None => muted(tr!(locale, "No ratings yet").into(), "store-reviews-none"),
        };
        let more = page.next.is_some().then(|| {
            let id = id.clone();
            Button::new("store-reviews-more")
                .outline()
                .small()
                .label(tr!(locale, "Show More"))
                .loading(loading)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.review(MORE_REVIEWS_COMMAND, Some(id.clone()), window, cx)
                }))
        });
        let mine = page
            .you
            .as_ref()
            .and_then(|you| you.review.as_ref())
            .map(|review| review.id.clone());
        div()
            .debug_selector(|| "store-reviews".into())
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.))
                    .child(summary)
                    .children(self.render_your_review(&id, page.you.as_ref(), cx)),
            )
            .children(
                page.you
                    .as_ref()
                    .and_then(|you| you.review.as_ref())
                    .filter(|review| review.hidden)
                    .map(|review| self.render_review(review, true, cx)),
            )
            .children(
                page.reviews.iter().map(|review| {
                    self.render_review(review, mine.as_ref() == Some(&review.id), cx)
                }),
            )
            .children(failed)
            .children(more.map(|more| div().flex().child(Self::named("store-reviews-more", more))))
            .into_any_element()
    }

    /// What the reader may do: sign in, write a review, change the one written, or why not.
    fn render_your_review(
        &self,
        id: &str,
        you: Option<&You>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let button = |name: &'static str, label: &'static str, command, cx: &mut Context<Self>| {
            // The sign-in is about no extension.
            let id = (command != SIGN_IN_COMMAND).then(|| id.to_owned());
            Button::new(name).outline().small().label(label).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.review(command, id.clone(), window, cx)
                }),
            )
        };
        let Some(you) = you else {
            return self
                .content
                .takes_sign_ins()
                .then(|| {
                    let label = tr!(locale, "Sign In to Rate");
                    let button = button("store-reviews-sign-in", label, SIGN_IN_COMMAND, cx);
                    Self::named("store-reviews-sign-in", button.outline())
                })
                .into_iter()
                .collect();
        };
        if let Some(refusal) = you.refused {
            return vec![
                div()
                    .debug_selector(|| "store-reviews-refused".into())
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(store_reviews::refusal_text(refusal, locale))
                    .into_any_element(),
            ];
        }
        if you.review.is_none() {
            let label = tr!(locale, "Write a Review");
            let button = button("store-reviews-write", label, WRITE_REVIEW_COMMAND, cx);
            return vec![Self::named("store-reviews-write", button.primary())];
        }
        let label = tr!(locale, "Edit Your Review");
        let edit = button("store-reviews-edit", label, WRITE_REVIEW_COMMAND, cx);
        let label = tr!(locale, "Delete");
        let delete = button("store-reviews-delete", label, DELETE_REVIEW_COMMAND, cx);
        vec![
            Self::named("store-reviews-edit", edit.outline()),
            Self::named("store-reviews-delete", delete.ghost()),
        ]
    }

    /// One review: its stars, who wrote it and when, and its text.
    fn render_review(&self, review: &Review, mine: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let mut about = vec![review.login.clone(), review.written.clone()];
        if review.edited {
            about.push(tr!(locale, "edited", in "review").into());
        }
        let selector = format!("store-review-{}", review.id);
        // One cannot report one's own.
        let report = (!mine && self.content.takes_sign_ins()).then(|| {
            let review = review.id.clone();
            Button::new(SharedString::from(format!("store-report-{review}")))
                .ghost()
                .xsmall()
                .label(tr!(locale, "Report"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.review(REPORT_REVIEW_COMMAND, Some(review.clone()), window, cx)
                }))
        });
        div()
            .debug_selector(move || selector)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Rating::new(
                            SharedString::from(format!("store-stars-{}", review.id)),
                            review.stars,
                        )
                        .size(px(10.5)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(about.join(" · ")),
                    )
                    .children(report),
            )
            .when(review.hidden, |this| {
                this.child(
                    div()
                        .debug_selector(|| "store-review-hidden".into())
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.warning)
                        .child(tr!(
                            locale,
                            "The store's team hid this review. Only you see it."
                        )),
                )
            })
            .when(!review.text.is_empty(), |this| {
                this.child(div().whitespace_normal().child(review.text.clone()))
            })
            .into_any_element()
    }

    fn render_failed(&self, error: String, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_color(t.text.muted)
                    .child(format!("Open VSX did not answer: {error}.")),
            )
            .child(
                Button::new("extension-page-retry")
                    .outline()
                    .small()
                    .label(tr!(locale, "Try Again"))
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
            )
            .into_any_element()
    }
}

impl Render for ExtensionPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.asked {
            cx.defer_in(window, |this, window, cx| this.ask(window, cx));
        }
        let t = glint_theme::theme(cx).clone();
        let dark = t.appearance == glint_theme::Appearance::Dark;
        if self.asked && dark != self.dark && matches!(self.documents, Read::Done(_)) {
            // `<picture>` picks again.
            cx.defer_in(window, |this, _, cx| this.prepare_again(cx));
        }
        // The head stays; the tab's body below it scrolls on its own.
        let column = || div().w_full().max_w(WIDTH).px(px(24.));
        let centered = || div().flex().justify_center();
        let head = self.head.clone();
        let top = match &head {
            Some(head) => div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(self.render_head(head, cx))
                .child(self.render_actions(cx))
                // A registry server has no README or changelog Glint reads: Details only.
                .when(
                    !matches!(self.extension, ExtensionRef::Registry(_)),
                    |this| this.child(self.render_tabs(cx)),
                )
                .into_any_element(),
            // Not listed yet.
            None => self.render_unlisted(cx),
        };
        let shown = self.shown_tab();
        if shown == PageTab::Reviews && !self.reviews_read {
            cx.defer_in(window, |this, _, cx| this.read_reviews(cx));
        }
        let body = head.map(|head| match shown {
            PageTab::Details | PageTab::Reviews => div()
                .id("extension-page-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    centered().child(column().py(px(12.)).child(if shown == PageTab::Reviews {
                        self.render_reviews(cx)
                    } else {
                        self.render_details(&head, cx)
                    })),
                )
                .into_any_element(),
            PageTab::Readme | PageTab::Changelog => centered()
                .size_full()
                .child(
                    column()
                        .h_full()
                        .pt(px(12.))
                        .child(self.render_document(&head, cx)),
                )
                .into_any_element(),
        });
        div()
            .id("extension-page")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            // An area too short for the head and the body scrolls whole.
            .overflow_y_scroll()
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.secondary)
            .child(
                centered()
                    .flex_none()
                    .child(column().pt(px(20.)).child(top)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(BODY_MIN)
                    .debug_selector(|| "extension-page-body".into())
                    .children(body),
            )
            .test_support()
    }
}

impl TabItem for ExtensionPage {
    fn tab_title(&self, _: &App) -> SharedString {
        match (&self.head, &self.extension) {
            (Some(head), _) => head.name.clone().into(),
            (None, ExtensionRef::Glint(id) | ExtensionRef::Installed { id, .. }) => {
                id.clone().into()
            }
            (None, ExtensionRef::OpenVsx(listing)) => listing.display_name.clone().into(),
            (None, ExtensionRef::Registry(server)) => server.display_name().to_owned().into(),
        }
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::Blocks)
    }

    fn allows_preview(&self) -> bool {
        true
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        let (from, id, listing) = match &self.extension {
            ExtensionRef::Glint(id) => ("glint".to_string(), id.clone(), None),
            ExtensionRef::Installed { source, id } => {
                (source.label().to_string(), id.clone(), None)
            }
            ExtensionRef::OpenVsx(listing) => (
                "openVsx".to_string(),
                listing.id(),
                Some(SavedListing::from(listing)),
            ),
            // The registry's answer is kept in memory only: its page is not restored.
            ExtensionRef::Registry(_) => return None,
        };
        Some(SerializedItem::ExtensionPage { from, id, listing })
    }
}
