//! A color theme an extension contributes, read as written.
//!
//! A theme file is JSON with comments: `name`, `type` (`dark`, `light`, `hc`,
//! `hcLight`), `colors` (workbench colors by key), `tokenColors` (TextMate
//! rules: `scope` and `settings.foreground`), `semanticTokenColors`, and
//! `include`, a theme it builds on (read first; this file's colors and rules
//! win, and a `null` color unsets one it gave). Colors stay text here (`#rgb`,
//! `#rgba`, `#rrggbb`, `#rrggbbaa`): `glint_theme::vscode` reads them and
//! makes a Glint theme of it all.
//!
//! TextMate `.tmTheme` files (XML property lists) are not read yet.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::manifest::ThemeContribution;
use crate::{json, resolve};

/// How deep `include` chains may go (a loop stops here).
const MAX_INCLUDES: usize = 8;

/// A token rule (`tokenColors`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenColor {
    /// Its scope selectors (`keyword.control`, `source.rust entity.name`);
    /// none: the default foreground.
    pub scopes: Vec<String>,
    /// Its foreground.
    pub foreground: Option<String>,
}

/// A color theme, as its files say it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorTheme {
    /// Its name.
    pub name: String,
    /// Light (`true`) or dark, when the theme says.
    pub light: Option<bool>,
    /// Workbench colors by key.
    pub colors: HashMap<String, String>,
    /// Token rules, in order (an included theme's first).
    pub token_colors: Vec<TokenColor>,
    /// Semantic token colors by selector (`function`, `variable.readonly`).
    pub semantic_token_colors: HashMap<String, String>,
}

/// Why a color theme could not be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A theme file could not be read or is not JSON.
    #[error(transparent)]
    Json(#[from] json::Error),
    /// Its `include` chain goes deeper than Glint follows (a loop, most likely).
    #[error("{}: includes nest too deep", .0.display())]
    TooDeep(PathBuf),
    /// A TextMate `.tmTheme`, which Glint does not read yet.
    #[error("{}: TextMate .tmTheme themes are not supported yet", .0.display())]
    TmTheme(PathBuf),
    /// The file is JSON but not an object.
    #[error("{}: not a color theme", .0.display())]
    NotATheme(PathBuf),
}

/// The theme `contribution` names: its file and every file it includes. Its
/// name is the contribution's label; light or dark is the contribution's
/// `uiTheme`.
pub fn read(contribution: &ThemeContribution) -> Result<ColorTheme, Error> {
    let mut theme = read_file(&contribution.path)?;
    theme.name = contribution.label.clone();
    theme.light = Some(contribution.is_light());
    Ok(theme)
}

/// The theme in the file at `path` (and every file it includes).
pub fn read_file(path: &Path) -> Result<ColorTheme, Error> {
    let mut theme = ColorTheme::default();
    load(path, &mut theme, 0)?;
    Ok(theme)
}

fn load(path: &Path, theme: &mut ColorTheme, depth: usize) -> Result<(), Error> {
    if depth > MAX_INCLUDES {
        return Err(Error::TooDeep(path.to_path_buf()));
    }
    if is_tm_theme(path) {
        return Err(Error::TmTheme(path.to_path_buf()));
    }
    let value = json::read(path)?;
    if !value.is_object() {
        return Err(Error::NotATheme(path.to_path_buf()));
    }
    let dir = path.parent().unwrap_or(Path::new(""));
    if let Some(include) = json::string(&value, "include") {
        load(&resolve(dir, include), theme, depth + 1)?;
    }
    if let Some(name) = json::string(&value, "name") {
        theme.name = name.to_string();
    }
    if let Some(kind) = json::string(&value, "type") {
        theme.light = Some(matches!(kind, "light" | "hcLight" | "hc-light" | "vs"));
    }
    if let Some(colors) = value.get("colors").and_then(Value::as_object) {
        for (key, value) in colors {
            match value.as_str() {
                Some(color) => {
                    theme.colors.insert(key.clone(), color.trim().to_string());
                }
                // `null` unsets a color an included theme gave.
                None => {
                    theme.colors.remove(key);
                }
            }
        }
    }
    match value.get("tokenColors") {
        Some(Value::Array(rules)) => theme.token_colors.extend(token_colors(rules)),
        Some(Value::String(file)) => {
            let file = resolve(dir, file);
            if is_tm_theme(&file) {
                log::info!(
                    "{}: token colors from a .tmTheme are not read yet",
                    file.display()
                );
            } else {
                // A JSON file of rules (an array, or an object with
                // `tokenColors` or `settings`).
                let rules = json::read(&file)?;
                let rules = match &rules {
                    Value::Array(rules) => rules.as_slice(),
                    other => other
                        .get("tokenColors")
                        .or_else(|| other.get("settings"))
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                };
                theme.token_colors.extend(token_colors(rules));
            }
        }
        _ => {}
    }
    if let Some(semantic) = value.get("semanticTokenColors").and_then(Value::as_object) {
        for (selector, value) in semantic {
            // A color, or `{ "foreground": … }`.
            let color = match value {
                Value::String(text) => Some(text.as_str()),
                other => json::string(other, "foreground"),
            };
            if let Some(color) = color {
                theme
                    .semantic_token_colors
                    .insert(selector.clone(), color.trim().to_string());
            }
        }
    }
    Ok(())
}

fn is_tm_theme(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tmTheme"))
}

/// `tokenColors` rules: `scope` is a string (selectors split by commas) or an
/// array of them; a rule without `scope` sets the default foreground.
fn token_colors(rules: &[Value]) -> Vec<TokenColor> {
    rules
        .iter()
        .filter_map(|rule| {
            let settings = rule.get("settings")?;
            let foreground = json::string(settings, "foreground").map(|c| c.trim().to_string());
            let scopes = match rule.get("scope") {
                Some(Value::String(scopes)) => split_scopes(scopes),
                Some(Value::Array(scopes)) => scopes
                    .iter()
                    .filter_map(Value::as_str)
                    .flat_map(split_scopes)
                    .collect(),
                _ => Vec::new(),
            };
            Some(TokenColor { scopes, foreground })
        })
        .collect()
}

fn split_scopes(scopes: &str) -> Vec<String> {
    scopes
        .split(',')
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn a_theme_with_comments_its_rules_and_semantic_colors() {
        let dir = TempDir::new("color-theme");
        let path = dir.write(
            "themes/night.json",
            // With a BOM, comments and trailing commas, as people's themes have.
            &("\u{feff}".to_string()
                + r##"{
                // Night
                "name": "Night", /* its name */
                "type": "dark",
                "colors": {
                    "editor.background": "#101010",
                    "focusBorder": " #3388ff80 ",
                },
                "tokenColors": [
                    { "settings": { "foreground": "#dddddd" } },
                    { "scope": "comment, string.quoted", "settings": { "foreground": "#777777", "fontStyle": "italic" } },
                    { "scope": ["keyword", "storage.type"], "settings": { "foreground": "#ff0000" } },
                    { "name": "no settings" }
                ],
                "semanticTokenColors": { "function": "#00ff00", "variable.readonly": { "foreground": "#0000ff" }, "x": { "bold": true } }
            }"##),
        );
        let theme = read_file(&path).unwrap();
        assert_eq!(theme.name, "Night");
        assert_eq!(theme.light, Some(false));
        assert_eq!(theme.colors["editor.background"], "#101010");
        assert_eq!(theme.colors["focusBorder"], "#3388ff80");
        assert_eq!(theme.token_colors.len(), 3);
        assert!(theme.token_colors[0].scopes.is_empty());
        assert_eq!(theme.token_colors[0].foreground.as_deref(), Some("#dddddd"));
        assert_eq!(theme.token_colors[1].scopes, ["comment", "string.quoted"]);
        assert_eq!(theme.token_colors[2].scopes, ["keyword", "storage.type"]);
        assert_eq!(theme.semantic_token_colors["function"], "#00ff00");
        assert_eq!(theme.semantic_token_colors["variable.readonly"], "#0000ff");
        assert!(!theme.semantic_token_colors.contains_key("x"));

        // The extension's package.json names it and says whether it is light.
        let theme = read(&ThemeContribution {
            label: "Shown Name".into(),
            ui_theme: "vs".into(),
            path,
        })
        .unwrap();
        assert_eq!(theme.name, "Shown Name");
        assert_eq!(theme.light, Some(true));
        assert_eq!(theme.colors["editor.background"], "#101010");
    }

    #[test]
    fn includes_come_first_and_the_including_theme_wins() {
        let dir = TempDir::new("color-theme-include");
        dir.write(
            "themes/base.json",
            r##"{ "type": "light", "colors": { "a": "#111111", "b": "#222222", "c": "#333333" },
                 "tokenColors": [{ "scope": "keyword", "settings": { "foreground": "#010101" } }] }"##,
        );
        dir.write(
            "themes/rules.json",
            r##"[{ "scope": "string", "settings": { "foreground": "#020202" } }]"##,
        );
        let path = dir.write(
            "themes/sub/child.json",
            r##"{ "include": "../base.json", "name": "Child",
                 "colors": { "b": "#bbbbbb", "c": null },
                 "tokenColors": "./../rules.json" }"##,
        );
        let theme = read_file(&path).unwrap();
        assert_eq!(theme.name, "Child");
        assert_eq!(theme.light, Some(true));
        assert_eq!(theme.colors["a"], "#111111");
        assert_eq!(theme.colors["b"], "#bbbbbb");
        assert!(!theme.colors.contains_key("c"), "null unsets");
        let scopes: Vec<_> = theme
            .token_colors
            .iter()
            .map(|rule| rule.scopes.join(","))
            .collect();
        assert_eq!(scopes, ["keyword", "string"]);
    }

    #[test]
    fn loops_tm_themes_and_missing_files_are_errors() {
        let dir = TempDir::new("color-theme-errors");
        let path = dir.write("a.json", r#"{ "include": "./a.json" }"#);
        assert!(
            read_file(&path)
                .unwrap_err()
                .to_string()
                .contains("too deep")
        );
        let tm = dir.write("b.tmTheme", "<plist/>");
        assert!(read_file(&tm).unwrap_err().to_string().contains("tmTheme"));
        read_file(&dir.path().join("none.json")).unwrap_err();
    }
}
