//! The kit's text area supplies text handling, the clipboard, selection
//! and the input method. Its frame and forced foreground would obscure
//! the drawing, so the drawing supplies those here.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use glint_extension_host::{Align, Event};
use gpui_kit::base::input::{
    Escape, Indent, IndentInline, InputBase, InputEditorStyle, InputEditsEvent, InputEvent,
    TabSize, TextareaState,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Global,
    InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _, Pixels, Rgba,
    SharedString, Size, Styled as _, Subscription, TextRun, Window, font, px, size,
};

use super::{Canvas, ExtensionView, Fonts, rect, screen};

/// The text area keeps this much free at the right of its lines.
const MARGIN: Pixels = px(10.);

/// A label has no tab stops, so Tab writes spaces.
const INDENT: TabSize = TabSize {
    tab_size: 4,
    hard_tabs: false,
};

/// The text system lives for the whole application. Install each view's
/// files once, only when a field actually needs them. Settings keeps the
/// person's own lists of font families and never reads this registry.
#[derive(Default)]
struct Installed(HashSet<Vec<PathBuf>>);

impl Global for Installed {}

fn install(fonts: &Fonts, files: &[PathBuf], cx: &mut App) {
    if files.is_empty() || cx.default_global::<Installed>().0.contains(files) {
        return;
    }
    let bytes = fonts.input_fonts();
    if !bytes.is_empty()
        && let Err(error) = cx.text_system().add_fonts(bytes)
    {
        log::warn!("fonts of an extension view: {error}");
    }
    cx.default_global::<Installed>().0.insert(files.to_vec());
}

pub(super) struct Field {
    input: Entity<TextareaState>,
    sent: String,
    _subscriptions: [Subscription; 2],
}

impl Field {
    fn new(
        text: String,
        wraps: bool,
        window: &mut Window,
        cx: &mut Context<ExtensionView>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(1)
                .soft_wrap(wraps)
                .tab_size(INDENT)
                .default_value(text.clone())
        });
        let edits = cx.subscribe(&input, |view, input, event: &InputEditsEvent, cx| {
            // A second keystroke may already have changed the input by
            // the time this event arrives. Take this event's own text.
            if let Some((_, after)) = event.edits().last() {
                view.typed(&input, after.to_string(), cx);
            }
        });
        let leave = cx.subscribe(&input, |view, input, event: &InputEvent, cx| {
            // Enter and Shift+Enter have already started a new line.
            let done = matches!(
                event,
                InputEvent::Blur
                    | InputEvent::PressEnter {
                        secondary: true,
                        ..
                    }
            );
            if done
                && view
                    .current_field()
                    .is_some_and(|field| field.input == input)
            {
                view.end_typing(cx);
            }
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        Self {
            input,
            sent: text,
            _subscriptions: [edits, leave],
        }
    }
}

/// The size of the widest line and of all lines together, as they stand
/// with a break at `wrap`.
fn measure(
    text: SharedString,
    family: &str,
    font_size: Pixels,
    line: Pixels,
    wrap: Option<Pixels>,
    window: &Window,
) -> Size<Pixels> {
    let run = TextRun {
        len: text.len(),
        font: font(family.to_owned()),
        color: Default::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_text(text, font_size, &[run], wrap, None);
    let mut all = size(px(0.), px(0.));
    for shaped in shaped.iter().flatten() {
        let lines = shaped.size(line);
        all.width = all.width.max(lines.width);
        all.height += lines.height;
    }
    size(all.width, all.height.max(line))
}

impl Canvas {
    pub(super) fn render_field(
        &mut self,
        fonts: Option<&Arc<Fonts>>,
        files: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<ExtensionView>,
    ) -> Option<AnyElement> {
        let field = self.field.as_ref()?;
        if !files.is_empty() {
            install(fonts?, files, cx);
        }
        let typing = self.typing.get_or_insert_with(|| {
            Field::new(field.text.clone(), field.wrap.is_some(), window, cx)
        });
        // Replies to earlier letters move or resize the field but must
        // never overwrite the input's composition or selection.
        let t = glint_theme::theme(cx).clone();
        let foreground = Rgba::try_from(field.color.as_str())
            .map(Into::into)
            .unwrap_or(t.text.primary);
        let style = InputEditorStyle {
            foreground,
            background: t.surface.editor,
            caret: t.editor.caret_top,
            selection: t.editor.selection,
            ..Default::default()
        };
        let text = typing.input.update(cx, |state, _| {
            state.set_editor_style(style);
            SharedString::from(state.value().replace("\r\n", "\n"))
        });
        let r = &field.bounds;
        let bounds = rect(self.camera, r.x, r.y, r.width, r.height);
        // GPUI textures are bounded even if a component asks for an
        // enormous glyph at maximum zoom.
        let font_size = px(screen(field.size * self.camera.scale).clamp(1., 512.));
        // The window rounds the height of a line. Without the same here, the
        // field is a pixel short and its text scrolls.
        let line = (font_size * screen(field.line_height)).round();
        let wrap = field
            .wrap
            .map(|width| px(screen(width * self.camera.scale)).max(font_size));
        // The guest learns of a letter a moment after the person sees it.
        // Measure here, so that the text never scrolls inside the field. A
        // text area starts every line at the left, so the alignment places
        // the widest one.
        let lines = measure(text, &field.font, font_size, line, wrap, window);
        let free = bounds.size.width - lines.width;
        let left = match field.align {
            Align::Left => px(0.),
            Align::Center => free / 2.,
            Align::Right => free,
        };
        // Room for the caret and the next letter. More of it would keep a
        // click beside the text from ending the typing.
        let spare = (font_size * 2.).max(px(2.));
        let width = wrap.map_or(lines.width + spare, |wrap| wrap.min(lines.width + spare));
        Some(
            InputBase::new(("drawing-label", typing.input.entity_id()))
                .absolute()
                .left(bounds.origin.x + left)
                .top(bounds.origin.y)
                .w(width + MARGIN)
                .h(lines.height.max(bounds.size.height))
                .font_family(field.font.clone())
                // The field shapes its text in the window's inherited color.
                .text_color(foreground)
                .text_size(font_size)
                .line_height(line)
                .cursor_text()
                .occlude()
                .on_action(cx.listener(|view, _: &Escape, _, cx| view.end_typing(cx)))
                // Tab moves whole lines, wherever in them the caret is.
                .capture_action(|_: &IndentInline, window, cx| {
                    cx.stop_propagation();
                    window.dispatch_action(Box::new(Indent), cx);
                })
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(typing.input.clone())
                .into_any_element(),
        )
    }
}

impl ExtensionView {
    /// Whether a label is open, including the frame before the input
    /// acquires the keyboard.
    pub fn field_open(&self) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|edit| edit.canvas.field.is_some())
    }

    fn current_field(&self) -> Option<&Field> {
        self.editing.as_ref()?.canvas.typing.as_ref()
    }

    /// The actual native field, for tests of input and focus.
    #[cfg(any(test, feature = "test-support"))]
    pub fn field_input(&self) -> Option<Entity<TextareaState>> {
        Some(self.current_field()?.input.clone())
    }

    /// The text the extension has of the open label.
    #[cfg(any(test, feature = "test-support"))]
    pub fn field_text(&self) -> Option<String> {
        Some(self.current_field()?.sent.clone())
    }

    fn typed(&mut self, input: &Entity<TextareaState>, text: String, cx: &mut Context<Self>) {
        // A text from the clipboard of Windows ends its lines with two characters.
        let text = text.replace("\r\n", "\n");
        if let Some(field) = self
            .editing
            .as_mut()
            .and_then(|edit| edit.canvas.typing.as_mut())
            && &field.input == input
            && field.sent != text
        {
            field.sent.clone_from(&text);
            self.send_event(Event::Typed(text), cx);
        }
    }

    pub(in super::super) fn sync_field(&mut self, cx: &mut Context<Self>) {
        if let Some(field) = self.current_field() {
            let input = field.input.clone();
            let text = input.read(cx).value().to_string();
            self.typed(&input, text, cx);
        }
    }

    pub(in super::super) fn dismiss_field(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editing else {
            return;
        };
        edit.canvas.field = None;
        if let Some(field) = edit.canvas.typing.take() {
            let focus = self.focus_handle.clone();
            let id = cx.entity_id();
            // Never take focus back from a different tab or the palette.
            cx.defer(move |cx| {
                cx.with_window(id, move |window, cx| {
                    if field.input.focus_handle(cx).is_focused(window) {
                        focus.focus(window, cx);
                    }
                });
            });
            cx.notify();
        }
    }
}
