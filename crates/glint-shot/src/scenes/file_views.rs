//! A file as an extension shows it: the drawing, what the tab says without one, and the text of
//! the same file. The extension is the one of glint-extension-host's tests, under another name:
//! what it draws is written in the file.

use std::path::Path;
use std::time::Duration;

use glint_base::item::OpenMode;
use glint_l10n::Locale;
use glint_platform::process::Spawn as _;
use glint_tabs::items::extension_view::ExtensionView;
use glint_theme::Platform;

use crate::demo::Demo;
use crate::scene::{Scene, Step, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "file-view",
    "file-view-stale",
    "file-view-error",
    "file-view-stopped",
    "file-view-preparing",
    "file-view-text",
];

const FILE: &str = "docs/release-flow.excalidraw";

const MANIFEST: &str = r#"{
    "id": "excalidraw", "name": "Excalidraw", "version": "0.1.0", "publisher": "glint",
    "description": "Shows Excalidraw files as drawings.", "license": "MIT",
    "repository": "https://example.com/excalidraw", "glint": ">=0.5.0",
    "code": { "wasm": "extension.wasm", "api": "0.2" },
    "contributes": { "views": [{
        "id": "excalidraw.drawing", "title": "Drawing", "files": ["*.excalidraw"],
        "l10n": { "ru": { "title": "рисунок" } }
    }] }
}"#;

/// "raw" has the extension give the rest as its picture.
const DRAWING: &str = concat!(
    r##"raw <svg xmlns="http://www.w3.org/2000/svg" width="720" height="300">"##,
    r##"<g fill="none" stroke="#6b7fd7" stroke-width="3">"##,
    r##"<rect x="20" y="100" width="170" height="90" rx="14"/>"##,
    r##"<rect x="275" y="100" width="170" height="90" rx="14"/>"##,
    r##"<rect x="530" y="100" width="170" height="90" rx="14"/>"##,
    r##"<path d="M192 145 H268 M256 136 L270 145 L256 154"/>"##,
    r##"<path d="M447 145 H523 M511 136 L525 145 L511 154"/></g>"##,
    r##"<g fill="#3f9d7b" font-family="sans-serif" font-size="26" text-anchor="middle">"##,
    r##"<text x="105" y="154">Build</text><text x="360" y="154">Sign</text>"##,
    r##"<text x="615" y="154">Publish</text></g></svg>"##,
);

/// How Excalidraw's own files begin.
const TEXT: &str = r##"{
  "type": "excalidraw",
  "version": 2,
  "source": "https://excalidraw.com",
  "elements": [
    {
      "id": "build",
      "type": "rectangle",
      "x": 20,
      "y": 100,
      "width": 170,
      "height": 90,
      "strokeColor": "#1e1e1e",
      "roughness": 1
    }
  ],
  "appState": { "viewBackgroundColor": "#ffffff" },
  "files": {}
}
"##;

/// Links the extension in a folder of this scene's own. Its code cannot be read when `held`: it
/// stays at being prepared.
fn link(held: bool) -> std::io::Result<std::path::PathBuf> {
    // A folder of each run's own: the one before may be held still.
    static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = glint_platform::temp::run_dir(&format!("glint-shot-139-{run}"));
    let folder = dir.join("excalidraw");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("glint-extension.json"), MANIFEST)?;
    let code = folder.join("extension.wasm");
    std::fs::write(
        &code,
        include_bytes!("../../../glint-extension-host/tests/fixtures/views.wasm"),
    )?;
    let root = dir.join("extensions");
    glint_extensions::glint::link_folder(&folder, &root, &glint_base::extensions::host())
        .map_err(std::io::Error::other)?;
    if held {
        // A pipe nobody writes into: whoever reads it waits.
        std::fs::remove_file(&code)?;
        std::process::Command::new("mkfifo")
            .arg(&code)
            .status_alone()?;
    }
    Ok(root)
}

/// Installs the extension and opens the file with `text`.
fn open(text: &'static str, held: bool) -> Step {
    step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let path = root.join(FILE);
        let folder = path.parent().unwrap_or(Path::new("."));
        let made = std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(&path, text))
            .and_then(|()| link(held));
        match made {
            Ok(extensions) => glint_base::extensions::set_glint_extensions_dir(extensions, cx),
            Err(error) => println!("file-view: {error}"),
        }
        ws.open_path(&path, OpenMode::Permanent, None, window, cx);
    })
}

/// Its code runs on a thread of its own: the app hears it between these steps.
fn wait() -> Vec<Step> {
    (0..30)
        .map(|_| step(|_, _, _| std::thread::sleep(Duration::from_millis(20))))
        .collect()
}

/// Types `text` in place of the file's.
fn change(text: &'static str) -> Step {
    step(move |ws, _, cx| {
        for view in ws.items_of::<ExtensionView>(cx) {
            let document = view.read(cx).document().clone();
            document.update(cx, |document, cx| {
                let all = 0..document.text().len();
                document.edit(glint_text::ChangeSet::replace(all, text), cx);
            });
        }
    })
}

fn run(command: &'static str) -> Step {
    step(move |ws, window, cx| ws.run_command(command, window, cx))
}

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let files = {
        let open_files = demo.open_files.clone();
        step(move |ws, window, cx| open_files(ws, window, cx))
    };
    let shot = |name: &'static str, steps: Vec<Vec<Step>>| Scene {
        fresh: true,
        ..scene(name, [vec![files.clone()], steps.concat()].concat())
    };
    let drawing = || vec![vec![open(DRAWING, false)], wait()];
    let error = || vec![vec![open("{ \"type\": \"excalid", false)], wait()];
    // Few steps: only the spinner's time passes.
    let preparing = || vec![vec![open(DRAWING, true)], wait()[..3].to_vec()];
    let text = || {
        let mut steps = vec![vec![open(TEXT, false)], wait()];
        steps.push(vec![run("workbench.action.reopenTextEditor")]);
        steps
    };
    let stale = || {
        let mut steps = drawing();
        steps.push(vec![change("{ \"type\": \"excalid")]);
        steps.push(wait());
        steps
    };
    let stopped = || vec![vec![open("trap", false)], wait()];
    let on = |platform: Platform, scene: Scene| Scene { platform, ..scene };
    let ru = |scene: Scene| Scene {
        locale: Locale::Ru,
        ..scene
    };
    vec![
        shot("file-view", drawing()),
        shot("file-view-stale", stale()),
        shot("file-view-error", error()),
        shot("file-view-stopped", stopped()),
        shot("file-view-preparing", preparing()),
        shot("file-view-text", text()),
        on(Platform::Windows, shot("win-file-view", drawing())),
        on(Platform::Linux, shot("linux-file-view", drawing())),
        ru(shot("ru-file-view", drawing())),
        ru(shot("ru-file-view-error", error())),
        ru(shot("ru-file-view-preparing", preparing())),
        ru(shot("ru-file-view-text", text())),
    ]
}
