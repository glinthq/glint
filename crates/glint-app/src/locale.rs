//! The interface language: the `locale` setting and the system's preferred languages resolved into
//! one [`Locale`], applied to every view (`glint_ui::locale`) and to the menus.
//!
//! It applies at once: a change of `locale` re-installs the menu bar and redraws
//! the windows; nothing in the stage-1 surfaces (⇧⌘P, the menus) is built once.
//! Tests and screenshots (`config::init_static`) never read the machine's
//! languages, so they are English unless a test says otherwise.

use glint_l10n::Locale;
use gpui_kit::{App, Global};

use glint_base::{config, followers};

/// The system's preferred languages, most preferred first, read once.
struct SystemLanguages(Vec<String>);

impl Global for SystemLanguages {}

/// The system's preferred languages: read from the machine on first use, none for
/// a static configuration (tests and screenshots).
fn system_languages(cx: &mut App) -> Vec<String> {
    if let Some(languages) = cx.try_global::<SystemLanguages>() {
        return languages.0.clone();
    }
    let read =
        cx.has_global::<config::AppConfig>() && !cx.global::<config::AppConfig>().force_static;
    let languages = if read {
        glint_l10n::system_languages()
    } else {
        Vec::new()
    };
    cx.set_global(SystemLanguages(languages.clone()));
    languages
}

/// Gives the system's preferred languages as `languages` (tests: a Russian or an
/// English machine), and applies the result.
pub fn set_system_languages(languages: Vec<String>, cx: &mut App) {
    cx.set_global(SystemLanguages(languages));
    apply(cx);
}

/// What `"auto"` gives on this machine: the first of the system's languages that
/// Glint has, else English.
pub fn auto_locale(cx: &mut App) -> Locale {
    let system = system_languages(cx);
    glint_l10n::resolve(
        glint_settings::settings::DisplayLanguage::Auto.setting(),
        &system,
    )
}

/// The language the settings and the system give now.
pub fn resolved(cx: &mut App) -> Locale {
    let setting = config::settings(cx).workbench.locale;
    let system = system_languages(cx);
    glint_l10n::resolve(setting.setting(), &system)
}

/// Makes the resolved language the interface's: the views' and the menus'. Returns whether it changed.
pub fn apply(cx: &mut App) -> bool {
    let locale = resolved(cx);
    let changed = glint_ui::locale(cx) != locale || !cx.has_global::<Applied>();
    if !changed {
        return false;
    }
    cx.set_global(Applied);
    glint_ui::set_locale(locale, cx);
    followers::tell(|follow| follow.language, cx);
    cx.refresh_windows();
    true
}

/// A palette command's label in `locale` («Категория: Название») and, when that is a translation,
/// its English label ("Category: Title") as the alias the palette shows beside it and matches too.
pub fn command_labels(
    info: &glint_settings::CommandInfo,
    platform: glint_theme::Platform,
    locale: Locale,
) -> (gpui_kit::SharedString, Option<gpui_kit::SharedString>) {
    let english = info.palette_label_on(platform);
    let title = info.title_on(platform);
    let label = format!(
        "{}: {}",
        glint_l10n::category_name(locale, info.category.name()),
        glint_l10n::command_title(locale, &info.id, &title)
    );
    let alias = (label != english).then(|| english.into());
    (label.into(), alias)
}

/// The language has been applied once (the kit's locale is set).
struct Applied;

impl Global for Applied {}

/// Applies the language at start, before the first window and the menu bar.
pub fn init(cx: &mut App) {
    apply(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn a_static_configuration_is_english_whatever_the_machine(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            config::init_static(cx);
            init(cx);
            assert_eq!(glint_ui::locale(cx), Locale::En);
            assert!(cx.global::<SystemLanguages>().0.is_empty());
        });
    }
}
