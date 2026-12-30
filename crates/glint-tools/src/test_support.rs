//! Fixtures for tests and the gallery: self-deleting temp directories and a
//! small git repository with history, staged and unstaged changes and a stash.
//!
//! Git runs isolated from the user's configuration (`GIT_CONFIG_GLOBAL` is the null
//! device, `GIT_CONFIG_NOSYSTEM=1`, no hooks, no signing), so fixtures never read or
//! touch the user's real git setup.

pub mod views;

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_platform::process::Spawn as _;
use glint_project::git::GitOptions;
use glint_theme::Platform;

/// A directory under the system temp dir, removed on drop.
#[derive(Debug)]
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Creates `<tmp>/glint-tools-<prefix>-<n>-<nanos>-<run>`, a folder of this
    /// run alone (`glint_platform::temp::run_dir`).
    pub fn new(prefix: &str) -> io::Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or_default();
        let path = glint_platform::temp::run_dir(&format!("glint-tools-{prefix}-{n}-{nanos}"));
        std::fs::create_dir_all(&path)?;
        // Canonical form (`/private/var/...` on macOS) so paths compare equal to git's.
        let path = canonical(&path)?;
        Ok(Self { path })
    }

    /// The directory.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", self.path);
        }
    }
}

/// Names the row of a table a test is at: see [`at_row`].
#[must_use = "the row is named while this lives"]
pub struct Row(String);

/// Names the row of a table a test goes through, while the answer lives: a check that fails
/// meanwhile, in the test or in a helper it calls, has the name printed under its message.
pub fn at_row(name: impl std::fmt::Display) -> Row {
    Row(name.to_string())
}

impl Drop for Row {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("in the row: {}", self.0);
        }
    }
}

/// `path` with its links and short names resolved. On Windows without the `\\?\`
/// that `canonicalize` puts before a path: the paths git reports have none, and a
/// folder a person opens has none either.
fn canonical(path: &Path) -> io::Result<PathBuf> {
    let path = std::fs::canonicalize(path)?;
    if cfg!(windows)
        && let Some(plain) = path.to_str().and_then(|text| text.strip_prefix(r"\\?\"))
        && !plain.starts_with(r"UNC\")
    {
        return Ok(PathBuf::from(plain));
    }
    Ok(path)
}

/// The file that is always empty, as `platform` names it. Windows' is `NUL`, written
/// `nul` here: Git for Windows looks for that spelling.
fn null_device(platform: Platform) -> &'static str {
    platform.pick3("/dev/null", "nul", "/dev/null")
}

/// A `core.hooksPath` no hook can be under: the null device, or on Windows (where
/// `/dev/null` is a folder that may exist) the repository's own `HEAD`, a file.
fn no_hooks_path(platform: Platform) -> &'static str {
    platform.pick3("/dev/null", ".git/HEAD", "/dev/null")
}

/// Environment that isolates git from the user's global and system configuration.
pub fn isolated_git_env() -> Vec<(OsString, OsString)> {
    [
        ("GIT_CONFIG_GLOBAL", null_device(Platform::native())),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        // Settings a machine gives git in the environment.
        ("GIT_CONFIG_COUNT", "0"),
        ("GIT_AUTHOR_NAME", "Glint Tests"),
        ("GIT_AUTHOR_EMAIL", "tests@glint.invalid"),
        ("GIT_COMMITTER_NAME", "Glint Tests"),
        ("GIT_COMMITTER_EMAIL", "tests@glint.invalid"),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into()))
    .collect()
}

/// [`GitOptions`] with [`isolated_git_env`].
pub fn git_options() -> GitOptions {
    GitOptions {
        env: isolated_git_env(),
        ..GitOptions::default()
    }
}

/// Runs `git <args>` in `dir` with the isolated environment; returns stdout.
pub fn git(dir: &Path, args: &[&str]) -> io::Result<String> {
    git_at(dir, args, None)
}

/// Like [`git`], with author/committer dates `age` in the past.
pub fn git_at(dir: &Path, args: &[&str], age: Option<Duration>) -> io::Result<String> {
    let mut command = Command::new("git");
    command.current_dir(dir).args(args);
    for (k, v) in isolated_git_env() {
        command.env(k, v);
    }
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        command.env_remove(var);
    }
    if let Some(age) = age {
        let when = SystemTime::now()
            .checked_sub(age)
            .unwrap_or(UNIX_EPOCH)
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        let date = format!("@{when} +0000");
        command.env("GIT_AUTHOR_DATE", &date);
        command.env("GIT_COMMITTER_DATE", &date);
    }
    let output = command.output_alone()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Writes `contents` to `dir/rel`, creating parent directories.
pub fn write(dir: &Path, rel: &str, contents: &str) -> io::Result<()> {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, contents)
}

/// `git init` with a local identity, no signing and no hooks.
pub fn init_repo(dir: &Path) -> io::Result<()> {
    git(dir, &["init", "-q", "-b", "main"])?;
    for (key, value) in [
        ("user.name", "Glint Tests"),
        ("user.email", "tests@glint.invalid"),
        ("commit.gpgsign", "false"),
        ("tag.gpgsign", "false"),
        ("core.hooksPath", no_hooks_path(Platform::native())),
    ] {
        git(dir, &["config", key, value])?;
    }
    Ok(())
}

/// The demo element.rs before the change (HEAD).
pub const ELEMENT_RS_OLD: &str = r#"use gpui::{Bounds, Pixels, Window};

use crate::caret::CaretAnimation;
use crate::layout::LayoutState;

/// Paints the editor: gutter, text and carets.
pub struct EditorElement {
    style: EditorStyle,
}

impl EditorElement {
    pub fn new(editor: &Entity<Editor>, cx: &App) -> Self {
        let style = EditorStyle::from_theme(cx);
        Self { style }
    }

    fn visible_rows(&self, bounds: Bounds<Pixels>, scroll_y: f32) -> Range<usize> {
        let line_height = self.style.line_height.0;
        let first = (scroll_y / line_height).floor() as usize;
        let count = (bounds.size.height.0 / line_height).ceil() as usize + 1;
        first..first + count
    }

    fn paint_carets(&mut self, layout: &LayoutState, window: &mut Window) {
        for caret in &layout.carets {
            let origin = caret.to;
            window.paint_quad(fill(Bounds::new(origin, CARET), self.style.caret));
        }
    }

    fn gutter_width(&self) -> Pixels {
        self.style.gutter_width
    }
}
"#;

/// The demo element.rs in the work tree.
pub const ELEMENT_RS_NEW: &str = r#"use gpui::{Bounds, Pixels, Window};

use crate::caret::CaretAnimation;
use crate::layout::LayoutState;

/// Paints the editor: gutter, text and carets.
pub struct EditorElement {
    style: EditorStyle,
    animation: CaretAnimation,
}

impl EditorElement {
    pub fn new(editor: &Entity<Editor>, cx: &App) -> Self {
        let style = EditorStyle::from_theme(cx);
        Self { style, animation: CaretAnimation::default() }
    }

    fn visible_rows(&self, bounds: Bounds<Pixels>, scroll_y: f32) -> Range<usize> {
        let line_height = self.style.line_height.0;
        let first = (scroll_y / line_height).floor() as usize;
        let count = (bounds.size.height.0 / line_height).ceil() as usize + 1;
        first..first + count
    }

    fn paint_carets(&mut self, layout: &LayoutState, window: &mut Window) {
        for caret in &layout.carets {
            // 70 ms ease-out glide between positions.
            let glide = self.animation.progress();
            let origin = caret.from.lerp(caret.to, ease_out_cubic(glide));
            window.paint_quad(fill(Bounds::new(origin, CARET), self.style.caret));
        }
    }

    fn gutter_width(&self) -> Pixels {
        self.style.gutter_width
    }
}
"#;

const LIB_RS: &str = "//! Glint's code editor.\n\nmod caret;\nmod editor;\nmod element;\nmod layout;\n\npub use editor::Editor;\npub use element::EditorElement;\n";

const EDITOR_RS: &str = r#"use crate::layout::LayoutState;

/// An editor view over a shared document.
pub struct Editor {
    layout: LayoutState,
    // TODO: soft wrap
    scroll_top: f32,
}

impl Editor {
    pub fn new() -> Self {
        Self { layout: LayoutState::default(), scroll_top: 0.0 }
    }

    pub fn scroll_to(&mut self, y: f32) {
        self.scroll_top = y.max(0.0);
    }
}
"#;

const LAYOUT_RS: &str = r#"/// Positions computed in prepaint.
#[derive(Default)]
pub struct LayoutState {
    pub carets: Vec<Caret>,
    // TODO: cache shaped lines between frames
    pub line_height: f32,
}

pub struct Caret {
    pub from: Point,
    pub to: Point,
}
"#;

/// A small caret module (staged in the demo repository).
pub const CARET_RS: &str = r#"use std::time::{Duration, Instant};

/// Caret glide animation (70 ms, ease-out).
#[derive(Default)]
pub struct CaretAnimation {
    started: Option<Instant>,
}

impl CaretAnimation {
    pub const DURATION: Duration = Duration::from_millis(70);

    pub fn progress(&self) -> f32 {
        match self.started {
            Some(start) => (start.elapsed().as_secs_f32() / Self::DURATION.as_secs_f32()).min(1.0),
            None => 1.0,
        }
    }
}
"#;

/// Builds a demo workspace in `dir`: a small Rust project with three commits,
/// a staged change (`element.rs`), a staged new file (`caret.rs`), unstaged
/// changes (`Cargo.toml`, `editor.rs`), an untracked file and one stash.
pub fn demo_repo(dir: &Path) -> io::Result<()> {
    init_repo(dir)?;
    write(dir, ".gitignore", "/target\n*.log\n")?;
    write(
        dir,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
    )?;
    write(
        dir,
        "README.md",
        "# glint\n\nA fast native IDE.\n\n- TODO: screenshots\n",
    )?;
    write(
        dir,
        "rust-toolchain.toml",
        "[toolchain]\nchannel = \"1.100.0\"\n",
    )?;
    write(
        dir,
        "crates/glint-editor/Cargo.toml",
        "[package]\nname = \"glint-editor\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(dir, "crates/glint-editor/src/lib.rs", LIB_RS)?;
    write(dir, "crates/glint-editor/src/layout.rs", LAYOUT_RS)?;
    write(dir, "crates/glint-editor/src/editor.rs", EDITOR_RS)?;
    write(dir, "crates/glint-editor/src/element.rs", ELEMENT_RS_OLD)?;
    write(
        dir,
        "crates/glint-theme/src/lib.rs",
        "//! Design tokens.\n\npub const ACCENT: u32 = 0x00BC7D;\n",
    )?;
    write(
        dir,
        "crates/glint-theme/Cargo.toml",
        "[package]\nname = \"glint-theme\"\nversion = \"0.1.0\"\n",
    )?;
    write(
        dir,
        "docs/ARCHITECTURE.md",
        "# Architecture\n\nTODO: diagrams\n",
    )?;
    git_at(dir, &["add", "-A"], Some(Duration::from_secs(3 * 3600)))?;
    git_at(
        dir,
        &["commit", "-q", "-m", "text: undo groups"],
        Some(Duration::from_secs(3 * 3600)),
    )?;
    write(
        dir,
        "crates/glint-theme/src/lib.rs",
        "//! Design tokens.\n\npub const ACCENT: u32 = 0x00BC7D;\npub const CANVAS: u32 = 0x0A0A0A;\n",
    )?;
    git_at(dir, &["add", "-A"], Some(Duration::from_secs(3600)))?;
    git_at(
        dir,
        &["commit", "-q", "-m", "syntax: 15 languages"],
        Some(Duration::from_secs(3600)),
    )?;
    write(
        dir,
        "README.md",
        "# glint\n\nA fast native IDE in Rust.\n\n- TODO: screenshots\n",
    )?;
    git_at(dir, &["add", "-A"], Some(Duration::from_secs(120)))?;
    git_at(
        dir,
        &["commit", "-q", "-m", "theme: Nova preset"],
        Some(Duration::from_secs(120)),
    )?;

    // A stash.
    write(
        dir,
        "docs/ARCHITECTURE.md",
        "# Architecture\n\nWIP: layers\n",
    )?;
    git(dir, &["stash", "push", "-q", "-m", "docs: layers draft"])?;

    // Staged.
    write(dir, "crates/glint-editor/src/element.rs", ELEMENT_RS_NEW)?;
    write(dir, "crates/glint-editor/src/caret.rs", CARET_RS)?;
    git(
        dir,
        &[
            "add",
            "crates/glint-editor/src/element.rs",
            "crates/glint-editor/src/caret.rs",
        ],
    )?;
    // Unstaged.
    write(
        dir,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[profile.dev]\nopt-level = 1\n",
    )?;
    write(
        dir,
        "crates/glint-editor/src/editor.rs",
        &EDITOR_RS.replace("scroll_top: f32,", "scroll_top: f32,\n    focused: bool,"),
    )?;
    write(
        dir,
        "crates/glint-theme/src/motion.rs",
        "pub const FAST_MS: u64 = 80;\n",
    )?;
    write(dir, "build.log", "ignored\n")?;
    Ok(())
}

/// A repository with a long history, made in one `git fast-import` stream (a commit loop would take
/// minutes): `main` has `commits` commits or a few more, a third of them merges of short side
/// branches, every tenth commit of `main` has a tag, and every commit changes a file, so a commit's
/// card has something to tell. Shaped like the work repository that once made History lag, with
/// 4,141 commits, 1,048 merges and 445 tags.
pub fn big_repo(dir: &Path, commits: usize) -> io::Result<()> {
    use std::io::Write as _;
    use std::process::Stdio;

    init_repo(dir)?;
    let mut stream = String::new();
    let mut mark = 0usize;
    let mut main: Option<usize> = None;
    let mut made = 0usize;
    let mut tags = 0usize;
    let mut commit = |stream: &mut String,
                      branch: &str,
                      from: Option<usize>,
                      merge: Option<usize>| {
        mark += 1;
        let msg = format!("Change {mark} on {branch}");
        stream.push_str(&format!(
            "commit refs/heads/{branch}\nmark :{mark}\nauthor Glint Tests <tests@glint.invalid> {time} +0000\ncommitter Glint Tests <tests@glint.invalid> {time} +0000\ndata {len}\n{msg}\n",
            time = 1_700_000_000 + mark * 60,
            len = msg.len(),
        ));
        if let Some(from) = from {
            stream.push_str(&format!("from :{from}\n"));
        }
        if let Some(merge) = merge {
            stream.push_str(&format!("merge :{merge}\n"));
        }
        let body = format!("line {mark}\n");
        stream.push_str(&format!(
            "M 644 inline {branch}.txt\ndata {}\n{body}\n",
            body.len()
        ));
        mark
    };
    while made < commits {
        if made % 3 == 2 {
            // A side branch of two commits from main, merged back.
            let side = format!("side{}", made % 7);
            let first = commit(&mut stream, &side, main, None);
            let second = commit(&mut stream, &side, Some(first), None);
            main = Some(commit(&mut stream, "main", main, Some(second)));
            made += 3;
        } else {
            main = Some(commit(&mut stream, "main", main, None));
            made += 1;
        }
        if made / 10 > tags {
            tags = made / 10;
            if let Some(at) = main {
                stream.push_str(&format!("reset refs/tags/v{tags}\nfrom :{at}\n\n"));
            }
        }
    }
    let mut import = Command::new("git");
    import
        .args(["fast-import", "--quiet"])
        .current_dir(dir)
        .stdin(Stdio::piped());
    for (key, value) in isolated_git_env() {
        import.env(key, value);
    }
    let mut child = import.spawn_alone()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(stream.as_bytes())?;
    }
    if !child.wait()?.success() {
        return Err(io::Error::other("git fast-import failed"));
    }
    git(dir, &["reset", "-q", "--hard", "main"])?;
    Ok(())
}
