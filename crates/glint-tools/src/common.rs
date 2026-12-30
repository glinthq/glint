//! Small value types shared by several tools.

use std::ops::Range;
use std::path::Path;
use std::time::{Duration, SystemTime};

use glint_platform::num::saturate;

/// A position in a text file: 0-based line and **byte** column (the convention of
/// `glint-text`, `glint-syntax` and `glint-project` search results).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextPosition {
    /// 0-based line.
    pub line: u32,
    /// Byte column within the line.
    pub column: u32,
}

impl TextPosition {
    /// A position.
    pub const fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }
}

/// A range in a text file (see [`TextPosition`]).
pub type TextRange = Range<TextPosition>;

/// Renders an age ("now", "5 min", "3 h", "yesterday", "4 days", "3 wk", "2 mo", "1 y").
pub fn format_age(age: Duration) -> String {
    let secs = age.as_secs();
    const MIN: u64 = 60;
    const HOUR: u64 = 60 * MIN;
    const DAY: u64 = 24 * HOUR;
    match secs {
        s if s < MIN => "now".to_string(),
        s if s < HOUR => format!("{} min", s / MIN),
        s if s < DAY => format!("{} h", s / HOUR),
        s if s < 2 * DAY => "yesterday".to_string(),
        s if s < 14 * DAY => format!("{} days", s / DAY),
        s if s < 60 * DAY => format!("{} wk", s / (7 * DAY)),
        s if s < 365 * DAY => format!("{} mo", s / (30 * DAY)),
        s => format!("{} y", s / (365 * DAY)),
    }
}

/// The age of `then` relative to `now` (future times count as "now").
pub fn format_since(now: SystemTime, then: SystemTime) -> String {
    format_age(now.duration_since(then).unwrap_or_default())
}

/// The age of a Unix timestamp (seconds) relative to `now`.
pub fn format_since_unix(now: SystemTime, unix_secs: i64) -> String {
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(saturate::<u64>(unix_secs.max(0)));
    format_since(now, then)
}

/// The person's home folder (`$HOME`; the user profile on Windows).
pub fn home_dir() -> Option<std::path::PathBuf> {
    std::env::home_dir().filter(|home| !home.as_os_str().is_empty())
}

/// `~/…` for paths under `home`, the path itself otherwise.
pub fn tildify(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home
        && let Ok(rest) = path.strip_prefix(home)
    {
        if rest.as_os_str().is_empty() {
            return "~".to_string();
        }
        return format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display());
    }
    path.display().to_string()
}

/// Parent directory of a relative path for display (`"a/b/c.rs"` → `"a/b"`, `"c.rs"` → `""`).
pub fn parent_dir(path: &Path) -> String {
    path.parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn ages_read_naturally() {
        assert_eq!(format_age(Duration::from_secs(5)), "now");
        assert_eq!(format_age(Duration::from_secs(5 * 60)), "5 min");
        assert_eq!(format_age(Duration::from_secs(3 * 3600)), "3 h");
        assert_eq!(format_age(Duration::from_secs(30 * 3600)), "yesterday");
        assert_eq!(format_age(Duration::from_secs(4 * 86400)), "4 days");
        assert_eq!(format_age(Duration::from_secs(21 * 86400)), "3 wk");
        assert_eq!(format_age(Duration::from_secs(90 * 86400)), "3 mo");
        assert_eq!(format_age(Duration::from_secs(800 * 86400)), "2 y");
        let now = SystemTime::now();
        assert_eq!(format_since(now, now + Duration::from_secs(60)), "now");
    }

    #[test]
    fn paths_display_compactly() {
        let home = PathBuf::from("/Users/me");
        // `~`, then the rest as the system writes it: `~/src/glint`, on Windows
        // `~\src\glint`.
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            tildify(&home.join("src").join("glint"), Some(&home)),
            format!("~{sep}src{sep}glint")
        );
        assert_eq!(tildify(Path::new("/Users/me"), Some(&home)), "~");
        assert_eq!(tildify(Path::new("/opt/x"), Some(&home)), "/opt/x");
        assert_eq!(parent_dir(Path::new("a/b/c.rs")), "a/b");
        assert_eq!(parent_dir(Path::new("c.rs")), "");
    }
}
