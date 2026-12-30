//! Onboarding: detection from a fake home, the import plan preview (applied /
//! unmapped / conflicts), apply and "Start fresh" — writing only into a temp
//! config directory, never into the user's real files.

extern crate gpui_kit as gpui;

use crate::common;

use glint_platform::num::saturate;
use glint_theme::{AccentColor, BaseColor, Style};
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use glint_settings::import::{ConflictResolution, EditorKind};
use glint_settings::keymap::KeymapPreset;
use glint_tools::onboarding::{OnboardingEvent, OnboardingView, Placement, PreviewTab, Step};
use glint_tools::test_support::{TempDir, write};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, Pixels, Point, ScrollDelta,
    ScrollEvent, TestAppContext, TouchPhase, VisualTestContext, point, px, size,
};

const VSCODE_SETTINGS: &str = r#"{
    // comments are fine
    "editor.fontSize": 15,
    "editor.tabSize": 2,
    "editor.formatOnSave": true,
    "workbench.startupEditor": "none",
    "[rust]": { "editor.tabSize": 4 }
}"#;

const VSCODE_KEYS: &str = r#"[
    { "key": "cmd+d", "command": "editor.action.copyLinesDownAction" },
    { "key": "cmd+shift+l", "command": "extension.unknownThing" }
]"#;

/// Where VS Code keeps its files in a home folder on a Mac.
const VSCODE: &str = "Library/Application Support/Code/User";

struct Fixture {
    _dir: TempDir,
    home: PathBuf,
    config: PathBuf,
    window: AnyWindowHandle,
    view: Entity<OnboardingView>,
}

/// The first run in a window that shows all of it, with VS Code's `settings` and `keys` in the
/// home folder, and Glint's own settings when `existing` says some.
fn open_onboarding(
    [settings, keys]: [&str; 2],
    existing: Option<&str>,
    cx: &mut TestAppContext,
) -> Fixture {
    let dir = TempDir::new("onboarding").expect("temp dir");
    let home = dir.path().join("home");
    write(&home, &format!("{VSCODE}/settings.json"), settings).expect("write");
    write(&home, &format!("{VSCODE}/keybindings.json"), keys).expect("write");
    std::fs::create_dir_all(home.join(".config/zed")).expect("zed dir");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).expect("config");
    if let Some(text) = existing {
        write(&config, "settings.json", text).expect("write");
    }
    let (config2, home2) = (config.clone(), home.clone());
    let (window, view) = open(cx, move |window, cx| {
        let mut view = OnboardingView::new(config2, window, cx);
        view.detect(Some(&home2), cx);
        view
    });
    let f = Fixture {
        _dir: dir,
        home,
        config,
        window,
        view,
    };
    resize(1200., 1600., &f, cx);
    f
}

fn resize(width: f32, height: f32, f: &Fixture, cx: &mut TestAppContext) {
    VisualTestContext::from_window(f.window, cx).simulate_resize(size(px(width), px(height)));
    settle(cx, f.window);
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The names of the files in Glint's folder.
fn written(f: &Fixture) -> Vec<String> {
    let files = std::fs::read_dir(&f.config).expect("the folder");
    let mut names: Vec<String> = files
        .map(|file| file.expect("a file").file_name().to_string_lossy().into())
        .collect();
    names.sort();
    names
}

/// Clicks the button `id`.
fn click(id: &'static str, f: &Fixture, cx: &mut TestAppContext) {
    cx.update_window(f.window, |_, window, cx| window.click(id, cx))
        .expect("window");
    settle(cx, f.window);
}

/// Clicks the card, dot or chip that `selector` names.
fn pick(selector: &'static str, f: &Fixture, cx: &mut TestAppContext) {
    let mut cx = VisualTestContext::from_window(f.window, cx);
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

/// The steps of the first run: the one that is done has a check and no number, and the words stand
/// beside the circles.
#[gpui_kit::test]
fn a_done_step_has_a_check(cx: &mut TestAppContext) {
    let f = open_onboarding([VSCODE_SETTINGS, VSCODE_KEYS], None, cx);
    cx.update(|cx| {
        f.view
            .update(cx, |view, cx| view.set_placement(Placement::Tab, cx))
    });
    let done = |cx: &mut TestAppContext| {
        settle(cx, f.window);
        let mut cx = VisualTestContext::from_window(f.window, cx);
        for (circle, words) in [
            ("onboarding-step-1", "onboarding-step-label-1"),
            ("onboarding-step-2", "onboarding-step-label-2"),
        ] {
            let circle = cx.debug_bounds(circle).expect(circle);
            let words = cx.debug_bounds(words).expect(words);
            assert!(words.left() > circle.right(), "{words:?} beside {circle:?}");
            assert_eq!(words.center().y, circle.center().y);
        }
        ["onboarding-done-1", "onboarding-done-2"].map(|check| cx.debug_bounds(check).is_some())
    };
    assert_eq!(done(cx), [false, false]);
    cx.update(|cx| {
        f.view
            .update(cx, |view, cx| view.set_step(Step::Import, cx))
    });
    assert_eq!(done(cx), [true, false]);
}

/// The first run finds the editors, shows what it would bring over, and writes that into Glint's
/// own folder when the person says so.
#[gpui_kit::test]
fn an_import_is_shown_first_and_writes_only_the_config_folder(cx: &mut TestAppContext) {
    let f = open_onboarding([VSCODE_SETTINGS, VSCODE_KEYS], None, cx);
    let events = record::<_, OnboardingEvent>(cx, &f.view);
    let label = |cx: &mut TestAppContext| cx.update(|cx| f.view.read(cx).primary_label());
    cx.update(|cx| {
        let view = f.view.read(cx);
        let kinds: Vec<EditorKind> = view.editors().iter().map(|editor| editor.kind).collect();
        assert_eq!(kinds, [EditorKind::VsCode, EditorKind::Zed]);
        let plan = view.plan().expect("the plan");
        let applied = plan.applied.iter().map(|item| item.edit.describe());
        assert_eq!(
            applied.collect::<Vec<_>>(),
            [
                "editor.fontSize = 15",
                "editor.tabSize = 2",
                "editor.formatOnSave = true",
                "[rust] editor.tabSize = 4",
                "cmd+d → editor.action.copyLinesDownAction",
            ]
        );
        let unmapped = plan.unmapped.iter().map(|item| item.source.as_str());
        assert_eq!(
            unmapped.collect::<Vec<_>>(),
            [
                "workbench.startupEditor",
                "cmd+shift+l: extension.unknownThing"
            ]
        );
    });
    // Another editor, and back.
    for (editor, words) in [
        (1, "Import from Zed"),
        (0, "Import from Visual Studio Code"),
    ] {
        f.view
            .update(cx, |view, cx| view.select_editor(Some(editor), cx));
        settle(cx, f.window);
        assert_eq!(label(cx), words);
    }
    assert!(written(&f).is_empty(), "nothing is written before a yes");

    f.view.update(cx, |view, cx| {
        view.set_step(Step::Import, cx);
        view.set_preset(KeymapPreset::Jetbrains, cx);
    });
    settle(cx, f.window);
    assert_eq!(
        label(cx),
        "Import from Visual Studio Code with JetBrains shortcuts"
    );
    click("onboarding-import", &f, cx);
    assert_eq!(written(&f), ["keymap.json", "settings.json"]);
    let settings = read(&f.config.join("settings.json"));
    for line in [
        r#""editor.fontSize": 15"#,
        r#""glint.keymap.preset": "jetbrains""#,
        r#""workbench.colorTheme": "Nova Emerald Dark""#,
    ] {
        assert!(settings.contains(line), "{line} in {settings}");
    }
    let keymap = read(&f.config.join("keymap.json"));
    assert!(
        keymap.contains("editor.action.copyLinesDownAction"),
        "{keymap}"
    );
    for (file, text) in [
        ("settings.json", VSCODE_SETTINGS),
        ("keybindings.json", VSCODE_KEYS),
    ] {
        let theirs = read(&f.home.join(VSCODE).join(file));
        assert_eq!(theirs, text, "VS Code's {file} is only read");
    }

    // Nothing is left to do on the page: it is done, and a notification says what came over.
    assert_eq!(
        *events.borrow(),
        [
            OnboardingEvent::Applied {
                settings: f.config.join("settings.json"),
                source: Some("Visual Studio Code".to_string()),
                settings_changed: 6,
                keybindings_added: 1,
                preset: KeymapPreset::Jetbrains,
            },
            OnboardingEvent::Finished,
        ]
    );
    let summary = cx.update(|cx| f.view.read(cx).summary().cloned());
    let (title, detail) = summary
        .expect("a summary")
        .describe(KeymapPreset::Jetbrains);
    assert_eq!(title, "Moved in from Visual Studio Code");
    assert_eq!(
        detail,
        "Imported 6 settings and 1 shortcut. Keyboard shortcuts: JetBrains."
    );
}

#[test]
fn the_main_button_says_what_it_will_do() {
    use glint_tools::onboarding::primary_label;
    let (code, jetbrains) = (KeymapPreset::Vscode, KeymapPreset::Jetbrains);
    // The source editor's own preset: just the import.
    assert_eq!(
        primary_label(Some("Visual Studio Code"), Some(code), code),
        "Import from Visual Studio Code"
    );
    // Another preset is named, so the label follows the preset cards.
    assert_eq!(
        primary_label(Some("Visual Studio Code"), Some(code), jetbrains),
        "Import from Visual Studio Code with JetBrains shortcuts"
    );
    // While the plan loads the editor's preset is not known yet.
    assert_eq!(
        primary_label(Some("Cursor"), None, jetbrains),
        "Import from Cursor"
    );
    // Nothing to import: the preset is all there is to choose.
    assert_eq!(
        primary_label(None, None, KeymapPreset::Zed),
        "Start with Zed shortcuts"
    );
}

/// Esc skips. In a tab ⌘↵ goes on to the second step; on the welcome page, where theme and import
/// are together, it imports at once.
#[gpui_kit::test]
fn enter_goes_on_in_a_tab_and_imports_from_the_page(cx: &mut TestAppContext) {
    let f = open_onboarding([VSCODE_SETTINGS, VSCODE_KEYS], None, cx);
    let events = record::<_, OnboardingEvent>(cx, &f.view);
    press(cx, f.window, "escape");
    assert_eq!(*events.borrow(), [OnboardingEvent::Skipped]);
    press(cx, f.window, "cmd-enter");
    settle(cx, f.window);
    assert_eq!(cx.update(|cx| f.view.read(cx).step()), Step::Import);
    assert!(written(&f).is_empty(), "the first step writes nothing");

    f.view.update(cx, |view, cx| {
        view.set_step(Step::Theme, cx);
        view.set_placement(Placement::Page, cx);
    });
    settle(cx, f.window);
    click("onboarding-open", &f, cx);
    assert_eq!(events.borrow().last(), Some(&OnboardingEvent::OpenFolder));
    press(cx, f.window, "cmd-enter");
    settle(cx, f.window);
    let settings = read(&f.config.join("settings.json"));
    assert!(settings.contains(r#""editor.fontSize": 15"#), "{settings}");
}

/// Import pressed before the plan is read, twice even, still imports. The step stays when it is
/// done: the host closes the tab or the page.
#[gpui_kit::test]
fn next_step_while_the_plan_loads_still_imports(cx: &mut TestAppContext) {
    let dir = TempDir::new("onboarding-early").expect("temp dir");
    let (home, config) = (dir.path().join("home"), dir.path().join("config"));
    let theirs = "{ \"editor.fontSize\": 17 }";
    write(&home, &format!("{VSCODE}/settings.json"), theirs).expect("write");
    std::fs::create_dir_all(&config).expect("config");
    let folder = config.clone();
    let (window, view) = open(cx, move |window, cx| {
        let mut view = OnboardingView::new(folder, window, cx);
        view.detect(Some(&home), cx);
        view.set_step(Step::Import, cx);
        view
    });
    assert!(cx.update(|cx| view.read(cx).is_planning()));
    press(cx, window, "cmd-enter");
    press(cx, window, "cmd-enter");
    settle(cx, window);
    let text = read(&config.join("settings.json"));
    assert!(text.contains("\"editor.fontSize\": 17"), "{text}");
    cx.update(|cx| {
        let view = view.read(cx);
        assert_eq!(view.step(), Step::Import);
        let source = view.summary().and_then(|summary| summary.source.clone());
        assert_eq!(source.as_deref(), Some("Visual Studio Code"));
    });
}

#[gpui_kit::test]
fn conflicts_keep_existing_values_unless_flipped(cx: &mut TestAppContext) {
    let existing = "{\n    // mine\n    \"editor.fontSize\": 13,\n    \"editor.tabSize\": 8\n}\n";
    let f = open_onboarding([VSCODE_SETTINGS, VSCODE_KEYS], Some(existing), cx);
    let conflicts: Vec<String> = cx.update(|cx| {
        let plan = f.view.read(cx).plan().expect("the plan");
        plan.conflicts.iter().map(|c| c.edit.describe()).collect()
    });
    assert_eq!(conflicts, ["editor.fontSize = 15", "editor.tabSize = 2"]);
    f.view.update(cx, |view, cx| {
        view.set_conflict_resolution(0, ConflictResolution::UseImported, cx);
        view.apply(cx);
    });
    settle(cx, f.window);
    let settings = read(&f.config.join("settings.json"));
    for line in [
        "// mine",
        r#""editor.fontSize": 15"#,
        r#""editor.tabSize": 8"#,
    ] {
        assert!(settings.contains(line), "{line} in {settings}");
    }
}

/// Start Fresh imports nothing. Each choice of the look is shown at once, any accent on any grays
/// as the theme picker offers them, and is written with the preset. The default grays and style
/// are written only over others.
#[gpui_kit::test]
fn start_fresh_writes_the_look_and_the_preset_alone(cx: &mut TestAppContext) {
    let f = open_onboarding([VSCODE_SETTINGS, VSCODE_KEYS], None, cx);
    let events = record::<_, OnboardingEvent>(cx, &f.view);
    let look = |dark, accent, base, style| OnboardingEvent::ThemeSelected {
        dark,
        accent,
        base,
        style,
    };
    type Names = &'static [&'static str];
    // What is picked, what the app hears of it, how many settings that changes, which lines of
    // settings.json say it and which keys it leaves out.
    let walk: [(Names, _, usize, Names, Names); 3] = [
        (
            &["theme-light"],
            look(false, AccentColor::Emerald, BaseColor::Neutral, Style::Nova),
            2,
            &[
                r#""workbench.colorTheme": "Nova Emerald Light""#,
                r#""glint.keymap.preset": "vscode""#,
            ],
            &[
                "editor.fontSize",
                "glint.theme.baseColor",
                "glint.theme.style",
            ],
        ),
        (
            &[
                "theme-dark",
                "onboarding-accent-Blue",
                "onboarding-base-Zinc",
                "onboarding-style-Maia",
            ],
            look(true, AccentColor::Blue, BaseColor::Zinc, Style::Maia),
            // The preset is written already.
            3,
            &[
                r#""workbench.colorTheme": "Nova Blue Dark""#,
                r#""glint.theme.baseColor": "zinc""#,
                r#""glint.theme.style": "maia""#,
            ],
            &[],
        ),
        (
            &["onboarding-base-Neutral", "onboarding-style-Nova"],
            look(true, AccentColor::Blue, BaseColor::Neutral, Style::Nova),
            2,
            &[
                r#""workbench.colorTheme": "Nova Blue Dark""#,
                r#""glint.theme.baseColor": "neutral""#,
                r#""glint.theme.style": "nova""#,
            ],
            &[],
        ),
    ];
    for (picks, heard, changed, lines, missing) in walk {
        for selector in picks {
            pick(selector, &f, cx);
        }
        assert_eq!(events.borrow().last(), Some(&heard));
        click("onboarding-continue", &f, cx);
        click("onboarding-fresh", &f, cx);
        let applied = OnboardingEvent::Applied {
            settings: f.config.join("settings.json"),
            source: None,
            settings_changed: changed,
            keybindings_added: 0,
            preset: KeymapPreset::Vscode,
        };
        assert_eq!(events.borrow().iter().rev().nth(1), Some(&applied));
        assert_eq!(written(&f), ["settings.json"], "no shortcut came over");
        let settings = read(&f.config.join("settings.json"));
        for line in lines {
            assert!(settings.contains(line), "{line} in {settings}");
        }
        for key in missing {
            assert!(!settings.contains(key), "{key} in {settings}");
        }
        f.view.update(cx, |view, cx| view.set_step(Step::Theme, cx));
        settle(cx, f.window);
    }
}

// ----- one wheel gesture moves one area -----

/// The Import step in a window short enough for the page to scroll. The preview shows what cannot
/// be imported: `unknown` settings of VS Code's.
fn open_short_import(unknown: usize, keys: &str, cx: &mut TestAppContext) -> Fixture {
    let settings: Vec<String> = (0..unknown)
        .map(|ix| format!("\"acme.option{ix:02}\": {ix}"))
        .collect();
    let settings = format!("{{ {} }}", settings.join(", "));
    let f = open_onboarding([&settings, keys], None, cx);
    f.view.update(cx, |view, cx| {
        view.set_step(Step::Import, cx);
        view.set_preview_tab(PreviewTab::Unmapped, cx);
    });
    resize(900., 560., &f, cx);
    f
}

/// The preview list's bounds in the last frame: its top moves with the page.
fn preview_bounds(f: &Fixture, cx: &mut TestAppContext) -> Bounds<Pixels> {
    cx.update_window(f.window, |_, window, _| {
        window.find("preview-rows").bounds()
    })
    .expect("window")
}

/// How far the preview list itself is scrolled.
fn preview_top(f: &Fixture, cx: &mut TestAppContext) -> f32 {
    cx.update(|cx| f32::from(f.view.read(cx).preview_scroll_top()))
}

/// One wheel packet in `touch_phase` at `position`, then a frame.
fn packet(
    position: Point<Pixels>,
    delta: ScrollDelta,
    touch_phase: TouchPhase,
    f: &Fixture,
    cx: &mut TestAppContext,
) {
    VisualTestContext::from_window(f.window, cx).simulate_event(ScrollEvent {
        position,
        delta,
        touch_phase,
        ..Default::default()
    });
    frame(cx, f.window);
}

/// Where the pointer is.
#[derive(Clone, Copy, Debug)]
enum At {
    /// Over the preview list.
    List,
    /// Where the list is not yet: a few pixels above its place before the page moved.
    Above,
    /// In the page's top padding.
    Margin,
}

/// What the hand does.
#[derive(Clone, Copy, Debug)]
enum Wheel {
    /// Fingers down on a trackpad, one packet for each pair of pixels, fingers up.
    Swipe(&'static [(f32, f32)]),
    /// A packet without a phase: the momentum of a swipe.
    Momentum(f32),
    /// So many notches of a mouse wheel, of three lines each, sideways with Shift.
    Notches(usize, (f32, f32)),
    /// Nothing, long enough for the next packet to start a gesture of its own.
    Pause,
}

/// GPUI scrolls whatever is under the pointer, and the list slides under the pointer as the page
/// scrolls. A gesture moves only what it began over: the list keeps it at its ends too, and the
/// page keeps it over the list.
#[gpui_kit::test]
fn a_wheel_gesture_scrolls_only_what_it_began_over(cx: &mut TestAppContext) {
    use Wheel::*;
    /// One notch of the wheel, three lines.
    const NOTCH: f32 = 69.;
    let beside = point(px(450.), px(12.));
    let over = |list: Bounds<Pixels>| point(list.center().x, list.top() + px(20.));

    // How far the list and the page scroll at most.
    let f = open_short_import(40, "[]", cx);
    let start = preview_bounds(&f, cx);
    let far = ScrollDelta::Pixels(point(px(0.), px(-5000.)));
    packet(over(start), far, TouchPhase::Moved, &f, cx);
    cx.executor().advance_clock(Duration::from_millis(400));
    packet(beside, far, TouchPhase::Moved, &f, cx);
    let list_end = preview_top(&f, cx);
    let page_end = f32::from(start.top() - preview_bounds(&f, cx).top());
    assert!(list_end > 200. && page_end > 200., "both have room below");

    /// A gesture, and how far down the list and the page are after it.
    type Step = (At, Wheel, (f32, f32));
    // The settings in the list, and what the hand does.
    #[rustfmt::skip]
    let cases: &[(&str, usize, &[Step])] = &[
        ("over the list", 40, &[
            (At::List, Momentum(-60.), (60., 0.)),
            (At::List, Momentum(-5000.), (list_end, 0.)),
            (At::List, Momentum(-200.), (list_end, 0.)),
            (At::List, Notches(1, (0., -3.)), (list_end, 0.)),
            (At::List, Momentum(30.), (list_end - 30., 0.)),
        ]),
        ("beside the list", 40, &[(At::Margin, Momentum(-80.), (0., 80.))]),
        ("over a list that fits", 2, &[(At::List, Momentum(-50.), (0., 50.))]),
        ("sideways over the list", 40, &[
            (At::List, Swipe(&[(-12., -5.), (-12., -5.)]), (10., 0.)),
            (At::List, Pause, (10., 0.)),
            (At::List, Notches(1, (-3., 0.)), (10. + NOTCH, 0.)),
        ]),
        ("one slanted packet", 40, &[
            (At::List, Swipe(&[(0., -10.), (-6., -4.), (0., -10.)]), (24., 0.)),
        ]),
        ("the list slides under the pointer", 40, &[
            (At::Above, Swipe(&[(0., -10.); 10]), (0., 100.)),
            (At::Above, Swipe(&[(0., -10.); 3]), (30., 100.)),
        ]),
        ("a mouse wheel to the end of the page", 40, &[
            (At::Above, Notches(40, (0., -3.)), (0., page_end)),
            (At::List, Pause, (0., page_end)),
            (At::List, Notches(1, (0., -3.)), (NOTCH, page_end)),
        ]),
        ("the pointer leaves the list", 40, &[
            (At::List, Swipe(&[(0., -30.)]), (30., 0.)),
            (At::Margin, Momentum(-60.), (90., 0.)),
            (At::Margin, Pause, (90., 0.)),
            (At::Margin, Momentum(-40.), (90., 40.)),
        ]),
    ];
    for (name, unknown, steps) in cases {
        let f = open_short_import(*unknown, "[]", cx);
        let start = preview_bounds(&f, cx);
        for (step, (at, wheel, moved)) in steps.iter().enumerate() {
            let at = match at {
                At::List => over(preview_bounds(&f, cx)),
                At::Above => point(start.center().x, start.top() - px(15.)),
                At::Margin => beside,
            };
            let pixels = |x: f32, y: f32| ScrollDelta::Pixels(point(px(x), px(y)));
            match wheel {
                Swipe(packets) => {
                    packet(at, pixels(0., 0.), TouchPhase::Started, &f, cx);
                    for (x, y) in *packets {
                        packet(at, pixels(*x, *y), TouchPhase::Moved, &f, cx);
                    }
                    packet(at, pixels(0., 0.), TouchPhase::Ended, &f, cx);
                }
                Momentum(y) => packet(at, pixels(0., *y), TouchPhase::Moved, &f, cx),
                Notches(count, (x, y)) => {
                    for _ in 0..*count {
                        let lines = ScrollDelta::Lines(point(*x, *y));
                        packet(at, lines, TouchPhase::Moved, &f, cx);
                    }
                }
                Pause => cx.executor().advance_clock(Duration::from_millis(400)),
            }
            let page = f32::from(start.top() - preview_bounds(&f, cx).top());
            assert_eq!((preview_top(&f, cx), page), *moved, "{name}, {step}");
        }
    }
}

#[gpui_kit::test]
fn the_preview_list_starts_at_the_top_for_other_rows(cx: &mut TestAppContext) {
    // Twenty shortcuts that Glint maps, so that both tabs overflow the list.
    let keys: Vec<String> = (0..20)
        .map(|ix| {
            let key = char::from(b'a' + saturate::<u8>(ix));
            format!(
                r#"{{ "key": "ctrl+alt+{key}", "command": "editor.action.copyLinesDownAction" }}"#
            )
        })
        .collect();
    let f = open_short_import(40, &format!("[ {} ]", keys.join(", ")), cx);
    let scroll = |cx: &mut TestAppContext| {
        let list = preview_bounds(&f, cx);
        let at = point(list.center().x, list.top() + px(20.));
        let down = ScrollDelta::Pixels(point(px(0.), px(-90.)));
        packet(at, down, TouchPhase::Moved, &f, cx);
        assert_eq!(preview_top(&f, cx), 90.);
    };
    let show = |tab: PreviewTab, cx: &mut TestAppContext| {
        f.view.update(cx, |view, cx| view.set_preview_tab(tab, cx));
        settle(cx, f.window);
        assert_eq!(preview_top(&f, cx), 0., "{tab:?}");
    };
    // Another tab.
    scroll(cx);
    show(PreviewTab::Applied, cx);
    scroll(cx);
    show(PreviewTab::Unmapped, cx);
    // Another plan: another editor or other options.
    scroll(cx);
    f.view
        .update(cx, |view, cx| view.select_editor(Some(0), cx));
    settle(cx, f.window);
    assert_eq!(preview_top(&f, cx), 0.);
    let tab = cx.update(|cx| f.view.read(cx).preview_tab());
    assert_eq!(tab, PreviewTab::Unmapped, "the same tab");
}
