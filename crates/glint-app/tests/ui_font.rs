//! The interface has a font of its own (`glint.ui.fontFamily`), and code keeps its font. The
//! machine's fonts are a stand-in's, so every system tests the same ones.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glint_app::workspace::IslandRef;
use glint_base::item::OpenMode;
use glint_base::tools::{Dock, ToolId};
use glint_platform::Platform;
use glint_tabs::items::terminal::TerminalTool;
use gpui_kit::{
    App, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout,
    NoopTextSystem, Pixels, PlatformTextSystem, Point, RenderGlyphParams, Size, TestAppContext,
    TestDispatcher, TextRenderingMode, VisualTestContext, px, size,
};

use crate::common::{self, Project, keys, run, settings};

/// The interface and the code each in a font of its own.
const BOTH: &str = r#"{ "glint.ui.fontFamily": "Round Sans", "editor.fontFamily": "Other Mono" }"#;

/// The families this machine has, with the width of their characters in thousandths of the
/// font's size. A font's id is its place here.
const FONTS: [(&str, f32); 6] = [
    ("JetBrains Mono", 600.),
    ("Other Mono", 700.),
    ("Round Sans", 450.),
    // The system's own: GPUI's name for it on macOS and Windows, a common one on Linux.
    (".SystemUIFont", 500.),
    ("DejaVu Sans", 500.),
    // The last of GPUI's own fallbacks: it panics on a machine with none of them.
    ("Arial", 500.),
];

/// Remembers every font it was asked for, by family, with its fallbacks.
#[derive(Default)]
struct Fonts {
    fallbacks: Mutex<HashMap<String, Vec<Vec<String>>>>,
}

impl Fonts {
    fn width(font: FontId) -> f32 {
        FONTS.get(font.0).map_or(600., |(_, width)| *width)
    }
}

impl PlatformTextSystem for Fonts {
    fn add_fonts(&self, _: Vec<Cow<'static, [u8]>>) -> anyhow::Result<()> {
        Ok(())
    }

    fn all_font_names(&self) -> Vec<String> {
        FONTS.iter().map(|(name, _)| (*name).to_owned()).collect()
    }

    fn font_id(&self, font: &Font) -> anyhow::Result<FontId> {
        let names = font.fallbacks.as_ref();
        let names = names.map_or_else(Vec::new, |list| list.fallback_list().to_vec());
        let mut seen = self.fallbacks.lock().expect("fallbacks");
        seen.entry(font.family.to_string()).or_default().push(names);
        FONTS
            .iter()
            .position(|(name, _)| font.family == *name)
            .map(FontId)
            .ok_or_else(|| anyhow::anyhow!("no font {}", font.family))
    }

    fn font_metrics(&self, font: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> anyhow::Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, _: GlyphId) -> anyhow::Result<Size<f32>> {
        Ok(size(Self::width(font), 0.))
    }

    fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &RenderGlyphParams,
    ) -> anyhow::Result<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> anyhow::Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }

    /// The stand-in's characters are 600 wide: a font of another width is drawn as if it
    /// were that much larger.
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let width = runs.first().map_or(600., |run| Self::width(run.font_id));
        let mut layout = NoopTextSystem.layout_line(text, font_size * (width / 600.), runs);
        layout.font_size = font_size;
        layout
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

/// Runs `test` in an app on a machine with [`FONTS`].
fn with_fonts(test: impl FnOnce(&mut TestAppContext)) {
    with_these(Arc::default(), test);
}

fn with_these(fonts: Arc<Fonts>, test: impl FnOnce(&mut TestAppContext)) {
    let dispatcher = TestDispatcher::new(0);
    let mut cx = TestAppContext::build_with_text_system(dispatcher, None, fonts);
    test(&mut cx);
    cx.run_until_parked();
    cx.quit();
}

/// The interface's family and the code's, as Glint and the kit's components have them.
fn families(cx: &App) -> [String; 2] {
    let font = &glint_theme::theme(cx).font;
    let kit = &gpui_kit::base::Theme::global(cx).tokens.typography;
    assert_eq!(kit.sans, font.ui_family, "what gpui-base draws");
    assert_eq!(kit.mono, font.code_family, "its code");
    [font.ui_family.to_string(), font.code_family.to_string()]
}

/// A setting applies at once, and without it the interface has the code's font. A family that is not
/// installed gives way to the next one. A theme's preview and a switch of look change neither font.
#[test]
fn the_interface_and_the_code_have_fonts_of_their_own() {
    with_fonts(|cx| {
        let project = Project::rust();
        let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
        let system = Platform::native().pick3(".SystemUIFont", ".SystemUIFont", "DejaVu Sans");
        for (text, shown) in [
            ("{}", ["JetBrains Mono", "JetBrains Mono"]),
            (
                r#"{ "glint.ui.fontFamily": "Round Sans" }"#,
                ["Round Sans", "JetBrains Mono"],
            ),
            (BOTH, ["Round Sans", "Other Mono"]),
            (
                r#"{ "editor.fontFamily": "Other Mono" }"#,
                ["Other Mono", "Other Mono"],
            ),
            (
                r#"{ "glint.ui.fontFamily": "", "editor.fontFamily": "Other Mono" }"#,
                ["Other Mono", "Other Mono"],
            ),
            ("{}", ["JetBrains Mono", "JetBrains Mono"]),
            (
                r#"{ "glint.ui.fontFamily": "No Such Font" }"#,
                ["JetBrains Mono", "JetBrains Mono"],
            ),
            (
                r#"{ "glint.ui.fontFamily": "No Such Font, 'Round Sans'",
                     "editor.fontFamily": "No Such Mono, Other Mono" }"#,
                ["Round Sans", "Other Mono"],
            ),
            (
                r#"{ "glint.ui.fontFamily": "system-ui" }"#,
                [system, "JetBrains Mono"],
            ),
        ] {
            settings(text, cx);
            assert_eq!(cx.update(|_, cx| families(cx)), shown, "{text}");
        }

        settings(BOTH, cx);
        let look = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| (glint_theme::theme(cx).name.to_string(), families(cx)))
        };
        let both = ["Round Sans", "Other Mono"].map(str::to_owned);
        let (first, _) = look(cx);
        run("workbench.action.selectTheme", &workspace, cx);
        keys("down", cx);
        let (preview, fonts) = look(cx);
        assert_ne!(preview, first);
        assert_eq!(fonts, both, "{preview}");
        keys("escape", cx);
        assert_eq!(look(cx), (first, both.clone()));
        run("workbench.action.toggleLightDarkThemes", &workspace, cx);
        let (light, fonts) = look(cx);
        assert!(light.ends_with("Light"), "{light}");
        assert_eq!(fonts, both, "{light}");
    });
}

/// Anthropic Sans has no Cyrillic: the system's font drew it only when the text system was told so,
/// and macOS chose Helvetica by itself. So the window's text, the editor and the terminal name the
/// rest of their list, and the interface the system's font after it.
#[test]
fn the_rest_of_each_list_stands_in_for_missing_letters() {
    let fonts = Arc::<Fonts>::default();
    with_these(fonts.clone(), |cx| {
        let project = Project::new(&[("one.txt", "one line of code\n")]);
        let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
        let file = project.path("one.txt");
        common::open(&file, OpenMode::Permanent, &workspace, cx);
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.focus_tool(ToolId::Terminal, window, cx))
        });
        // What was drawn with `family` since the last look, by its fallbacks. The theme itself asks
        // once without any, to see whether a family is there.
        let drawn = |family: &str| {
            let seen = std::mem::take(&mut *fonts.fallbacks.lock().expect("fallbacks"));
            let mut lists = seen.get(family).cloned().unwrap_or_default();
            lists.retain(|list| !list.is_empty());
            lists.dedup();
            lists
        };
        let system = Platform::native().pick3(".AppleSystemUIFont", "Segoe UI", "DejaVu Sans");
        settings(r#"{ "glint.ui.fontFamily": "Round Sans" }"#, cx);
        assert_eq!(drawn("Round Sans"), [[system]]);
        settings(
            r#"{ "glint.ui.fontFamily": "Round Sans, Arial, system-ui",
                 "editor.fontFamily": "Other Mono" }"#,
            cx,
        );
        assert_eq!(drawn("Round Sans"), [["Arial", system]]);
        // Back to no lists: the theme's look for a family would carry its last one.
        settings("{}", cx);
        drawn("Other Mono");
        settings(r#"{ "editor.fontFamily": "Other Mono, Round Sans" }"#, cx);
        assert_eq!(drawn("Other Mono"), [["Round Sans", "JetBrains Mono"]]);
    });
}

/// An app starts with the fonts of the settings file.
#[test]
fn the_fonts_outlive_a_restart() {
    let file = common::isolate().join("config/settings.json");
    std::fs::write(&file, BOTH).expect("write");
    with_fonts(|cx| {
        cx.update(|cx| {
            glint_base::config::init(cx);
            glint_app::app::init(cx);
            assert_eq!(families(cx), ["Round Sans", "Other Mono"]);
        });
    });
    std::fs::remove_file(&file).expect("remove");
}

#[test]
fn the_editor_and_the_terminal_keep_the_code_font() {
    with_fonts(|cx| {
        let project = Project::new(&[("one.txt", "one line of code\n")]);
        let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
        let file = project.path("one.txt");
        common::open(&file, OpenMode::Permanent, &workspace, cx);
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.focus_tool(ToolId::Terminal, window, cx))
        });
        settings("{}", cx);
        // How far a caret ten characters into the line is from its start.
        let editor = |cx: &mut VisualTestContext| {
            let text = common::active_text(&workspace, cx);
            text.read_with(cx, |text, cx| {
                let at = |offset| -> Point<Pixels> {
                    text.position_for_offset(offset, cx).expect("drawn")
                };
                at(10).x - at(0).x
            })
        };
        let terminal = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |ws, cx| {
                let bottom = ws.island(IslandRef::Dock(Dock::Bottom));
                let bottom = bottom.expect("the bottom panel").read(cx);
                let tool = bottom.active_item().expect("a tool").to_any_entity();
                let tool = tool.downcast::<TerminalTool>().expect("the terminal");
                let view = tool.read(cx).view().expect("its view").read(cx);
                let at = |col| view.cell_center(0, col).expect("drawn").x;
                at(10) - at(0)
            })
        };
        let before = (editor(cx), terminal(cx));
        assert!(before.0 > px(0.) && before.1 > px(0.));

        settings(r#"{ "glint.ui.fontFamily": "Round Sans" }"#, cx);
        assert_eq!((editor(cx), terminal(cx)), before, "the interface's font");

        settings(BOTH, cx);
        assert!(editor(cx) > before.0, "the code font");
        assert!(
            terminal(cx) > before.1,
            "the terminal follows the code font"
        );

        settings(
            r#"{ "glint.ui.fontFamily": "Round Sans", "editor.fontFamily": "Other Mono",
                 "terminal.integrated.fontFamily": "JetBrains Mono" }"#,
            cx,
        );
        assert_eq!(terminal(cx), before.1, "a terminal font of its own");
    });
}
