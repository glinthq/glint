//! A real window editing one file with the VS Code default keybindings.
//!
//!   cargo run -p glint-editor --example editor -- <file>
//!
//! Keys come from `glint_settings::commands::DEFAULT_KEYBINDINGS` (VS Code's defaults on this platform)
//! mapped through `glint_editor::command_actions()`; ⌘S saves, ⌘Q quits, ⌘\ toggles
//! the light theme (with Ctrl on Windows and Linux). The window title shows the file
//! name, `●` when dirty, the caret position, and the language / encoding / line ending.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use glint_editor::{Document, Editor, EditorEvent, EditorOptions, KEY_CONTEXT};
use glint_settings::commands::DEFAULT_KEYBINDINGS;
use glint_ui::{FileIcon, Island, IslandTab};
use gpui_kit::{
    Action, App, AppContext as _, Bounds, Context, Entity, InteractiveElement, IntoElement,
    KeyBinding, KeyBindingContextPredicate, ParentElement, Render, SharedString, Styled,
    Subscription, Window, WindowBounds, WindowOptions, div, px, size,
};

gpui_kit::actions!(editor_example, [Save, Quit, ToggleTheme]);

struct Workspace {
    editor: Entity<Editor>,
    status: SharedString,
    _subscription: Subscription,
}

impl Workspace {
    fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let document = cx.new(|cx| Document::open(path, cx));
        let editor = cx.new(|cx| Editor::new(document, window, cx));
        editor.update(cx, |e, cx| {
            e.set_options(
                EditorOptions {
                    trim_trailing_whitespace: true,
                    insert_final_newline: true,
                    ..Default::default()
                },
                cx,
            );
            e.focus(window, cx);
        });
        let subscription =
            cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                EditorEvent::SelectionsChanged
                | EditorEvent::Edited
                | EditorEvent::DirtyChanged(_)
                | EditorEvent::Saved => this.update_status(window, cx),
                EditorEvent::CmdClick { offset } => log::info!("cmd-click at {offset}"),
                _ => {}
            });
        Self {
            editor,
            status: SharedString::default(),
            _subscription: subscription,
        }
    }

    fn update_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let e = self.editor.read(cx);
        let (line, column) = e.cursor_position(cx);
        let selected = e.selection_length(cx);
        let mut status = format!("{line}:{column}");
        if selected > 0 {
            status.push_str(&format!(" ({selected} selected)"));
        }
        status.push_str(&format!(
            "   {}   {}   {}   {}",
            e.indentation_label(cx),
            e.encoding_label(cx),
            e.line_ending_label(cx),
            e.language_name(cx)
        ));
        let dirty = if e.is_dirty(cx) { "● " } else { "" };
        window.set_window_title(&format!("{dirty}{} — Glint editor", e.title(cx)));
        self.status = status.into();
        cx.notify();
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        let task = self.editor.update(cx, |e, cx| e.save(cx));
        cx.spawn(async move |_, _| {
            if let Err(e) = task.await {
                log::error!("save failed: {e}");
            }
        })
        .detach();
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let editor = self.editor.read(cx);
        let title = editor.title(cx);
        let dirty = editor.is_dirty(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.surface.canvas)
            .font_family(t.font.ui_family.clone())
            .on_action(cx.listener(Self::save))
            .on_action(|_: &Quit, _, cx| cx.quit())
            .on_action(|_: &ToggleTheme, _, cx| {
                glint_theme::toggle_appearance(cx);
            })
            .child(div().h(px(30.)).flex_none())
            .child(
                div().flex_1().min_h_0().px(t.space.panel_gap).child(
                    Island::new("editor")
                        .size_full()
                        .focused(true)
                        .tab(
                            IslandTab::new("tab", title.clone())
                                .icon(FileIcon::for_path(&title))
                                .selected(true)
                                .focused(true)
                                .dirty(dirty),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .size_full()
                                .child(self.editor.clone()),
                        ),
                ),
            )
            .child(
                div()
                    .h(t.metrics.statusbar_height)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(px(14.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(self.status.clone()),
            )
    }
}

/// Binds VS Code's default keys for every command the editor implements.
fn bind_vscode_keys(cx: &mut App) {
    let actions: HashMap<&'static str, Box<dyn Action>> =
        glint_editor::command_actions().into_iter().collect();
    let predicate: Rc<KeyBindingContextPredicate> =
        match KeyBindingContextPredicate::parse(KEY_CONTEXT) {
            Ok(p) => p.into(),
            Err(e) => {
                log::error!("bad context: {e}");
                return;
            }
        };
    let mut bindings = Vec::new();
    for binding in DEFAULT_KEYBINDINGS {
        let Some(action) = actions.get(binding.command) else {
            continue;
        };
        let Some(keys) = binding.keys_on(glint_theme::platform(cx)) else {
            continue;
        };
        match KeyBinding::load(
            &keys.to_gpui(),
            action.boxed_clone(),
            Some(predicate.clone()),
            false,
            None,
            cx,
        ) {
            Ok(b) => bindings.push(b),
            Err(e) => log::warn!("{keys}: {e}"),
        }
    }
    cx.bind_keys(bindings);
    glint_editor::init(cx);
    let platform = glint_theme::platform(cx);
    cx.bind_keys([
        KeyBinding::new(platform.pick("cmd-s", "ctrl-s"), Save, None),
        KeyBinding::new(platform.pick("cmd-q", "ctrl-q"), Quit, None),
        KeyBinding::new(platform.pick("cmd-\\", "ctrl-\\"), ToggleTheme, None),
    ]);
}

fn main() {
    env_logger::init();
    let Some(path) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: cargo run -p glint-editor --example editor -- <file>");
        std::process::exit(2);
    };
    gpui_kit::application()
        .with_assets(glint_ui::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            glint_theme::init(cx);
            glint_ui::init(cx);
            bind_vscode_keys(cx);
            let bounds = Bounds::centered(None, size(px(1200.), px(820.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            let opening = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Workspace::new(path, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(e) = opening.await {
                    eprintln!("cannot open a window: {e}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}
