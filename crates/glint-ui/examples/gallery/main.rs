//! Headless gallery: renders every glint-ui component, a FleetMain-style
//! window and the ⌘K popup over it to PNG files (dark + light).
//!
//!   cargo run -p glint-ui --example gallery -- <out-dir> [scene-filter]
//!
//! Uses GPUI's offscreen renderer (macOS and Linux): no visible window, no Screen
//! Recording permission. Output is 2× scale.

mod code;

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;

use glint_kit::badge::Badge;
use glint_kit::button::{Button, ButtonSize};
use glint_kit::checkbox::Checkbox;
use glint_kit::input::Input;
use glint_kit::switch::Switch;
use glint_kit::tabs::{TabsList, TabsTrigger, TabsVariant};
use glint_theme::Theme;
use glint_ui::picker::DemoLeading;
use glint_ui::picker::{
    CodeLine, CodePreview, DemoDelegate, DemoItem, KeyHint, Picker, PickerOverlay,
};
use glint_ui::style::sizes;
use glint_ui::*;
use gpui_kit::base::input::InputState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, FontWeight, HeadlessAppContext, Hsla, IntoElement,
    ParentElement, Render, SharedString, Styled, StyledText, Window, div, point,
    prelude::FluentBuilder as _, px, size,
};

type RenderFn = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type Builder = fn(&mut Window, &mut App) -> RenderFn;

struct Scene {
    name: &'static str,
    width: f32,
    height: f32,
    build: Builder,
}

struct SceneView {
    render: RenderFn,
}

impl Render for SceneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.render)(window, cx)
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let out_dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/glint-ui-gallery".to_string()),
    );
    let filter = std::env::args().nth(2);
    std::fs::create_dir_all(&out_dir)?;

    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(glint_ui::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(gpui_kit::init);
    cx.update(glint_theme::init);
    cx.update(glint_ui::init);

    let scenes = [
        Scene {
            name: "kit",
            width: 900.,
            height: 360.,
            build: kit_scene,
        },
        Scene {
            name: "controls",
            width: 1000.,
            height: 500.,
            build: controls_scene,
        },
        Scene {
            name: "islands",
            width: 1200.,
            height: 440.,
            build: islands_scene,
        },
        // Selection and hover states at fixed places, for the hover shots below.
        Scene {
            name: "tab-states",
            width: 760.,
            height: 120.,
            build: tab_states_scene,
        },
        Scene {
            name: "tree",
            width: 380.,
            height: 600.,
            build: tree_scene,
        },
        Scene {
            name: "bars",
            width: 1200.,
            height: 150.,
            build: bars_scene,
        },
        Scene {
            name: "picker",
            width: 800.,
            height: 440.,
            build: picker_scene,
        },
        Scene {
            name: "picker-groups",
            width: 800.,
            height: 440.,
            build: picker_groups_scene,
        },
        Scene {
            name: "window",
            width: 1440.,
            height: 900.,
            build: window_scene,
        },
        Scene {
            name: "window-goto",
            width: 1440.,
            height: 900.,
            build: window_goto_scene,
        },
        // A short window: the popup must stop above the bottom edge and the
        // result list shrinks (and scrolls) instead.
        Scene {
            name: "goto-short",
            width: 1000.,
            height: 480.,
            build: window_goto_scene,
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
            let path = out_dir.join(format!("{}-{appearance}.png", scene.name));
            render_scene(&mut cx, scene, &path, None)?;
            println!("saved {}", path.display());
            // The same scene with the pointer over one element (real hover).
            for (name, suffix, x, y) in HOVER_SHOTS {
                if *name == scene.name {
                    let path = out_dir.join(format!("{}-{suffix}-{appearance}.png", scene.name));
                    render_scene(&mut cx, scene, &path, Some((*x, *y)))?;
                    println!("saved {}", path.display());
                }
            }
        }
    }
    Ok(())
}

/// Scenes captured again with the pointer at (x, y): scene, file suffix, x, y.
const HOVER_SHOTS: &[(&str, &str, f32, f32)] = &[
    ("tab-states", "hover-inactive", 40., 33.),
    ("tab-states", "hover-active", 190., 33.),
    ("tab-states", "hover-focused", 345., 33.),
    ("tab-states", "hover-row", 560., 33.),
];

fn render_scene(
    cx: &mut HeadlessAppContext,
    scene: &Scene,
    path: &PathBuf,
    pointer: Option<(f32, f32)>,
) -> Result<(), Box<dyn Error>> {
    let build = scene.build;
    let (handle, _) = glint_ui::testing::open_headless_window(
        cx,
        size(px(scene.width), px(scene.height)),
        |window, cx| {
            let render = build(window, cx);
            cx.new(|_| SceneView { render })
        },
    )?;
    // Two frames: the first lays out entities created by the builder (focus,
    // inputs), the second is what we capture.
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    if let Some((x, y)) = pointer {
        // Hover styles follow the hit test of the last frame: move, then draw.
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                    position: point(px(x), px(y)),
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
            window.render_frame(cx);
        })?;
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))?;
    }
    let image = cx.capture_screenshot(handle)?;
    image.save(path)?;
    cx.update_window(handle, |_, window, _| window.remove_window())?;
    Ok(())
}

fn theme(cx: &App) -> &Theme {
    glint_theme::theme(cx)
}

/// A labelled gallery section.
fn section(title: &'static str, cx: &App) -> gpui_kit::Div {
    let t = theme(cx);
    div().flex().flex_col().gap(px(10.)).child(
        div()
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.faint)
            .child(title),
    )
}

fn row() -> gpui_kit::Div {
    div().flex().items_center().gap(px(10.))
}

fn page(cx: &App) -> gpui_kit::Div {
    let t = theme(cx);
    div()
        .size_full()
        .p(px(24.))
        .flex()
        .flex_col()
        .gap(px(22.))
        .bg(t.surface.canvas)
        .font_family(t.font.ui_family.clone())
        .text_size(t.font.ui_size)
        .text_color(t.text.primary)
}

// ---------------------------------------------------------------- scenes ----

fn kit_scene(window: &mut Window, cx: &mut App) -> RenderFn {
    let empty = cx.new(|cx| InputState::new(window, cx).placeholder("Commit message…"));
    let filled = cx.new(|cx| InputState::new(window, cx).default_value("editor: smooth caret"));
    let focused = cx.new(|cx| InputState::new(window, cx).default_value("focused input"));
    let handle = gpui_kit::Focusable::focus_handle(focused.read(cx), cx);
    window.focus(&handle, cx);
    Box::new(move |_, cx| {
        let t = theme(cx);
        page(cx)
            .child(
                div()
                    .text_size(t.font.ui_size_lg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("GPUI Kit through the Glint theme bridge"),
            )
            .child(
                section("Button", cx).child(
                    row()
                        .child(
                            Button::new("primary")
                                .primary()
                                .icon(IconName::Check)
                                .label("Commit"),
                        )
                        .child(Button::new("secondary").secondary().label("Secondary"))
                        .child(Button::new("outline").outline().label("Outline"))
                        .child(Button::new("ghost").ghost().label("Ghost"))
                        .child(Button::new("danger").danger().label("Delete"))
                        .child(
                            Button::new("icon")
                                .size(ButtonSize::Icon)
                                .outline()
                                .icon(IconName::Search),
                        )
                        .child(Button::new("small").primary().small().label("Small")),
                ),
            )
            .child(
                section("Input", cx).child(
                    row()
                        .child(div().w(px(260.)).child(Input::new(&empty)))
                        .child(div().w(px(260.)).child(Input::new(&filled)))
                        .child(div().w(px(260.)).child(Input::new(&focused))),
                ),
            )
            .child(
                section("Tabs · Switch · Checkbox · Tag", cx).child(
                    row()
                        .gap(px(18.))
                        .child(
                            TabsList::new("seg")
                                .child(TabsTrigger::new("files").active(true).child("Files"))
                                .child(TabsTrigger::new("symbols").child("Symbols"))
                                .child(TabsTrigger::new("commands").child("Commands")),
                        )
                        .child(
                            TabsList::new("line")
                                .variant(TabsVariant::Line)
                                .child(TabsTrigger::new("editor").child("editor.rs"))
                                .child(
                                    TabsTrigger::new("element").active(true).child("element.rs"),
                                ),
                        ),
                ),
            )
            .child(
                row()
                    .gap(px(18.))
                    .child(Switch::new("sw-on").checked(true).label("Autosave"))
                    .child(Switch::new("sw-off").checked(false).label("Format on save"))
                    .child(Checkbox::new("cb").checked(true).label("Trim whitespace"))
                    .child(Badge::new().child("rust"))
                    .child(Badge::new().outline().child("main")),
            )
            .into_any_element()
    })
}

#[allow(clippy::single_range_in_vec_init)]
fn controls_scene(_: &mut Window, _: &mut App) -> RenderFn {
    Box::new(|_, cx| {
        let t = theme(cx).clone();
        page(cx)
            .child(
                section(
                    "IconButton: panel closed · open · accent · indicator · disabled",
                    cx,
                )
                .child(
                    row()
                        .gap(px(6.))
                        .child(IconButton::panel_toggle("b1", PanelSide::Left, false))
                        .child(IconButton::panel_toggle("b2", PanelSide::Left, true))
                        .child(IconButton::new("b3", IconName::Zap).accent(true))
                        .child(IconButton::new("b4", IconName::Bell).indicator(true))
                        .child(IconButton::new("b5", IconName::Play).disabled(true))
                        .child(IconButton::new("b6", IconName::Settings))
                        .child(IconButton::new("b7", IconName::Search)),
                ),
            )
            .child(
                section("Kbd · KeyChord · Chip · SegmentedControl", cx).child(
                    row()
                        .gap(px(14.))
                        .child(Kbd::keystroke("cmd-k"))
                        .child(Kbd::keystroke("cmd-shift-p"))
                        .child(Kbd::keystroke("cmd-enter"))
                        .child(Kbd::new("esc"))
                        .child(KeyChord::new("shift-cmd-g"))
                        .child(Chip::new("▲ 2").tone(Tone::Warning))
                        .child(Chip::new("✓ 0"))
                        .child(Chip::new("● 1").tone(Tone::Error))
                        .child(Chip::new("↑1").tone(Tone::Accent))
                        .child(
                            SegmentedControl::new("seg", ["line", "block", "underline"])
                                .selected(0),
                        ),
                ),
            )
            .child(
                section("KindBadge", cx).child(div().flex().flex_wrap().gap(px(10.)).children(
                    SymbolKind::ALL.into_iter().map(|kind| {
                        row()
                            .gap(px(6.))
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(KindBadge::new(kind))
                            .child(format!("{kind:?}"))
                    }),
                )),
            )
            .child(
                section("FileIcon", cx).child(
                    div().flex().flex_wrap().gap(px(12.)).children(
                        [
                            "main.rs",
                            "app.ts",
                            "index.js",
                            "main.py",
                            "main.go",
                            "lib.c",
                            "lib.cpp",
                            "init.lua",
                            "README.md",
                            "package.json",
                            "Cargo.toml",
                            "ci.yml",
                            "index.html",
                            "app.css",
                            "build.sh",
                            "Cargo.lock",
                            ".gitignore",
                            "LICENSE",
                        ]
                        .into_iter()
                        .map(|name| {
                            row()
                                .gap(px(6.))
                                .text_size(t.font.ui_size)
                                .text_color(t.text.secondary)
                                .child(FileIcon::for_path(name))
                                .child(name)
                        })
                        .chain([row()
                            .gap(px(6.))
                            .text_color(t.text.secondary)
                            .child(FileIcon::folder(false))
                            .child("src")
                            .child(FileIcon::folder(true))
                            .child("crates")]),
                    ),
                ),
            )
            .child(
                section("HighlightedLabel: text · fill", cx).child(
                    row()
                        .gap(px(24.))
                        .child(HighlightedLabel::from_char_indices(
                            "element.rs",
                            &[0, 1, 2, 8, 9],
                        ))
                        .child(HighlightedLabel::from_char_indices(
                            "ease_out_cubic",
                            &[0, 1],
                        ))
                        .child(
                            HighlightedLabel::new(
                                "let rows = self.visible_rows(bounds);",
                                vec![16..28],
                            )
                            .match_style(MatchStyle::Fill)
                            .color(t.text.secondary),
                        ),
                ),
            )
            .into_any_element()
    })
}

fn code_line(number: usize, text: &str, t: &Theme) -> CodeLine {
    CodeLine {
        number,
        text: SharedString::from(text.to_string()),
        spans: code::highlight(text, t),
    }
}

/// Island tabs and a tree row at fixed places (the hover shots point at them): an
/// inactive tab, the active tab of an unfocused island, the active tab of the
/// focused island, a selected tree row.
fn tab_states_scene(_: &mut Window, _: &mut App) -> RenderFn {
    Box::new(|_, cx| {
        let t = theme(cx).clone();
        let at = |x: f32, child: AnyElement| {
            div()
                .absolute()
                .left(px(x))
                .top(px(20.))
                .child(child)
                .into_any_element()
        };
        let label = |x: f32, text: &'static str| {
            div()
                .absolute()
                .left(px(x))
                .top(px(60.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(text)
                .into_any_element()
        };
        div()
            .size_full()
            .relative()
            .bg(t.surface.panel)
            .font_family(t.font.ui_family.clone())
            .child(at(
                20.,
                IslandTab::new("s-files", "Files").into_any_element(),
            ))
            .child(label(20., "inactive"))
            .child(at(
                170.,
                IslandTab::new("s-git", "Git")
                    .selected(true)
                    .into_any_element(),
            ))
            .child(label(150., "active"))
            .child(at(
                320.,
                IslandTab::new("s-term", "Terminal")
                    .lucide(IconName::Terminal)
                    .selected(true)
                    .focused(true)
                    .into_any_element(),
            ))
            .child(label(300., "focused island"))
            .child(
                div()
                    .absolute()
                    .left(px(480.))
                    .top(px(20.))
                    .w(px(260.))
                    .child(TreeRow::file("s-row", "element.rs", 0).selected(true))
                    .into_any_element(),
            )
            .child(label(490., "selected row"))
            .into_any_element()
    })
}

fn islands_scene(_: &mut Window, _: &mut App) -> RenderFn {
    Box::new(|_, cx| {
        let t = theme(cx).clone();
        div()
            .size_full()
            .p(t.space.panel_gap)
            .flex()
            .gap(t.space.panel_gap)
            .bg(t.surface.canvas)
            .font_family(t.font.ui_family.clone())
            .child(
                Island::new("editor")
                    .flex_1()
                    .focused(true)
                    .tab(
                        IslandTab::new("t1", "element.rs")
                            .icon(FileIcon::for_path("element.rs"))
                            .selected(true)
                            .closable(true),
                    )
                    .tab(
                        IslandTab::new("t2", "editor.rs")
                            .icon(FileIcon::for_path("editor.rs"))
                            .dirty(true)
                            .closable(true),
                    )
                    .tab(
                        IslandTab::new("t3", "Cargo.toml")
                            .icon(FileIcon::for_path("Cargo.toml"))
                            .closable(true),
                    )
                    .show_add(true)
                    .header_end(
                        row()
                            .gap(px(6.))
                            .child(Chip::new("▲ 2").tone(Tone::Warning))
                            .child(Chip::new("✓ 0")),
                    )
                    .child(div().p(px(8.)).child(CodePreview::new(
                        vec![
                            code_line(10, "impl EditorElement {", &t),
                            code_line(11, "    pub fn new(editor: &Entity<Editor>) -> Self {", &t),
                            code_line(12, "        let style = EditorStyle::from_theme(cx);", &t),
                            code_line(13, "        Self { editor: editor.clone(), style }", &t),
                            code_line(14, "    }", &t),
                        ],
                        Some(12),
                    ))),
            )
            .child(
                Island::new("tools")
                    .w(px(300.))
                    .tab(IslandTab::new("files", "Files"))
                    .tab(IslandTab::new("search", "Search"))
                    .tab(
                        IslandTab::new("git", "Git")
                            .badge("4", Tone::Accent)
                            .selected(true),
                    )
                    .show_add(true)
                    .child(
                        div()
                            .pt(px(2.))
                            .child(
                                TreeRow::file("a", "element.rs", 0)
                                    .git(GitStatus::Modified)
                                    .selected(true),
                            )
                            .child(TreeRow::file("b", "caret.rs", 0).git(GitStatus::Added))
                            .child(TreeRow::file("c", "editor.rs", 0).git(GitStatus::Modified))
                            .child(TreeRow::file("d", "Cargo.toml", 0).git(GitStatus::Modified)),
                    ),
            )
            .child(
                Island::new("empty")
                    .w(px(340.))
                    .tab(
                        IslandTab::new("term", "Terminal")
                            .lucide(IconName::Terminal)
                            .selected(true),
                    )
                    .tab(IslandTab::new("problems", "Problems").badge("2", Tone::Warning))
                    .show_add(true)
                    .child(
                        EmptyState::new("No open editors")
                            .icon(IconName::Files)
                            .description("Open a file from the tree or jump anywhere.")
                            .action_hint("go-to", "Go to file", Some("cmd-p".into()), |_, _, _| {})
                            .action_hint("everywhere", "Search everywhere", None, |_, _, _| {})
                            .hint("Commands", "cmd-shift-p"),
                    ),
            )
            .into_any_element()
    })
}

fn files_tree(selected: bool) -> Vec<AnyElement> {
    vec![
        TreeRow::header("root", "glint").into_any_element(),
        TreeRow::dir("crates", "crates", 0)
            .expanded(true)
            .into_any_element(),
        TreeRow::dir("editor", "glint-editor", 1)
            .expanded(true)
            .git(GitStatus::Modified)
            .into_any_element(),
        TreeRow::dir("src", "src", 2)
            .expanded(true)
            .into_any_element(),
        TreeRow::file("element", "element.rs", 3)
            .git(GitStatus::Modified)
            .selected(selected)
            .into_any_element(),
        TreeRow::file("editor-rs", "editor.rs", 3)
            .git(GitStatus::Modified)
            .into_any_element(),
        TreeRow::file("caret", "caret.rs", 3)
            .git(GitStatus::Untracked)
            .into_any_element(),
        TreeRow::file("lib", "lib.rs", 3).into_any_element(),
        TreeRow::file("cargo", "Cargo.toml", 2).into_any_element(),
        TreeRow::dir("project", "glint-project", 1).into_any_element(),
        TreeRow::dir("syntax", "glint-syntax", 1).into_any_element(),
        TreeRow::dir("terminal", "glint-terminal", 1).into_any_element(),
        TreeRow::dir("text", "glint-text", 1).into_any_element(),
        TreeRow::dir("theme", "glint-theme", 1)
            .git(GitStatus::Untracked)
            .into_any_element(),
        TreeRow::dir("docs", "docs", 0).into_any_element(),
        TreeRow::file("gitignore", ".gitignore", 0)
            .git(GitStatus::Ignored)
            .into_any_element(),
        TreeRow::file("lock", "Cargo.lock", 0).into_any_element(),
        TreeRow::file("toml", "Cargo.toml", 0)
            .git(GitStatus::Modified)
            .into_any_element(),
        TreeRow::file("toolchain", "rust-toolchain.toml", 0).into_any_element(),
    ]
}

fn tree_scene(_: &mut Window, _: &mut App) -> RenderFn {
    Box::new(|_, cx| {
        let t = theme(cx).clone();
        div()
            .size_full()
            .p(t.space.panel_gap)
            .flex()
            .bg(t.surface.canvas)
            .child(
                Island::new("files")
                    .flex_1()
                    .tab(IslandTab::new("files", "Files").selected(true))
                    .tab(IslandTab::new("search", "Search"))
                    .tab(IslandTab::new("git", "Git").badge("4", Tone::Accent))
                    .show_add(true)
                    .child(div().pt(px(2.)).children(files_tree(true))),
            )
            .into_any_element()
    })
}

/// Placeholder for the macOS traffic lights (drawn by the OS in the real app).
/// The colors are the system's, not theme tokens, and only appear in shots.
fn traffic_lights() -> impl IntoElement {
    let light = |hex: u32| {
        div()
            .size(px(12.))
            .rounded_full()
            .bg(Hsla::from(gpui_kit::rgb(hex)))
    };
    div()
        .flex()
        .flex_none()
        .gap(px(8.))
        .mr(sizes::TRAFFIC_LIGHT_TRAILING - px(4.))
        .child(light(0xFF5F57))
        .child(light(0xFEBC2E))
        .child(light(0x28C840))
}

fn title_bar() -> TitleBar {
    TitleBar::new()
        .traffic_light_space(false)
        .left(traffic_lights())
        .left(IconButton::panel_toggle("left", PanelSide::Left, true).tooltip("Left panel ⌘B"))
        .left(IconButton::panel_toggle("bottom", PanelSide::Bottom, true))
        .left(IconButton::panel_toggle("right", PanelSide::Right, true))
        .left(TitleBar::separator())
        .left(IconButton::new("tools", IconName::LayoutGrid))
        .center(WorkspaceTitle::new("glint").branch("main").sync("↑2"))
        .right(IconButton::new("smart", IconName::Zap).accent(true))
        .right(IconButton::new("run", IconName::Play))
        .right(IconButton::new("search", IconName::Search))
        .right(IconButton::new("bell", IconName::Bell).indicator(true))
        .right(IconButton::new("settings", IconName::Settings))
}

fn info_bar() -> InfoBar {
    InfoBar::new()
        .left(
            Breadcrumbs::new(["crates", "glint-editor", "src", "element.rs"])
                .symbols(["impl EditorElement", "paint_carets"]),
        )
        .item(InfoItem::new("25:52"))
        .item(InfoItem::new("UTF-8"))
        .item(InfoItem::new("LF"))
        .item(InfoItem::new("Rust").emphasized())
        .item(InfoItem::new("rust-analyzer").dot(Tone::Success))
}

fn bars_scene(_: &mut Window, _: &mut App) -> RenderFn {
    Box::new(|_, cx| {
        let t = theme(cx).clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .bg(t.surface.canvas)
            .child(title_bar())
            .child(
                div()
                    .mx(px(16.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child("TitleBar (top) · InfoBar (bottom)"),
            )
            .child(info_bar())
            .into_any_element()
    })
}

fn demo_delegate(t: &Theme) -> DemoDelegate {
    let preview = vec![
        code_line(14, "    }", t),
        code_line(15, "", t),
        code_line(
            16,
            "    fn visible_rows(&self, bounds: Bounds<Pixels>, scroll_y: f32) -> Range<usize> {",
            t,
        ),
        code_line(17, "        let line_height = self.style.line_height.0;", t),
        code_line(
            18,
            "        let first = (scroll_y / line_height).floor() as usize;",
            t,
        ),
        code_line(19, "        // …", t),
    ];
    let crumbs = [
        "crates",
        "glint-editor",
        "src",
        "element.rs",
        "EditorElement",
    ];
    let files = [
        "crates/glint-editor/src/element.rs",
        "crates/glint-editor/src/editor.rs",
        "crates/glint-editor/src/caret.rs",
        "crates/glint-editor/src/lib.rs",
        "crates/glint-editor/Cargo.toml",
        "crates/glint-ui/src/picker.rs",
        "crates/glint-ui/src/island.rs",
        "crates/glint-theme/src/lib.rs",
        "docs/DESIGN.md",
        "Cargo.toml",
        ".gitignore",
    ];
    // Group headings show while the query is empty (Fleet: RECENT, SYMBOLS, FILES).
    let mut goto = vec![DemoItem::heading("Recent")];
    goto.extend(files[..2].iter().map(|p| DemoItem::file(p)));
    goto.push(DemoItem::heading("Symbols"));
    goto.push(
        DemoItem::new("EditorElement")
            .leading(DemoLeading::Symbol(SymbolKind::Struct))
            .detail("glint-editor::element")
            .location("element.rs:8"),
    );
    goto.push(
        DemoItem::new("visible_rows")
            .leading(DemoLeading::Symbol(SymbolKind::Method))
            .detail("impl EditorElement")
            .location("element.rs:16"),
    );
    goto.push(DemoItem::heading("Files"));
    goto.extend(files[2..].iter().map(|p| DemoItem::file(p)));
    let actions = vec![
        DemoItem::new("Go to File")
            .keystroke("cmd-p")
            .leading(DemoLeading::Icon(IconName::Files)),
        DemoItem::new("Toggle Line Comment")
            .keystroke("cmd-/")
            .leading(DemoLeading::Icon(IconName::Code)),
        DemoItem::new("Format Document")
            .keystroke("shift-alt-f")
            .leading(DemoLeading::Icon(IconName::Wrench)),
        DemoItem::new("Toggle Terminal")
            .keystroke("ctrl-`")
            .leading(DemoLeading::Icon(IconName::Terminal)),
        DemoItem::new("Open Settings (JSON)")
            .keystroke("cmd-,")
            .leading(DemoLeading::Icon(IconName::Settings)),
    ];
    let tools = vec![
        DemoItem::new("Files").leading(DemoLeading::Icon(IconName::Files)),
        DemoItem::new("Git").leading(DemoLeading::Icon(IconName::GitBranch)),
        DemoItem::new("Structure").leading(DemoLeading::Icon(IconName::ListTree)),
        DemoItem::new("Terminal").leading(DemoLeading::Icon(IconName::Terminal)),
    ];
    let hit = |text: &str, location: &str| {
        DemoItem::new(text.to_string())
            .location(location.to_string())
            .breadcrumbs(crumbs)
    };
    let hits = vec![
        hit(
            "fn visible_rows(&self, bounds: Bounds<Pixels>, scroll_y: f32)",
            "element.rs:16",
        )
        .preview(preview.clone(), Some(16)),
        hit(
            "let rows = self.visible_rows(bounds, scroll.y);",
            "element.rs:88",
        )
        .preview(preview.clone(), Some(16)),
        hit(
            "for row in self.visible_rows(bounds, 0.0) {",
            "element.rs:131",
        )
        .preview(preview.clone(), Some(16)),
        hit(
            "/// Uses visible_rows to shape only what is on screen.",
            "editor.rs:42",
        )
        .preview(preview, Some(16)),
    ];
    DemoDelegate::new()
        .mode("Go to", "Go to file, symbol or line", goto)
        .mode("Actions", "Run an action", actions)
        .mode("Tools", "Open a tool", tools)
        .text_mode("Text search", "Search text in the project", hits)
        .filter("In folder:", "crates/", None)
        .filter("Mask:", "*.rs", Some(px(240.)))
        .status_format(|matches, files| format!("{matches} matches in {files} files · 3 ms").into())
        .hints(vec![
            KeyHint::new("enter", "open"),
            KeyHint::new("secondary-enter", "in panel"),
            KeyHint::new("tab", "mode"),
        ])
}

fn picker_scene(window: &mut Window, cx: &mut App) -> RenderFn {
    picker_with_query("er", 1, window, cx)
}

fn picker_groups_scene(window: &mut Window, cx: &mut App) -> RenderFn {
    picker_with_query("", 0, window, cx)
}

fn picker_with_query(query: &str, selected: usize, window: &mut Window, cx: &mut App) -> RenderFn {
    let delegate = demo_delegate(theme(cx));
    let picker = cx.new(|cx| {
        let mut picker = Picker::new(delegate, window, cx);
        picker.set_query(query.to_string(), window, cx);
        picker.set_selected(selected, window, cx);
        picker
    });
    picker.update(cx, |picker, cx| picker.focus(window, cx));
    Box::new(move |_, cx| {
        let t = theme(cx).clone();
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(24.))
            .bg(t.surface.canvas)
            .child(picker.clone())
            .into_any_element()
    })
}

fn code_view(t: &Theme) -> impl IntoElement {
    let lines: [(Option<usize>, &str, Option<&str>, bool); 22] = [
        (Some(10), "impl EditorElement {", None, false),
        (None, "", Some("1 usage"), false),
        (
            Some(11),
            "    pub fn new(editor: &Entity<Editor>, cx: &App) -> Self {",
            None,
            true,
        ),
        (
            Some(12),
            "        let style = EditorStyle::from_theme(cx);",
            None,
            false,
        ),
        (
            Some(13),
            "        Self { editor: editor.clone(), style }",
            None,
            false,
        ),
        (Some(14), "    }", None, false),
        (Some(15), "", None, false),
        (None, "", Some("3 usages"), false),
        (
            Some(16),
            "    fn visible_rows(&self, bounds: Bounds<Pixels>, scroll_y: f32) -> Range<usize> {",
            None,
            true,
        ),
        (
            Some(17),
            "        let line_height = self.style.line_height.0;",
            None,
            false,
        ),
        (
            Some(18),
            "        let first = (scroll_y / line_height).floor() as usize;",
            None,
            false,
        ),
        (
            Some(19),
            "        let count = (bounds.size.height.0 / line_height).ceil() as usize + 1;",
            None,
            false,
        ),
        (Some(20), "        first..first + count", None, false),
        (Some(21), "    }", None, false),
        (Some(22), "", None, false),
        (None, "", Some("1 usage"), false),
        (
            Some(23),
            "    fn paint_carets(&mut self, layout: &LayoutState, window: &mut Window) {",
            None,
            true,
        ),
        (
            Some(24),
            "        for caret in &layout.carets {",
            None,
            false,
        ),
        (
            Some(25),
            "            let glide = caret.animation.progress(); // 70ms ease-out",
            None,
            false,
        ),
        (
            Some(26),
            "            let origin = caret.from.lerp(caret.to, ease_out_cubic(glide));",
            None,
            false,
        ),
        (
            Some(27),
            "            window.paint_quad(fill(Bounds::new(origin, CARET), self.style.caret));",
            None,
            false,
        ),
        (Some(28), "        }", None, false),
    ];
    let current = 25;
    let line_height = t.font.code_line_height;
    div()
        .flex_1()
        .flex()
        .min_h_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pt(px(2.))
                .font_family(t.font.code_family.clone())
                .text_size(t.font.code_size)
                .line_height(line_height)
                .text_color(t.syntax.text)
                .children(lines.into_iter().map(|(number, text, hint, fold)| {
                    match (number, hint) {
                        (None, Some(hint)) => div()
                            .h(px(18.))
                            .pl(px(64.))
                            .flex()
                            .items_end()
                            .text_size(t.font.ui_size_xs)
                            .text_color(t.editor.hint)
                            .child(hint)
                            .into_any_element(),
                        _ => {
                            let number = number.unwrap_or(0);
                            let is_current = number == current;
                            let caret_at = text.find(" //");
                            let styled = StyledText::new(SharedString::from(text.to_string()))
                                .with_highlights(code::highlight(text, t));
                            div()
                                .flex()
                                .items_center()
                                .h(line_height)
                                .whitespace_nowrap()
                                .when(is_current, |this| this.bg(t.editor.current_line))
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(42.))
                                        .pr(px(6.))
                                        .flex()
                                        .justify_end()
                                        .text_size(px(12.))
                                        .text_color(if is_current {
                                            t.editor.line_number_active
                                        } else {
                                            t.editor.line_number
                                        })
                                        .child(number.to_string()),
                                )
                                .child(div().flex_none().w(px(16.)).flex().justify_center().when(
                                    fold,
                                    |this| {
                                        this.child(icon(
                                            IconName::ChevronDown,
                                            px(12.),
                                            t.editor.line_number,
                                        ))
                                    },
                                ))
                                .child(div().relative().child(styled).when(is_current, |this| {
                                    // The caret sits where the comment starts.
                                    let col = caret_at.unwrap_or(text.len()) as f32;
                                    this.child(
                                        div()
                                            .absolute()
                                            .top(px(2.))
                                            .left(px(col * 7.8))
                                            .w(px(2.))
                                            .h(px(18.))
                                            .rounded(px(1.))
                                            .bg(t.editor.caret_top),
                                    )
                                }))
                                .into_any_element()
                        }
                    }
                })),
        )
        .child(
            // Scrollbar with change and problem markers.
            div()
                .relative()
                .flex_none()
                .w(t.metrics.scrollbar_width)
                .child(
                    div()
                        .absolute()
                        .top(px(6.))
                        .left(px(3.))
                        .w(px(6.))
                        .h(px(120.))
                        .rounded(px(3.))
                        .bg(t.editor.scrollbar_thumb),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(140.))
                        .left(px(8.))
                        .w(px(4.))
                        .h(px(3.))
                        .bg(t.status.warning),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(230.))
                        .left(px(8.))
                        .w(px(4.))
                        .h(px(3.))
                        .bg(t.status.warning),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(96.))
                        .left_0()
                        .w(px(3.))
                        .h(px(22.))
                        .bg(t.git.added),
                ),
        )
}

fn terminal_view(t: &Theme) -> impl IntoElement {
    let n = &t.terminal.normal;
    let b = &t.terminal.bright;
    let prompt = |rest: &'static str| {
        div()
            .flex()
            .gap(px(8.))
            .child(div().text_color(b[2]).child("glint"))
            .child(div().text_color(n[4]).child("main"))
            .child(div().text_color(t.text.faint).child("❯"))
            .child(rest)
    };
    let status = |word: &'static str, color: Hsla, rest: &'static str| {
        div()
            .flex()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(word),
            )
            .child(rest)
    };
    div()
        .px(px(14.))
        .py(px(6.))
        .font_family(t.font.code_family.clone())
        .text_size(t.font.ui_size)
        .line_height(px(20.))
        .text_color(t.terminal.foreground)
        .child(prompt("cargo run -p glint-app"))
        .child(status(
            "   Compiling",
            n[2],
            " glint-editor v0.1.0 (crates/glint-editor)",
        ))
        .child(status("warning", n[3], ": unused variable: `glide`"))
        .child(status(
            "    Finished",
            n[2],
            " `dev` profile [optimized] target(s) in 2.31s",
        ))
        .child(status("     Running", n[2], " `target/debug/glint`"))
        .child(prompt("").child(div().w(px(8.)).h(px(15.)).bg(t.terminal.cursor)))
}

fn structure_rows() -> Vec<AnyElement> {
    let item = |id: &'static str, label: &'static str, depth: usize, kind: SymbolKind| {
        TreeRow::item(id, label, depth).icon(KindBadge::new(kind))
    };
    vec![
        item("s1", "EditorElement", 0, SymbolKind::Struct).into_any_element(),
        item("s2", "impl EditorElement", 0, SymbolKind::Impl).into_any_element(),
        item("s3", "new", 1, SymbolKind::Function).into_any_element(),
        item("s4", "visible_rows", 1, SymbolKind::Function).into_any_element(),
        item("s5", "paint_carets", 1, SymbolKind::Function)
            .selected(true)
            .into_any_element(),
        item("s6", "gutter_width", 1, SymbolKind::Function).into_any_element(),
        item("s7", "LayoutState", 0, SymbolKind::Struct).into_any_element(),
        item("s8", "impl Element", 0, SymbolKind::Impl).into_any_element(),
        item("s9", "request_layout", 1, SymbolKind::Function).into_any_element(),
        item("s10", "prepaint", 1, SymbolKind::Function).into_any_element(),
        item("s11", "paint", 1, SymbolKind::Function).into_any_element(),
    ]
}

fn workspace(t: &Theme) -> gpui_kit::Div {
    let gap = t.space.panel_gap;
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(t.surface.canvas)
        .font_family(t.font.ui_family.clone())
        .child(title_bar())
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(gap)
                .px(gap)
                .child(
                    Island::new("files")
                        .w(t.metrics.sidebar_width)
                        .flex_none()
                        .tab(IslandTab::new("files", "Files").selected(true))
                        .tab(IslandTab::new("search", "Search"))
                        .tab(IslandTab::new("git", "Git").badge("4", Tone::Accent))
                        .show_add(true)
                        .child(div().pt(px(2.)).children(files_tree(true))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(gap)
                        .child(
                            Island::new("editor")
                                .flex_1()
                                .focused(true)
                                .tab(
                                    IslandTab::new("e1", "element.rs")
                                        .icon(FileIcon::for_path("element.rs"))
                                        .selected(true)
                                        .closable(true),
                                )
                                .tab(
                                    IslandTab::new("e2", "editor.rs")
                                        .icon(FileIcon::for_path("editor.rs"))
                                        .dirty(true)
                                        .closable(true),
                                )
                                .tab(
                                    IslandTab::new("e3", "buffer.rs")
                                        .icon(FileIcon::for_path("buffer.rs"))
                                        .preview(true)
                                        .closable(true),
                                )
                                .tab(
                                    IslandTab::new("e4", "Cargo.toml")
                                        .icon(FileIcon::for_path("Cargo.toml"))
                                        .closable(true),
                                )
                                .show_add(true)
                                .header_end(
                                    row()
                                        .gap(px(6.))
                                        .child(Chip::new("▲ 2").tone(Tone::Warning))
                                        .child(Chip::new("✓ 0")),
                                )
                                .child(code_view(t)),
                        )
                        .child(
                            Island::new("bottom")
                                .h(t.metrics.terminal_height)
                                .flex_none()
                                .tab(
                                    IslandTab::new("term", "Terminal")
                                        .lucide(IconName::Terminal)
                                        .selected(true),
                                )
                                .tab(
                                    IslandTab::new("problems", "Problems")
                                        .badge("2", Tone::Warning),
                                )
                                .tab(IslandTab::new("run", "Run"))
                                .show_add(true)
                                .child(terminal_view(t)),
                        ),
                )
                .child(
                    Island::new("structure")
                        .w(t.metrics.right_panel_width)
                        .flex_none()
                        .tab(IslandTab::new("structure", "Structure").selected(true))
                        .show_add(true)
                        .child(div().pt(px(2.)).children(structure_rows())),
                ),
        )
        .child(info_bar())
}

fn window_scene(_: &mut Window, _: &mut App) -> RenderFn {
    Box::new(|_, cx| {
        let t = theme(cx).clone();
        workspace(&t).into_any_element()
    })
}

fn window_goto_scene(window: &mut Window, cx: &mut App) -> RenderFn {
    let delegate = demo_delegate(theme(cx)).active_mode_ix(3);
    let picker = cx.new(|cx| {
        let mut picker = Picker::new(delegate, window, cx);
        picker.set_query("visible_rows", window, cx);
        picker
    });
    picker.update(cx, |picker, cx| picker.focus(window, cx));
    Box::new(move |_, cx| {
        let t = theme(cx).clone();
        div()
            .size_full()
            .relative()
            .child(workspace(&t))
            .child(PickerOverlay::new(picker.clone()))
            .into_any_element()
    })
}
