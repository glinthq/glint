//! Settings view: schema-generated rows, search, scope switching and edits that
//! round-trip through `settings.json` (comments preserved, invalid values
//! rejected) — all in temp directories.

extern crate gpui_kit as gpui;

use crate::common;

use std::path::PathBuf;

use common::*;
use glint_settings::SettingsStore;
use glint_settings::settings::LayerKind;
use glint_tools::settings_view::{Scope, SettingsPaths, SettingsView, SettingsViewEvent};
use glint_tools::test_support::{TempDir, write};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use serde_json::json;

const USER: &str =
    "{\n    // my settings\n    \"editor.fontSize\": 14,\n    \"editor.rulers\": [80],\n}\n";

struct Fixture {
    _dir: TempDir,
    user: PathBuf,
    workspace: PathBuf,
    window: AnyWindowHandle,
    view: Entity<SettingsView>,
}

fn open_settings(cx: &mut TestAppContext) -> Fixture {
    let dir = TempDir::new("settings").expect("temp dir");
    let user = dir.path().join("config/settings.json");
    write(dir.path(), "config/settings.json", USER).expect("write");
    let workspace = dir.path().join("project/.glint/settings.json");
    let paths = SettingsPaths {
        user: user.clone(),
        workspace: Some(workspace.clone()),
    };
    let (window, view) = open(cx, move |window, cx| SettingsView::new(paths, window, cx));
    Fixture {
        _dir: dir,
        user,
        workspace,
        window,
        view,
    }
}

fn read(path: &PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[gpui_kit::test]
fn reads_values_and_writes_them_back(cx: &mut TestAppContext) {
    let f = open_settings(cx);
    let events = record::<_, SettingsViewEvent>(cx, &f.view);
    assert_eq!(
        cx.update(|cx| f.view.read(cx).effective_value("editor.fontSize")),
        json!(14)
    );
    // Default from the schema when unset.
    assert_eq!(
        cx.update(|cx| f.view.read(cx).effective_value("editor.cursorBlinking")),
        json!("smooth")
    );
    f.view.update(cx, |view, cx| {
        view.set_value("editor.fontSize", Some(json!(16)), cx);
        view.set_value("editor.cursorBlinking", Some(json!("solid")), cx);
        view.set_value("editor.formatOnSave", Some(json!(true)), cx);
        view.set_value("editor.rulers", Some(json!([80, 120])), cx);
    });
    let text = read(&f.user);
    assert!(text.contains("// my settings"), "comments survive: {text}");
    // The written file loads in the real settings store.
    let mut store = SettingsStore::new();
    let report = store.set_text(LayerKind::User, &text);
    assert!(report.diagnostics.is_empty(), "{report:?}");
    let s = store.settings();
    assert_eq!(s.editor.font_size, 16.0);
    assert!(s.editor.format_on_save);
    assert_eq!(s.editor.ruler_columns().collect::<Vec<_>>(), [80, 120]);
    assert_eq!(events.borrow().len(), 4);
    assert!(matches!(
        &events.borrow()[0],
        SettingsViewEvent::SettingChanged { scope: Scope::User, key, value: Some(v) }
            if key == "editor.fontSize" && *v == json!(16)
    ));

    // Removing a key falls back to the default.
    f.view
        .update(cx, |view, cx| view.set_value("editor.fontSize", None, cx));
    assert!(!read(&f.user).contains("editor.fontSize"));
    assert_eq!(
        cx.update(|cx| f.view.read(cx).effective_value("editor.fontSize")),
        json!(13.0)
    );

    // A value the schema refuses is not written, and its row says why until a good one comes.
    let before = read(&f.user);
    for (key, value) in [
        ("editor.tabSize", json!(0)),
        ("editor.cursorStyle", json!("triangle")),
    ] {
        f.view
            .update(cx, |view, cx| view.set_value(key, Some(value), cx));
        assert!(
            cx.update(|cx| f.view.read(cx).error_for(key).is_some()),
            "{key}"
        );
    }
    assert_eq!(read(&f.user), before);
    f.view.update(cx, |view, cx| {
        view.set_value("editor.tabSize", Some(json!(2)), cx)
    });
    assert!(cx.update(|cx| f.view.read(cx).error_for("editor.tabSize").is_none()));
}

#[gpui_kit::test]
fn workspace_scope_writes_the_project_file(cx: &mut TestAppContext) {
    let f = open_settings(cx);
    with_window(cx, f.window, &f.view, |view, window, cx| {
        view.set_scope(Scope::Workspace, window, cx)
    });
    // Inherited from User until the workspace sets it.
    assert_eq!(
        cx.update(|cx| f.view.read(cx).effective_value("editor.fontSize")),
        json!(14)
    );
    f.view.update(cx, |view, cx| {
        view.set_value("editor.tabSize", Some(json!(2)), cx)
    });
    let text = read(&f.workspace);
    assert!(text.contains("\"editor.tabSize\": 2"), "{text}");
    assert!(!read(&f.user).contains("editor.tabSize"));
    assert_eq!(
        cx.update(|cx| f
            .view
            .read(cx)
            .scope_value(Scope::Workspace, "editor.tabSize")
            .cloned()),
        Some(json!(2))
    );
    // ⌘F / esc work from the keyboard; esc clears a search.
    with_window(cx, f.window, &f.view, |view, window, cx| {
        view.set_search("tab size", window, cx)
    });
    assert!(cx.update(|cx| f.view.read(cx).visible_keys().contains(&"editor.tabSize")));
    focus(cx, f.window, &f.view);
    press(cx, f.window, "escape");
    let (visible, total) = cx.update(|cx| {
        let view = f.view.read(cx);
        (view.visible_keys().len(), view.total())
    });
    assert_eq!(visible, total);
}

#[gpui_kit::test]
fn reload_picks_up_external_edits(cx: &mut TestAppContext) {
    let f = open_settings(cx);
    std::fs::write(&f.user, "{ \"editor.fontSize\": 20 }").expect("write");
    with_window(cx, f.window, &f.view, |view, window, cx| {
        view.reload(window, cx)
    });
    assert_eq!(
        cx.update(|cx| f.view.read(cx).effective_value("editor.fontSize")),
        json!(20)
    );
    // A broken file keeps the UI usable (defaults) and is reported.
    std::fs::write(&f.user, "{ \"editor.fontSize\": ").expect("write");
    with_window(cx, f.window, &f.view, |view, window, cx| {
        view.reload(window, cx)
    });
    assert_eq!(
        cx.update(|cx| f.view.read(cx).effective_value("editor.fontSize")),
        json!(13.0)
    );
    // Writing into a broken file is refused instead of clobbering it.
    f.view.update(cx, |view, cx| {
        view.set_value("editor.tabSize", Some(json!(2)), cx)
    });
    assert_eq!(read(&f.user), "{ \"editor.fontSize\": ");
    assert!(cx.update(|cx| f.view.read(cx).error_for("editor.tabSize").is_some()));
}

/// A value set here goes into the file as it is now: what the person wrote there meanwhile stays,
/// also before Glint read it again.
#[gpui_kit::test]
fn settings_writes_keep_edits_made_elsewhere(cx: &mut TestAppContext) {
    let f = open_settings(cx);
    let theirs = "{\n    // mine\n    \"editor.fontSize\": 14,\n    \"editor.tabSize\": 8\n}\n";
    std::fs::write(&f.user, theirs).expect("write");
    f.view.update(cx, |view, cx| {
        view.set_value("editor.formatOnSave", Some(json!(true)), cx)
    });
    let text = read(&f.user);
    for line in [
        "// mine",
        "\"editor.tabSize\": 8",
        "\"editor.formatOnSave\": true",
    ] {
        assert!(text.contains(line), "{line} in {text}");
    }
    let tab = cx.update(|cx| f.view.read(cx).effective_value("editor.tabSize"));
    assert_eq!(tab, json!(8));
}

// ----- Settings in a narrow tab -----

/// Below 600px the categories give way (as VS Code's Settings editor does),
/// the search field's count stays inside the field and a setting's title
/// and key inside its row.
#[gpui_kit::test]
fn settings_fit_a_narrow_tab(cx: &mut TestAppContext) {
    let f = open_settings(cx);
    for width in [900., 360.] {
        gpui_kit::VisualTestContext::from_window(f.window, cx)
            .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(900.)));
        for _ in 0..3 {
            frame(cx, f.window);
        }
        let categories = gpui_kit::VisualTestContext::from_window(f.window, cx)
            .debug_bounds("settings-categories")
            .is_some();
        assert_eq!(categories, width >= 600., "the categories at {width}px");
        let mut visual = gpui_kit::VisualTestContext::from_window(f.window, cx);
        let edge = gpui_kit::px(width);
        let search = visual
            .debug_bounds("settings-search")
            .expect("the search field");
        let count = visual
            .debug_bounds("settings-search-count")
            .expect("its count");
        assert!(
            count.right() <= search.right() && search.right() <= edge,
            "the count inside the field at {width}px: {count:?} in {search:?}"
        );
        for selector in ["setting-title", "setting-key"] {
            let bounds = visual.debug_bounds(selector).expect(selector);
            assert!(
                bounds.right() <= edge,
                "{selector} inside the editor at {width}px: {bounds:?}"
            );
        }
    }
}
