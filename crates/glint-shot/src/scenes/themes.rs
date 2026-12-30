//! The looks: shadcn's styles, themes and the theme picker.

use glint_base::tools::ToolId;
use glint_theme::Theme;

use super::extensions::machine_extensions;
use crate::demo::Demo;
use crate::scene::{Scene, files, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &["theme-slate-violet", "theme-shadcn-file", "theme-extension"];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = vec![
        // The theme picker, showing the theme the selection is on.
        scene(
            "theme-picker",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_theme_picker(glint_pickers::theme_picker::ThemeList::Themes, window, cx)
                }),
                step(|ws, window, cx| {
                    if let Some(picker) = ws.theme_picker().cloned() {
                        picker.update(cx, |picker, cx| picker.set_query("violet", window, cx));
                    }
                }),
                step(|_, _, _| {}),
            ],
        ),
        // Nova on another base color with another accent.
        scene("theme-slate-violet", {
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                use glint_theme::{AccentColor, Appearance, BaseColor};
                let appearance = glint_theme::theme(cx).appearance;
                let mut theme =
                    glint_theme::Theme::nova(appearance, BaseColor::Slate, AccentColor::Violet);
                theme.motion.animations = false;
                glint_theme::set_theme(theme, cx);
                let _ = appearance == Appearance::Dark;
                ws.focus_tool(ToolId::Git, window, cx);
            }));
            steps
        }),
        // A VS Code extension's color theme and file icon theme, from the
        // extensions installed in VS Code or Cursor on this machine (Nova and
        // Seti where they are not).
        scene("theme-extension", {
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                machine_extensions(cx);
                let name = match glint_theme::theme(cx).appearance {
                    glint_theme::Appearance::Dark => "Dracula Theme",
                    glint_theme::Appearance::Light => "GitHub Light Default",
                };
                if let Some(mut theme) = glint_base::extensions::theme_named(name, cx) {
                    theme.motion.animations = false;
                    glint_theme::set_theme(theme, cx);
                }
                glint_base::extensions::show_icon_theme("material-icon-theme", cx);
                ws.focus_tool(ToolId::Files, window, cx);
            }));
            steps
        }),
        // A shadcn theme from a CSS file.
        scene("theme-shadcn-file", {
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                let css = ":root {\n  --background: oklch(0.98 0.01 80);\n  --card: oklch(0.995 0.005 80);\n  --foreground: oklch(0.25 0.02 50);\n  --muted-foreground: oklch(0.5 0.02 60);\n  --primary: oklch(0.62 0.14 40);\n  --primary-foreground: oklch(0.99 0 0);\n  --border: oklch(0.9 0.01 70);\n  --radius: 0.5rem;\n}\n.dark {\n  --background: oklch(0.2 0.01 60);\n  --card: oklch(0.25 0.01 60);\n  --popover: oklch(0.27 0.01 60);\n  --foreground: oklch(0.95 0.01 80);\n  --muted-foreground: oklch(0.7 0.02 70);\n  --accent: oklch(0.32 0.015 60);\n  --primary: oklch(0.7 0.14 45);\n  --primary-foreground: oklch(0.2 0.02 40);\n  --border: oklch(1 0 0 / 12%);\n  --radius: 0.5rem;\n}\n";
                let appearance = glint_theme::theme(cx).appearance;
                let themes = glint_theme::shadcn::themes("sunset", css);
                if let Some(mut theme) = themes.into_iter().find(|t| t.appearance == appearance) {
                    theme.motion.animations = false;
                    glint_theme::set_theme(theme, cx);
                }
                ws.focus_tool(ToolId::Git, window, cx);
            }));
            steps
        }),
    ];

    // The workspace in each shadcn style: corners, density, elevation.
    let style_names = [
        "style-vega",
        "style-nova",
        "style-maia",
        "style-lyra",
        "style-mira",
        "style-luma",
        "style-sera",
        "style-rhea",
    ];
    for (name, style) in style_names.into_iter().zip(glint_theme::Style::ALL) {
        scenes.push(scene(
            name,
            vec![
                files(open_files),
                step(move |ws, window, cx| {
                    let appearance = glint_theme::theme(cx).appearance;
                    let mut theme = match appearance {
                        glint_theme::Appearance::Dark => Theme::dark(),
                        glint_theme::Appearance::Light => Theme::light(),
                    }
                    .with_style(style);
                    theme.motion.animations = false;
                    glint_theme::set_theme(theme, cx);
                    ws.focus_tool(ToolId::Files, window, cx);
                }),
            ],
        ));
    }
    // The theme picker's styles: shadcn's eight.
    scenes.push(scene(
        "theme-picker-styles",
        vec![
            files(open_files),
            step(|ws, window, cx| {
                ws.open_theme_picker(glint_pickers::theme_picker::ThemeList::Styles, window, cx)
            }),
            step(|_, _, _| {}),
        ],
    ));
    scenes
}
