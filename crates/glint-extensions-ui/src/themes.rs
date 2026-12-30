//! The theme the settings ask for: a Nova theme, one of a shadcn/ui file's, or an
//! extension's, with the fonts, the style and the motion of the settings.
//!
//! [`glint_base::config`] says when to build it again ([`glint_base::config::Hooks::theme`]).

use std::path::{Path, PathBuf};

use glint_settings::Settings;
use glint_settings::settings::ReduceMotion;
use glint_theme::{Appearance, Theme};
use gpui_kit::base::ReduceMotionPreference;
use gpui_kit::{App, WindowAppearance, px};

use glint_base::config::{self, AppConfig};

/// Gives `theme` the font families `settings` ask for, for code and for the interface
/// (unresolved, see [`build_theme`]).
fn apply_font_families(theme: &mut Theme, settings: &Settings) {
    let font = &mut theme.font;
    let mut code: Vec<_> = config::font_families(&settings.editor.font_family)
        .map(|family| gpui_kit::SharedString::from(family.to_string()))
        .collect();
    code.append(&mut font.code_family_candidates);
    font.code_family_candidates = code;
    font.ui_family_candidates = config::font_families(&settings.workbench.ui_font_family)
        .flat_map(|family| match family.to_ascii_lowercase().as_str() {
            "system-ui" | "sans-serif" => glint_theme::system_ui_families().to_vec(),
            _ => vec![family],
        })
        .map(|family| family.to_string().into())
        .collect();
}

/// The name of the theme the settings ask for (`window.autoDetectColorScheme`
/// picks the preferred dark or light one by the OS).
pub fn theme_name(settings: &Settings, os_dark: bool) -> &str {
    let workbench = &settings.workbench;
    if workbench.auto_detect_color_scheme {
        if os_dark {
            &workbench.preferred_dark_color_theme
        } else {
            &workbench.preferred_light_color_theme
        }
    } else {
        &workbench.color_theme
    }
}

/// The Nova themes' grays (`glint.theme.baseColor`).
pub fn base_color(settings: &Settings) -> glint_theme::BaseColor {
    use glint_settings::settings::ThemeBaseColor as B;
    match settings.glint.theme_base_color {
        B::Neutral => glint_theme::BaseColor::Neutral,
        B::Stone => glint_theme::BaseColor::Stone,
        B::Zinc => glint_theme::BaseColor::Zinc,
        B::Gray => glint_theme::BaseColor::Gray,
        B::Slate => glint_theme::BaseColor::Slate,
    }
}

/// The shadcn style of the interface (`glint.theme.style`).
pub fn style(settings: &Settings) -> glint_theme::Style {
    use glint_settings::settings::ThemeStyle as S;
    match settings.glint.theme_style {
        S::Vega => glint_theme::Style::Vega,
        S::Nova => glint_theme::Style::Nova,
        S::Maia => glint_theme::Style::Maia,
        S::Lyra => glint_theme::Style::Lyra,
        S::Mira => glint_theme::Style::Mira,
        S::Luma => glint_theme::Style::Luma,
        S::Sera => glint_theme::Style::Sera,
        S::Rhea => glint_theme::Style::Rhea,
    }
}

/// `style` as the setting has it.
pub fn style_setting(style: glint_theme::Style) -> glint_settings::settings::ThemeStyle {
    use glint_settings::settings::ThemeStyle as S;
    match style {
        glint_theme::Style::Vega => S::Vega,
        glint_theme::Style::Nova => S::Nova,
        glint_theme::Style::Maia => S::Maia,
        glint_theme::Style::Lyra => S::Lyra,
        glint_theme::Style::Mira => S::Mira,
        glint_theme::Style::Luma => S::Luma,
        glint_theme::Style::Sera => S::Sera,
        glint_theme::Style::Rhea => S::Rhea,
    }
}

/// Where shadcn/ui theme files go: `<config>/themes/` (none for an in-memory
/// configuration).
pub fn themes_dir(cx: &App) -> Option<PathBuf> {
    cx.try_global::<AppConfig>()
        .and_then(|config| config.paths())
        .map(|paths| paths.dir().join("themes"))
}

/// The themes of the shadcn/ui CSS files in `dir`, in file name order.
pub fn file_themes(dir: Option<&Path>) -> Vec<Theme> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "css"))
        .collect();
    files.sort();
    files
        .into_iter()
        .flat_map(|path| {
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            match std::fs::read_to_string(&path) {
                Ok(css) => glint_theme::shadcn::themes(&stem, &css),
                Err(error) => {
                    log::warn!("theme {}: {error}", path.display());
                    Vec::new()
                }
            }
        })
        .collect()
}

/// The themes of the shadcn/ui files, and the extension color themes among
/// `names` (an extension's theme file is read only when its name is asked
/// for): what [`theme_named`] and [`build_theme`] choose from.
pub fn themes_with(names: &[&str], cx: &mut App) -> Vec<Theme> {
    let mut themes = file_themes(themes_dir(cx).as_deref());
    let base = base_color(&config::settings(cx));
    for name in names {
        let known = Theme::nova_named(name, base).is_some()
            || themes
                .iter()
                .any(|theme| theme.name.as_ref().eq_ignore_ascii_case(name.trim()));
        if !known && let Some(theme) = glint_base::extensions::theme_named(name, cx) {
            themes.push(theme);
        }
    }
    themes
}

/// The theme called `name`: a Nova theme on the settings' base color, or one
/// of `files`; else Nova Emerald of the look the name says ("Light" in it is
/// light).
pub fn theme_named(name: &str, settings: &Settings, files: &[Theme]) -> Theme {
    let base = base_color(settings);
    if let Some(theme) = Theme::nova_named(name, base) {
        return theme;
    }
    if let Some(theme) = files
        .iter()
        .find(|theme| theme.name.as_ref().eq_ignore_ascii_case(name.trim()))
    {
        return theme.clone();
    }
    let appearance = if name.to_ascii_lowercase().contains("light") {
        Appearance::Light
    } else {
        Appearance::Dark
    };
    Theme::nova(appearance, base, glint_theme::AccentColor::Emerald)
}

/// Builds the theme for `settings` (unresolved fonts; `glint_theme::set_theme`
/// resolves them). `files` are the themes of the shadcn/ui files.
pub fn build_theme(
    settings: &Settings,
    os_dark: bool,
    reduce_motion: bool,
    files: &[Theme],
) -> Theme {
    let mut theme = theme_named(theme_name(settings, os_dark), settings, files);
    theme.apply_style(style(settings));
    apply_font_families(&mut theme, settings);
    let size = settings.editor.font_size.clamp(6., 40.);
    theme.font.code_size = px(size);
    theme.font.code_line_height = px(settings.editor.line_height_px());
    theme.motion.animations = match settings.workbench.reduce_motion {
        ReduceMotion::On => false,
        ReduceMotion::Off => true,
        ReduceMotion::Auto => !reduce_motion,
    };
    theme
}

/// Rebuilds and installs the theme from the current settings, then re-applies the
/// GPUI Kit bridge.
pub fn apply_theme(cx: &mut App) {
    config::ensure(cx);
    let settings = config::settings(cx);
    // The kit's own motion (its toasts slide in) asks GPUI, which knows the system's choice
    // but not the person's in the settings.
    gpui_kit::base::set_reduce_motion_preference(
        match settings.workbench.reduce_motion {
            ReduceMotion::On => ReduceMotionPreference::Reduce,
            ReduceMotion::Off => ReduceMotionPreference::Allow,
            ReduceMotion::Auto => ReduceMotionPreference::System,
        },
        cx,
    );
    let os_dark = matches!(
        cx.window_appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let files = themes_with(&[theme_name(&settings, os_dark)], cx);
    let mut theme = build_theme(&settings, os_dark, cx.reduce_motion(), &files);
    if cx.global::<AppConfig>().force_static {
        theme.motion.animations = false;
    }
    install_theme(theme, cx);
    glint_base::extensions::apply_icon_theme(cx);
}

/// Installs `theme` as the global theme (`glint_theme::set_theme`: resolves the font
/// family by loading the candidates directly, then refreshes every window).
pub fn install_theme(theme: Theme, cx: &mut App) {
    glint_theme::set_theme(theme, cx);
}

/// The theme of the other look: the same theme's other half ("Nova Blue
/// Dark" ↔ "Nova Blue Light", "Claude Dark" ↔ "Claude Light" when the file
/// has both), else the preferred theme of that look.
pub fn other_look(
    current: &str,
    appearance: Appearance,
    settings: &Settings,
    files: &[Theme],
) -> String {
    let (from, to) = match appearance {
        Appearance::Dark => (" Dark", " Light"),
        Appearance::Light => (" Light", " Dark"),
    };
    if let Some(stem) = current.trim().strip_suffix(from) {
        let twin = format!("{stem}{to}");
        let exists = Theme::nova_named(&twin, base_color(settings)).is_some()
            || files
                .iter()
                .any(|theme| theme.name.as_ref().eq_ignore_ascii_case(&twin));
        if exists {
            return twin;
        }
    }
    match appearance {
        Appearance::Dark => settings.workbench.preferred_light_color_theme.clone(),
        Appearance::Light => settings.workbench.preferred_dark_color_theme.clone(),
    }
}

/// Writes `workbench.colorTheme` to the user settings file (the watcher applies it):
/// the theme of the other look ([`other_look`]). Without a settings file location
/// the theme switches in memory only.
pub fn toggle_light_dark(cx: &mut App) -> anyhow::Result<()> {
    config::ensure(cx);
    let settings = config::settings(cx);
    let current = glint_theme::theme(cx);
    let (name, appearance) = (current.name.to_string(), current.appearance);
    // The other half of an extension's theme, if it has one ("GitHub Dark"
    // ↔ "GitHub Light").
    let twins = [
        name.replace(" Dark", " Light"),
        name.replace(" Light", " Dark"),
    ];
    let files = themes_with(&[twins[0].as_str(), twins[1].as_str()], cx);
    let next = other_look(&name, appearance, &settings, &files);
    if cx.global::<AppConfig>().paths().is_none() {
        let files = themes_with(&[next.as_str()], cx);
        let mut theme = theme_named(&next, &settings, &files);
        apply_font_families(&mut theme, &settings);
        theme.motion.animations = !cx.global::<AppConfig>().force_static;
        install_theme(theme, cx);
        return Ok(());
    }
    config::write_user_setting("workbench.colorTheme", serde_json::Value::String(next), cx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_settings::{LayerKind, SettingsStore};

    fn with_user(text: &str) -> Settings {
        let mut store = SettingsStore::new();
        store.set_text(LayerKind::User, text);
        store.settings().clone()
    }

    /// A theme by name: Nova with any accent on the base color the settings pick, a shadcn/ui
    /// file's theme, else Nova Emerald of the look the name says. When the settings follow the
    /// system, its look picks between the two preferred names.
    #[test]
    fn the_settings_pick_the_theme() {
        use glint_theme::BaseColor;

        let dir = glint_platform::temp::run_dir("glint-themes");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("claude.css"),
            ":root { --background: #faf9f5; --primary: #c96442; }\n\
             .dark { --background: #262624; --primary: #d97757; }",
        )
        .expect("write");
        std::fs::write(dir.join("notes.txt"), "not a theme").expect("write");
        let files = file_themes(Some(&dir));
        let names: Vec<&str> = files.iter().map(|theme| theme.name.as_ref()).collect();
        assert_eq!(names, ["Claude Light", "Claude Dark"]);
        assert!(file_themes(Some(&dir.join("missing"))).is_empty());
        assert!(file_themes(None).is_empty());

        const FOLLOWS: &str = r#"{ "window.autoDetectColorScheme": true,
            "workbench.preferredDarkColorTheme": "Claude Dark",
            "workbench.preferredLightColorTheme": "Nova Rose Light" }"#;
        for (settings, os_dark, name, appearance, canvas) in [
            (
                "{}",
                false,
                "Nova Emerald Dark",
                Appearance::Dark,
                BaseColor::Neutral.shades()[10],
            ),
            (
                r#"{ "workbench.colorTheme": "Nova Blue Dark", "glint.theme.baseColor": "zinc" }"#,
                false,
                "Nova Blue Dark",
                Appearance::Dark,
                BaseColor::Zinc.shades()[10],
            ),
            (
                r#"{ "workbench.colorTheme": "Claude Light" }"#,
                true,
                "Claude Light",
                Appearance::Light,
                0xfaf9f5,
            ),
            // A name no theme has: Nova Emerald, light when it says so.
            (
                r#"{ "workbench.colorTheme": "One Light Pro", "glint.theme.baseColor": "stone" }"#,
                true,
                "Nova Emerald Light",
                Appearance::Light,
                BaseColor::Stone.shades()[1],
            ),
            (FOLLOWS, true, "Claude Dark", Appearance::Dark, 0x262624),
            (
                FOLLOWS,
                false,
                "Nova Rose Light",
                Appearance::Light,
                BaseColor::Neutral.shades()[1],
            ),
        ] {
            let theme = build_theme(&with_user(settings), os_dark, false, &files);
            assert_eq!(theme.name.as_ref(), name, "{settings}");
            assert_eq!(theme.appearance, appearance, "{settings}");
            assert_eq!(theme.surface.canvas, glint_theme::hex(canvas), "{settings}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The code's and the interface's fonts are asked for apart, whichever theme is built.
    #[test]
    fn theme_takes_fonts_and_motion_from_settings() {
        let system_ui = glint_theme::system_ui_families();
        let mono = glint_theme::system_mono_family();
        let asks_mono = format!(r#"{{ "editor.fontFamily": "{mono}" }}"#);
        for (json, code, ui) in [
            // The interface follows the code's font until it has one of its own.
            ("{}", &["JetBrains Mono"][..], vec![]),
            (
                r#"{ "glint.ui.fontFamily": " " }"#,
                &["JetBrains Mono"],
                vec![],
            ),
            (
                r#"{ "glint.ui.fontFamily": "'Inter', system-ui" }"#,
                &["JetBrains Mono"],
                [&["Inter"], system_ui].concat(),
            ),
            (
                r#"{ "editor.fontFamily": "'Fira Code', Iosevka, monospace" }"#,
                &["Fira Code", "Iosevka", "JetBrains Mono"],
                vec![],
            ),
            // One of Glint's own fallbacks, asked for by name, comes first too.
            (&asks_mono, &[mono], vec![]),
        ] {
            let mut settings = with_user(json);
            settings.workbench.auto_detect_color_scheme = true;
            for os_dark in [true, false] {
                let font = build_theme(&settings, os_dark, false, &[]).font;
                assert_eq!(font.code_family_candidates[..code.len()], *code, "{json}");
                assert_eq!(font.ui_family_candidates[..], ui[..], "{json}");
            }
        }
        // The terminal takes the first one.
        for (list, first) in [
            ("\"Fira Code\", monospace", Some("Fira Code")),
            ("monospace", None),
        ] {
            assert_eq!(config::primary_font_family(list).as_deref(), first);
        }

        for (asked, size) in [(2., 6.), (15., 15.), (100., 40.)] {
            let mut settings = Settings::default();
            settings.editor.font_size = asked;
            settings.editor.line_height = 24.;
            let font = build_theme(&settings, true, false, &[]).font;
            assert_eq!((font.code_size, font.code_line_height), (px(size), px(24.)));
        }

        for (setting, system_reduces, animations) in [
            (ReduceMotion::Auto, true, false),
            (ReduceMotion::Auto, false, true),
            (ReduceMotion::On, false, false),
            (ReduceMotion::Off, true, true),
        ] {
            let mut settings = Settings::default();
            settings.workbench.reduce_motion = setting;
            let theme = build_theme(&settings, true, system_reduces, &[]);
            assert_eq!(theme.motion.animations, animations, "{setting:?}");
        }
    }
}
