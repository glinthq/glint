//! The demo project the scenes show, and the made-up home around it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_platform::num::saturate;
use glint_platform::process::Spawn as _;
use gpui_kit::Window;

use crate::scene::{StepFn, expand_tree, find_item};

pub(crate) fn write(root: &Path, rel: &str, text: &str) -> std::io::Result<()> {
    let path = root.join(rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

pub(crate) fn git(root: &Path, args: &[&str]) -> std::io::Result<()> {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=Glint",
            "-c",
            "user.email=glint@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status_alone()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("git {args:?} failed")))
    }
}

/// The README of the Markdown preview scenes (the `MarkdownPreview` mockup's).
const PREVIEW_README: &str = "<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"assets/brand/logo-on-dark.svg\">\n  <img src=\"assets/brand/logo-on-light.svg\" alt=\"Glint\" height=\"56\">\n</picture>\n\nA fast, native code editor for macOS, Windows and Linux, written in Rust. It draws every pixel itself on the GPU through [GPUI](https://www.gpui.rs).\n\n## Install\n\n| System | How |\n| --- | --- |\n| macOS 11 or later | the disk image |\n| Windows 10 or later | the installer, no admin rights |\n| Linux, glibc 2.35 | `install.sh` into `~/.local` |\n\n> [!NOTE]\n> To build from source you need Rust 1.100.0, pinned in `rust-toolchain.toml`.\n\n```bash\ncargo run --release -p glint-app -- /path/to/project\n```\n\n## Before a release\n\n- [x] Write the version's section in `CHANGELOG.md`\n- [x] Bump the version in `Cargo.toml`\n- [ ] Run `scripts/check.sh`, then tag the commit\n\nSee [RELEASING.md](docs/RELEASING.md) for the rest.\n\n<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"docs/images/glint-dark.png\">\n  <img src=\"docs/images/glint-light.png\" alt=\"Glint: two editors side by side\">\n</picture>\n";

pub(crate) fn make_demo_project(root: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    write(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[profile.dev]\nopt-level = 1\n",
    )?;
    write(
        root,
        "rust-toolchain.toml",
        "[toolchain]\nchannel = \"1.100.0\"\n",
    )?;
    write(root, ".gitignore", "/target\n")?;
    write(root, "README.md", PREVIEW_README)?;
    // The Markdown preview scenes: the logo and screenshot the README shows, a
    // file whose image is not there, an empty one.
    write(
        root,
        "assets/brand/logo-on-dark.svg",
        include_str!("../../../assets/brand/logo-on-dark.svg"),
    )?;
    write(
        root,
        "assets/brand/logo-on-light.svg",
        include_str!("../../../assets/brand/logo-on-light.svg"),
    )?;
    for (rel, bytes) in [
        (
            "docs/images/glint-dark.png",
            &include_bytes!("../../../docs/images/glint-dark.png")[..],
        ),
        (
            "docs/images/glint-light.png",
            &include_bytes!("../../../docs/images/glint-light.png")[..],
        ),
    ] {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
    }
    write(
        root,
        "docs/RELEASING.md",
        "# Releasing\n\nThe release script signs the archive, then uploads it with the feed:\n\n![Release flow](images/release-flow.png)\n\nSee [the changelog](../CHANGELOG.md) and [the site](https://tryglint.dev).\n",
    )?;
    write(root, "docs/NOTES.md", "")?;
    write(
        root,
        "docs/DESIGN.md",
        "# Design\n\nshadcn visuals, Fleet layout.\n",
    )?;
    write(
        root,
        "crates/glint-editor/Cargo.toml",
        "[package]\nname = \"glint-editor\"\nversion.workspace = true\nedition.workspace = true\n",
    )?;
    write(
        root,
        "crates/glint-editor/src/lib.rs",
        "//! The editor.\n\nmod caret;\nmod editor;\nmod element;\n\npub use editor::Editor;\npub use element::EditorElement;\n",
    )?;
    write(root, "crates/glint-editor/src/editor.rs", EDITOR_RS)?;
    write(root, "crates/glint-editor/src/element.rs", ELEMENT_RS)?;
    write(
        root,
        "crates/glint-editor/src/caret.rs",
        "/// Caret blink and glide.\npub struct Caret {\n    pub visible: bool,\n}\n",
    )?;
    for name in [
        "glint-project",
        "glint-syntax",
        "glint-terminal",
        "glint-text",
        "glint-theme",
    ] {
        write(
            root,
            &format!("crates/{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\n"),
        )?;
        write(
            root,
            &format!("crates/{name}/src/lib.rs"),
            "//! Placeholder.\n",
        )?;
    }
    write(
        root,
        ".glint/settings.json",
        r#"// Project settings (JSON with comments).
{
  "editor.tabSize": 4,
  "editor.rulers": [100],
  "editor.formatOnSave": true,
  "files.exclude": { "target": true },
  "[markdown]": { "editor.wordWrap": "on" },
  "glint.layout.right": ["outline"],
  "terminal.integrated.fontSize": 13
}
"#,
    )?;
    git(root, &["init", "-q"])?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "Initial commit"])?;
    git(root, &["branch", "feature/islands"])?;
    git(root, &["branch", "fix/caret-glide"])?;
    // Long names truncate in the branch picker, the age stays in view.
    git(
        root,
        &[
            "branch",
            "feat/NT-1248/edit-the-columns-and-the-order-of-a-shared-notebook-without-leaving-the-page",
        ],
    )?;
    // Working-tree changes for the decorations and the gutter: an added, a
    // modified and a deleted line in element.rs, a staged Cargo.toml, an
    // untracked file.
    write(
        root,
        "crates/glint-editor/src/element.rs",
        &element_worktree(),
    )?;
    write(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[profile.dev]\nopt-level = 1\ndebug = \"line-tables-only\"\n",
    )?;
    git(root, &["add", "Cargo.toml"])?;
    write(
        root,
        "crates/glint-theme/src/tokens.rs",
        "pub const RADIUS: f32 = 10.0;\n",
    )?;
    Ok(root.to_path_buf())
}

/// element.rs in the working tree: an added, a modified and a deleted line.
pub(crate) fn element_worktree() -> String {
    ELEMENT_RS
        .replace("/// Paints visible lines, the gutter and carets.\n", "")
        .replace(
            "    style: EditorStyle,\n",
            "    style: EditorStyle,\n    glide: Glide,\n",
        )
        .replace("as usize + 1;", "as usize + 2;")
}

pub(crate) fn demo_diagnostics(
    element: &Path,
    editor: &Path,
) -> Vec<glint_tools::problems::Diagnostic> {
    use glint_tools::TextPosition as P;
    use glint_tools::problems::{Diagnostic, Severity};
    let d =
        |path: &Path, line, start, end, severity, message: &str, code: Option<&str>| Diagnostic {
            path: path.to_path_buf(),
            range: P::new(line, start)..P::new(line, end),
            severity,
            message: message.to_string(),
            source: Some("rustc".to_string()),
            code: code.map(str::to_string),
        };
    vec![
        d(
            element,
            13,
            20,
            43,
            Severity::Error,
            "cannot find type `EditorStyle` in this scope",
            Some("E0412"),
        ),
        d(
            element,
            8,
            4,
            9,
            Severity::Warning,
            "unused variable: `glide`",
            Some("unused_variables"),
        ),
        d(
            editor,
            11,
            11,
            14,
            Severity::Info,
            "consider using `Vec::with_capacity`",
            None,
        ),
    ]
}

/// A fake home with VS Code settings and keybindings (onboarding detection).
pub(crate) fn make_fake_home(home: &Path) -> std::io::Result<()> {
    // VS Code's settings where each system keeps them, so the first-run scenes of every system (the
    // website shows the visitor's own) find VS Code as Glint finds it there:
    // `glint_settings::import::EditorRoots::under_home`.
    for (code, modifier) in [
        ("Library/Application Support/Code/User", "cmd"),
        (".config/Code/User", "ctrl"),
        ("AppData/Roaming/Code/User", "ctrl"),
    ] {
        write(
            home,
            &format!("{code}/settings.json"),
            r#"{
    "editor.fontSize": 14,
    "editor.tabSize": 2,
    "editor.fontFamily": "JetBrains Mono",
    "editor.formatOnSave": true,
    "editor.rulers": [100],
    "files.autoSave": "onFocusChange",
    "editor.minimap.enabled": false,
    "[rust]": { "editor.formatOnSave": true },
    "git.autofetch": true
}"#,
        )?;
        // The keys as VS Code writes them on that system.
        write(
            home,
            &format!("{code}/keybindings.json"),
            &format!(
                r#"[
    {{ "key": "{modifier}+d", "command": "editor.action.copyLinesDownAction" }},
    {{ "key": "ctrl+tab", "command": "workbench.action.nextEditor" }},
    {{ "key": "{modifier}+shift+r", "command": "editor.action.rename" }}
]"#
            ),
        )?;
    }
    Ok(())
}

pub(crate) fn write_recent(data: &Path, project: &Path) -> std::io::Result<()> {
    let now = glint_base::persistence::now_secs();
    let entries = serde_json::json!([
        { "path": project, "name": "glint", "branch": "main", "opened_at": now },
        { "path": "/Users/me/Projects/map-viewer", "name": "map-viewer", "branch": "main", "opened_at": now - 86_400 - 3600 },
        { "path": "/Users/me/Projects/photo-studio", "name": "photo-studio", "branch": "dev", "opened_at": now - 2 * 86_400 },
        { "path": "/Users/me/Projects/mail-gateway", "name": "mail-gateway", "branch": "main", "opened_at": now - 3 * 86_400 },
    ]);
    std::fs::write(
        data.join("recent.json"),
        serde_json::to_string_pretty(&entries).unwrap_or_default(),
    )
}

const EDITOR_RS: &str = r#"use std::ops::Range;

/// A text editor over a rope buffer.
pub struct Editor {
    text: String,
    selections: Vec<Range<usize>>,
    scroll_top: f32,
}

impl Editor {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            selections: vec![0..0],
            scroll_top: 0.0,
        }
    }

    pub fn insert(&mut self, at: usize, text: &str) {
        self.text.insert_str(at, text);
        for selection in &mut self.selections {
            if selection.start >= at {
                selection.start += text.len();
                selection.end += text.len();
            }
        }
    }
}
"#;

pub(crate) const ELEMENT_RS: &str = r#"use gpui::{Bounds, Entity, Pixels, Window};
use std::ops::Range;

use crate::editor::Editor;

/// Paints visible lines, the gutter and carets.
pub struct EditorElement {
    editor: Entity<Editor>,
    style: EditorStyle,
}

impl EditorElement {
    pub fn new(editor: &Entity<Editor>, cx: &App) -> Self {
        let style = EditorStyle::from_theme(cx);
        Self { editor: editor.clone(), style }
    }

    fn visible_rows(&self, bounds: Bounds<Pixels>, scroll_y: f32) -> Range<usize> {
        let line_height = self.style.line_height.0;
        let first = (scroll_y / line_height).floor() as usize;
        let count = (bounds.size.height.0 / line_height).ceil() as usize + 1;
        first..first + count
    }

    fn paint_carets(&mut self, layout: &LayoutState, window: &mut Window) {
        for caret in &layout.carets {
            let glide = caret.animation.progress(); // 70ms ease-out
            let origin = caret.from.lerp(caret.to, ease_out_cubic(glide));
            window.paint_quad(fill(Bounds::new(origin, CARET), self.style.caret));
        }
    }

    fn gutter_width(&self, lines: usize) -> f32 {
        let digits = lines.max(1).ilog10() as f32 + 1.0;
        digits * self.style.char_width + 28.0
    }
}

pub struct LayoutState {
    pub carets: Vec<CaretLayout>,
    pub rows: Range<usize>,
}

impl Element for EditorElement {
    fn request_layout(&mut self, window: &mut Window) -> LayoutId {
        window.request_layout(Style::default(), [])
    }

    fn prepaint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> LayoutState {
        let rows = self.visible_rows(bounds, 0.0);
        LayoutState { carets: Vec::new(), rows }
    }

    fn paint(&mut self, layout: &mut LayoutState, window: &mut Window) {
        self.paint_carets(layout, window);
    }
}
"#;

/// 24 seconds of a mono 16-bit WAV with a music-like envelope (beats, swells and a
/// quiet bridge), for the audio player's waveform.
pub(crate) fn demo_track() -> Vec<u8> {
    const RATE: u32 = 8000;
    let frames = RATE * 24;
    let mut data = Vec::with_capacity(frames as usize * 2);
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let beat = (-((t * 2.).fract()) * 6.).exp();
        let swell = 0.55 + 0.45 * (t * 0.42).sin();
        let bridge = if (11.0..15.0).contains(&t) { 0.25 } else { 1.0 };
        let tone = (t * 220. * std::f32::consts::TAU).sin() * 0.6
            + (t * 331. * std::f32::consts::TAU).sin() * 0.3
            + (t * 97. * std::f32::consts::TAU).sin() * 0.4 * beat;
        let fade = (t / 0.8).min(1.).min((24. - t) / 1.5);
        let value = (tone * (0.25 + 0.75 * beat) * swell * bridge * fade).clamp(-1., 1.);
        data.extend(saturate::<i16>(value * 0.8 * 32767.).to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend((36 + saturate::<u32>(data.len())).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(saturate::<u32>(data.len()).to_le_bytes());
    out.extend(data);
    out
}

/// A stand-in `npm` for the worktree setup scenes: `npm ci` installs, waits (`hold`) or fails as
/// `$ROOT_WORKTREE_PATH/.glint/npm-mode` says; `npm run db:drop` fails.
pub(crate) fn make_setup_tools(bin: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(bin)?;
    let npm = bin.join("npm");
    std::fs::write(
        &npm,
        r#"#!/bin/sh
mode=$(cat "$ROOT_WORKTREE_PATH/.glint/npm-mode" 2>/dev/null)
if [ "$1" = "run" ] && [ "$2" = "db:drop" ]; then
  echo "> glint-demo@0.7.4 db:drop"
  echo "> docker compose exec db dropdb glint_demo_fix_the_caret_blink"
  echo "service "db" is not running"
  exit 1
fi
if [ "$1" = "run" ]; then
  echo "> glint-demo@0.7.4 $2"
  echo "> vite build"
  echo "✓ 412 modules transformed."
  echo "dist/index.html   0.46 kB │ gzip: 0.30 kB"
  echo "✓ built in 2.81s"
  exit 0
fi
echo "npm warn deprecated inflight@1.0.6: This module is not supported, and leaks memory."
echo "npm warn deprecated glob@7.2.3: Glob versions prior to v9 are no longer supported"
case "$mode" in
  hold)
    printf '\033[32m⠙\033[0m reify:typescript: http fetch GET 200 https://registry.npmjs.org/typescript 1204ms\n'
    echo "⠹ reify:@types/node: timing reifyNode:node_modules/@types/node Completed in 812ms"
    echo "⠸ reify:esbuild: timing build:link Completed in 43ms"
    exec sleep 30
    ;;
  fail)
    echo "npm error code ERESOLVE"
    echo "npm error ERESOLVE could not resolve"
    echo "npm error"
    echo "npm error While resolving: glint-demo@0.7.4"
    echo "npm error Found: react@19.2.0"
    echo "npm error node_modules/react"
    echo "npm error   react@"^19.2.0" from the root project"
    echo "npm error"
    echo "npm error Could not resolve dependency:"
    echo "npm error peer react@"^18.0.0" from @glint/caret-demo@2.1.0"
    echo "npm error"
    echo "npm error Fix the upstream dependency conflict, or retry"
    echo "npm error this command with --force or --legacy-peer-deps"
    exit 1
    ;;
esac
echo "added 1312 packages, and audited 1313 packages in 41s"
echo "212 packages are looking for funding"
echo "  run \`npm fund\` for details"
echo "found 0 vulnerabilities"
"#,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&npm, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// The demo project the scenes share. A scene that changes it (a branch, a commit, a file an
/// agent writes) must not show in those after it, or a picture would depend on what was drawn
/// before it.
pub(crate) struct Project {
    root: PathBuf,
    /// [`state`] when it was made.
    made: Vec<u8>,
}

impl Project {
    pub(crate) fn make(root: &Path) -> std::io::Result<Self> {
        let root = make_demo_project(root)?;
        let made = state(&root)?;
        Ok(Self { root, made })
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Its folder, made anew if a scene changed anything in it.
    pub(crate) fn as_made(&mut self) -> std::io::Result<&Path> {
        if state(&self.root)? != self.made {
            std::fs::remove_dir_all(&self.root)?;
            *self = Self::make(&self.root)?;
        }
        Ok(&self.root)
    }
}

/// What git says of the project at `root`: the branch, the files that are changed, new or
/// ignored, every ref, the worktrees and the repository's settings.
fn state(root: &Path) -> std::io::Result<Vec<u8>> {
    let mut state = Vec::new();
    for args in [
        &["status", "--porcelain", "--branch", "--ignored"][..],
        &["for-each-ref"],
        &["worktree", "list", "--porcelain"],
        &["config", "--local", "--list"],
    ] {
        let output = Command::new("git")
            .args(args)
            .current_dir(root)
            .output_alone()?;
        // One that fails (a scene took the repository away) is a change too.
        state.extend(output.stdout);
        state.extend(output.stderr);
    }
    Ok(state)
}

/// What the scenes are made against.
pub(crate) struct Demo {
    /// The private folder everything runs in: the project, a made-up home, settings and data.
    pub(crate) sandbox: PathBuf,
    /// Opens the project's files, as [`crate::scene::files`] does in a scene.
    pub(crate) open_files: Arc<StepFn>,
}

/// The step that opens the files of the demo project at `project`.
pub(crate) fn open_files(project: &Path) -> Arc<StepFn> {
    let root = project.to_path_buf();
    Arc::new(
        move |ws: &mut Workspace, window: &mut Window, cx: &mut gpui_kit::Context<Workspace>| {
            let root = root.clone();
            ws.open_path(
                &root.join("crates/glint-editor/src/editor.rs"),
                OpenMode::Permanent,
                None,
                window,
                cx,
            );
            ws.open_path(
                &root.join("Cargo.toml"),
                OpenMode::Permanent,
                None,
                window,
                cx,
            );
            ws.open_path(
                &root.join("crates/glint-editor/src/element.rs"),
                OpenMode::Permanent,
                Some((24, 12)),
                window,
                cx,
            );
            ws.open_path(
                &root.join("crates/glint-editor/src/caret.rs"),
                OpenMode::Preview,
                None,
                window,
                cx,
            );
            // Show element.rs (the preview stays as the last tab).
            if let Some(item) = find_item(ws, "element.rs", cx) {
                ws.focus_item(item.item_id(), window, cx);
            }
            expand_tree(ws, &root, cx);
        },
    )
}
