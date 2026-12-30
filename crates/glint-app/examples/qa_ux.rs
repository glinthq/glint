//! UX / visual QA scenes (headless), complementing `glint-shot`.
//!
//! ```text
//! QA_SANDBOX=<dir> cargo run -p glint-app --example qa_ux -- <out-dir> [scene-filter]
//! ```
//!
//! Renders real `Workspace` windows offscreen at 2x into `<out-dir>/<scene>-<dark|light>.png`.
//! All state lives in private config/data folders under `$QA_SANDBOX` (generated demo
//! projects included); nothing of the user's is read or written.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use glint_app::workspace::split::Direction;
use glint_app::workspace::{Overlay, Workspace, WorkspaceOptions};
use glint_base::item::OpenMode;
use glint_base::notifications::Notification;
use glint_base::tools::{Dock, ToolDescriptor, ToolId};
use glint_pickers::popup::PopupMode;
use glint_platform::process::Spawn as _;
use glint_tabs::items::terminal::TerminalTool;
use glint_tabs::items::tools::{OnboardingItem, ProblemsItem, SettingsItem};
use glint_theme::Theme;
use glint_tools::onboarding::Step as OnboardingStep;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, PlatformInput, Window, point, px, size,
};

type StepFn = dyn Fn(&Entity<Workspace>, &mut Window, &mut App);
type Step = Box<StepFn>;

#[derive(Clone, Copy, PartialEq)]
enum Root {
    None,
    Demo,
    Clean,
    NoGit,
    Empty,
}

struct Scene {
    name: &'static str,
    width: f32,
    height: f32,
    root: Root,
    light: bool,
    steps: Vec<Step>,
}

fn sc(name: &'static str, steps: Vec<Step>) -> Scene {
    Scene {
        name,
        width: 1440.,
        height: 900.,
        root: Root::Demo,
        light: false,
        steps,
    }
}

/// A step on the workspace entity.
fn ws(
    f: impl Fn(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>) + 'static,
) -> Step {
    Box::new(move |w, window, cx| w.update(cx, |w, cx| f(w, window, cx)))
}

/// A step on the window (real key / mouse input).
fn win(f: impl Fn(&mut Window, &mut App) + 'static) -> Step {
    Box::new(move |_, window, cx| f(window, cx))
}

fn press(keys: &'static str) -> Step {
    win(move |window, cx| {
        for key in keys.split(' ') {
            window.press(key, cx);
        }
    })
}

fn typ(text: &'static str) -> Step {
    win(move |window, cx| window.input(text, cx))
}

fn hover(x: f32, y: f32) -> Step {
    win(move |window, cx| window.simulate_mouse_move(point(px(x), px(y)), cx))
}

fn click(x: f32, y: f32) -> Step {
    win(move |window, cx| {
        let at = point(px(x), px(y));
        window.simulate_mouse_move(at, cx);
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
    })
}

const TERMINAL_OUTPUT: &str = "\x1b[32mglint\x1b[0m \x1b[34mmain\x1b[0m \x1b[90m❯\x1b[0m cargo test\r\n\
\x1b[1;32m    Finished\x1b[0m `test` profile in 0.31s\r\n\
\x1b[32mglint\x1b[0m \x1b[34mmain\x1b[0m \x1b[90m❯\x1b[0m ";

fn open(rel: &'static str, mode: OpenMode) -> Step {
    ws(move |w, window, cx| {
        let root = w.root(cx).unwrap_or_default();
        w.open_path(&root.join(rel), mode, None, window, cx);
    })
}

fn open_std() -> Vec<Step> {
    vec![
        open("crates/glint-editor/src/editor.rs", OpenMode::Permanent),
        open("Cargo.toml", OpenMode::Permanent),
        open("crates/glint-editor/src/element.rs", OpenMode::Permanent),
        open("crates/glint-editor/src/caret.rs", OpenMode::Preview),
    ]
}

fn with(mut a: Vec<Step>, b: Vec<Step>) -> Vec<Step> {
    a.extend(b);
    a
}

fn type_in_editor(text: &'static str) -> Step {
    ws(move |w, _, cx| {
        if let Some(item) = w.active_editor(cx) {
            let editor = item.read(cx).editor().clone();
            editor.update(cx, |e, cx| {
                e.go_to(1, 1, cx);
                e.handle_text_input(text, cx);
            });
        }
    })
}

fn main() -> Result<(), Box<dyn Error>> {
    let out_dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/qa-ux".into()),
    );
    let filter = std::env::args().nth(2);
    std::fs::create_dir_all(&out_dir)?;
    let sandbox = PathBuf::from(
        std::env::var_os("QA_SANDBOX").ok_or("set QA_SANDBOX to a private scratch folder")?,
    )
    .join(format!("qa-ux-{}", std::process::id()));
    std::fs::remove_dir_all(&sandbox).ok();
    std::fs::create_dir_all(sandbox.join("config"))?;
    std::fs::create_dir_all(sandbox.join("data"))?;
    // SAFETY: single-threaded at this point.
    unsafe {
        std::env::set_var("GLINT_CONFIG_DIR", sandbox.join("config"));
        std::env::set_var("GLINT_DATA_DIR", sandbox.join("data"));
    }
    let demo = make_demo_project(&sandbox.join("glint"))?;
    let clean = make_clean_project(&sandbox.join("clean-repo"))?;
    let nogit = sandbox.join("no-git");
    write(&nogit, "main.py", "print('hi')\n")?;
    write(&nogit, "notes.md", "# notes\n")?;
    let empty = sandbox.join("empty-folder");
    std::fs::create_dir_all(&empty)?;
    write_recent(&sandbox.join("data"), &demo)?;

    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(glint_app::AppAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
        glint_base::tools::register(
            ToolDescriptor::new(ToolId::Terminal, |ctx, window, cx| {
                let settings = ctx.settings.clone();
                Box::new(cx.new(|cx| {
                    TerminalTool::display_only(TERMINAL_OUTPUT.as_bytes(), &settings, window, cx)
                })) as Box<dyn glint_base::item::ItemHandle>
            }),
            cx,
        );
    });

    let scenes: Vec<Scene> = vec![
        // ---- CommandPopup states, via real keys ----
        sc(
            "p-goto-keys-noresults",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-p"),
                    typ("zzqxw"),
                ],
            ),
        ),
        sc(
            "p-help",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::GoTo, "?", window, cx)
                })],
            ),
        ),
        sc(
            "p-prefix-actions",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::GoTo, ">split", window, cx)
                })],
            ),
        ),
        sc(
            "p-ws-symbols",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::GoTo, "#Editor", window, cx)
                })],
            ),
        ),
        sc(
            "p-ws-symbols-empty",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::GoTo, "#", window, cx)
                })],
            ),
        ),
        sc(
            "p-search-empty-recent",
            with(
                open_std(),
                vec![
                    ws(|w, _, _| {
                        w.remember_search("visible_rows".into());
                        w.remember_search("caret".into());
                    }),
                    ws(|w, window, cx| w.toggle_popup(PopupMode::Search, "", window, cx)),
                ],
            ),
        ),
        sc(
            "p-search-noresults",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::Search, "zzqxwv", window, cx)
                })],
            ),
        ),
        sc(
            "p-search-badregex",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::Search, "(unclosed", window, cx)
                })],
            ),
        ),
        sc(
            "p-actions-noresults",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::Actions, "qqqzzz", window, cx)
                })],
            ),
        ),
        sc(
            "p-tools-query",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::Tools, "term", window, cx)
                })],
            ),
        ),
        sc(
            "p-tools-scrolled",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.toggle_popup(PopupMode::Tools, "", window, cx)),
                    press("down down down down down down down down down down"),
                ],
            ),
        ),
        sc(
            "p-line-out-of-range",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::GoTo, ":9999", window, cx)
                })],
            ),
        ),
        sc(
            "p-tab-cycle",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-p"),
                    typ("edit"),
                    press("ctrl-tab"),
                ],
            ),
        ),
        sc(
            "p-backspace-prefix",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-p"),
                    typ(">"),
                    press("backspace"),
                ],
            ),
        ),
        sc(
            "p-goto-hover-row",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.toggle_popup(PopupMode::GoTo, "", window, cx)),
                    hover(720., 245.),
                ],
            ),
        ),
        Scene {
            name: "p-goto-no-folder-actions",
            width: 1440.,
            height: 900.,
            root: Root::None,
            light: false,
            steps: vec![ws(|w, window, cx| {
                w.toggle_popup(PopupMode::Actions, "", window, cx)
            })],
        },
        Scene {
            name: "p-search-no-folder",
            width: 1440.,
            height: 900.,
            root: Root::None,
            light: false,
            steps: vec![ws(|w, window, cx| {
                w.toggle_popup(PopupMode::Search, "foo", window, cx)
            })],
        },
        // ---- verification flows (keyboard / mouse) ----
        sc(
            "v-active-maximize-terminal",
            with(
                open_std(),
                vec![
                    win(|window, _| window.activate_window()),
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("ctrl-`"),
                    win(|window, _| println!("window active: {}", window.is_window_active())),
                    press("cmd-shift-'"),
                ],
            ),
        ),
        sc(
            "v-maximize-terminal-keys",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("ctrl-`"),
                    press("cmd-shift-'"),
                ],
            ),
        ),
        sc(
            "v-maximize-files-click",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    click(80., 160.),
                    press("cmd-shift-'"),
                ],
            ),
        ),
        sc(
            "v-popup-arrows",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-p"),
                    press("down down"),
                ],
            ),
        ),
        sc(
            "v-popup-arrows-query",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-p"),
                    typ("rs"),
                    press("down down"),
                ],
            ),
        ),
        sc(
            "v-click-tools-arrows",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    click(211., 19.),
                    press("down down"),
                ],
            ),
        ),
        sc(
            "v-click-search-arrows",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    click(1352., 19.),
                    press("down down"),
                ],
            ),
        ),
        sc(
            "v-api-goto-arrows",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.toggle_popup(PopupMode::GoTo, "", window, cx)),
                    press("down down"),
                ],
            ),
        ),
        sc(
            "v-popup-ctrl-n",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-p"),
                    press("ctrl-n ctrl-n"),
                ],
            ),
        ),
        sc(
            "v-popup-escape",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-p"),
                    press("escape"),
                ],
            ),
        ),
        sc(
            "v-goto-enter",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-p"),
                    typ("README"),
                    press("enter"),
                ],
            ),
        ),
        sc(
            "v-line-enter",
            with(
                open_std(),
                vec![
                    open("crates/glint-editor/src/element.rs", OpenMode::Permanent),
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("ctrl-g"),
                    typ("12"),
                    press("enter"),
                ],
            ),
        ),
        sc(
            "v-tools-term-enter",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-shift-p"),
                    press("ctrl-tab"),
                    typ("term"),
                    press("enter"),
                ],
            ),
        ),
        sc(
            "v-cmd-w",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-w cmd-w"),
                ],
            ),
        ),
        sc(
            "v-esc-from-panel",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_tool(ToolId::Git, window, cx)),
                    press("escape"),
                ],
            ),
        ),
        sc(
            "v-files-keys",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_tool(ToolId::Files, window, cx)),
                    press("down down right"),
                ],
            ),
        ),
        sc(
            "v-shift-esc",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_tool(ToolId::Files, window, cx)),
                    press("shift-escape"),
                ],
            ),
        ),
        // ---- tabs ----
        Scene {
            light: true,
            ..sc(
                "tabs-states",
                with(
                    open_std(),
                    vec![
                        // dirty inactive tab: edit editor.rs then switch back to element.rs
                        open("crates/glint-editor/src/editor.rs", OpenMode::Permanent),
                        type_in_editor("// x\n"),
                        open("crates/glint-editor/src/element.rs", OpenMode::Permanent),
                        type_in_editor("// y\n"),
                        ws(|w, window, cx| w.focus_editor(window, cx)),
                    ],
                ),
            )
        },
        sc(
            "tabs-dirty-hover",
            with(
                open_std(),
                vec![
                    open("crates/glint-editor/src/element.rs", OpenMode::Permanent),
                    type_in_editor("// y\n"),
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    hover(620., 56.),
                ],
            ),
        ),
        sc(
            "tabs-hover-inactive",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    hover(380., 56.),
                ],
            ),
        ),
        sc(
            "tabs-overflow",
            with(
                open_std(),
                vec![
                    open("crates/glint-editor/src/lib.rs", OpenMode::Permanent),
                    open("crates/glint-theme/src/lib.rs", OpenMode::Permanent),
                    open("crates/glint-text/src/lib.rs", OpenMode::Permanent),
                    open("crates/glint-syntax/src/lib.rs", OpenMode::Permanent),
                    open(
                        "crates/glint-editor/src/a_really_long_module_name_for_tab_truncation_checks.rs",
                        OpenMode::Permanent,
                    ),
                    open("README.md", OpenMode::Permanent),
                    open("docs/DESIGN.md", OpenMode::Permanent),
                    open("rust-toolchain.toml", OpenMode::Permanent),
                    open("crates/glint-editor/src/editor.rs", OpenMode::Permanent),
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                ],
            ),
        ),
        sc(
            "tabs-overflow-split",
            with(
                open_std(),
                vec![
                    open("crates/glint-editor/src/lib.rs", OpenMode::Permanent),
                    open("README.md", OpenMode::Permanent),
                    open("docs/DESIGN.md", OpenMode::Permanent),
                    open("crates/glint-editor/src/editor.rs", OpenMode::Permanent),
                    ws(|w, window, cx| w.split(Direction::Right, window, cx)),
                    ws(|w, window, cx| w.toggle_dock(Dock::Right, window, cx)),
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                ],
            ),
        ),
        sc(
            "untitled",
            with(
                open_std(),
                vec![ws(|w, window, cx| w.new_untitled(window, cx)), typ("hello")],
            ),
        ),
        sc(
            "run-placeholder",
            with(
                open_std(),
                vec![ws(|w, window, cx| w.focus_tool(ToolId::Run, window, cx))],
            ),
        ),
        // ---- panels via keys ----
        sc(
            "keys-cmd-b-hide-left",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-b"),
                ],
            ),
        ),
        sc(
            "keys-cmd-j-bottom",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-j"),
                ],
            ),
        ),
        sc(
            "keys-alt-cmd-b-right",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("alt-cmd-b"),
                ],
            ),
        ),
        sc(
            "keys-cmd-backslash-split",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-\\"),
                ],
            ),
        ),
        sc(
            "keys-ctrl-backtick",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("ctrl-`"),
                ],
            ),
        ),
        sc(
            "keys-cmd-f",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-f"),
                    typ("zzz_nomatch"),
                ],
            ),
        ),
        sc(
            "keys-cmd-comma",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-,"),
                ],
            ),
        ),
        sc(
            "keys-shift-cmd-o",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-shift-o"),
                ],
            ),
        ),
        sc(
            "keys-ctrl-g",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("ctrl-g"),
                ],
            ),
        ),
        sc(
            "keys-cmd-t",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-t"),
                ],
            ),
        ),
        sc(
            "keys-shift-cmd-f",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    press("cmd-shift-f"),
                ],
            ),
        ),
        sc(
            "bottom-maximized",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.toggle_dock(Dock::Bottom, window, cx)),
                    ws(|w, window, cx| w.focus_tool(ToolId::Terminal, window, cx)),
                    ws(|w, window, cx| w.toggle_maximize(window, cx)),
                ],
            ),
        ),
        sc(
            "left-maximized",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_tool(ToolId::Files, window, cx)),
                    ws(|w, window, cx| w.toggle_maximize(window, cx)),
                ],
            ),
        ),
        sc("gutter-hover", with(open_std(), vec![hover(311., 400.)])),
        sc(
            "drag-tab-split-zone",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_editor(window, cx)),
                    win(|window, cx| {
                        let from = point(px(490.), px(56.));
                        window.dispatch_event(
                            PlatformInput::MouseDown(MouseDownEvent {
                                button: MouseButton::Left,
                                position: from,
                                modifiers: Modifiers::default(),
                                click_count: 1,
                                first_mouse: false,
                            }),
                            cx,
                        );
                        for (x, y) in [(500., 60.), (700., 200.), (1100., 400.), (1250., 450.)] {
                            window.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    position: point(px(x), px(y)),
                                    pressed_button: Some(MouseButton::Left),
                                    modifiers: Modifiers::default(),
                                }),
                                cx,
                            );
                            window.render_frame(cx);
                        }
                    }),
                ],
            ),
        ),
        Scene {
            name: "small-all-panels",
            width: 960.,
            height: 600.,
            root: Root::Demo,
            light: false,
            steps: with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_dock(Dock::Bottom, window, cx);
                    w.toggle_dock(Dock::Right, window, cx);
                    w.focus_editor(window, cx);
                })],
            ),
        },
        Scene {
            name: "tiny-window",
            width: 720.,
            height: 460.,
            root: Root::Demo,
            light: false,
            steps: with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_dock(Dock::Bottom, window, cx);
                    w.toggle_dock(Dock::Right, window, cx);
                    w.focus_editor(window, cx);
                })],
            ),
        },
        Scene {
            name: "small-popup",
            width: 960.,
            height: 600.,
            root: Root::Demo,
            light: false,
            steps: with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.toggle_popup(PopupMode::GoTo, "rs", window, cx)
                })],
            ),
        },
        Scene {
            name: "small-welcome",
            width: 960.,
            height: 600.,
            root: Root::None,
            light: true,
            steps: vec![],
        },
        Scene {
            name: "small-onboarding-import",
            width: 960.,
            height: 600.,
            root: Root::Demo,
            light: false,
            steps: {
                let home = sandbox.join("home");
                make_fake_home(&home)?;
                vec![ws(move |w, window, cx| {
                    w.show_onboarding(window, cx);
                    for item in w.items_of::<OnboardingItem>(cx) {
                        let home = home.clone();
                        item.update(cx, |item, cx| {
                            item.view().update(cx, |v, cx| {
                                v.detect(Some(&home), cx);
                                v.set_step(OnboardingStep::Import, cx);
                            })
                        });
                    }
                })]
            },
        },
        // ---- tools: empty / degraded states ----
        Scene {
            root: Root::Clean,
            light: true,
            ..sc(
                "git-clean",
                vec![ws(|w, window, cx| w.focus_tool(ToolId::Git, window, cx))],
            )
        },
        Scene {
            root: Root::NoGit,
            ..sc(
                "git-norepo",
                vec![ws(|w, window, cx| w.focus_tool(ToolId::Git, window, cx))],
            )
        },
        Scene {
            root: Root::Empty,
            ..sc("files-empty-folder", vec![])
        },
        sc(
            "problems-empty",
            with(
                open_std(),
                vec![ws(|w, window, cx| {
                    w.focus_tool(ToolId::Problems, window, cx)
                })],
            ),
        ),
        sc(
            "search-tool-noresults",
            with(
                open_std(),
                vec![ws(|w, window, cx| w.search_in_tool("zzqxwv", window, cx))],
            ),
        ),
        sc(
            "search-tool-empty",
            with(
                open_std(),
                vec![ws(|w, window, cx| w.focus_tool(ToolId::Search, window, cx))],
            ),
        ),
        sc(
            "structure-markdown",
            vec![
                open("README.md", OpenMode::Permanent),
                ws(|w, window, cx| {
                    w.toggle_dock(Dock::Right, window, cx);
                    w.focus_editor(window, cx);
                }),
            ],
        ),
        sc(
            "structure-filter-nomatch",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| {
                        w.toggle_dock(Dock::Right, window, cx);
                    }),
                    ws(|w, window, cx| w.focus_tool(ToolId::Structure, window, cx)),
                    typ("zzqx"),
                ],
            ),
        ),
        sc(
            "problems-filter-nomatch",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_tool(ToolId::Problems, window, cx)),
                    ws(|w, _, cx| {
                        let root = w.root(cx).unwrap_or_default();
                        for p in w.items_of::<ProblemsItem>(cx) {
                            let d = glint_tools::problems::Diagnostic {
                        path: root.join("crates/glint-editor/src/element.rs"),
                        range: glint_tools::TextPosition::new(3, 0)..glint_tools::TextPosition::new(3, 4),
                        severity: glint_tools::problems::Severity::Error,
                        message: "a very long diagnostic message that keeps going and going to see whether the problems row wraps, ellipsizes, or overflows the panel width at the default size".into(),
                        source: Some("rustc".into()), code: Some("E0001".into()) };
                            p.update(cx, |p, cx| {
                                p.tool().update(cx, |t, cx| t.set_diagnostics(vec![d], cx))
                            });
                        }
                    }),
                ],
            ),
        ),
        sc(
            "diff-untracked",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.focus_tool(ToolId::Git, window, cx)),
                    ws(|w, window, cx| {
                        let r = w.root(cx).unwrap_or_default();
                        w.open_diff(
                            &r.join("crates/glint-theme/src/tokens.rs"),
                            false,
                            glint_base::item::OpenMode::Permanent,
                            window,
                            cx,
                        );
                    }),
                ],
            ),
        ),
        sc(
            "settings-search",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.open_settings(window, cx)),
                    ws(|w, window, cx| {
                        for s in w.items_of::<SettingsItem>(cx) {
                            s.update(cx, |s, cx| {
                                s.view()
                                    .update(cx, |v, cx| v.set_search("font", window, cx))
                            });
                        }
                    }),
                ],
            ),
        ),
        sc(
            "settings-search-none",
            with(
                open_std(),
                vec![
                    ws(|w, window, cx| w.open_settings(window, cx)),
                    ws(|w, window, cx| {
                        for s in w.items_of::<SettingsItem>(cx) {
                            s.update(cx, |s, cx| {
                                s.view()
                                    .update(cx, |v, cx| v.set_search("zzqxw", window, cx))
                            });
                        }
                    }),
                ],
            ),
        ),
        sc(
            "settings-menu",
            with(
                open_std(),
                vec![ws(|w, _, cx| w.toggle_overlay(Overlay::SettingsMenu, cx))],
            ),
        ),
        sc(
            "workspace-menu",
            with(
                open_std(),
                vec![
                    hover(684., 19.),
                    win(|window, cx| {
                        window.dispatch_event(
                            PlatformInput::MouseDown(MouseDownEvent {
                                button: MouseButton::Left,
                                position: point(px(660.), px(19.)),
                                modifiers: Modifiers::default(),
                                click_count: 1,
                                first_mouse: false,
                            }),
                            cx,
                        );
                        window.dispatch_event(
                            PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
                                button: MouseButton::Left,
                                position: point(px(660.), px(19.)),
                                modifiers: Modifiers::default(),
                                click_count: 1,
                            }),
                            cx,
                        );
                    }),
                ],
            ),
        ),
        sc(
            "titlebar-hover-run",
            with(open_std(), vec![hover(1320., 19.)]),
        ),
        sc(
            "notif-long",
            with(
                open_std(),
                vec![ws(|w, _, cx| {
                    w.notify(Notification::error("Cannot push to origin/feature/a-very-long-branch-name-that-keeps-going").message("remote: Permission to someone/some-repository-name.git denied to user. fatal: unable to access 'https://example.invalid/some/very/long/path.git/': The requested URL returned error: 403"), cx);
                    for i in 0..4 {
                        w.notify(Notification::info(format!("Info {i}")), cx);
                    }
                })],
            ),
        ),
        Scene {
            light: true,
            ..sc(
                "light-popup-goto",
                with(
                    open_std(),
                    vec![ws(|w, window, cx| {
                        w.toggle_popup(PopupMode::GoTo, "edrs", window, cx)
                    })],
                ),
            )
        },
        Scene {
            light: true,
            ..sc(
                "light-notifications",
                with(
                    open_std(),
                    vec![ws(|w, _, cx| {
                        w.notify(Notification::success("Switched to main"), cx);
                        w.notify(
                            Notification::warning("settings.json has warnings")
                                .message("3:5: unknown setting"),
                            cx,
                        );
                    })],
                ),
            )
        },
        Scene {
            light: true,
            root: Root::Demo,
            width: 960.,
            height: 600.,
            name: "light-empty-editor",
            steps: vec![],
        },
    ];

    for appearance in ["dark", "light"] {
        cx.update(|cx| -> Result<(), Box<dyn Error>> {
            let mut theme = if appearance == "dark" {
                Theme::dark()
            } else {
                Theme::light()
            };
            theme.motion.animations = false;
            glint_theme::set_theme(theme, cx);
            Ok(())
        })?;
        for scene in &scenes {
            if filter.as_deref().is_some_and(|f| !scene.name.contains(f)) {
                continue;
            }
            if appearance == "light" && !scene.light {
                continue;
            }
            let root = match scene.root {
                Root::None => None,
                Root::Demo => Some(demo.clone()),
                Root::Clean => Some(clean.clone()),
                Root::NoGit => Some(nogit.clone()),
                Root::Empty => Some(empty.clone()),
            };
            let path = out_dir.join(format!("{}-{appearance}.png", scene.name));
            match render_scene(&mut cx, scene, root, &path) {
                Ok(()) => println!("saved {}", path.display()),
                Err(e) => println!("FAILED {}: {e}", scene.name),
            }
            // Scenes share the demo project: undo working-tree edits.
            std::fs::write(
                demo.join("crates/glint-editor/src/element.rs"),
                element_worktree(),
            )
            .ok();
        }
    }
    std::fs::remove_dir_all(&sandbox).ok();
    Ok(())
}

fn render_scene(
    cx: &mut HeadlessAppContext,
    scene: &Scene,
    root: Option<PathBuf>,
    path: &Path,
) -> Result<(), Box<dyn Error>> {
    let options = WorkspaceOptions {
        watch: false,
        persist: false,
        fake_traffic_lights: true,
        chrome: None,
        animate: false,
        first_run: false,
    };
    let (handle, workspace): (AnyWindowHandle, Entity<Workspace>) =
        glint_ui::testing::open_headless_window(
            cx,
            size(px(scene.width), px(scene.height)),
            |window, cx| cx.new(|cx| Workspace::new(root.clone(), options, window, cx)),
        )?;
    settle(cx, handle)?;
    let index = cx.update(|cx| {
        workspace
            .read(cx)
            .project()
            .map(|p| p.read(cx).index().clone())
    });
    if let Some(index) = index {
        index.wait_ready(Duration::from_secs(5));
    }
    settle(cx, handle)?;
    for step in &scene.steps {
        cx.update_window(handle, |_, window, cx| step(&workspace, window, cx))?;
        settle(cx, handle)?;
    }
    for _ in 0..20 {
        cx.advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    let image = cx.capture_screenshot(handle)?;
    image.save(path)?;
    cx.update_window(handle, |_, window, _| window.remove_window())?;
    cx.run_until_parked();
    Ok(())
}

fn settle(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> Result<(), Box<dyn Error>> {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    }
    Ok(())
}

// ----- demo projects -----

fn write(root: &Path, rel: &str, text: &str) -> std::io::Result<()> {
    let path = root.join(rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

fn git(root: &Path, args: &[&str]) -> std::io::Result<()> {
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
        // No global configuration: the file that is always empty (Windows' is `nul`).
        .env(
            "GIT_CONFIG_GLOBAL",
            glint_platform::Platform::native().pick3("/dev/null", "nul", "/dev/null"),
        )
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

fn make_clean_project(root: &Path) -> std::io::Result<PathBuf> {
    write(
        root,
        "src/main.rs",
        "fn main() {\n    println!(\"hi\");\n}\n",
    )?;
    write(root, "Cargo.toml", "[package]\nname = \"clean\"\n")?;
    git(root, &["init", "-q"])?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "Initial commit"])?;
    Ok(root.to_path_buf())
}

fn make_demo_project(root: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    write(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[profile.dev]\nopt-level = 1\n",
    )?;
    write(
        root,
        "rust-toolchain.toml",
        "[toolchain]\nchannel = \"1.100.0\"\n",
    )?;
    write(root, ".gitignore", "/target\n")?;
    write(
        root,
        "README.md",
        "# glint\n\nA fast native IDE.\n\n## Build\n\nRun `cargo run`.\n",
    )?;
    write(
        root,
        "docs/DESIGN.md",
        "# Design\n\nshadcn visuals, Fleet layout.\n",
    )?;
    write(
        root,
        "crates/glint-editor/src/lib.rs",
        "//! The editor.\n\nmod caret;\nmod editor;\nmod element;\n",
    )?;
    write(root, "crates/glint-editor/src/editor.rs", EDITOR_RS)?;
    write(root, "crates/glint-editor/src/element.rs", ELEMENT_RS)?;
    write(
        root,
        "crates/glint-editor/src/caret.rs",
        "/// Caret blink and glide.\npub struct Caret {\n    pub visible: bool,\n}\n",
    )?;
    write(
        root,
        "crates/glint-editor/src/a_really_long_module_name_for_tab_truncation_checks.rs",
        "pub fn f() {}\n",
    )?;
    for name in ["glint-syntax", "glint-text", "glint-theme"] {
        write(
            root,
            &format!("crates/{name}/src/lib.rs"),
            "//! Placeholder.\npub fn placeholder() {}\n",
        )?;
    }
    git(root, &["init", "-q"])?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "Initial commit"])?;
    git(root, &["branch", "feature/islands"])?;
    write(
        root,
        "crates/glint-editor/src/element.rs",
        &element_worktree(),
    )?;
    write(
        root,
        "crates/glint-theme/src/tokens.rs",
        "pub const RADIUS: f32 = 10.0;\n",
    )?;
    Ok(root.to_path_buf())
}

fn element_worktree() -> String {
    ELEMENT_RS
        .replace(
            "    style: EditorStyle,\n",
            "    style: EditorStyle,\n    glide: Glide,\n",
        )
        .replace("as usize + 1;", "as usize + 2;")
}

fn make_fake_home(home: &Path) -> std::io::Result<()> {
    let code = "Library/Application Support/Code/User";
    write(
        home,
        &format!("{code}/settings.json"),
        "{\n  \"editor.fontSize\": 14,\n  \"editor.tabSize\": 2,\n  \"workbench.colorTheme\": \"One Dark Pro\"\n}",
    )?;
    write(
        home,
        &format!("{code}/keybindings.json"),
        "[\n  { \"key\": \"cmd+d\", \"command\": \"editor.action.copyLinesDownAction\" }\n]",
    )
}

fn write_recent(data: &Path, project: &Path) -> std::io::Result<()> {
    let now = glint_base::persistence::now_secs();
    let entries = serde_json::json!([
        { "path": project, "name": "glint", "branch": "main", "opened_at": now },
        { "path": "/Users/me/Projects/map-viewer", "name": "map-viewer", "branch": "main", "opened_at": now - 86_400 },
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
}

impl Editor {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), selections: vec![0..0] }
    }
}
"#;

const ELEMENT_RS: &str = r#"use gpui::{Bounds, Entity, Pixels, Window};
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
}
"#;
