//! The interface language as a value, and how it is chosen.

/// A language Glint's interface can be shown in.
///
/// It is a value, as `glint_platform::Platform` is: pure code takes it as a
/// parameter, and the UI crates read the current one from `glint_ui::locale(cx)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Locale {
    /// English: the language every string is written in.
    #[default]
    En,
    /// Russian.
    Ru,
}

impl Locale {
    /// Every language Glint has, English first.
    pub const ALL: [Locale; 2] = [Locale::En, Locale::Ru];

    /// The language's tag, as the `locale` setting writes it (`"en"`, `"ru"`).
    pub const fn tag(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Ru => "ru",
        }
    }

    /// The language's name in itself ("English", "Русский"), as a language
    /// picker lists it.
    pub const fn native_name(self) -> &'static str {
        match self {
            Locale::En => "English",
            Locale::Ru => "Русский",
        }
    }

    /// The language a BCP 47 or POSIX tag names, if Glint has it: `ru`, `ru-RU`,
    /// `ru_RU.UTF-8` and `ru@latin` all name Russian; `C`, `POSIX` and languages
    /// Glint does not have name none.
    pub fn from_tag(tag: &str) -> Option<Locale> {
        let language = tag
            .trim()
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or_default();
        Locale::ALL
            .into_iter()
            .find(|locale| language.eq_ignore_ascii_case(locale.tag()))
    }
}

/// The language the `locale` setting gives on a system whose preferred languages
/// are `system` (most preferred first).
///
/// A tag Glint has wins. `"auto"` (or an empty or unknown value) takes the first
/// of the system's languages that Glint has, so a system that prefers German and
/// then Russian gets Russian, and one that prefers English gets English even
/// when Russian comes after it. With none of them, English.
///
/// ```
/// use glint_l10n::{Locale, resolve};
/// assert_eq!(resolve("auto", &["ru-RU", "en-US"]), Locale::Ru);
/// assert_eq!(resolve("en", &["ru-RU"]), Locale::En);
/// ```
pub fn resolve<S: AsRef<str>>(setting: &str, system: &[S]) -> Locale {
    if let Some(locale) = Locale::from_tag(setting) {
        return locale;
    }
    system
        .iter()
        .find_map(|tag| Locale::from_tag(tag.as_ref()))
        .unwrap_or_default()
}

/// The system's preferred languages, most preferred first (BCP 47 tags such as
/// `ru-RU`): macOS's preferred languages, Windows' user languages, `LANGUAGE`,
/// `LC_ALL`, `LC_MESSAGES` and `LANG` on Linux. The one call in this crate that
/// reads the machine.
pub fn system_languages() -> Vec<String> {
    sys_locale::get_locales().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_the_setting_and_the_system() {
        use Locale::{En, Ru};
        for (setting, system, expected) in [
            // A language Glint has wins over the system.
            ("ru", "en-US", Ru),
            ("en", "ru-RU", En),
            // The first of the system's languages that Glint has.
            ("auto", "ru-RU en-US", Ru),
            ("auto", "ru_RU.UTF-8", Ru),
            ("auto", "en-RU ru-RU", En),
            ("auto", "de-DE ru@latin", Ru),
            ("auto", "de-DE fr-FR", En),
            ("auto", "C POSIX rue", En),
            ("auto", "", En),
            // An unknown value is read as "auto" (the settings report it).
            ("fr", "RU", Ru),
            ("", "", En),
        ] {
            let system: Vec<&str> = system.split_whitespace().collect();
            let locale = resolve(setting, &system);
            assert_eq!(
                locale, expected,
                "{setting:?} where the system has {system:?}"
            );
        }
        // The setting's values, and what the language picker shows for them.
        assert_eq!(Locale::ALL.map(Locale::tag), ["en", "ru"]);
        assert_eq!(Locale::ALL.map(Locale::native_name), ["English", "Русский"]);
    }
}
