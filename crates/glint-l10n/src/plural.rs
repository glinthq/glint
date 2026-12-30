//! Plural categories, by the rules of Unicode CLDR.

use crate::Locale;

/// The form a count takes, as CLDR names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plural {
    /// English 1; Russian 1, 21, 31, 101 («1 файл»).
    One,
    /// Russian 2–4, 22–24, 102 («2 файла»).
    Few,
    /// Russian 0, 5–20, 25–30, 100, 111 («5 файлов»).
    Many,
    /// Everything else: English 0 and 2+, Russian fractions.
    Other,
}

impl Plural {
    /// Its index in a Russian table's forms: one, few, many, other.
    pub(crate) const fn index(self) -> usize {
        match self {
            Plural::One => 0,
            Plural::Few => 1,
            Plural::Many => 2,
            Plural::Other => 3,
        }
    }
}

/// The form of the whole number `n` in `locale`.
///
/// Russian follows CLDR's integer rules: `one` when the last digit is 1 and the
/// last two are not 11; `few` when the last digit is 2–4 and the last two are not
/// 12–14; `many` otherwise. Fractions (`other`) are not counted in the interface.
///
/// ```
/// use glint_l10n::{Locale, Plural, plural};
/// assert_eq!(plural(Locale::Ru, 21), Plural::One);
/// assert_eq!(plural(Locale::Ru, 12), Plural::Many);
/// assert_eq!(plural(Locale::En, 2), Plural::Other);
/// ```
pub fn plural(locale: Locale, n: u64) -> Plural {
    match locale {
        Locale::En => {
            if n == 1 {
                Plural::One
            } else {
                Plural::Other
            }
        }
        Locale::Ru => {
            let (last, last_two) = (n % 10, n % 100);
            if last == 1 && last_two != 11 {
                Plural::One
            } else if (2..=4).contains(&last) && !(12..=14).contains(&last_two) {
                Plural::Few
            } else {
                Plural::Many
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_and_english_plurals() {
        for n in [1, 21, 31, 101, 1001] {
            assert_eq!(plural(Locale::Ru, n), Plural::One, "{n}");
        }
        for n in [2, 3, 4, 22, 24, 102] {
            assert_eq!(plural(Locale::Ru, n), Plural::Few, "{n}");
        }
        for n in [0, 5, 9, 10, 11, 12, 14, 19, 20, 25, 100, 111, 112] {
            assert_eq!(plural(Locale::Ru, n), Plural::Many, "{n}");
        }
        assert_eq!(plural(Locale::En, 1), Plural::One);
        for n in [0, 2, 5, 11, 21] {
            assert_eq!(plural(Locale::En, n), Plural::Other, "{n}");
        }
        // The words, as the popup counts its matches.
        let matches = |n| crate::count(Locale::Ru, n, "{n} match", "{n} matches", &[]);
        assert_eq!(matches(1), "1 совпадение");
        assert_eq!(matches(2), "2 совпадения");
        assert_eq!(matches(5), "5 совпадений");
        assert_eq!(matches(11), "11 совпадений");
        assert_eq!(matches(21), "21 совпадение");
        assert_eq!(matches(22), "22 совпадения");
        let english = |n| crate::count(Locale::En, n, "{n} match", "{n} matches", &[]);
        assert_eq!(english(1), "1 match");
        assert_eq!(english(4), "4 matches");
    }
}
