//! A file as an extension shows it: a picture of its text (`contributes.views`).
//!
//! The tab holds the file's [`Document`], the one its editors show, so it follows typing beside it,
//! an agent and a `git checkout`, has the file's unsaved dot and saves it. The extension gets the
//! text and gives an SVG ([`glint_project_host::extension_host::draw`]); [`drawing`](super::drawing)
//! draws it with the fonts the extension brings, and the picture is looked at as an image file is
//! ([`viewer`]).
//!
//! One drawing runs at a time. What changes meanwhile is drawn once, after it, as it is then. A tab
//! that is not in sight draws nothing until it is. The picture before stays, with its zoom and its
//! place, until the next one is there; when the extension cannot draw a later text it stays too,
//! dimmed, with the reason above it.
//!
//! When its extension goes, or the file cannot be read as text, the tab asks for the text editor in
//! its place ([`Request::OpenAsText`]).

mod canvas;
mod editing;
mod keys;
mod toolbar;

use editing::Editing;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_editor::{Document, DocumentEvent};
use glint_kit::button::Button;
use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::menu::PopupMenuItem;
use glint_l10n::tr;
use glint_platform::num::saturate;
use glint_project_host::extension_host::{self, NoPicture};
use glint_project_host::file_views::{self, FileView};
use glint_ui::{EmptyState, IconName};
use gpui_kit::{
    AnyElement, AnyEntity, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, ImageSource, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseMoveEvent, ParentElement, Render, RenderImage, SharedString, Styled, Subscription, Task,
    Window, div, prelude::FluentBuilder as _, px,
};

use glint_base::config::AppConfig;
use glint_base::extensions::GlintExtensions;
use glint_base::item::{ItemEvent, Request, TabIcon, TabItem, display_path};
use glint_base::notifications::Notification;
use glint_base::persistence::SerializedItem;

use super::drawing::{Drawing, Fonts};
use super::viewer::{self, Viewer, Views, Zoom};

/// A first picture that takes longer shows that it is being made.
const SPINNER_AFTER: Duration = Duration::from_millis(300);
/// How often the spinner's words are looked at: whether the code is still being compiled.
const SPINNER_WORDS: Duration = Duration::from_millis(250);
/// A copied picture has at least this many pixels to one of its units, however small it shows.
const COPY_SCALE: f32 = 2.;

/// A picture on the screen: the drawing, and its pixels at one scale.
struct Shown {
    drawing: Arc<Drawing>,
    image: Arc<RenderImage>,
    /// Device pixels to one of the drawing's units.
    scale: f32,
}

/// A file as an extension shows it. See the [module docs](self).
pub struct ExtensionView {
    document: Entity<Document>,
    /// The git companion of the document: an editor opened later finds it with its change bars.
    _held: Option<AnyEntity>,
    root: Option<PathBuf>,
    /// The agent worktree the file is in: its folder and branch.
    worktree: Option<(PathBuf, SharedString)>,
    view: FileView,
    editing: Option<Editing>,
    viewer: Viewer,
    focus_handle: FocusHandle,
    /// The view's fonts, once a drawing needed them.
    fonts: Option<Arc<Fonts>>,
    /// The text, or how it is to be drawn, changed after the last drawing began.
    stale: bool,
    /// Whether the last drawing was asked for a dark theme.
    dark: bool,
    /// The drawing under way.
    drawing: Option<Task<()>>,
    /// The newest drawing; `shown` follows it once it has pixels.
    drawn: Option<Arc<Drawing>>,
    shown: Option<Shown>,
    /// The pixels being made.
    raster: Option<Task<()>>,
    /// Why the last text has no picture.
    trouble: Option<NoPicture>,
    /// The first picture has taken [`SPINNER_AFTER`].
    slow: bool,
    _spinner: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ItemEvent> for ExtensionView {}

impl Focusable for ExtensionView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Views for ExtensionView {
    fn viewer(&mut self) -> &mut Viewer {
        &mut self.viewer
    }
}

impl ExtensionView {
    /// A tab that shows `document` in `view`. `held` is kept with it (its change bars).
    pub fn new(
        document: Entity<Document>,
        held: Option<AnyEntity>,
        view: FileView,
        root: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&document, |this, _, cx| {
                if this.editable(cx) != this.editing.is_some() {
                    this.stale = true;
                    cx.notify();
                }
            }),
            cx.subscribe(&document, Self::document_changed),
            cx.observe_global::<GlintExtensions>(Self::follow_extension),
            cx.observe_global::<AppConfig>(Self::follow_extension),
            // Pixels live in the window's texture atlas until dropped from it.
            cx.on_release(|this, cx| {
                this.release_canvas(cx);
                if let Some(shown) = this.shown.take() {
                    cx.drop_image(shown.image, None);
                }
            }),
        ];
        // A document that failed before this tab says nothing more.
        if matches!(
            document.read(cx).load_state(),
            glint_editor::LoadState::Failed(_)
        ) {
            let this = cx.entity();
            cx.defer(move |cx| this.update(cx, |this, cx| this.become_text(cx)));
        }
        Self {
            document,
            _held: held,
            root,
            worktree: None,
            view,
            editing: None,
            viewer: Viewer::new(),
            focus_handle: cx.focus_handle(),
            fonts: None,
            stale: true,
            dark: false,
            drawing: None,
            drawn: None,
            shown: None,
            raster: None,
            trouble: None,
            slow: false,
            _spinner: None,
            _subscriptions: subscriptions,
        }
    }

    /// Marks the file as an agent worktree's, as
    /// [`EditorItem::set_worktree`](super::editor::EditorItem::set_worktree) does.
    pub fn set_worktree(&mut self, folder: PathBuf, branch: SharedString) {
        self.worktree = Some((folder, branch));
    }

    /// The file's document.
    pub fn document(&self) -> &Entity<Document> {
        &self.document
    }

    /// The view it is shown in.
    pub fn view(&self) -> &FileView {
        &self.view
    }

    /// The pixels on the screen (tests).
    pub fn image(&self) -> Option<&Arc<RenderImage>> {
        self.shown.as_ref().map(|shown| &shown.image)
    }

    /// The size of the picture on the screen, in its own units.
    pub fn picture_size(&self) -> Option<(f32, f32)> {
        if self.editing.is_some() {
            return self.canvas_size();
        }
        self.shown.as_ref().map(|shown| shown.drawing.size())
    }

    /// Whether the picture is the text's as it is now: nothing waits to be drawn or is under way.
    pub fn is_settled(&self) -> bool {
        if self.editing.is_some() {
            return !self.stale && self.drawing.is_none() && self.canvas_settled();
        }
        let newest = match (&self.drawn, &self.shown) {
            (Some(drawn), Some(shown)) => Arc::ptr_eq(drawn, &shown.drawing),
            (None, None) => true,
            _ => false,
        };
        !self.stale && self.drawing.is_none() && self.raster.is_none() && newest
    }

    /// Why the last text has no picture: a sentence.
    pub fn trouble(&self) -> Option<&str> {
        self.trouble
            .as_ref()
            .or_else(|| self.editing.as_ref()?.warning.as_ref())
            .map(NoPicture::sentence)
    }

    /// The current zoom.
    pub fn zoom(&self) -> Zoom {
        self.viewer.zoom()
    }

    /// Where the picture is scrolled to (zero or negative, as a scroll offset is).
    pub fn scroll_offset(&self) -> gpui_kit::Point<gpui_kit::Pixels> {
        self.viewer.scroll_offset()
    }

    /// Zooms to `scale` about the middle of the view.
    pub fn zoom_to(&mut self, scale: f32, cx: &mut Context<Self>) {
        let size = self.picture_size();
        self.viewer.zoom_at(scale, None, size);
        cx.notify();
    }

    fn path<'a>(&self, cx: &'a App) -> Option<&'a Path> {
        self.document.read(cx).path()
    }

    fn file_name(&self, cx: &App) -> String {
        self.document.read(cx).title().to_string()
    }

    fn document_changed(
        &mut self,
        _: Entity<Document>,
        event: &DocumentEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            DocumentEvent::Edited { .. } | DocumentEvent::Loaded | DocumentEvent::Reloaded => {
                self.stale = true;
                cx.notify();
                cx.emit(ItemEvent::Changed);
            }
            DocumentEvent::PathChanged => {
                if self.editing.is_some() {
                    self.stop_session(cx);
                }
                self.stale = true;
                self.follow_extension(cx);
                cx.notify();
                cx.emit(ItemEvent::Changed);
            }
            DocumentEvent::LoadFailed(_) => self.become_text(cx),
            DocumentEvent::DirtyChanged(dirty) => {
                // The first edit turns a preview tab into a permanent one.
                if *dirty {
                    cx.emit(ItemEvent::Pin);
                }
                cx.emit(ItemEvent::Changed);
            }
            DocumentEvent::Saved
            | DocumentEvent::ConflictChanged(_)
            | DocumentEvent::DeletedOnDisk(_) => cx.emit(ItemEvent::Changed),
            _ => {}
        }
    }

    /// The extensions or the settings changed, or the file's name: an updated view draws again,
    /// one that is gone leaves the text.
    fn follow_extension(&mut self, cx: &mut Context<Self>) {
        let now = self.path(cx).and_then(|path| {
            file_views::views_of(path, self.root.as_deref(), cx)
                .into_iter()
                .find(|view| view.id == self.view.id)
        });
        match now {
            Some(view) if view != self.view => {
                if self.editing.is_some() {
                    self.stop_session(cx);
                }
                self.view = view;
                self.fonts = None;
                self.trouble = None;
                self.stale = true;
                cx.notify();
            }
            Some(_) => {}
            None => self.become_text(cx),
        }
    }

    fn become_text(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path(cx).map(Path::to_path_buf) {
            cx.emit(ItemEvent::Request(Request::OpenAsText { path }));
        }
    }

    /// Whether the extension's code was stopped, so that only [`Self::try_again`] draws.
    pub fn is_stopped(&self) -> bool {
        matches!(self.trouble, Some(NoPicture::Stopped(_)))
    }

    /// Draws again after the extension's code was stopped.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        if !self.is_stopped() {
            return;
        }
        self.trouble = None;
        self.stale = true;
        if self.editing.is_some() {
            self.stop_session(cx);
        }
        cx.notify();
    }

    /// Draws the text as it is now, when it is not drawn yet and no drawing runs.
    fn ensure_drawn(&mut self, cx: &mut Context<Self>) {
        let dark = glint_theme::theme(cx).appearance == glint_theme::Appearance::Dark;
        if self.editable(cx) {
            self.ensure_session(dark, cx);
            return;
        }
        if self.editing.is_some() {
            self.stop_session(cx);
            self.trouble = None;
        }
        self.stale |= dark != self.dark;
        // Code that was stopped is not run again by each letter typed: it would be off after
        // three. Try Again runs it.
        if !self.stale
            || self.is_stopped()
            || self.drawing.is_some()
            || self.document.read(cx).is_loading()
        {
            return;
        }
        self.stale = false;
        self.dark = dark;
        let text = self.document.read(cx).text().clone();
        let picture = extension_host::draw(
            (&self.view.extension, &self.view.extension_name),
            &self.view.id,
            (self.file_name(cx), text),
            dark,
            cx,
        );
        let name = self.view.extension_name.clone();
        let (files, fonts) = (self.view.fonts.clone(), self.fonts.clone());
        let read = cx.background_spawn(async move {
            let picture = picture.await?;
            let fonts = fonts.unwrap_or_else(|| Arc::new(Fonts::load(&files)));
            let drawing = Drawing::read(&picture.svg, &fonts).map_err(|error| {
                NoPicture::Failed(format!(
                    "The {name} extension gave a picture Glint cannot read: {error}."
                ))
            })?;
            Ok::<_, NoPicture>((Arc::new(drawing), fonts))
        });
        let of = self.view.clone();
        self.drawing = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| this.drawing_ended(&of, result, cx))
                .ok();
        }));
        if self.shown.is_none() {
            self.watch_first_picture(cx);
        }
    }

    fn drawing_ended(
        &mut self,
        of: &FileView,
        result: Result<(Arc<Drawing>, Arc<Fonts>), NoPicture>,
        cx: &mut Context<Self>,
    ) {
        self.drawing = None;
        cx.notify();
        // The extension was updated meanwhile: its new version draws.
        if *of != self.view {
            return;
        }
        match result {
            Ok((drawing, fonts)) => {
                self.fonts = Some(fonts);
                self.drawn = Some(drawing);
                self.trouble = None;
            }
            Err(NoPicture::Off(sentence)) => {
                // Turned off or uninstalled by the person, it needs no words.
                if extension_host::is_off(&self.view.extension, cx) {
                    cx.emit(ItemEvent::Notify(Notification::error(sentence)));
                }
                self.become_text(cx);
            }
            Err(trouble) => self.trouble = Some(trouble),
        }
    }

    /// Says that the first picture is being made, once it has taken a while, and what of it takes
    /// the time.
    fn watch_first_picture(&mut self, cx: &mut Context<Self>) {
        self.slow = false;
        self._spinner = Some(cx.spawn(async move |this, cx| {
            let mut wait = SPINNER_AFTER;
            loop {
                cx.background_executor().timer(wait).await;
                wait = SPINNER_WORDS;
                let goes_on = this.update(cx, |this, cx| {
                    this.slow = true;
                    cx.notify();
                    this.drawing.is_some()
                });
                if !matches!(goes_on, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// Rasterizes the newest drawing when it has no pixels yet, or when the zoom or the screen asks
    /// for others than those shown.
    fn ensure_raster(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(drawing) = self.drawn.clone().filter(|_| self.raster.is_none()) else {
            return;
        };
        let display = match self.viewer.zoom() {
            Zoom::Scale(scale) => scale,
            Zoom::Fit => self.viewer.fit_scale(drawing.size()),
        };
        let scale = drawing.raster_scale(window.scale_factor() * display);
        if let Some(shown) = &self.shown
            && Arc::ptr_eq(&shown.drawing, &drawing)
            && (scale / shown.scale - 1.).abs() < 0.02
        {
            return;
        }
        let pixels = cx.background_spawn({
            let drawing = drawing.clone();
            async move { drawing.raster(scale, None) }
        });
        self.raster = Some(cx.spawn(async move |this, cx| {
            let image = pixels.await;
            this.update(cx, |this, cx| {
                this.raster = None;
                match image {
                    Some(image) => {
                        let new = Shown {
                            drawing,
                            image,
                            scale,
                        };
                        if let Some(old) = this.shown.replace(new) {
                            cx.drop_image(old.image, None);
                        }
                    }
                    None => {
                        this.drawn = this.shown.as_ref().map(|shown| shown.drawing.clone());
                        this.trouble = Some(NoPicture::Failed(format!(
                            "The {} extension gave a picture with no pixels.",
                            this.view.extension_name
                        )));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Puts the picture on the clipboard, as a PNG. The drawing lies on the window, so the copy has the
    /// window's color under it: the light lines of a dark window would be lost on a white page.
    pub fn copy_image(&mut self, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.copy_canvas(cx);
            return;
        }
        let Some(shown) = &self.shown else {
            return;
        };
        let drawing = shown.drawing.clone();
        let scale = drawing.raster_scale(shown.scale.max(COPY_SCALE));
        // A theme's editor may let the panel through.
        let surface = &glint_theme::theme(cx).surface;
        let window = surface.panel.blend(surface.editor);
        let encoded = cx.background_spawn(async move {
            let raster = drawing
                .raster(scale, Some(window))
                .ok_or(viewer::CopyError::NoPixels)?;
            viewer::clipboard_png(&raster)
        });
        viewer::copy(encoded, cx);
    }

    /// Asks where, then saves a copy of the file there, as its text is now.
    pub fn save_as(&mut self, cx: &mut Context<Self>) {
        if self.has_pending_input() {
            let finished = self.finish_input(cx);
            cx.spawn(async move |this, cx| {
                if finished.await.is_ok() {
                    this.update(cx, Self::save_copy).ok();
                }
            })
            .detach();
        } else {
            self.save_copy(cx);
        }
    }

    fn save_copy(&mut self, cx: &mut Context<Self>) {
        let document = self.document.read(cx);
        let Some(path) = document.path().map(Path::to_path_buf) else {
            return;
        };
        let unsaved = document
            .is_dirty()
            .then(|| (document.buffer().snapshot(), document.encoding()));
        viewer::save_as(path, unsaved, cx);
    }

    fn copy_path(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path(cx) {
            let path = path.display().to_string();
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(path));
        }
    }

    fn reveal(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path(cx).map(Path::to_path_buf) {
            cx.reveal_path(&path);
        }
    }

    fn text_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("view-open-text")
            .outline()
            .small()
            .icon(IconName::FileCode)
            .label(tr!(glint_ui::locale(cx), "Open as Text"))
            .on_click(cx.listener(|this, _, _, cx| this.become_text(cx)))
            .into_any_element()
    }

    fn try_again_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.is_stopped().then(|| {
            Button::new("view-try-again")
                .outline()
                .small()
                .icon(IconName::RotateCw)
                .label(tr!(glint_ui::locale(cx), "Try Again"))
                .on_click(cx.listener(|this, _, _, cx| this.try_again(cx)))
                .into_any_element()
        })
    }

    fn render_toolbar(&self, size: Option<(f32, f32)>, cx: &mut Context<Self>) -> AnyElement {
        // The reason a picture is out of date takes the place of its facts, which are not the
        // text's any more.
        let trouble = size.and(self.trouble());
        let info = match (trouble, size) {
            (Some(trouble), _) => trouble.to_string(),
            (None, Some((w, h))) => {
                let side = |side: f32| saturate::<u32>(side.round());
                let bytes = saturate::<u64>(self.document.read(cx).text().len());
                format!(
                    "{} × {} · {}",
                    side(w),
                    side(h),
                    glint_editor::io::human_size(bytes)
                )
            }
            (None, None) => String::new(),
        };
        let tone = match trouble {
            Some(_) => viewer::Info::Warning,
            None => viewer::Info::Facts,
        };
        // Without a picture the reason and its buttons, Open as Text too, are in the middle of the
        // view.
        let again = trouble.and_then(|_| self.try_again_button(cx));
        viewer::toolbar(self.file_name(cx), info, tone, cx)
            .when(size.is_some(), |bar| {
                bar.children(viewer::zoom_buttons(&self.viewer, size, cx))
            })
            .children(again)
            .when(size.is_some() || self.trouble.is_none(), |bar| {
                bar.child(self.text_button(cx))
            })
            .into_any_element()
    }

    /// Why there is no picture, and what can be done.
    fn render_trouble(&self, trouble: &NoPicture, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx);
        let title = tr!(
            glint_ui::locale(cx),
            "Cannot show {file}",
            file = self.file_name(cx)
        );
        div()
            .debug_selector(|| "view-trouble".into())
            .size_full()
            .bg(t.surface.editor)
            .child(
                EmptyState::new(title)
                    .icon(IconName::Image)
                    .description(trouble.sentence().to_string())
                    .content(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .gap(px(8.))
                            .children(self.try_again_button(cx))
                            .child(self.text_button(cx)),
                    ),
            )
            .into_any_element()
    }

    /// The first picture is being made.
    fn render_waiting(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let waiting = div().size_full().bg(t.surface.editor);
        if !self.slow {
            return waiting.into_any_element();
        }
        let compiles = !extension_host::is_prepared(&self.view.extension, cx);
        waiting
            .debug_selector(|| "view-waiting".into())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(glint_ui::spinner(px(18.), t.text.muted, cx))
            .when(compiles, |waiting| {
                waiting.child(
                    div()
                        .debug_selector(|| "view-preparing".into())
                        .text_color(t.text.muted)
                        .child(tr!(
                            glint_ui::locale(cx),
                            "Preparing {name}…",
                            name = self.view.extension_name
                        )),
                )
            })
            .into_any_element()
    }

    fn end_pan(&mut self, cx: &mut Context<Self>) {
        if self.viewer.end_pan() {
            cx.notify();
        }
    }
}

impl Render for ExtensionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_drawn(cx);
        self.ensure_raster(window, cx);
        let t = glint_theme::theme(cx).clone();
        let size = self.picture_size();
        self.viewer.picture = size;
        let body = match (&self.shown, &self.trouble) {
            _ if self.canvas_size().is_some() => self.render_canvas(window, cx),
            (Some(shown), trouble) => viewer::picture(
                &self.viewer,
                ImageSource::Render(shown.image.clone()),
                size,
                trouble.is_some(),
                cx,
            ),
            (None, Some(trouble)) => self.render_trouble(trouble, cx),
            (None, None) => self.render_waiting(cx),
        };
        div()
            .id("extension-view")
            .track_focus(&self.focus_handle)
            .when(self.editing.is_some(), |view| {
                view.key_context(self.action_context(cx))
                    .on_key_down(cx.listener(Self::view_key))
                    .on_key_down(cx.listener(Self::canvas_key_down))
                    .on_key_up(cx.listener(Self::canvas_key_up))
                    .on_action(cx.listener(Self::cut_in_view))
                    .on_action(cx.listener(Self::paste_in_view))
                    .on_action(cx.listener(Self::select_all_in_view))
                    .on_action(cx.listener(|this, _: &gpui_kit::base::input::Undo, _, cx| {
                        this.history(false, cx)
                    }))
                    .on_action(cx.listener(|this, _: &gpui_kit::base::input::Redo, _, cx| {
                        this.history(true, cx)
                    }))
            })
            // ⌘C and Edit's Copy, as in the image viewer.
            .on_action(cx.listener(|this, _: &gpui_kit::base::input::Copy, _, cx| {
                this.copy_in_view(cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.shown.is_some() && this.viewer.zoom_key(event) {
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if this.viewer.pan_move(event) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_pan(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_pan(cx)),
            )
            .size_full()
            .flex()
            .flex_col()
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.secondary)
            .child(self.render_toolbar(size, cx))
            .child(div().flex_1().min_h_0().child(body))
            .context_menu({
                let this = cx.entity().downgrade();
                let picture = size.is_some();
                let locale = glint_ui::locale(cx);
                let reveal =
                    glint_l10n::platform_word(locale, glint_theme::platform(cx).reveal_label());
                move |menu, _, _| {
                    let item = |label: &'static str, run: fn(&mut Self, &mut Context<Self>)| {
                        let this = this.clone();
                        PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            this.update(cx, run).ok();
                        })
                    };
                    menu.when(picture, |menu| {
                        menu.item(item(tr!(locale, "Copy"), Self::copy_in_view))
                    })
                    .item(item(tr!(locale, "Save As…"), Self::save_as))
                    .separator()
                    .item(item(tr!(locale, "Copy Path"), Self::copy_path))
                    .item(item(reveal, Self::reveal))
                }
            })
    }
}

impl TabItem for ExtensionView {
    fn tab_title(&self, cx: &App) -> SharedString {
        super::editor::title_of(&self.document, cx)
    }

    fn tab_icon(&self, cx: &App) -> TabIcon {
        TabIcon::File(self.document.read(cx).title())
    }

    fn tab_detail(&self, _: &App) -> Option<SharedString> {
        self.worktree.as_ref().map(|(_, branch)| branch.clone())
    }

    fn breadcrumb_root(&self, _: &App) -> Option<PathBuf> {
        self.worktree
            .as_ref()
            .and_then(|(folder, _)| folder.parent().map(Path::to_path_buf))
    }

    fn tab_tooltip(&self, cx: &App) -> Option<SharedString> {
        super::editor::tooltip_of(&self.document, self.root.as_deref(), cx)
    }

    fn project_path(&self, cx: &App) -> Option<PathBuf> {
        self.path(cx).map(Path::to_path_buf)
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.document.read(cx).is_dirty()
    }

    fn allows_preview(&self) -> bool {
        true
    }

    fn close_confirmation(&self, cx: &App) -> Option<SharedString> {
        (self.is_dirty(cx) || self.has_pending_input())
            .then(|| format!("Save changes to {}?", self.tab_title(cx)).into())
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<anyhow::Result<()>> {
        let options = super::editor::options_for(&self.document, cx).save_options();
        if self.has_pending_input() {
            let finished = self.finish_input(cx);
            let document = self.document.clone();
            return window.spawn(cx, async move |cx| {
                finished.await?;
                cx.update(|window, cx| super::editor::save_file(document, options, window, cx))?
                    .await
            });
        }
        super::editor::save_file(self.document.clone(), options, window, cx)
    }

    fn serialize(&self, cx: &App) -> Option<SerializedItem> {
        let path = self.path(cx)?;
        Some(SerializedItem::File {
            path: match &self.root {
                Some(root) if path.starts_with(root) => display_path(path, Some(root)),
                _ => path.display().to_string(),
            },
            preview: false,
            line: 0,
            column: 0,
        })
    }
}
