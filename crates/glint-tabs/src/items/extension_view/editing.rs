//! One outstanding call per tab. A reply is for the document version sent
//! with that call. Only the document can tell the tab what to save or undo.

use super::{Drawing, ExtensionView, Fonts, canvas::Canvas};
use futures_channel::oneshot;
use glint_extension_host::{ActionState, Answer, EditText, Event, Paste, Phase};
use glint_project_host::extension_host::{EditRequest, EditSession, NoPicture};
use glint_text::ChangeSet;
use gpui_kit::{App, AppContext as _, Context, KeyDownEvent, Task, Window};
use std::collections::VecDeque;
use std::sync::Arc;

pub(super) struct Editing {
    pub(super) canvas: Canvas,
    session: EditSession,
    version: u64,
    queue: VecDeque<EditRequest>,
    writing_clipboard: bool,
    /// A refused edit is still reported after the picture catches up.
    pub(super) warning: Option<NoPicture>,
    actions: Vec<ActionState>,
    // Keep a draft until the guest acknowledges the end of typing.
    draft: Option<String>,
    ready: bool,
    ending: bool,
    waiters: Vec<oneshot::Sender<anyhow::Result<()>>>,
}

fn clipboard_write(request: &EditRequest) -> bool {
    matches!(request, EditRequest::Input(Event::Copy | Event::Cut))
}

fn movement(request: &EditRequest) -> bool {
    matches!(request, EditRequest::Input(Event::Pointer(p)) if matches!(p.phase, Phase::Move))
}

impl Editing {
    fn enqueue(&mut self, request: EditRequest) {
        // A press, release or keystroke separates two runs of moves.
        if movement(&request) && self.queue.back().is_some_and(movement) {
            self.queue.pop_back();
        }
        self.queue.push_back(request);
    }

    fn finish(&mut self, error: Option<&NoPicture>) {
        for waiter in self.waiters.drain(..) {
            // An abandoned save no longer waits for a result.
            waiter
                .send(match error {
                    Some(reason) => Err(anyhow::anyhow!("{}", reason.sentence())),
                    None => Ok(()),
                })
                .ok();
        }
    }
}

/// Do not let ChangeSet sort a bad answer into a good one. Check even
/// empty edits, which ChangeSet would omit.
fn checked(edits: Vec<EditText>, document: &glint_editor::Document) -> Option<ChangeSet> {
    let text = document.text();
    let mut at = 0;
    let mut placed = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = usize::try_from(edit.start).ok()?;
        let end = usize::try_from(edit.end).ok()?;
        if start < at
            || end < start
            || end > text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            return None;
        }
        at = end;
        placed.push((start..end, edit.text));
    }
    ChangeSet::from_edits(placed).ok()
}

impl ExtensionView {
    pub(super) fn editable(&self, cx: &App) -> bool {
        let doc = self.document.read(cx);
        self.view.actions.is_some() && doc.is_editable() && !doc.disk_state().readonly
    }

    pub(super) fn stop_session(&mut self, cx: &mut Context<Self>) {
        self.drawing = None;
        self.release_canvas(cx);
        self.editing = None;
        self.stale = true;
    }

    pub(super) fn ensure_session(&mut self, dark: bool, cx: &mut Context<Self>) {
        if self.is_stopped() {
            return;
        }
        let doc = self.document.read(cx);
        if self.editing.is_none() {
            if !self.stale {
                return;
            }
            self.drawing = None;
            self.drawn = None;
            self.raster = None;
            if let Some(old) = self.shown.take() {
                cx.drop_image(old.image, None);
            }
            let session = match EditSession::new(
                &self.view.extension,
                &self.view.extension_name,
                &self.view.id,
                cx,
            ) {
                Ok(session) => session,
                Err(error) => {
                    self.stale = false;
                    self.trouble = Some(error);
                    return;
                }
            };
            let doc = self.document.read(cx);
            self.editing = Some(Editing {
                canvas: Canvas::default(),
                session,
                version: doc.version(),
                queue: VecDeque::from([EditRequest::Open(
                    self.file_name(cx),
                    doc.text().clone(),
                    dark,
                )]),
                warning: None,
                writing_clipboard: false,
                actions: Vec::new(),
                ready: false,
                draft: None,
                ending: false,
                waiters: Vec::new(),
            });
            self.watch_first_picture(cx);
        } else if let Some(edit) = &mut self.editing {
            if edit.version != doc.version() {
                edit.ready = false;
                edit.draft = None;
                edit.version = doc.version();
                edit.queue.clear();
                edit.ending = false;
                edit.enqueue(EditRequest::Text(doc.text().clone()));
                self.dismiss_field(cx);
            }
            if self.dark != dark && self.trouble.is_some() {
                self.dark = dark;
                self.reopen(cx);
            } else if self.dark != dark
                && let Some(edit) = &mut self.editing
            {
                edit.enqueue(EditRequest::Input(Event::Dark(dark)));
            }
        }
        self.stale = false;
        self.dark = dark;
        self.next_event(cx);
    }

    pub(super) fn action_context(&self, cx: &App) -> gpui_kit::KeyContext {
        let mut context = gpui_kit::KeyContext::default();
        context.add("EditableView");
        if !self.field_open() {
            for action in self.view.actions.iter().flatten() {
                if self.action_enabled(&action.id, cx) {
                    context.add(glint_base::command_hub::view_action_context(&action.id));
                }
            }
        }
        context
    }

    /// Commands in the palette and keymap are scoped to this tab.
    pub fn action_enabled(&self, id: &str, cx: &App) -> bool {
        self.editable(cx)
            && self.trouble.is_none()
            && self.view.actions.iter().flatten().any(|a| a.id == id)
            && self
                .editing
                .as_ref()
                .is_some_and(|e| e.ready && e.actions.iter().any(|a| a.id == id && a.enabled))
    }

    pub(super) fn action_on(&self, id: &str) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|e| e.actions.iter().any(|a| a.id == id && a.on))
    }

    // Only Glint's own edit commands carry clipboard data. A shortcut
    // chosen by a guest or a button it names cannot trigger a paste.
    fn handles_clipboard(&self, id: &str, cx: &App) -> bool {
        self.editable(cx)
            && self.trouble.is_none()
            && !self.field_open()
            && self
                .editing
                .as_ref()
                .is_some_and(|e| e.ready && e.actions.iter().any(|a| a.id == id && a.enabled))
    }

    pub(super) fn copy_in_view(&mut self, cx: &mut Context<Self>) {
        if self.handles_clipboard("edit.copy", cx) {
            self.send_event(Event::Copy, cx);
        } else if !self.field_open() {
            self.copy_image(cx);
        }
    }

    pub(super) fn cut_in_view(
        &mut self,
        _: &gpui_kit::base::input::Cut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus_handle.is_focused(window) && self.handles_clipboard("edit.cut", cx) {
            self.send_event(Event::Cut, cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn paste_in_view(
        &mut self,
        _: &gpui_kit::base::input::Paste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_handle.is_focused(window) || !self.handles_clipboard("edit.paste", cx) {
            cx.propagate();
            return;
        }
        let Some(edit) = &self.editing else { return };
        let at = edit.canvas.paste_position();
        // A quick Paste belongs to the preceding Copy or Cut. Do not read
        // older clipboard text or read the system clipboard later on.
        let text = if edit.writing_clipboard || edit.queue.iter().any(clipboard_write) {
            String::new()
        } else if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            && !text.is_empty()
            && text.len() <= 32 * 1024 * 1024
        {
            text
        } else {
            return;
        };
        self.send_event(Event::Paste(Paste { text, at }), cx);
    }

    /// Invokes a command of this view. The guest never gets a command capability.
    pub fn run_view_action(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.action_enabled(id, cx) {
            self.send_event(Event::Action(id.into()), cx);
        }
    }

    /// The workspace routes Select All to the focused input. A drawing
    /// can serve that command when the canvas itself has the keyboard.
    pub(super) fn select_all_in_view(
        &mut self,
        _: &gpui_kit::base::input::SelectAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mac = glint_theme::platform(cx).is_mac();
        if self.focus_handle.is_focused(window)
            && !self.field_open()
            && let Some(action) = self.view.actions.iter().flatten().find(|action| {
                matches!(action.key.as_deref(), Some("cmd+a"))
                    || (!mac && action.key.as_deref() == Some("ctrl+a"))
            })
            && glint_base::config::key_for_command(&action.id, cx).is_none()
            && self.action_enabled(&action.id, cx)
        {
            self.send_event(Event::Action(action.id.clone()), cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn view_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_handle.is_focused(window) || self.editing.is_none() || self.field_open() {
            return;
        }
        let key = &event.keystroke;
        let (bindings, pending) = cx
            .key_bindings()
            .borrow()
            .bindings_for_input(&[key], &window.context_stack());
        if pending || !bindings.is_empty() {
            return;
        }
        let mac = glint_theme::platform(cx).is_mac();
        let matches = |action: &glint_extensions::glint::manifest::ViewAction| {
            let pressed = action
                .key
                .iter()
                .chain(&action.alternate_keys)
                .any(|binding| {
                    let Ok(seq) = glint_settings::KeySequence::parse(binding) else {
                        return false;
                    };
                    let seq = if mac { seq } else { seq.cmd_as_ctrl() };
                    let stroke = seq.first();
                    let m = stroke.modifiers;
                    let k = key.modifiers;
                    stroke.key == key.key
                        && (m.ctrl, m.alt, m.shift, m.cmd)
                            == (k.control, k.alt, k.shift, k.platform)
                });
            (pressed
                && glint_base::config::key_for_command(&action.id, cx).is_none()
                && self.action_enabled(&action.id, cx))
            .then(|| action.id.clone())
        };
        if let Some(id) = self.view.actions.iter().flatten().find_map(matches) {
            self.run_view_action(&id, cx);
            cx.stop_propagation();
        }
    }

    /// Sends a drawing-space input through the same queue as a native gesture.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_event(&mut self, event: Event, cx: &mut Context<Self>) {
        self.send_event(event, cx)
    }

    pub(super) fn send_event(&mut self, event: Event, cx: &mut Context<Self>) {
        if !self.editable(cx) || self.is_stopped() {
            return;
        }
        let Some(edit) = &mut self.editing else {
            return;
        };
        if !edit.ready || edit.version != self.document.read(cx).version() {
            return;
        }
        // A preview can be replaced before the extension's first edit
        // arrives. Keep the tab as soon as a gesture can change the file.
        if matches!(&event, Event::Pointer(p) if matches!(p.phase, Phase::Down))
            || matches!(
                event,
                Event::Action(_) | Event::Typed(_) | Event::Paste(_) | Event::Cut
            )
        {
            cx.emit(super::ItemEvent::Pin);
        }
        if let Event::Typed(text) = &event {
            edit.draft = Some(text.clone());
        }
        edit.enqueue(EditRequest::Input(event));
        self.next_event(cx);
    }

    pub(super) fn end_typing(&mut self, cx: &mut Context<Self>) {
        if self.field_open() {
            self.sync_field(cx);
            self.dismiss_field(cx);
            if let Some(edit) = &mut self.editing {
                edit.ending = true;
            }
            self.send_event(Event::TypingEnded, cx);
        }
    }

    /// A close must wait for a release or a finished input before it can
    /// decide whether to ask about unsaved changes.
    pub fn has_pending_input(&self) -> bool {
        self.field_open()
            || self
                .editing
                .as_ref()
                .is_some_and(|edit| edit.ending || self.drawing.is_some() || !edit.queue.is_empty())
    }

    /// Finishes the native input and waits off the UI thread for pending edits.
    pub fn finish_input(&mut self, cx: &mut Context<Self>) -> Task<anyhow::Result<()>> {
        self.end_typing(cx);
        if self.has_pending_input()
            && let Some(edit) = &mut self.editing
        {
            let (done, reply) = oneshot::channel();
            edit.waiters.push(done);
            return cx.background_spawn(async move { reply.await? });
        }
        Task::ready(Ok(()))
    }

    fn next_event(&mut self, cx: &mut Context<Self>) {
        if self.drawing.is_some() || self.is_stopped() {
            return;
        }
        let Some(edit) = &mut self.editing else {
            return;
        };
        let request = loop {
            let Some(request) = edit.queue.pop_front() else {
                edit.finish(self.trouble.as_ref());
                return;
            };
            // An unsuccessful copy leaves its waiting pastes empty.
            if !matches!(&request,EditRequest::Input(Event::Paste(data)) if data.text.is_empty()) {
                break request;
            }
        };
        let copy = matches!(request, EditRequest::Input(Event::Copy));
        edit.writing_clipboard = clipboard_write(&request);
        let version = edit.version;
        let reset = matches!(request, EditRequest::Open(..));
        let sync = reset || matches!(request, EditRequest::Text(_));
        let ending = matches!(request, EditRequest::Input(Event::TypingEnded));
        let input = matches!(
            request,
            EditRequest::Input(
                Event::Pointer(_)
                    | Event::Typed(_)
                    | Event::Action(_)
                    | Event::TypingEnded
                    | Event::Paste(_)
                    | Event::Cut
            )
        );
        // A new press can safely start from a re-opened picture. An
        // interrupted gesture has no target in the new instance.
        let retry = match &request {
            EditRequest::Input(Event::Pointer(p)) if matches!(p.phase, Phase::Down) => {
                Some(Event::Pointer(*p))
            }
            EditRequest::Input(Event::Action(id)) => Some(Event::Action(id.clone())),
            _ => None,
        };
        let reply = edit.session.send(request, cx);
        let fonts = self.fonts.clone();
        let files = self.view.fonts.clone();
        // An answer with edits is atomic. Reject a malformed SVG before
        // writing the text, even if the bad layer comes last. The version
        // check below also covers time spent reading the SVG.
        let checked = cx.background_spawn(async move {
            let result = reply.await?;
            if let Some(answer) = &result
                && !answer.edits.is_empty()
                && answer.changed.iter().any(|layer| layer.svg.is_some())
            {
                let fonts = fonts.unwrap_or_else(|| Arc::new(Fonts::load(&files)));
                for svg in answer.changed.iter().filter_map(|layer| layer.svg.as_ref()) {
                    Drawing::read(svg, &fonts).map_err(|error| {
                        NoPicture::Failed(format!(
                            "The extension gave a layer Glint cannot read: {error}."
                        ))
                    })?;
                }
            }
            Ok::<_, NoPicture>(result)
        });
        self.drawing = Some(cx.spawn(async move |this, cx| {
            let result = checked.await;
            this.update(cx, |this, cx| {
                this.drawing = None;
                cx.notify();
                let Some(edit) = &mut this.editing else {
                    return;
                };
                edit.writing_clipboard = false;
                if ending {
                    edit.ending = false;
                }
                if !this.editable(cx) {
                    this.stop_session(cx);
                    return;
                }
                let outcome = match result {
                    Ok(None) => {
                        this.lost_instance(retry, cx);
                        return;
                    }
                    Ok(Some(reply)) if this.document.read(cx).version() != version => {
                        if !reply.edits.is_empty()
                            && let Some(edit) = &mut this.editing
                        {
                            edit.warning = Some(NoPicture::Failed(
                                glint_l10n::tr!(
                                    glint_ui::locale(cx),
                                    "The file changed before the view could apply its edits."
                                )
                                .into(),
                            ));
                            edit.finish(edit.warning.clone().as_ref());
                        }
                        // The next delta might assume we showed this answer.
                        // Open afresh when that delta has no common base.
                        if reset
                            || !reply.changed.is_empty()
                            || !reply.removed.is_empty()
                            || reply.order.is_some()
                        {
                            this.reopen(cx);
                            return;
                        }
                        this.ensure_session(this.dark, cx);
                        return;
                    }
                    Ok(Some(reply)) => {
                        if ending && let Some(edit) = &mut this.editing {
                            edit.draft = None;
                        }
                        let picture = copy && reply.clipboard.is_none();
                        let accepted = this.accept(reply, reset, sync, input, cx);
                        if picture && accepted.is_ok() {
                            this.copy_canvas(cx);
                        }
                        accepted
                    }
                    // A partial line typed beside the drawing can fail to parse.
                    // Its failure cannot cancel a later snapshot in the queue.
                    Err(NoPicture::Said(_) | NoPicture::Failed(_))
                        if this.document.read(cx).version() != version =>
                    {
                        this.reopen(cx);
                        return;
                    }
                    Err(reason) => Err(reason),
                };
                if let Err(reason) = outcome {
                    let stopped = matches!(reason, NoPicture::Stopped(_) | NoPicture::Off(_));
                    if input && matches!(reason, NoPicture::Failed(_)) {
                        if let Some(edit) = &mut this.editing {
                            edit.finish(Some(&reason));
                            edit.warning = Some(reason);
                        }
                        this.reopen(cx);
                        return;
                    }
                    this.trouble = Some(reason);
                    if let Some(edit) = &mut this.editing {
                        edit.finish(this.trouble.as_ref());
                        if stopped || sync {
                            edit.ready = false;
                            edit.actions.clear();
                            edit.queue.clear();
                            edit.ending = false;
                        }
                    }
                    if stopped {
                        this.dismiss_field(cx);
                    }
                }
                this.next_event(cx);
            })
            .ok();
        }));
    }

    fn lost_instance(&mut self, retry: Option<Event>, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editing else {
            return;
        };
        let mut pending = VecDeque::new();
        if let Some(text) = edit.draft.take() {
            let reason = NoPicture::Failed(glint_l10n::tr!(
                glint_ui::locale(cx),
                "The view restarted before it could save this text: {text}",
                text = text
            ));
            edit.finish(Some(&reason));
            edit.warning = Some(reason);
        } else if let Some(event) = retry
            && edit.version == self.document.read(cx).version()
        {
            pending = std::mem::take(&mut edit.queue);
            pending.push_front(EditRequest::Input(event));
        }
        self.reopen(cx);
        if let Some(edit) = &mut self.editing {
            edit.queue.extend(pending);
        }
    }

    fn reopen(&mut self, cx: &mut Context<Self>) {
        let doc = self.document.read(cx);
        let file = self.file_name(cx);
        if let Some(edit) = &mut self.editing {
            edit.ready = false;
            edit.ending = false;
            edit.queue.clear();
            edit.version = doc.version();
            edit.enqueue(EditRequest::Open(file, doc.text().clone(), self.dark));
        }
        self.next_event(cx);
    }

    fn accept(
        &mut self,
        mut reply: Answer,
        reset: bool,
        sync: bool,
        input: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), NoPicture> {
        let Some(edit) = &mut self.editing else {
            return Ok(());
        };
        edit.canvas.validate(&reply, reset)?;
        if !reply.edits.is_empty() {
            let invalid = || {
                NoPicture::Failed(
                    glint_l10n::tr!(
                        glint_ui::locale(cx),
                        "The view returned invalid edits. The file is unchanged."
                    )
                    .into(),
                )
            };
            if !input {
                return Err(invalid());
            }
            let changes = checked(std::mem::take(&mut reply.edits), self.document.read(cx))
                .ok_or_else(invalid)?;
            if !changes.is_empty() && !self.document.update(cx, |doc, cx| doc.edit(changes, cx)) {
                return Err(NoPicture::Failed(
                    "The view could not edit this file.".into(),
                ));
            }
            edit.version = self.document.read(cx).version();
        }
        if let Some(text) = reply.clipboard.take() {
            for pending in edit.queue.iter_mut().take_while(|r| !clipboard_write(r)) {
                if let EditRequest::Input(Event::Paste(paste)) = pending {
                    paste.text.clone_from(&text);
                }
            }
            super::viewer::copy_selection(text, cx);
        }
        if edit.ending {
            reply.field = None;
        }
        if sync {
            edit.ready = true;
        }
        edit.actions = std::mem::take(&mut reply.actions);
        if !sync && input {
            edit.warning = None;
        }
        self.update_canvas(&reply, reset, cx);
        self.trouble = None;
        Ok(())
    }

    pub(super) fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        let finished = self.finish_input(cx);
        let doc = self.document.clone();
        cx.spawn(async move |_, cx| {
            if finished.await.is_ok() {
                doc.update(cx, |doc, cx| if redo { doc.redo(cx) } else { doc.undo(cx) });
            }
        })
        .detach();
    }
}
