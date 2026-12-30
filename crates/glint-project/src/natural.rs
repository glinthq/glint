//! Natural, case-insensitive ordering of file names (`file2` < `file10`, `a` < `B`).
//!
//! The comparison is a *total order* (consistent with `==`): names that only differ in case or
//! in leading zeros are ordered by a final byte-wise tie-break, so sorting is deterministic.

use std::cmp::Ordering;

/// Compares two file names naturally and case-insensitively.
///
/// Rules, applied left to right:
/// - runs of ASCII digits compare by numeric value (`9` < `10`, arbitrary length, no overflow);
/// - a digit run sorts before any other character at the same position;
/// - other characters compare by their lowercase form with Latin diacritics folded
///   (`Ärger` sorts next to `apfel`, `Éclair` next to `eclair`, like Finder and VS Code);
/// - a shorter name that is a prefix of the other sorts first.
///
/// Names that compare equal under these rules fall back to comparing unfolded lowercase
/// characters (`eclair` < `éclair`) and finally bytes (`A` < `a`, `a01` < `a1`), so
/// `natural_cmp(a, b) == Ordering::Equal` exactly when `a == b`.
///
/// ```
/// use glint_project::natural_cmp;
/// let mut names = vec!["file10.rs", "File2.rs", "file1.rs", "a.rs", "Ärger.md"];
/// names.sort_by(|a, b| natural_cmp(a, b));
/// assert_eq!(names, ["a.rs", "Ärger.md", "file1.rs", "File2.rs", "file10.rs"]);
/// ```
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let folded = natural_cmp_level(a, b, Level::Folded);
    if folded != Ordering::Equal {
        return folded;
    }
    // For ASCII the folded and lowercase levels are identical.
    if !(a.is_ascii() && b.is_ascii()) {
        let lower = natural_cmp_level(a, b, Level::Lowercase);
        if lower != Ordering::Equal {
            return lower;
        }
    }
    a.cmp(b)
}

/// Orders directory entries: directories first, then [`natural_cmp`] by name.
pub fn entry_cmp(a_is_dir: bool, a_name: &str, b_is_dir: bool, b_name: &str) -> Ordering {
    b_is_dir
        .cmp(&a_is_dir)
        .then_with(|| natural_cmp(a_name, b_name))
}

/// How characters (outside digit runs) are compared at one level of [`natural_cmp`].
#[derive(Clone, Copy)]
enum Level {
    /// Simple case folding + Latin diacritics removed (`É` → `e`).
    Folded,
    /// Full lowercase mapping.
    Lowercase,
}

fn fold(c: char) -> char {
    use nucleo_matcher::chars;
    chars::to_lower_case(chars::normalize(c))
}

/// One level of the natural comparison (a total preorder: a lexicographic order over
/// "number" and "character key" tokens).
fn natural_cmp_level(a: &str, b: &str, level: Level) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    loop {
        match (i < a.len(), j < b.len()) {
            (false, false) => return Ordering::Equal,
            (false, true) => return Ordering::Less,
            (true, false) => return Ordering::Greater,
            (true, true) => {}
        }
        let (ca, cb) = (a[i], b[j]);
        match (ca.is_ascii_digit(), cb.is_ascii_digit()) {
            (true, true) => {
                let end_a = digit_run_end(a, i);
                let end_b = digit_run_end(b, j);
                let ord = compare_numbers(&a[i..end_a], &b[j..end_b]);
                if ord != Ordering::Equal {
                    return ord;
                }
                i = end_a;
                j = end_b;
            }
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {
                // Compare one character (not byte) at a time.
                let (char_a, len_a) = decode_char(a, i);
                let (char_b, len_b) = decode_char(b, j);
                let ord = if char_a.is_ascii() && char_b.is_ascii() {
                    char_a
                        .to_ascii_lowercase()
                        .cmp(&char_b.to_ascii_lowercase())
                } else {
                    match level {
                        Level::Folded => fold(char_a).cmp(&fold(char_b)),
                        Level::Lowercase => char_a.to_lowercase().cmp(char_b.to_lowercase()),
                    }
                };
                if ord != Ordering::Equal {
                    return ord;
                }
                i += len_a;
                j += len_b;
            }
        }
    }
}

fn digit_run_end(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|b| !b.is_ascii_digit())
        .map_or(bytes.len(), |n| start + n)
}

/// Compares two ASCII digit strings by value without parsing (no overflow).
fn compare_numbers(a: &[u8], b: &[u8]) -> Ordering {
    let strip = |s: &[u8]| -> usize { s.iter().take_while(|&&d| d == b'0').count() };
    let a = &a[strip(a)..];
    let b = &b[strip(b)..];
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// Decodes the UTF-8 character starting at byte `i` (which is always a char boundary here,
/// because the caller only ever advances by whole characters or ASCII digit runs).
fn decode_char(bytes: &[u8], i: usize) -> (char, usize) {
    let width = match bytes[i] {
        b if b < 0x80 => 1,
        b if b >= 0xF0 => 4,
        b if b >= 0xE0 => 3,
        _ => 2,
    };
    let end = (i + width).min(bytes.len());
    std::str::from_utf8(&bytes[i..end])
        .ok()
        .and_then(|s| s.chars().next())
        .map_or((char::REPLACEMENT_CHARACTER, 1), |c| (c, c.len_utf8()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Names as they come, and in the order of the tree. A folder ends in `/`.
    const NAMES: [(&str, &str); 8] = [
        (
            "file10 file2 file1 file02 file",
            "file file1 file02 file2 file10",
        ),
        ("v1.10.0 v1.9.3", "v1.9.3 v1.10.0"),
        // Longer than any integer.
        (
            "100000000000000000000000000 99999999999999999999999999",
            "99999999999999999999999999 100000000000000000000000000",
        ),
        (
            "b readme A README a B Cargo.toml build.rs",
            "A a B b build.rs Cargo.toml README readme",
        ),
        ("ab a_ a- a1", "a1 a- a_ ab"),
        (
            "Ärger zebra apfel Éclair été eclair Zürich",
            "apfel Ärger eclair Éclair été zebra Zürich",
        ),
        // The table of accents has no Cyrillic; its capitals still count as its letters.
        ("яблоко Банан арбуз", "арбуз Банан яблоко"),
        ("a z/ a10/ a9/", "a9/ a10/ z/ a"),
    ];

    #[test]
    fn names_sort_as_a_person_reads_them() {
        for (names, want) in NAMES {
            let mut sorted: Vec<&str> = names.split(' ').collect();
            sorted.sort_by(|a, b| entry_cmp(a.ends_with('/'), a, b.ends_with('/'), b));
            assert_eq!(sorted.join(" "), want);
        }
    }

    fn name() -> impl Strategy<Value = String> {
        prop::string::string_regex("[a-cA-C0-2_.éÉäÄßё-]{0,7}").expect("valid regex")
    }

    proptest! {
        /// Else a sort panics, or puts the same names in another order each time.
        #[test]
        fn the_order_is_total(a in name(), b in name(), c in name()) {
            let names = [&a, &b, &c];
            for x in names {
                for y in names {
                    let order = natural_cmp(x, y);
                    prop_assert_eq!(order == Ordering::Equal, x == y);
                    prop_assert_eq!(order, natural_cmp(y, x).reverse());
                    for z in names {
                        if order.is_le() && natural_cmp(y, z).is_le() {
                            prop_assert!(natural_cmp(x, z).is_le());
                        }
                    }
                }
            }
        }
    }
}
