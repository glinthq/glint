//! # glint-l10n
//!
//! Glint's interface in more than one language. Every string is written in English where it is
//! used, and English is its key: a string with no translation shows its English, never a key and
//! never an empty label.
//!
//! What the crate provides:
//! - [`Locale`], a value as `glint_platform::Platform` is, and [`resolve`], which
//!   turns the `locale` setting and the system's languages ([`system_languages`])
//!   into one;
//! - [`plural`]: the forms a count takes (CLDR's one, few, many, other);
//! - the marking macros [`tr!`] and [`trn!`]. They take only string literals, so
//!   a test reads every marked string from the sources and checks that it has its
//!   Russian (`tests/complete.rs`);
//! - [`command_title`] and [`category_name`]: a command's title by its id and a
//!   palette category by its English name (the English stays in
//!   `glint-settings`; this crate never depends on it), and [`platform_word`] for
//!   the few titles that name a part of the system;
//! - [`search_key`], the text a search compares (Russian «ё» as «е»).
//!
//! The Russian tables are Rust source in `src/ru/`, compiled in: nothing is read at
//! start. The crate has no UI, no global state and no threads; its one dependency
//! is `sys-locale`. Every Glint crate may depend on it. A UI crate reads the current
//! locale from `glint_ui::locale(cx)`; pure code takes a [`Locale`].
//!
//! ```
//! use glint_l10n::{Locale, tr, trn};
//! assert_eq!(tr!(Locale::Ru, "Save"), "Сохранить");
//! assert_eq!(tr!(Locale::En, "Save"), "Save");
//! assert_eq!(trn!(Locale::Ru, 4, "{n} match", "{n} matches"), "4 совпадения");
//! assert_eq!(
//!     tr!(Locale::Ru, "No tools match '{query}'", query = "split"),
//!     "Нет инструментов по запросу «split»"
//! );
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

mod catalog;
mod locale;
mod plural;
mod ru;

use std::borrow::Cow;
use std::fmt::{Display, Write as _};

pub use locale::{Locale, resolve, system_languages};
pub use plural::{Plural, plural};

/// A string in `locale`: its English (a string literal) when the locale is English
/// or has no translation.
///
/// - `tr!(locale, "Save")` → `&'static str`;
/// - `tr!(locale, "Open", in "heading")`: a context, for an English word that needs
///   two translations ("Open" as a heading over open files, and as a file's tag);
/// - `tr!(locale, "No tools match '{query}'", query = text)` → `String`, each
///   `{name}` filled with its value.
#[macro_export]
macro_rules! tr {
    ($locale:expr, $english:literal $(,)?) => {
        $crate::text($locale, "", $english)
    };
    ($locale:expr, $english:literal, in $context:literal $(,)?) => {
        $crate::text($locale, $context, $english)
    };
    ($locale:expr, $english:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::fill(
            $crate::text($locale, "", $english),
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    };
}

/// A count in `locale`, in the form its number takes: `trn!(locale, n, "{n} match",
/// "{n} matches")` → `String`, with `{n}` the number. Further `{name}`s are filled
/// as [`tr!`] fills them: `trn!(locale, n, "{n} line", "{n} lines", file = name)`.
///
/// The English gives the one and the other form; the Russian table gives all four
/// of CLDR's (one, few, many, other), keyed by the English other form.
#[macro_export]
macro_rules! trn {
    ($locale:expr, $count:expr, $one:literal, $other:literal $(,)?) => {
        $crate::count($locale, ($count) as u64, $one, $other, &[])
    };
    ($locale:expr, $count:expr, $one:literal, $other:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::count(
            $locale,
            ($count) as u64,
            $one,
            $other,
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    };
}

/// Marks an English string literal for translation where it is kept, not shown: a
/// table of menu rows, a field of a struct. It expands to the literal itself, and
/// the code that shows it later passes it through [`translate`]. (gettext's `N_`.)
///
/// ```
/// use glint_l10n::{Locale, en, translate};
/// const ROWS: [&str; 2] = [en!("Cut"), en!("Copy")];
/// assert_eq!(translate(Locale::Ru, ROWS[1]), "Копировать");
/// ```
#[macro_export]
macro_rules! en {
    ($english:literal $(,)?) => {
        $english
    };
    ($english:literal, in $context:literal $(,)?) => {
        $english
    };
}

/// A string marked with [`en!`] (or any English this crate's tables have), in
/// `locale`; `english` itself when there is no translation.
pub fn translate(locale: Locale, english: &str) -> &str {
    match locale {
        Locale::En => english,
        Locale::Ru => catalog::ru().text("", english).unwrap_or(english),
    }
}

/// A string marked with `en!(english, in context)`, in `locale`: for an English word
/// that needs two translations ("Commit" as a group of commands, and as one).
pub fn translate_in<'a>(locale: Locale, context: &str, english: &'a str) -> &'a str {
    match locale {
        Locale::En => english,
        Locale::Ru => catalog::ru().text(context, english).unwrap_or(english),
    }
}

/// What [`tr!`] expands to: `english` in `locale` (`context` is `""` when none).
#[doc(hidden)]
pub fn text(locale: Locale, context: &str, english: &'static str) -> &'static str {
    match locale {
        Locale::En => english,
        Locale::Ru => catalog::ru().text(context, english).unwrap_or(english),
    }
}

/// What [`trn!`] expands to: the form of `n` in `locale`, `{n}` and `args` filled.
#[doc(hidden)]
pub fn count(
    locale: Locale,
    n: u64,
    one: &'static str,
    other: &'static str,
    args: &[(&str, &dyn Display)],
) -> String {
    let form = plural(locale, n);
    let template = match locale {
        Locale::En => {
            if form == Plural::One {
                one
            } else {
                other
            }
        }
        Locale::Ru => match catalog::ru().plural(other) {
            Some(forms) => forms[form.index()],
            None if n == 1 => one,
            None => other,
        },
    };
    let mut with_n: Vec<(&str, &dyn Display)> = Vec::with_capacity(args.len() + 1);
    with_n.push(("n", &n));
    with_n.extend_from_slice(args);
    fill(template, &with_n)
}

/// `template` with each `{name}` replaced by its value in `args`. A `{name}` with
/// no value stays as it is written.
#[doc(hidden)]
pub fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let name = &after[..close];
                match args.iter().find(|(key, _)| *key == name) {
                    Some((_, value)) => {
                        write!(out, "{value}").ok();
                    }
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The title of the command `id` in `locale`. `english` is its English title on
/// the platform at hand (`CommandInfo::title_on`), returned when the locale is
/// English or the command has no translation. A title that names a part of the
/// system ("Reveal in File Explorer" for `revealFileInOS` on Windows) has its own
/// translation, looked up by the id and that English.
pub fn command_title<'a>(locale: Locale, id: &str, english: &'a str) -> &'a str {
    match locale {
        Locale::En => english,
        Locale::Ru => {
            let ru = catalog::ru();
            ru.platform_title(id, english)
                .or_else(|| ru.command(id))
                .unwrap_or(english)
        }
    }
}

/// The description of the setting `key` in `locale` (the Settings view). `english` is the
/// schema's, returned when the locale is English or the setting has no translation.
pub fn setting_description<'a>(locale: Locale, key: &str, english: &'a str) -> &'a str {
    match locale {
        Locale::En => english,
        Locale::Ru => crate::ru::settings::SETTINGS
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(english, |(_, ru)| ru),
    }
}

/// A command palette category ("File") in `locale`.
pub fn category_name(locale: Locale, english: &str) -> &str {
    match locale {
        Locale::En => english,
        Locale::Ru => catalog::ru().category(english).unwrap_or(english),
    }
}

/// A word that names a part of the system, as `glint_platform::Platform` gives it in
/// English ("Reveal in Finder", "Move to Recycle Bin", "Exit"), in `locale`.
pub fn platform_word(locale: Locale, english: &str) -> &str {
    match locale {
        Locale::En => english,
        Locale::Ru => catalog::ru().platform(english).unwrap_or(english),
    }
}

/// The text a search compares: Russian «ё» is read as «е», as Russian is mostly
/// typed. The result has the same length in bytes and in chars, so match positions
/// in it are positions in `text`.
pub fn search_key(text: &str) -> Cow<'_, str> {
    if text.contains(['ё', 'Ё']) {
        Cow::Owned(
            text.chars()
                .map(|c| match c {
                    'ё' => 'е',
                    'Ё' => 'Е',
                    c => c,
                })
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

/// What the tables hold, for the completeness tests of other crates (every palette
/// command, category and platform word has its translation).
pub mod check {
    use crate::{Locale, catalog};

    /// Whether the command `id` has a title in `locale`.
    pub fn has_command(locale: Locale, id: &str) -> bool {
        match locale {
            Locale::En => true,
            Locale::Ru => catalog::ru().command(id).is_some(),
        }
    }

    /// The ids of the commands `locale` has titles for.
    pub fn command_ids(locale: Locale) -> Vec<&'static str> {
        match locale {
            Locale::En => Vec::new(),
            Locale::Ru => crate::ru::commands::COMMANDS
                .iter()
                .map(|(id, _)| *id)
                .collect(),
        }
    }

    /// The keys of the settings whose description `locale` has.
    pub fn setting_keys(locale: Locale) -> Vec<&'static str> {
        match locale {
            Locale::En => Vec::new(),
            Locale::Ru => crate::ru::settings::SETTINGS
                .iter()
                .map(|(key, _)| *key)
                .collect(),
        }
    }

    /// Whether the command `id` has a title in `locale` for its English title
    /// `english` on a platform where that differs from the registry's.
    pub fn has_platform_title(locale: Locale, id: &str, english: &str) -> bool {
        match locale {
            Locale::En => true,
            Locale::Ru => catalog::ru().platform_title(id, english).is_some(),
        }
    }

    /// Whether the category `english` has a name in `locale`.
    pub fn has_category(locale: Locale, english: &str) -> bool {
        match locale {
            Locale::En => true,
            Locale::Ru => catalog::ru().category(english).is_some(),
        }
    }

    /// Whether the platform word `english` has a translation in `locale`.
    pub fn has_platform_word(locale: Locale, english: &str) -> bool {
        match locale {
            Locale::En => true,
            Locale::Ru => catalog::ru().platform(english).is_some(),
        }
    }

    /// Every `(context, English)` string `locale` translates.
    pub fn texts(locale: Locale) -> Vec<(&'static str, &'static str)> {
        match locale {
            Locale::En => Vec::new(),
            Locale::Ru => crate::ru::ui::TEXTS
                .iter()
                .map(|(context, english, _)| (*context, *english))
                .collect(),
        }
    }

    /// Every count (by its English other form) `locale` translates.
    pub fn counts(locale: Locale) -> Vec<&'static str> {
        match locale {
            Locale::En => Vec::new(),
            Locale::Ru => crate::ru::ui::COUNTS
                .iter()
                .map(|(other, _)| *other)
                .collect(),
        }
    }

    /// Whether `(context, english)` has a translation in `locale`.
    pub fn has_text(locale: Locale, context: &str, english: &str) -> bool {
        match locale {
            Locale::En => true,
            Locale::Ru => catalog::ru().text(context, english).is_some(),
        }
    }

    /// The translation of `(context, english)` in `locale`, if there is one.
    pub fn translation(locale: Locale, context: &str, english: &str) -> Option<&'static str> {
        match locale {
            Locale::En => None,
            Locale::Ru => catalog::ru().text(context, english),
        }
    }

    /// The four forms (one, few, many, other) of the count whose English other form
    /// is `other`, if `locale` has it.
    pub fn count_forms(locale: Locale, other: &str) -> Option<[&'static str; 4]> {
        match locale {
            Locale::En => None,
            Locale::Ru => catalog::ru().plural(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strings looked up through the functions the macros call: a macro here would be read by
    /// `tests/complete.rs` as a string to translate.
    #[test]
    fn each_lookup_gives_russian_or_the_english() {
        use Locale::{En, Ru};
        let untranslated = |n| count(Ru, n, "{n} untranslated", "{n} untranslateds", &[]);
        for (shown, expected) in [
            (text(Ru, "", "Save"), "Сохранить"),
            (text(En, "", "Save"), "Save"),
            (text(Ru, "no such context", "Save"), "Save"),
            (
                text(Ru, "", "Nobody translated this"),
                "Nobody translated this",
            ),
            (&untranslated(1), "1 untranslated"),
            (&untranslated(3), "3 untranslateds"),
            (command_title(Ru, "undo", "Undo"), "Отменить"),
            (command_title(En, "undo", "Undo"), "Undo"),
            (
                command_title(Ru, "no.such.command", "Its Title"),
                "Its Title",
            ),
            // A title that names a part of the system goes by its English too.
            (
                command_title(Ru, "workbench.action.quit", "Quit"),
                "Завершить",
            ),
            (command_title(Ru, "workbench.action.quit", "Exit"), "Выход"),
            (platform_word(Ru, "Quit"), "Завершить"),
            (platform_word(Ru, "Exit"), "Выход"),
            (platform_word(Ru, "No Such Word"), "No Such Word"),
            (category_name(Ru, "File"), "Файл"),
            (category_name(En, "File"), "File"),
            (category_name(Ru, "No Such Category"), "No Such Category"),
            (
                setting_description(Ru, "no.such.setting", "What it does"),
                "What it does",
            ),
        ] {
            assert_eq!(shown, expected);
        }
    }

    #[test]
    fn fills_arguments_by_name() {
        let args: [(&str, &dyn Display); 2] = [("n", &4), ("query", &"сохр")];
        for [template, expected] in [
            ["{n} of «{query}», {n}", "4 of «сохр», 4"],
            ["{missing} stays", "{missing} stays"],
            ["no brace }{", "no brace }{"],
        ] {
            assert_eq!(fill(template, &args), expected);
        }
    }

    /// A key listed twice hides one of its translations, and an empty one draws an empty label.
    #[test]
    fn no_key_is_listed_twice() {
        let mut seen = std::collections::HashSet::new();
        let mut row = |key: String, russian: &str| {
            assert!(!russian.trim().is_empty(), "empty: {key}");
            assert!(seen.insert(key.clone()), "twice: {key}");
        };
        for (context, english, russian) in ru::ui::TEXTS {
            row(format!("text {context:?} {english:?}"), russian);
        }
        for (other, forms) in ru::ui::COUNTS {
            for (form, russian) in forms.iter().enumerate() {
                row(format!("form {form} of the count {other:?}"), russian);
            }
        }
        for (id, russian) in ru::commands::COMMANDS {
            row(format!("command {id}"), russian);
        }
        for (id, english, russian) in ru::commands::PLATFORM_TITLES {
            row(format!("command {id} as {english:?}"), russian);
        }
        for (english, russian) in ru::categories::CATEGORIES {
            row(format!("category {english}"), russian);
        }
        for (english, russian) in ru::platform::WORDS {
            row(format!("word {english:?}"), russian);
        }
        for (key, russian) in ru::settings::SETTINGS {
            row(format!("setting {key}"), russian);
        }
    }
}
