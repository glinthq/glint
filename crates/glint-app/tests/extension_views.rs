//! A file as an extension shows it (`contributes.views`): which tab it opens in, what its picture
//! follows, what the tab says when there is none, the way to the text and back, and the offer of
//! the extension. The component is the one glint-extension-host draws with in its tests: the first
//! word of a file's text says what it does.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_app::workspace::split::Direction;
use glint_base::extensions;
use glint_base::item::OpenMode;
use glint_base::tools::ToolId;
use glint_editor::Document;
use glint_extension_host::{HostOptions, Limits};
use glint_extensions::store::stand_in::StoreStandIn;
use glint_extensions_ui::extensions_store;
use glint_project_host::extension_host;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::extension_view::ExtensionView;
use glint_tabs::items::media::{MediaItem, Zoom};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    ClipboardEntry, ClipboardItem, Entity, ImageFormat, Modifiers, RenderImage, Rgba,
    TestAppContext, VisualTestContext, px,
};

use crate::common::{self, Project, click, open, run, said, settings, until};

const OPEN_AS_TEXT: &str = "workbench.action.reopenTextEditor";
const OTHER_VIEW: &str = "workbench.action.toggleEditorType";
const OFFER: &str = "The Excalidraw extension shows this file as a drawing.";
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// What was logged in this process.
static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        LOGGED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(record.args().to_string());
    }
    fn flush(&self) {}
}

/// The texts that were given to the extension to draw, the oldest first.
fn drawings() -> Vec<String> {
    let logged = LOGGED.lock().unwrap_or_else(PoisonError::into_inner);
    let drawn = logged
        .iter()
        .filter(|line| line.contains(": draw "))
        .filter_map(|line| line.rsplit_once(": "));
    drawn.map(|(_, text)| text.to_string()).collect()
}

/// The manifest of the extension `id` that shows `files`, with the fonts `fonts`.
fn manifest(id: &str, name: &str, files: &str, fonts: &[&str]) -> String {
    serde_json::json!({
        "id": id, "name": name, "version": "0.1.0", "publisher": "me",
        "description": "Draws what the tests ask.", "license": "MIT",
        "repository": "https://example.com/drawings", "glint": ">=0.5.0",
        "code": { "wasm": "extension.wasm", "api": "0.2" },
        "contributes": { "views": [{
            "id": format!("{id}.drawing"), "title": "Drawing", "files": [files], "fonts": fonts,
            "l10n": { "ru": { "title": "рисунок" } }
        }] }
    })
    .to_string()
}

fn component() -> Vec<u8> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../glint-extension-host/tests");
    std::fs::read(fixtures.join("fixtures/views.wasm")).expect("the component")
}

/// A folder of extensions, beside the folders of those linked in it.
struct Extensions(PathBuf);

impl Extensions {
    fn none(name: &str) -> Self {
        let dir = glint_platform::temp::run_dir(&format!("glint-app-views-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("a folder");
        Self(std::fs::canonicalize(&dir).expect("its path"))
    }

    /// With the one that shows `.excalidraw` files.
    fn drawing(name: &str) -> Self {
        let extensions = Self::none(name);
        extensions.link("excalidraw", "Excalidraw", "*.excalidraw", &[]);
        extensions
    }

    fn root(&self) -> PathBuf {
        self.0.join("extensions")
    }

    /// Links the extension `id`, which shows `files` and brings `fonts` (a name, the bytes).
    fn link(&self, id: &str, name: &str, files: &str, fonts: &[(&str, &[u8])]) {
        let folder = self.0.join(id);
        std::fs::create_dir_all(&folder).expect("its folder");
        for (font, bytes) in fonts {
            std::fs::write(folder.join(font), bytes).expect("its font");
        }
        let fonts: Vec<_> = fonts.iter().map(|(font, _)| *font).collect();
        std::fs::write(
            folder.join("glint-extension.json"),
            manifest(id, name, files, &fonts),
        )
        .expect("its manifest");
        std::fs::write(folder.join("extension.wasm"), component()).expect("its code");
        glint_extensions::glint::link_folder(&folder, &self.root(), &extensions::host())
            .expect("linked");
    }

    /// Glint reads them, as at start.
    fn read(&self, cx: &mut VisualTestContext) {
        let root = self.root();
        cx.update(|_, cx| extensions::set_glint_extensions_dir(root, cx));
        common::settle(cx);
    }
}

impl Drop for Extensions {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A window on `project` with `extensions` read, whose code runs within `limits`.
fn window_with<'a>(
    project: &Project,
    extensions: &Extensions,
    limits: Limits,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    log::set_logger(&Capture).ok();
    log::set_max_level(log::LevelFilter::Info);
    cx.executor().allow_parking();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let options = HostOptions {
        limits,
        ..HostOptions::default()
    };
    cx.update(|_, cx| extension_host::set_options(options, cx));
    extensions.read(cx);
    (workspace, cx)
}

fn window<'a>(
    project: &Project,
    extensions: &Extensions,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    window_with(project, extensions, Limits::default(), cx)
}

/// Opens a file, which is then in front, and waits for nothing.
fn show(path: &Path, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_path(path, OpenMode::Permanent, None, window, cx)
        })
    });
    common::settle(cx);
}

fn in_front(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<ExtensionView>> {
    cx.update(|_, cx| workspace.read(cx).active_file_view(cx))
}

/// The view in front, once it has drawn the text as it is.
fn drawn(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ExtensionView> {
    let view = in_front(workspace, cx).expect("a view in front");
    settled(&view, cx);
    view
}

fn settled(view: &Entity<ExtensionView>, cx: &mut VisualTestContext) {
    until(cx, "the text is drawn", |cx| {
        view.read_with(cx, |view, _| view.is_settled())
    });
}

fn image(view: &Entity<ExtensionView>, cx: &mut VisualTestContext) -> Arc<RenderImage> {
    view.read_with(cx, |view, _| view.image().expect("a picture").clone())
}

/// The color in the middle of the picture: red, green, blue, alpha.
fn color(view: &Entity<ExtensionView>, cx: &mut VisualTestContext) -> [u8; 4] {
    let image = image(view, cx);
    let size = image.size(0);
    let (width, height) = (size.width.0, size.height.0);
    let at = usize::try_from((height / 2 * width + width / 2) * 4).expect("in the picture");
    let bytes = image.as_bytes(0).expect("its pixels");
    [bytes[at + 2], bytes[at + 1], bytes[at], bytes[at + 3]]
}

fn trouble(view: &Entity<ExtensionView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| view.trouble().map(str::to_string))
}

fn document_of(view: &Entity<ExtensionView>, cx: &mut VisualTestContext) -> Entity<Document> {
    view.read_with(cx, |view, _| view.document().clone())
}

/// Replaces the whole text of `document`, as typing does: it is not saved.
fn write(document: &Entity<Document>, text: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        document.update(cx, |document, cx| {
            let all = 0..document.text().len();
            document.edit(glint_text::ChangeSet::replace(all, text), cx);
        })
    });
    cx.run_until_parked();
}

fn draws(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    common::frame(cx);
    cx.debug_bounds(selector).is_some()
}

/// Whether the window draws the button `id`.
fn has_button(id: &'static str, cx: &mut VisualTestContext) -> bool {
    common::frame(cx);
    cx.update(|window, _| window.try_find(id).is_some())
}

/// The file in front, when it is its text.
fn text_in_front(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| {
        let editor = workspace.read(cx).active_editor(cx)?;
        let document = editor.read(cx).document(cx);
        Some(document.read(cx).text().to_string())
    })
}

// ----- criterion 6 -----

/// Files, ⌘P, a link and a restored session open the drawing, in one tab. A picture's capitals do
/// not matter, and another file is text.
#[gpui_kit::test]
fn opens_everywhere(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("board.excalidraw", "fill red"),
        ("Loud.EXCALIDRAW", "fill green"),
        ("notes.md", "See [the board](board.excalidraw).\n"),
    ]);
    let extensions = Extensions::drawing("everywhere");
    let (workspace, cx) = window(&project, &extensions, cx);
    let board = project.path("board.excalidraw");
    let shows_board = |cx: &mut VisualTestContext| {
        let view = drawn(&workspace, cx);
        assert_eq!(color(&view, cx), RED);
        assert!(draws("media-image", cx));
        let path = document_of(&view, cx)
            .read_with(cx, |document, _| document.path().map(Path::to_path_buf));
        assert_eq!(path.as_deref(), Some(board.as_path()));
    };
    let close_all = |cx: &mut VisualTestContext| {
        run("workbench.action.closeAllEditors", &workspace, cx);
        assert!(in_front(&workspace, cx).is_none());
    };

    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.focus_tool(ToolId::Files, window, cx)));
    common::settle(cx);
    let row = cx
        .debug_bounds("files-row-board.excalidraw")
        .expect("its row in Files");
    cx.simulate_click(row.center(), Modifiers::default());
    common::settle(cx);
    shows_board(cx);
    close_all(cx);

    common::keys("cmd-p", cx);
    common::typed("board", cx);
    common::settle(cx);
    common::keys("enter", cx);
    common::settle(cx);
    shows_board(cx);
    close_all(cx);

    let notes = open(
        &project.path("notes.md"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    let editor = cx.update(|_, cx| notes.read(cx).editor().clone());
    common::caret_in("board.excalidraw", &editor, cx);
    run("editor.action.openLink", &workspace, cx);
    shows_board(cx);

    // Asked for again, it is the same tab.
    show(&board, &workspace, cx);
    assert_eq!(
        common::tabs(&workspace, cx),
        ["notes.md", "board.excalidraw"]
    );
    show(&project.path("Loud.EXCALIDRAW"), &workspace, cx);
    let loud = drawn(&workspace, cx);
    assert_eq!(color(&loud, cx), GREEN);
    show(&board, &workspace, cx);

    let layout = workspace.read_with(cx, |ws, cx| ws.serialize_layout(cx));
    close_all(cx);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.apply_layout(&layout, project.root(), window, cx)
        })
    });
    common::settle(cx);
    shows_board(cx);
    assert_eq!(common::tabs(&workspace, cx).len(), 3);
}

/// At start the window may be there before the extensions are read: a restored tab becomes the
/// drawing when they are, behind the tab in front too, and nothing else moves.
#[gpui_kit::test]
fn a_tab_restored_before_the_extensions_are_read_becomes_the_drawing(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("board.excalidraw", "fill red"),
        ("logo.svg", "fill green"),
        ("notes.txt", "hello\n"),
    ]);
    let extensions = Extensions::none("restored");
    let (workspace, cx) = window(&project, &extensions, cx);
    extensions.link("excalidraw", "Excalidraw", "*.excalidraw", &[]);
    extensions.link("logos", "Logos", "*.svg", &[]);
    let board = project.path("board.excalidraw");
    // The reading runs in the background, after the files are open.
    cx.update(|window, cx| {
        extensions::load_glint_extensions(cx);
        workspace.update(cx, |ws, cx| {
            for path in ["board.excalidraw", "logo.svg", "notes.txt"].map(|it| project.path(it)) {
                ws.open_path(&path, OpenMode::Permanent, None, window, cx);
            }
            assert!(ws.items_of::<ExtensionView>(cx).is_empty());
        });
    });
    common::settle(cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("hello\n"));
    assert_eq!(
        common::tabs(&workspace, cx),
        ["board.excalidraw", "logo.svg", "notes.txt"]
    );
    for (path, drawn_in) in [(&project.path("logo.svg"), GREEN), (&board, RED)] {
        show(path, &workspace, cx);
        let view = drawn(&workspace, cx);
        assert_eq!(color(&view, cx), drawn_in);
    }
    assert_eq!(common::tabs(&workspace, cx).len(), 3);
}

/// `workbench.editorAssociations`: the text for a pattern, or another extension's view by its id.
/// Without it the extension installed first shows the file. It decides for pictures too.
#[gpui_kit::test]
fn the_setting_wins(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("board.excalidraw", "fill red"),
        ("board.txt", "fill green"),
    ]);
    project.write("mark.svg", r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#);
    let extensions = Extensions::drawing("setting");
    extensions.link("other", "Other", "*.excalidraw", &[]);
    let (workspace, cx) = window(&project, &extensions, cx);
    let shown_by = |file: &str, cx: &mut VisualTestContext| {
        run("workbench.action.closeAllEditors", &workspace, cx);
        show(&project.path(file), &workspace, cx);
        let view = in_front(&workspace, cx)?;
        settled(&view, cx);
        Some(view.read_with(cx, |view, _| view.view().id.clone()))
    };
    let board = "board.excalidraw";
    assert_eq!(shown_by(board, cx).as_deref(), Some("excalidraw.drawing"));
    let associations = |text: &str| format!(r#"{{ "workbench.editorAssociations": {text} }}"#);
    settings(&associations(r#"{ "*.excalidraw": "default" }"#), cx);
    assert_eq!(shown_by(board, cx), None);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("fill red"));
    let named = r#"{ "*.excalidraw": "other.drawing", "*.txt": "excalidraw.drawing" }"#;
    settings(&associations(named), cx);
    assert_eq!(shown_by(board, cx).as_deref(), Some("other.drawing"));
    assert_eq!(
        shown_by("board.txt", cx).as_deref(),
        Some("excalidraw.drawing")
    );
    let pictures = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |ws, cx| ws.items_of::<MediaItem>(cx).len())
    };
    assert_eq!(shown_by("mark.svg", cx), None);
    assert_eq!(pictures(cx), 1);
    settings(&associations(r#"{ "*.svg": "default" }"#), cx);
    assert_eq!(shown_by("mark.svg", cx), None);
    assert_eq!(pictures(cx), 0);
    assert!(text_in_front(&workspace, cx).is_some_and(|text| text.contains("<svg")));
}

// ----- criteria 7 and 8 -----

/// A font of Glint's under a family name no system has.
fn renamed_font(family: &str) -> Vec<u8> {
    let name = "JetBrains Mono";
    assert_eq!(family.len(), name.len());
    let wide = |text: &str| text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let mut bytes = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/JetBrainsMono-Bold.ttf"),
    )
    .expect("the font");
    let pairs: [(Vec<u8>, Vec<u8>); 2] = [(wide(name), wide(family)), (name.into(), family.into())];
    for (from, to) in pairs {
        let mut at = 0;
        while let Some(found) = bytes[at..].windows(from.len()).position(|w| w == from) {
            at += found;
            bytes[at..at + to.len()].copy_from_slice(&to);
        }
    }
    bytes
}

/// Text is drawn with the font the extension brings, and a letter that font lacks with one of the
/// system's: it is not the box that stands for a letter nobody has.
#[gpui_kit::test]
fn fonts_of_the_extension(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.with", "text Glinted Pencil: gamma"),
        ("a.without", "text Glinted Pencil: gamma"),
        ("letter.with", "text Glinted Pencil: \u{5d0}"),
        ("nobodys.with", "text Glinted Pencil: \u{e9f7}"),
    ]);
    let extensions = Extensions::none("fonts");
    let font = renamed_font("Glinted Pencil");
    extensions.link("with", "With", "*.with", &[("Pencil.ttf", &font)]);
    extensions.link("without", "Without", "*.without", &[]);
    let (workspace, cx) = window(&project, &extensions, cx);
    let raster = |file: &str, cx: &mut VisualTestContext| {
        show(&project.path(file), &workspace, cx);
        let view = drawn(&workspace, cx);
        view.update(cx, |view, cx| view.zoom_to(1., cx));
        settled(&view, cx);
        assert_eq!(trouble(&view, cx), None);
        let image = image(&view, cx);
        image.as_bytes(0).expect("its pixels").to_vec()
    };
    let ink = |raster: &[u8]| raster.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0);
    let with = raster("a.with", cx);
    assert!(ink(&with), "the word is drawn");
    assert_ne!(with, raster("a.without", cx));
    let letter = raster("letter.with", cx);
    assert!(ink(&letter), "a letter of the system's");
    assert_ne!(letter, raster("nobodys.with", cx));
}

/// A picture written into the SVG is drawn; a file and an address the SVG names are not opened.
#[gpui_kit::test]
fn opens_nothing_outside(cx: &mut TestAppContext) {
    const DATA: &str = "data:image/svg+xml;utf8,\
        <svg xmlns='http://www.w3.org/2000/svg' width='200' height='100'>\
        <rect width='200' height='100' fill='red'/></svg>";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("asked, not waited");
    let address = listener.local_addr().expect("its address");
    let project = Project::new(&[]);
    project.write("secret.svg", DATA.split_once(',').expect("a picture").1);
    let secret = project.path("secret.svg");
    // Escaped, for it is an attribute's value.
    let data = DATA.replace('<', "&lt;");
    project.write("inside.excalidraw", format!("image {data}"));
    project.write("path.excalidraw", format!("image {}", secret.display()));
    let url = format!("image file://{}", secret.display());
    project.write("url.excalidraw", url);
    let web = format!("image http://{address}/a.png");
    project.write("web.excalidraw", web);
    let extensions = Extensions::drawing("outside");
    let (workspace, cx) = window(&project, &extensions, cx);
    let middle = |file: &str, cx: &mut VisualTestContext| {
        show(&project.path(file), &workspace, cx);
        let view = drawn(&workspace, cx);
        assert_eq!(trouble(&view, cx), None);
        color(&view, cx)
    };
    assert_eq!(middle("inside.excalidraw", cx), RED);
    for file in ["path.excalidraw", "url.excalidraw", "web.excalidraw"] {
        assert_eq!(middle(file, cx), [0; 4], "{file}");
    }
    let asked = listener.accept().expect_err("nobody asked");
    assert_eq!(asked.kind(), std::io::ErrorKind::WouldBlock);
}

// ----- criteria 9 and 10 -----

/// Typing in the text beside it, not saved, and a change on disk both reach the picture. The zoom
/// and the place stay, and the old picture stays until the new one is there.
#[gpui_kit::test]
fn follows_the_document(cx: &mut TestAppContext) {
    let project = Project::new(&[("board.excalidraw", "fill red")]);
    let extensions = Extensions::drawing("follows");
    let (workspace, cx) = window(&project, &extensions, cx);
    let board = project.path("board.excalidraw");
    show(&board, &workspace, cx);
    // The text on the left, the drawing on the right.
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.split(Direction::Right, window, cx));
    });
    common::settle(cx);
    let views = workspace.read_with(cx, |ws, cx| ws.items_of::<ExtensionView>(cx));
    assert_eq!(views.len(), 2, "a split shows the drawing again");
    let view = drawn(&workspace, cx);
    let left = views
        .iter()
        .find(|other| **other != view)
        .expect("the left one");
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.focus_item(left.entity_id(), window, cx))
    });
    run(OPEN_AS_TEXT, &workspace, cx);
    let editor = common::active_editor(&workspace, cx);
    assert_eq!(common::document(&editor, cx), document_of(&view, cx));

    let picture = cx
        .debug_bounds("media-image")
        .expect("the picture")
        .center();
    view.update(cx, |view, cx| view.zoom_to(8., cx));
    settled(&view, cx);
    common::frame(cx);
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: picture,
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-60.), px(-40.))),
        ..Default::default()
    });
    common::frame(cx);
    let place = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| (view.zoom(), view.scroll_offset()))
    };
    let before = place(cx);
    assert_eq!(before.0, Zoom::Scale(8.));
    assert_ne!(before.1, gpui_kit::Point::default(), "it is scrolled");

    common::focus(&editor, cx);
    common::keys("cmd-a", cx);
    common::typed("fill green", cx);
    settled(&view, cx);
    assert_eq!(color(&view, cx), GREEN);
    assert_eq!(place(cx), before);
    assert_eq!(project.read("board.excalidraw"), "fill red", "not saved");

    run("workbench.action.files.save", &workspace, cx);
    assert_eq!(project.read("board.excalidraw"), "fill green");
    project.write("board.excalidraw", "fill blue");
    let document = document_of(&view, cx);
    document.update(cx, |document, cx| document.check_disk(cx));
    until(cx, "the change on disk is drawn", |cx| {
        view.read_with(cx, |view, _| view.is_settled()) && color(&view, cx) == BLUE
    });
    assert_eq!(place(cx), before);
}

/// Twenty changes while a drawing runs are at most two drawings more, and the last text is the one
/// shown.
#[gpui_kit::test]
fn draws_only_the_last(cx: &mut TestAppContext) {
    let project = Project::new(&[("board.excalidraw", "sleep 300")]);
    let extensions = Extensions::drawing("last");
    let (workspace, cx) = window(&project, &extensions, cx);
    show(&project.path("board.excalidraw"), &workspace, cx);
    until(cx, "the first drawing runs", |_| !drawings().is_empty());
    let view = in_front(&workspace, cx).expect("the view");
    let document = document_of(&view, cx);
    for change in 1..20 {
        write(&document, &format!("fill #0000{change:02}"), cx);
        common::frame(cx);
    }
    write(&document, "fill green", cx);
    settled(&view, cx);
    assert_eq!(color(&view, cx), GREEN);
    let drawings = drawings();
    assert!(drawings.len() <= 3, "{drawings:?}");
    assert_eq!(drawings.last().map(String::as_str), Some("fill green"));
}

// ----- criterion 11 -----

/// What the tab says when there is no picture, and when a later text has none.
#[gpui_kit::test]
fn says_what_went_wrong(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("board.excalidraw", "half a drawing"),
        ("notes.txt", "hello\n"),
    ]);
    let extensions = Extensions::drawing("wrong");
    let limits = Limits {
        draw: Duration::from_millis(400),
        ..Limits::default()
    };
    let (workspace, cx) = window_with(&project, &extensions, limits, cx);
    let board = project.path("board.excalidraw");
    show(&board, &workspace, cx);
    let view = drawn(&workspace, cx);
    let not_a_drawing = "This is not a drawing: half a drawing";
    assert_eq!(trouble(&view, cx).as_deref(), Some(not_a_drawing));
    assert!(draws("view-trouble", cx) && has_button("view-open-text", cx));
    assert!(!draws("media-image", cx) && !has_button("view-try-again", cx));

    // Mended, it is drawn. Half typed again, the picture stays with the reason above it.
    let document = document_of(&view, cx);
    write(&document, "fill red", cx);
    settled(&view, cx);
    assert_eq!((color(&view, cx), trouble(&view, cx)), (RED, None));
    assert!(draws("media-image", cx) && !draws("view-trouble", cx));
    write(&document, "half a drawing", cx);
    settled(&view, cx);
    assert_eq!(trouble(&view, cx).as_deref(), Some(not_a_drawing));
    assert_eq!(color(&view, cx), RED);
    assert!(draws("media-image", cx) && !draws("view-trouble", cx));

    // An SVG that is none.
    write(&document, "raw <svg", cx);
    settled(&view, cx);
    let unread = trouble(&view, cx).expect("a reason");
    assert!(
        unread.starts_with("The Excalidraw extension gave a picture Glint cannot read"),
        "{unread}"
    );

    // Stopped, it draws again only when asked: three stops would turn it off.
    write(&document, "loop", cx);
    let stopped = "The Excalidraw extension stopped: it ran past its time.";
    until(cx, "it is stopped", |cx| {
        trouble(&view, cx).as_deref() == Some(stopped)
    });
    assert!(has_button("view-try-again", cx) && draws("media-image", cx));
    let before = drawings().len();
    write(&document, "fill green", cx);
    common::settle(cx);
    assert_eq!(drawings().len(), before);
    click("view-try-again", cx);
    settled(&view, cx);
    assert_eq!((color(&view, cx), trouble(&view, cx)), (GREEN, None));

    // The same by its command.
    write(&document, "loop", cx);
    until(cx, "it is stopped again", |cx| {
        trouble(&view, cx).as_deref() == Some(stopped)
    });
    write(&document, "fill green", cx);
    run("glint.extensions.retryView", &workspace, cx);
    settled(&view, cx);
    assert_eq!((color(&view, cx), trouble(&view, cx)), (GREEN, None));

    // Turned off, uninstalled: the text takes its place, and what was not saved stays.
    show(&project.path("notes.txt"), &workspace, cx);
    let off = r#"{ "glint.extensions.disabled": ["excalidraw"] }"#;
    settings(off, cx);
    cx.update(|_, cx| extensions::disabled_changed(cx));
    common::settle(cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("hello\n"));
    assert_eq!(
        common::tabs(&workspace, cx),
        ["board.excalidraw", "notes.txt"]
    );
    show(&board, &workspace, cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("fill green"));
}

/// Three stops turn the extension off until Glint restarts: the tab becomes the text editor and
/// says why, and the next file opens as text.
#[gpui_kit::test]
fn three_stops_leave_the_text(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("board.excalidraw", "loop"),
        ("next.excalidraw", "fill red"),
    ]);
    let extensions = Extensions::drawing("stops");
    let limits = Limits {
        draw: Duration::from_millis(100),
        ..Limits::default()
    };
    let (workspace, cx) = window_with(&project, &extensions, limits, cx);
    show(&project.path("board.excalidraw"), &workspace, cx);
    for _ in 0..2 {
        let view = drawn(&workspace, cx);
        assert!(trouble(&view, cx).is_some_and(|said| said.contains("stopped")));
        assert!(draws("view-trouble", cx));
        click("view-try-again", cx);
    }
    until(cx, "the text", |cx| in_front(&workspace, cx).is_none());
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("loop"));
    let said = said(&workspace, cx);
    assert!(
        said.iter().any(|title| title.contains("Excalidraw")),
        "{said:?}"
    );
    show(&project.path("next.excalidraw"), &workspace, cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("fill red"));
}

/// The first picture that takes a while shows that it is being made.
#[gpui_kit::test]
fn a_slow_first_picture_says_so(cx: &mut TestAppContext) {
    let project = Project::new(&[("board.excalidraw", "loop")]);
    let extensions = Extensions::drawing("waiting");
    let (workspace, cx) = window(&project, &extensions, cx);
    let path = project.path("board.excalidraw");
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_path(&path, OpenMode::Permanent, None, window, cx)
        })
    });
    until(cx, "it draws", |_| !drawings().is_empty());
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(!draws("view-waiting", cx));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(draws("view-waiting", cx));
    // Its code is ready: it draws.
    assert!(!draws("view-preparing", cx));
}

// ----- criterion 12 -----

/// Open as Text and Open as Drawing put one in the place of the other, by their buttons and their
/// commands. What is not saved survives both ways, and saves from both.
#[gpui_kit::test]
fn text_and_back(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("a.txt", "a\n"),
        ("board.excalidraw", "fill red"),
        ("logo.png", "no picture"),
        ("logo.svg", "<svg xmlns='http://www.w3.org/2000/svg'/>"),
        ("z.txt", "z\n"),
    ]);
    let extensions = Extensions::drawing("text-and-back");
    let (workspace, cx) = window(&project, &extensions, cx);
    let offered = |cx: &mut VisualTestContext| {
        let labels = cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.palette_labels(cx)));
        let ours = labels
            .into_iter()
            .filter(|(id, ..)| [OPEN_AS_TEXT, OTHER_VIEW].contains(&id.as_str()));
        ours.map(|(_, label, _)| label).collect::<Vec<_>>()
    };
    for file in ["a.txt", "board.excalidraw", "z.txt"] {
        show(&project.path(file), &workspace, cx);
    }
    assert_eq!(offered(cx), [""; 0]);
    // A picture's command says what its button does: only an SVG is text.
    for (file, says) in [("logo.png", "Binary"), ("logo.svg", "Text")] {
        show(&project.path(file), &workspace, cx);
        assert_eq!(offered(cx), [format!("View: Open as {says}")]);
        run("workbench.action.closeActiveEditor", &workspace, cx);
    }
    show(&project.path("board.excalidraw"), &workspace, cx);
    let tabs = ["a.txt", "board.excalidraw", "z.txt"];
    assert_eq!(common::tabs(&workspace, cx), tabs);
    let view = drawn(&workspace, cx);
    assert_eq!(offered(cx), ["View: Open as Text"]);
    write(&document_of(&view, cx), "fill green", cx);
    settled(&view, cx);

    click("view-open-text", cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("fill green"));
    assert_eq!(common::tabs(&workspace, cx), tabs);
    assert_eq!(offered(cx), ["View: Open as Drawing"]);
    // The keyboard is in the text.
    common::keys("cmd-a", cx);
    common::typed("fill blue", cx);
    click(
        gpui_kit::SharedString::from(format!("pane-action-{OTHER_VIEW}")),
        cx,
    );
    let view = drawn(&workspace, cx);
    assert_eq!(color(&view, cx), BLUE);
    assert_eq!(common::tabs(&workspace, cx), tabs);

    // ⌘C copies the picture, and ⌘S saves the text, both of the drawing in front.
    common::keys("cmd-c", cx);
    common::settle(cx);
    until(cx, "the picture is copied", |cx| {
        let item = cx.read_from_clipboard();
        item.is_some_and(|item| {
            matches!(item.entries(), [ClipboardEntry::Image(image)] if image.format == ImageFormat::Png)
        })
    });
    assert_eq!(project.read("board.excalidraw"), "fill red");
    common::keys("cmd-s", cx);
    common::settle(cx);
    assert_eq!(project.read("board.excalidraw"), "fill blue");

    run(OPEN_AS_TEXT, &workspace, cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("fill blue"));
    run(OTHER_VIEW, &workspace, cx);
    drawn(&workspace, cx);
    run(OTHER_VIEW, &workspace, cx);
    assert!(text_in_front(&workspace, cx).is_some());
    assert_eq!(common::tabs(&workspace, cx), tabs);

    settings(r#"{ "locale": "ru" }"#, cx);
    assert_eq!(offered(cx), ["Вид: Открыть как рисунок"]);
}

/// A drawing lies on the window, so what it leaves free has the window's color in a copy too: the light
/// lines of a dark window would be lost on a white page. What is drawn looks as on the screen, also when
/// it blends with what is under it in the drawing.
#[gpui_kit::test]
fn a_copy_has_the_windows_color(cx: &mut TestAppContext) {
    let half = concat!(
        "raw <svg xmlns='http://www.w3.org/2000/svg' width='200' height='100'>",
        "<rect x='100' width='100' height='100' fill='red' style='mix-blend-mode:multiply'/></svg>"
    );
    let project = Project::new(&[("board.excalidraw", half)]);
    let extensions = Extensions::drawing("copy");
    let (workspace, cx) = window(&project, &extensions, cx);
    let mut free = Vec::new();
    for theme in ["Nova Emerald Dark", "Nova Emerald Light"] {
        settings(&format!(r#"{{ "workbench.colorTheme": "{theme}" }}"#), cx);
        show(&project.path("board.excalidraw"), &workspace, cx);
        settled(&drawn(&workspace, cx), cx);
        cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(String::new())));
        common::keys("cmd-c", cx);
        common::settle(cx);
        let mut copied = None;
        until(cx, "the picture is copied", |cx| {
            let item = cx.read_from_clipboard();
            copied = item.and_then(|item| match item.entries() {
                [ClipboardEntry::Image(image)] => Some(image.bytes.clone()),
                _ => None,
            });
            copied.is_some()
        });
        let copied = copied.expect("a picture");
        let copied = image::load_from_memory(&copied).expect("a PNG").to_rgba8();
        let (width, height) = copied.dimensions();
        assert_eq!(copied.get_pixel(width * 3 / 4, height / 2).0, RED);
        let surface = cx.update(|_, cx| Rgba::from(glint_theme::theme(cx).surface.editor));
        let window = [surface.r, surface.g, surface.b, 1.].map(|part| f64::from(part) * 255.);
        let color = copied.get_pixel(width / 4, height / 2).0;
        for (part, window) in color.into_iter().zip(window) {
            assert!((f64::from(part) - window).abs() <= 1., "{theme}: {color:?}");
        }
        free.push(color);
    }
    assert_ne!(free[0], free[1]);
}

/// An offer counts once: when its extension is on, with no tab of its files open then. A text the
/// person asked for later stays when any extension changes.
#[gpui_kit::test]
fn a_chosen_text_stays_when_the_extensions_change(cx: &mut TestAppContext) {
    let project = Project::new(&[("board.excalidraw", "fill red")]);
    let extensions = Extensions::none("chosen");
    let (workspace, cx) = window(&project, &extensions, cx);
    common::trust(&workspace, cx);
    let board = project.path("board.excalidraw");
    show(&board, &workspace, cx);
    assert_eq!(offers(&workspace, cx), 1);
    run("workbench.action.closeAllEditors", &workspace, cx);

    extensions.link("excalidraw", "Excalidraw", "*.excalidraw", &[]);
    cx.update(|_, cx| extensions::load_glint_extensions(cx));
    common::settle(cx);
    show(&board, &workspace, cx);
    drawn(&workspace, cx);
    run(OPEN_AS_TEXT, &workspace, cx);
    extensions.link("other", "Other", "*.other", &[]);
    cx.update(|_, cx| extensions::load_glint_extensions(cx));
    common::settle(cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("fill red"));
}

/// Save As of a drawing (⇧⌘S) writes a copy as the text editor would: what is not saved, with the
/// file's own line ends.
#[gpui_kit::test]
fn save_as_keeps_the_line_ends(cx: &mut TestAppContext) {
    let project = Project::new(&[("board.excalidraw", "fill red\r\n")]);
    let extensions = Extensions::drawing("save-as");
    let (workspace, cx) = window(&project, &extensions, cx);
    show(&project.path("board.excalidraw"), &workspace, cx);
    let view = drawn(&workspace, cx);
    write(&document_of(&view, cx), "fill green\n", cx);
    run("workbench.action.files.saveAs", &workspace, cx);
    let copy = project.path("copy.excalidraw");
    let chosen = copy.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    until(cx, "the copy is written", |_| copy.exists());
    assert_eq!(project.read("copy.excalidraw"), "fill green\r\n");
    assert_eq!(project.read("board.excalidraw"), "fill red\r\n");
}

/// A place in a file goes to its text when that is open, also with the drawing in an island before.
#[gpui_kit::test]
fn a_place_goes_to_the_open_text(cx: &mut TestAppContext) {
    let project = Project::new(&[("board.excalidraw", "fill red\n\nlast\n")]);
    let extensions = Extensions::drawing("place");
    let (workspace, cx) = window(&project, &extensions, cx);
    let board = project.path("board.excalidraw");
    show(&board, &workspace, cx);
    let view = drawn(&workspace, cx);
    run("workbench.action.splitEditor", &workspace, cx);
    run(OPEN_AS_TEXT, &workspace, cx);
    let editor = common::active_editor(&workspace, cx);
    settled(&view, cx);
    common::frame(cx);
    let picture = cx.debug_bounds("media-image").expect("the drawing");
    cx.simulate_click(picture.center(), Modifiers::default());
    common::settle(cx);
    drawn(&workspace, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_path(&board, OpenMode::Permanent, Some((2, 1)), window, cx);
        });
    });
    common::settle(cx);
    assert_eq!(common::active_editor(&workspace, cx), editor);
    let row = editor.read_with(cx, |item, cx| item.editor().read(cx).cursor_position(cx).0);
    assert_eq!(row, 3);
}

/// Closing the only tab of a changed file asks, also when it is the drawing; with its text open
/// beside it nothing is lost and nothing is asked.
#[gpui_kit::test]
fn closing_a_changed_drawing_asks(cx: &mut TestAppContext) {
    let project = Project::new(&[("board.excalidraw", "fill red")]);
    let extensions = Extensions::drawing("closing");
    let (workspace, cx) = window(&project, &extensions, cx);
    show(&project.path("board.excalidraw"), &workspace, cx);
    let view = drawn(&workspace, cx);
    write(&document_of(&view, cx), "fill green", cx);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.split(Direction::Right, window, cx));
    });
    common::settle(cx);
    run("workbench.action.closeActiveEditor", &workspace, cx);
    assert!(!cx.has_pending_prompt());
    let left = workspace.read_with(cx, |ws, cx| ws.items_of::<ExtensionView>(cx).len());
    assert_eq!(left, 1);
    run("workbench.action.closeActiveEditor", &workspace, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save");
    common::settle(cx);
    assert_eq!(project.read("board.excalidraw"), "fill green");
    assert!(in_front(&workspace, cx).is_none());
}

// ----- criteria 13 and 14 -----

/// How many offers of the extension are open.
fn offers(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    let said = said(workspace, cx);
    said.iter().filter(|title| *title == OFFER).count()
}

/// A drawing that opens as text in a trusted folder is offered its extension, once. Install turns
/// its open tab into the drawing.
#[gpui_kit::test]
fn offers_the_extension(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("board.excalidraw", "fill red"),
        ("Second.excalidraw.json", "fill green"),
        ("notes.txt", "hello\n"),
    ]);
    let store = StoreStandIn::start().expect("a store");
    let own = manifest("excalidraw", "Excalidraw", "*.excalidraw", &[]);
    store
        .publish(&[
            ("glint-extension.json", own.as_bytes()),
            ("extension.wasm", &component()),
        ])
        .expect("published");
    let none = Extensions::none("offer");
    let (workspace, cx) = window(&project, &none, cx);
    let source = store.store();
    cx.update(|_, cx| extensions_store::use_store(source, cx));
    let board = project.path("board.excalidraw");

    // Not in a folder that is not trusted; when it is, for the file that is open.
    show(&board, &workspace, cx);
    assert_eq!(offers(&workspace, cx), 0);
    cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.trust_workspace(cx)));
    common::settle(cx);
    assert_eq!(offers(&workspace, cx), 1);
    assert!(store.requests().is_empty(), "the offer needs no network");
    show(&project.path("Second.excalidraw.json"), &workspace, cx);
    assert_eq!(offers(&workspace, cx), 1, "once");
    show(&project.path("notes.txt"), &workspace, cx);

    common::press(OFFER, &workspace, cx);
    until(cx, "the tab becomes the drawing", |cx| {
        workspace.read_with(cx, |ws, cx| ws.items_of::<ExtensionView>(cx).len()) == 1
    });
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("hello\n"));
    show(&board, &workspace, cx);
    let view = drawn(&workspace, cx);
    assert_eq!(color(&view, cx), RED);
}

/// Don't Show Again is kept, and nothing is offered for files that the setting opens as text, with
/// `glint.smartMode` off, or for others.
#[gpui_kit::test]
fn an_answered_offer_stays_away(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("board.excalidraw", "fill red"),
        ("board.json", "{}"),
        ("notes.txt", "hello\n"),
    ]);
    let store = StoreStandIn::start().expect("a store");
    let none = Extensions::none("answered");
    let (workspace, cx) = window(&project, &none, cx);
    let source = store.store();
    cx.update(|_, cx| extensions_store::use_store(source, cx));
    common::trust(&workspace, cx);
    let again = |cx: &mut VisualTestContext| {
        run("workbench.action.closeAllEditors", &workspace, cx);
        show(&project.path("board.excalidraw"), &workspace, cx);
        offers(&workspace, cx)
    };
    show(&project.path("board.json"), &workspace, cx);
    assert_eq!(offers(&workspace, cx), 0);
    settings(r#"{ "glint.smartMode": false }"#, cx);
    assert_eq!(again(cx), 0);
    settings(
        r#"{ "workbench.editorAssociations": { "*.excalidraw": "default" } }"#,
        cx,
    );
    assert_eq!(again(cx), 0);
    settings("{}", cx);
    assert_eq!(again(cx), 1);
    let offer = common::notification(OFFER, &workspace, cx);
    let button = offer.secondary.expect("Don't Show Again");
    assert_eq!(button.label, "Don't Show Again");
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.run_notification_action(&button.command, button.argument.as_deref(), window, cx)
        })
    });
    common::settle(cx);
    assert_eq!(offers(&workspace, cx), 0);
    let ignored = cx.update(|_, cx| {
        let settings = glint_base::config::settings(cx);
        settings.glint.extensions_ignored_recommendations.clone()
    });
    assert_eq!(ignored, ["excalidraw"]);
    // Another window on the folder would offer it, if the answer were not kept.
    assert_eq!(again(cx), 0);
}

/// A folder that is not trusted shows the drawing. With `glint.smartMode` off no code of
/// extensions runs, so it is text, and an open drawing becomes text.
#[gpui_kit::test]
fn trust_and_smart_mode(cx: &mut TestAppContext) {
    let project = Project::new(&[("board.excalidraw", "fill red")]);
    let extensions = Extensions::drawing("trust");
    let (workspace, cx) = window(&project, &extensions, cx);
    assert!(!glint_base::persistence::is_trusted(project.root()));
    let board = project.path("board.excalidraw");
    show(&board, &workspace, cx);
    let view = drawn(&workspace, cx);
    assert_eq!(color(&view, cx), RED);

    settings(r#"{ "glint.smartMode": false }"#, cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("fill red"));
    run("workbench.action.closeAllEditors", &workspace, cx);
    let before = drawings().len();
    show(&board, &workspace, cx);
    assert_eq!(text_in_front(&workspace, cx).as_deref(), Some("fill red"));
    assert_eq!(drawings().len(), before);
}

// ----- criterion 15 -----

/// While the extension draws, and does not end, the window works: it types, opens a file and
/// closes the drawing.
#[gpui_kit::test]
fn a_slow_view_blocks_nothing(cx: &mut TestAppContext) {
    let project = Project::new(&[
        ("board.excalidraw", "sleep 4000"),
        ("second.excalidraw", "fill red"),
        ("notes.txt", "hello\n"),
    ]);
    let extensions = Extensions::drawing("slow");
    let (workspace, cx) = window(&project, &extensions, cx);
    show(&project.path("board.excalidraw"), &workspace, cx);
    until(cx, "it draws", |_| !drawings().is_empty());
    let slept = || {
        let logged = LOGGED.lock().unwrap_or_else(PoisonError::into_inner);
        logged.iter().any(|line| line.ends_with(": slept"))
    };
    let notes: Entity<EditorItem> = open(
        &project.path("notes.txt"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    common::keys("cmd-a", cx);
    common::typed("typed meanwhile", cx);
    let text = common::document(&notes, cx).read_with(cx, |d, _| d.text().to_string());
    assert_eq!(text, "typed meanwhile");
    // Another file of the same extension opens, and waits its turn.
    show(&project.path("second.excalidraw"), &workspace, cx);
    show(&project.path("board.excalidraw"), &workspace, cx);
    run("workbench.action.closeActiveEditor", &workspace, cx);
    assert!(!slept(), "the window waited for the extension");
    show(&project.path("second.excalidraw"), &workspace, cx);
    let view = drawn(&workspace, cx);
    assert_eq!(color(&view, cx), RED);
}
