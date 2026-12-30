//! Timing of the hot paths: `cargo run -p glint-settings --example measure --release`.

use std::hint::black_box;
use std::time::{Duration, Instant};

use glint_settings::Platform;
use glint_settings::keymap::{Keymap, KeymapPreset, WhenExpr};
use glint_settings::settings::{LayerKind, SettingsStore, settings_schema};

const SETTINGS: &str = r##"{
    // A realistic user file: ~40 keys, comments, language blocks.
    "editor.fontFamily": "JetBrains Mono",
    "editor.fontSize": 14,
    "editor.lineHeight": 22,
    "editor.tabSize": 4,
    "editor.insertSpaces": true,
    "editor.cursorStyle": "line",
    "editor.cursorBlinking": "smooth",
    "editor.cursorSmoothCaretAnimation": "on",
    "editor.formatOnSave": true,
    "editor.rulers": [80, 100, { "column": 120, "color": "#333" }],
    "editor.wordWrap": "off",
    "editor.renderWhitespace": "boundary",
    "editor.autoClosingBrackets": "languageDefined",
    "editor.lineNumbers": "on",
    "editor.smoothScrolling": true,
    "editor.inlayHints.enabled": "on",
    "editor.stickyScroll.enabled": true,
    "files.autoSave": "afterDelay",
    "files.autoSaveDelay": 500,
    "files.exclude": { "**/target": true, "**/node_modules": true },
    "files.trimTrailingWhitespace": true,
    "files.insertFinalNewline": true,
    "files.associations": { "*.jsonl": "json" },
    "search.exclude": { "**/dist": true },
    "workbench.colorTheme": "Nova Emerald Dark",
    "window.zoomLevel": 0.5,
    "terminal.integrated.fontSize": 12,
    "terminal.integrated.env.osx": { "RUST_LOG": "info" },
    "explorer.confirmDelete": false,
    "git.autofetch": true,
    "glint.layout.left": ["files", "git"],
    "glint.layout.bottom": ["terminal", "problems"],
    "glint.layout.right": ["outline", "search"],
    "glint.keymap.preset": "vscode",
    "[rust]": { "editor.rulers": [100], "editor.defaultFormatter": "rust-analyzer" },
    "[markdown]": { "editor.wordWrap": "on" },
    "[javascript][typescript]": { "editor.tabSize": 2 },
}"##;

const KEYMAP: &str = r#"[
    { "key": "cmd+d", "command": "-editor.action.addSelectionToNextFindMatch" },
    { "key": "cmd+d", "command": "editor.action.copyLinesDownAction", "when": "editorTextFocus" },
    { "key": "ctrl+t", "command": "workbench.action.terminal.new" },
    { "key": "cmd+k cmd+c", "command": "editor.action.commentLine", "when": "editorTextFocus && !editorReadonly" },
    { "key": "cmd+e", "command": "workbench.view.explorer", "when": "resourceExtname =~ /\\.(rs|ts)$/i || terminalFocus" },
]"#;

fn time<T>(label: &str, iterations: u32, mut f: impl FnMut() -> T) -> Duration {
    // Warm up caches and lazily initialized statics.
    black_box(f());
    let start = Instant::now();
    for _ in 0..iterations {
        black_box(f());
    }
    let per = start.elapsed() / iterations;
    println!("{label:<48} {per:>12.2?}");
    per
}

fn main() {
    println!("{:<48} {:>12}", "operation", "per call");
    // The schema is built once and cached in a OnceLock: measure that first build.
    let start = Instant::now();
    black_box(settings_schema());
    println!(
        "{:<48} {:>12.2?}",
        "settings_schema() first build",
        start.elapsed()
    );
    time("settings_schema() cached", 100_000, settings_schema);
    time("SettingsStore::new()", 1000, SettingsStore::new);
    let mut store = SettingsStore::new();
    time("set_text(user, 40-key settings.json)", 1000, || {
        store.set_text(LayerKind::User, SETTINGS)
    });
    let invalid = SETTINGS.replace("\"editor.tabSize\": 4", "\"editor.tabSize\": \"four\"");
    time("set_text with one invalid value (slow path)", 1000, || {
        store.set_text(LayerKind::User, &invalid)
    });
    store.set_text(LayerKind::User, SETTINGS);
    time("for_language(\"rust\") cached", 100_000, || {
        store.for_language("rust")
    });
    time("for_language uncached (after a reload)", 1000, || {
        store.set_text(LayerKind::Project, "{}");
        store.for_language("typescript")
    });

    time("Keymap::new(vscode)", 1000, || {
        Keymap::new(KeymapPreset::Vscode, Platform::Mac)
    });
    time("Keymap::new(jetbrains)", 1000, || {
        Keymap::new(KeymapPreset::Jetbrains, Platform::Mac)
    });
    let mut keymap = Keymap::new(KeymapPreset::Vscode, Platform::Mac);
    time("Keymap::set_user_text(5 rules)", 1000, || {
        keymap.set_user_text(KEYMAP)
    });
    let when =
        "editorTextFocus && !editorReadonly && (editorLangId == rust || editorLangId in langs)";
    time("WhenExpr::parse (5 terms)", 100_000, || {
        WhenExpr::parse(when)
    });
}
