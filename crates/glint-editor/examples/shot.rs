//! Headless screenshots of the editor (dark + light), 2× scale.
//!
//!   cargo run -p glint-editor --example shot -- <out-dir> [scene-filter]
//!
//! Scenes, each in an editor island like `docs/design/mockups/FleetMain.dc.html`:
//! - `rust`: real code from `glint-text` with a selection, three carets, the find bar with
//!   matches, a folded region, git change bars, an error and a warning squiggle;
//! - `json`: a settings file with comments, a caret and a bracket pair;
//! - `markdown`: `docs/DESIGN.md` with the word under the caret highlighted;
//! - `wrap`: soft wrap at the view width: indented continuation rows, a selection across
//!   a wrap ending at the end of a screen row, find matches, a git bar and a squiggle on
//!   a wrapped line.
//! - `html-tags`: an HTML page with the caret in `<section>`: both `section` names linked, in the
//!   matching bracket's box and filled.
//! - `html-tags-attribute`: the caret on `id` of the same `<section>`: both names in the
//!   box, not filled (in a tag, not in a name: an edit there links nothing).
//!
//! Also prints the steady-state frame time of each scene.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use glint_editor::actions::{SelectDown, SelectLineEnd};
use glint_editor::{
    Diagnostic, Document, Editor, EditorOptions, GutterHunk, HunkKind, RenderWhitespace, Severity,
};
use glint_syntax::LanguageId;
use glint_text::{Selection, SelectionSet};
use glint_theme::Theme;
use glint_ui::{FileIcon, Island, IslandTab};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, HeadlessAppContext, InputEvent as _,
    IntoElement, MouseMoveEvent, ParentElement, Render, SharedString, Styled, Window, div, point,
    px, size,
};

const RUST_SOURCE: &str = include_str!("../../glint-text/src/selection.rs");
const MARKDOWN_SOURCE: &str = include_str!("../../../docs/DESIGN.md");
const JSON_SOURCE: &str = r#"{
  // Glint user settings (JSON with comments)
  "editor.fontFamily": "JetBrains Mono",
  "editor.fontSize": 13,
  "editor.lineHeight": 22,
  "editor.cursorBlinking": "smooth",
  "editor.cursorSmoothCaretAnimation": "on",
  "editor.rulers": [100],
  "editor.renderWhitespace": "selection",
  "editor.guides.indentation": true,
  "files.trimTrailingWhitespace": true,
  "files.insertFinalNewline": true,
  "workbench.colorTheme": "Nova Emerald Dark",
  "glint.layout.left": ["files", "git"],
  "glint.layout.bottom": ["terminal", "problems"],
  "[rust]": {
    "editor.tabSize": 4,
    "editor.formatOnSave": true,
    "editor.defaultFormatter": "rust-analyzer"
  },
  "[markdown]": {
    "editor.wordWrap": "on",
    "editor.quickSuggestions": false
  },
  "terminal.integrated.fontSize": 13,
  "search.exclude": {
    "**/target": true,
    "**/node_modules": true
  }
}
"#;

const HTML_SOURCE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Glint</title>
  <link rel="stylesheet" href="style.css">
</head>
<body>
  <header class="top">
    <a class="logo" href="/">Glint</a>
    <nav>
      <a href="/docs">Docs</a>
      <a href="/download">Download</a>
    </nav>
  </header>
  <section id="features" class="grid">
    <article class="card">
      <h2>Fast</h2>
      <p>Native, on the GPU.</p>
    </article>
    <article class="card">
      <h2>Familiar</h2>
      <p>VS Code's keys and settings.</p>
    </article>
  </section>
  <footer>
    <p>&copy; Glint</p>
  </footer>
</body>
</html>
"#;

/// The editor island with a tab header, on the window canvas.
struct Shell {
    editor: Entity<Editor>,
    title: SharedString,
    dirty: bool,
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let tab = IslandTab::new("tab", self.title.clone())
            .icon(FileIcon::for_path(&self.title))
            .selected(true)
            .focused(true)
            .dirty(self.dirty)
            .closable(true);
        div()
            .size_full()
            .bg(t.surface.canvas)
            .p(t.space.panel_gap)
            .font_family(t.font.ui_family.clone())
            .child(
                Island::new("editor-island")
                    .size_full()
                    .focused(true)
                    .tab(tab)
                    .tab(IslandTab::new("tab2", "lib.rs").icon(FileIcon::for_path("lib.rs")))
                    .tab(
                        IslandTab::new("tab3", "Cargo.toml").icon(FileIcon::for_path("Cargo.toml")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .size_full()
                            .child(self.editor.clone()),
                    ),
            )
    }
}

struct Scene {
    name: &'static str,
    title: &'static str,
    text: &'static str,
    language: LanguageId,
    setup: fn(&Entity<Editor>, AnyWindowHandle, &mut HeadlessAppContext),
}

fn offset_of(text: &str, needle: &str) -> usize {
    text.find(needle).unwrap_or(0)
}

fn nth_offset(text: &str, needle: &str, n: usize) -> usize {
    text.match_indices(needle).nth(n).map_or(0, |(i, _)| i)
}

fn row_of(text: &str, offset: usize) -> usize {
    text[..offset].matches('\n').count()
}

fn line_start(text: &str, row: usize) -> usize {
    if row == 0 {
        return 0;
    }
    text.match_indices('\n')
        .nth(row - 1)
        .map_or(0, |(i, _)| i + 1)
}

fn setup_rust(editor: &Entity<Editor>, window: AnyWindowHandle, cx: &mut HeadlessAppContext) {
    let text = RUST_SOURCE;
    let doc = cx.update(|cx| editor.read(cx).document().clone());
    let impl_row = row_of(text, offset_of(text, "impl SelectionSet {"));
    let single_row = row_of(text, offset_of(text, "    pub fn single("));
    // Git: an added block, a modified line, a deletion.
    let hunks = vec![
        GutterHunk::new(HunkKind::Added, impl_row + 9..impl_row + 12),
        GutterHunk::new(HunkKind::Modified, impl_row + 18..impl_row + 20),
        GutterHunk::new(HunkKind::Deleted, impl_row + 14..impl_row + 14),
    ];
    // Problems: an error, a warning and a hint in view.
    let err = offset_of(text, "primary.min(last)");
    let warn = nth_offset(text, "selections.is_empty()", 0);
    let diagnostics = vec![
        Diagnostic::new(
            err..err + "primary.min(last)".len(),
            Severity::Error,
            "mismatched types",
        ),
        Diagnostic::new(
            warn..warn + "selections".len(),
            Severity::Warning,
            "unused result",
        ),
        Diagnostic::new(warn + 11..warn + 19, Severity::Info, "consider `is_empty`"),
    ];
    let fold = cx.update(|cx| {
        doc.update(cx, |d, cx| {
            d.set_diff_hunks(hunks, cx);
            d.set_diagnostics(diagnostics, cx);
            d.folding_ranges()
                .iter()
                .find(|r| r.start_row == single_row)
                .map(|r| (r.start_row, r.end_row))
        })
    });
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |e, cx| {
            // Find bar first (it moves the selection to the first match), then our state.
            e.set_find_query("selections", window, cx);
            if let Some((start, end)) = fold {
                e.fold_rows(start, end, cx);
            }
            let sel_start = offset_of(text, "let selections: SmallVec") + 4;
            let sel_end = sel_start + "selections: SmallVec<[Selection; 1]>".len();
            let caret_row = row_of(text, err);
            let carets: Vec<Selection> = (0..3)
                .map(|i| Selection::cursor(line_start(text, caret_row + i) + 12))
                .collect();
            let mut all = carets;
            all.push(Selection::new(sel_start, sel_end));
            e.set_selections(SelectionSet::from_selections(all, 0), cx);
            let lh = e.options().line_height_px();
            e.set_scroll_position(0., (impl_row.saturating_sub(1)) as f32 * lh, cx);
            e.focus(window, cx);
        });
        // Hover the gutter so the fold chevrons show.
        window.dispatch_event(
            MouseMoveEvent {
                position: point(px(40.), px(330.)),
                pressed_button: None,
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
    })
    .ok();
}

fn setup_json(editor: &Entity<Editor>, window: AnyWindowHandle, cx: &mut HeadlessAppContext) {
    let text = JSON_SOURCE;
    let doc = cx.update(|cx| editor.read(cx).document().clone());
    let warn = offset_of(text, "\"editor.quickSuggestions\"");
    cx.update(|cx| {
        doc.update(cx, |d, cx| {
            d.set_diagnostics(
                vec![Diagnostic::new(
                    warn..warn + "\"editor.quickSuggestions\"".len(),
                    Severity::Warning,
                    "Unknown setting",
                )],
                cx,
            );
            d.set_diff_hunks(
                vec![
                    GutterHunk::new(HunkKind::Modified, 4..5),
                    GutterHunk::new(HunkKind::Added, 16..20),
                ],
                cx,
            );
        });
    });
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |e, cx| {
            let at = offset_of(text, "\"editor.tabSize\": 4") + "\"editor.tabSize\": 4".len();
            // Caret right after the `[rust]` block's closing brace shows the bracket pair.
            let brace = offset_of(text, "\n  },\n  \"[markdown]\"") + 4;
            let _ = at;
            let mut options = e.options().clone();
            options.rulers = vec![100];
            options.render_whitespace = RenderWhitespace::Selection;
            e.set_options(options, cx);
            e.set_selections(SelectionSet::cursor(brace), cx);
            e.focus(window, cx);
        });
    })
    .ok();
}

fn setup_html(editor: &Entity<Editor>, window: AnyWindowHandle, cx: &mut HeadlessAppContext) {
    let text = HTML_SOURCE;
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |e, cx| {
            // The caret in the opening tag's name: both `section` names get the box and,
            // linked, the fill.
            let caret = offset_of(text, "<section") + "<sec".len();
            e.set_selections(SelectionSet::cursor(caret), cx);
            e.focus(window, cx);
        });
    })
    .ok();
}

fn setup_html_attribute(
    editor: &Entity<Editor>,
    window: AnyWindowHandle,
    cx: &mut HeadlessAppContext,
) {
    let text = HTML_SOURCE;
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |e, cx| {
            // The caret on `id`: the box, no fill.
            let caret = offset_of(text, "<section id") + "<section i".len();
            e.set_selections(SelectionSet::cursor(caret), cx);
            e.focus(window, cx);
        });
    })
    .ok();
}

fn setup_markdown(editor: &Entity<Editor>, window: AnyWindowHandle, cx: &mut HeadlessAppContext) {
    let text = MARKDOWN_SOURCE;
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |e, cx| {
            let mut options: EditorOptions = e.options().clone();
            options.render_whitespace = RenderWhitespace::Selection;
            e.set_options(options, cx);
            let at = nth_offset(text, "shadcn", 2) + 2;
            let sel = offset_of(text, "**Visual style = shadcn/ui preset");
            e.set_selections(
                SelectionSet::from_selections(
                    [
                        Selection::cursor(at),
                        Selection::new(sel + 2, sel + 2 + "Visual style".len()),
                    ],
                    0,
                ),
                cx,
            );
            e.set_scroll_position(0., 0., cx);
            e.focus(window, cx);
        });
    })
    .ok();
}

const WRAP_SOURCE: &str = r#"//! Soft wrap keeps long lines on screen: each line continues on the next screen row, broken after whitespace and punctuation, and continuation rows keep the indentation of the line they belong to.

/// Opens `path` in an editor island, shows the welcome page when nothing is open, and remembers the island so that the next file opened from the tree, the finder or the command popup goes to the same place. A preview tab (single click in the tree) is replaced by the next preview instead of piling up, and becomes a normal tab as soon as it is edited, double-clicked or pinned; `focus` moves keyboard focus into the island, which is what ⌘P and the tree's Enter do, while a middle click opens in the background.
pub fn open_in_island(workspace: &mut Workspace, path: &Path, island: IslandId, focus: bool, preview: bool, cx: &mut Context<Workspace>) -> Option<Entity<Editor>> {
    let message = "Soft wrap never changes the text itself: copying, searching and saving see the original lines; only the screen rows differ.";
    if let Some(editor) = workspace.editor_for(path) {
        return Some(editor);
    }
    workspace.items.insert(island, Item::editor(path.to_path_buf(), preview, focus, cx).with_title(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    None
}
"#;

fn setup_wrap(editor: &Entity<Editor>, window: AnyWindowHandle, cx: &mut HeadlessAppContext) {
    let text = WRAP_SOURCE;
    let doc = cx.update(|cx| editor.read(cx).document().clone());
    let insert_row = row_of(text, offset_of(text, "    workspace.items.insert"));
    let bad = offset_of(text, "path.to_path_buf()");
    cx.update(|cx| {
        doc.update(cx, |d, cx| {
            // The bar and the squiggle follow the wrapped line onto its continuation rows.
            d.set_diff_hunks(
                vec![GutterHunk::new(
                    HunkKind::Modified,
                    insert_row..insert_row + 1,
                )],
                cx,
            );
            d.set_diagnostics(
                vec![Diagnostic::new(
                    bad..bad + "path.to_path_buf(), preview, focus, cx".len(),
                    Severity::Error,
                    "expected 3 arguments",
                )],
                cx,
            );
        })
    });
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |e, cx| {
            let mut options = e.options().clone();
            options.soft_wrap = glint_editor::SoftWrap::Viewport;
            e.set_options(options, cx);
            e.set_find_query("island", window, cx);
            // A caret in the middle of the doc comment's first screen row.
            let at = offset_of(text, "editor island,") + 3;
            e.set_selections(SelectionSet::cursor(at), cx);
            e.focus(window, cx);
        });
        // One frame so the view wraps at its width before the caret moves.
        window.render_frame(cx);
        // Shift+↓ crosses a wrap boundary, Shift+End stops at the end of that (middle)
        // screen row: the caret stays there instead of jumping to the next row.
        window.dispatch_action(Box::new(SelectDown), cx);
        window.dispatch_action(Box::new(SelectLineEnd), cx);
    })
    .ok();
}

fn render(scene: &Scene, theme: Theme, out: &Path) -> Result<(), Box<dyn Error>> {
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(glint_ui::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        glint_theme::init(cx);
        let mut theme = theme;
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
        glint_ui::init(cx);
        glint_editor::init(cx);
    });
    let text = scene.text;
    let language = scene.language;
    let title: SharedString = scene.title.into();
    let slot: std::rc::Rc<std::cell::RefCell<Option<Entity<Editor>>>> = Default::default();
    let slot_in = slot.clone();
    let (handle, _) = glint_ui::testing::open_headless_window(
        &mut cx,
        size(px(1120.), px(720.)),
        move |window, cx| {
            window.activate_window();
            let doc = cx.new(|cx| Document::new(text, Some(language), cx));
            let editor = cx.new(|cx| Editor::new(doc, window, cx));
            *slot_in.borrow_mut() = Some(editor.clone());
            cx.new(|_| Shell {
                editor,
                title,
                dirty: false,
            })
        },
    )?;
    let editor = slot.borrow_mut().take().ok_or("editor was not created")?;
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    (scene.setup)(&editor, handle, &mut cx);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;

    // Steady-state frame time (row cache hits).
    let frames = 30;
    let started = Instant::now();
    for _ in 0..frames {
        cx.update(|cx| editor.update(cx, |_, cx| cx.notify()));
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    }
    let whole = started.elapsed() / frames;
    let (element, stats) = cx.update(|cx| {
        let e = editor.read(cx);
        (e.last_frame_time(), e.last_frame_cache_stats())
    });
    println!(
        "{}: window frame {whole:?}, editor prepaint+paint {element:?}, cache {stats:?}",
        scene.name
    );

    let image = cx.capture_screenshot(handle)?;
    image.save(out)?;
    println!(
        "saved {} ({}x{})",
        out.display(),
        image.width(),
        image.height()
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let out_dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/glint-editor-shots".into()),
    );
    let filter = std::env::args().nth(2);
    std::fs::create_dir_all(&out_dir)?;
    let scenes = [
        Scene {
            name: "rust",
            title: "selection.rs",
            text: RUST_SOURCE,
            language: LanguageId::Rust,
            setup: setup_rust,
        },
        Scene {
            name: "json",
            title: "settings.json",
            text: JSON_SOURCE,
            language: LanguageId::Jsonc,
            setup: setup_json,
        },
        Scene {
            name: "markdown",
            title: "DESIGN.md",
            text: MARKDOWN_SOURCE,
            language: LanguageId::Markdown,
            setup: setup_markdown,
        },
        Scene {
            name: "html-tags",
            title: "index.html",
            text: HTML_SOURCE,
            language: LanguageId::Html,
            setup: setup_html,
        },
        Scene {
            name: "html-tags-attribute",
            title: "index.html",
            text: HTML_SOURCE,
            language: LanguageId::Html,
            setup: setup_html_attribute,
        },
        Scene {
            name: "wrap",
            title: "island.rs",
            text: WRAP_SOURCE,
            language: LanguageId::Rust,
            setup: setup_wrap,
        },
    ];
    for scene in &scenes {
        if filter.as_deref().is_some_and(|f| !scene.name.contains(f)) {
            continue;
        }
        for (suffix, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
            let out = out_dir.join(format!("{}-{suffix}.png", scene.name));
            render(scene, theme, &out)?;
        }
    }
    Ok(())
}
