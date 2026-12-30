//! The tables of one language as maps, built on first use.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::ru;

/// One language's translations.
pub(crate) struct Catalog {
    texts: HashMap<(&'static str, &'static str), &'static str>,
    counts: HashMap<&'static str, [&'static str; 4]>,
    commands: HashMap<&'static str, &'static str>,
    categories: HashMap<&'static str, &'static str>,
    platform: HashMap<&'static str, &'static str>,
    platform_titles: HashMap<(&'static str, &'static str), &'static str>,
}

impl Catalog {
    /// The translation of `english` in `context`.
    pub(crate) fn text(&self, context: &str, english: &str) -> Option<&'static str> {
        self.texts.get(&(context, english)).copied()
    }

    /// The four forms of the count whose English other form is `other`.
    pub(crate) fn plural(&self, other: &str) -> Option<[&'static str; 4]> {
        self.counts.get(other).copied()
    }

    /// The title of the command `id`.
    pub(crate) fn command(&self, id: &str) -> Option<&'static str> {
        self.commands.get(id).copied()
    }

    /// The name of the category `english`.
    pub(crate) fn category(&self, english: &str) -> Option<&'static str> {
        self.categories.get(english).copied()
    }

    /// The title of the command `id` whose English title on some platform is
    /// `english`, where that differs from the registry's.
    pub(crate) fn platform_title(&self, id: &str, english: &str) -> Option<&'static str> {
        self.platform_titles.get(&(id, english)).copied()
    }

    /// The translation of the platform word `english`.
    pub(crate) fn platform(&self, english: &str) -> Option<&'static str> {
        self.platform.get(english).copied()
    }
}

/// The Russian tables.
pub(crate) fn ru() -> &'static Catalog {
    static RU: OnceLock<Catalog> = OnceLock::new();
    RU.get_or_init(|| Catalog {
        texts: ru::ui::TEXTS
            .iter()
            .map(|(context, english, russian)| ((*context, *english), *russian))
            .collect(),
        counts: ru::ui::COUNTS.iter().copied().collect(),
        commands: ru::commands::COMMANDS.iter().copied().collect(),
        categories: ru::categories::CATEGORIES.iter().copied().collect(),
        platform: ru::platform::WORDS.iter().copied().collect(),
        platform_titles: ru::commands::PLATFORM_TITLES
            .iter()
            .map(|(id, english, russian)| ((*id, *english), *russian))
            .collect(),
    })
}
