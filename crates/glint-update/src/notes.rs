//! Release notes: `CHANGELOG.md` read as versions, each with a summary and a
//! detail.
//!
//! ```markdown
//! ## 0.3.0 — 2026-11-25
//!
//! - **Language servers:** Problems, completion, hover and go to definition.
//! - **Snippets:** VS Code snippets with tabstops.
//!
//! ### Language servers
//!
//! Free Markdown, up to the next version's heading.
//! ```
//!
//! The summary is the list right under a version's heading; every item names
//! its area in bold. Items with the same area form one row, in the order the
//! area first appears. Everything after the summary is the detail, kept as
//! Markdown for the UI to render.

use anyhow::{Result, bail};
use semver::Version;

/// The file the notes live in, at the repository root and inside a release
/// bundle.
pub const FILE_NAME: &str = "CHANGELOG.md";

/// The largest notes file an update's bundle may carry; a bigger one is
/// ignored.
pub const MAX_BYTES: u64 = 256 * 1024;

/// Every version's notes, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    /// Newest first, each version once.
    pub versions: Vec<VersionNotes>,
}

/// One version's notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionNotes {
    /// The version.
    pub version: Version,
    /// The release date as written, `YYYY-MM-DD`.
    pub date: String,
    /// The summary: one row per area.
    pub summary: Vec<Area>,
    /// The detail as Markdown; empty when the version has none.
    pub detail: String,
}

/// One row of a version's summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    /// The area's name, as written between `**` and `:**`.
    pub name: String,
    /// Its items, inline Markdown.
    pub items: Vec<String>,
}

/// Reads the notes. A heading that is not `## <version> — <YYYY-MM-DD>`, a
/// summary item without its area, a version without a summary and versions
/// out of order are errors that name their line.
pub fn parse(text: &str) -> Result<Notes> {
    let mut versions: Vec<VersionNotes> = Vec::new();
    let mut current: Option<Building> = None;
    // A `## ` inside a fenced code block is code, not the next version.
    let mut in_fence = false;
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let line = raw.trim_end();
        if !in_fence && let Some(rest) = line.strip_prefix("## ") {
            if let Some(done) = current.take() {
                versions.push(done.finish()?);
            }
            let (version, date) = heading(rest).ok_or_else(|| {
                anyhow::anyhow!(
                    "line {number}: a version heading is `## <version> — <YYYY-MM-DD>`, not `{line}`"
                )
            })?;
            if let Some(newer) = versions.last()
                && version >= newer.version
            {
                bail!(
                    "line {number}: {version} comes after {}; versions go newest first, each once",
                    newer.version
                );
            }
            current = Some(Building::new(version, date, number));
            continue;
        }
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        // Words before the first version belong to none.
        if let Some(building) = current.as_mut() {
            building.push(number, line)?;
        }
    }
    if let Some(done) = current.take() {
        versions.push(done.finish()?);
    }
    Ok(Notes { versions })
}

impl Notes {
    /// The versions at or below `version`, newest first: what a build of
    /// `version` may show.
    pub fn up_to(&self, version: &Version) -> Notes {
        Notes {
            versions: self
                .versions
                .iter()
                .filter(|notes| notes.version <= *version)
                .cloned()
                .collect(),
        }
    }

    /// The notes of one version.
    pub fn get(&self, version: &Version) -> Option<&VersionNotes> {
        self.versions.iter().find(|v| v.version == *version)
    }
}

impl VersionNotes {
    /// The date in words: `November 25, 2026`.
    pub fn long_date(&self) -> String {
        match self.date_parts() {
            Some((year, month, day)) => format!("{} {day}, {year}", MONTHS[month - 1]),
            None => self.date.clone(),
        }
    }

    /// The date without the year: `Nov 25`.
    pub fn short_date(&self) -> String {
        match self.date_parts() {
            Some((_, month, day)) => format!("{} {day}", &MONTHS[month - 1][..3]),
            None => self.date.clone(),
        }
    }

    fn date_parts(&self) -> Option<(u32, usize, u32)> {
        date(&self.date)
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// `0.3.0 — 2026-11-25` → the version and the date.
fn heading(rest: &str) -> Option<(Version, String)> {
    let (version, day) = rest.split_once(" — ")?;
    let version = Version::parse(version.trim()).ok()?;
    let day = day.trim();
    date(day)?;
    Some((version, day.to_owned()))
}

/// `2026-11-25` → year, month (1–12) and day (1–31).
fn date(text: &str) -> Option<(u32, usize, u32)> {
    let mut parts = text.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if parts.next().is_some() || !digits(year, 4) || !digits(month, 2) || !digits(day, 2) {
        return None;
    }
    let (year, month, day): (u32, usize, u32) =
        (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((year, month, day))
}

/// `**Area:** text` → the area and the text, both not empty.
fn area_item(item: &str) -> Option<(&str, &str)> {
    item.strip_prefix("**")
        .and_then(|rest| rest.split_once(":**"))
        .map(|(area, text)| (area.trim(), text.trim()))
        .filter(|(area, text)| !area.is_empty() && !text.is_empty())
}

/// Whether `line` ends a list instead of continuing its last item.
fn ends_list(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with('#') || line.starts_with("```") || line.starts_with('>')
}

/// Where a version's lines go while it is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Blank lines between the heading and the summary.
    BeforeSummary,
    /// The summary's items.
    Summary,
    /// Blank lines after an item: the summary goes on if an item follows.
    Gap,
    /// Everything after the summary.
    Detail,
}

/// A version being read.
struct Building {
    version: Version,
    date: String,
    line: usize,
    summary: Vec<Area>,
    /// The last item added, as (area, item), for a wrapped line.
    last: Option<(usize, usize)>,
    detail: Vec<String>,
    part: Part,
}

impl Building {
    fn new(version: Version, date: String, line: usize) -> Self {
        Building {
            version,
            date,
            line,
            summary: Vec::new(),
            last: None,
            detail: Vec::new(),
            part: Part::BeforeSummary,
        }
    }

    /// Reads one line of the version, the way Markdown reads a list: blank
    /// lines between items keep it one list, and a line that is not an item
    /// continues the one before it (indented or not) until a blank line, a
    /// heading, a fence or a quote ends the list.
    fn push(&mut self, number: usize, line: &str) -> Result<()> {
        let blank = line.trim().is_empty();
        let item = line.strip_prefix("- ");
        match self.part {
            Part::BeforeSummary if blank => {}
            Part::BeforeSummary => match item {
                Some(item) => {
                    self.part = Part::Summary;
                    self.item(number, item)?;
                }
                None => self.detail_line(line),
            },
            Part::Summary if blank => self.part = Part::Gap,
            Part::Summary => match item {
                Some(item) => self.item(number, item)?,
                None if ends_list(line) => self.detail_line(line),
                None => self.wrap(line),
            },
            Part::Gap if blank => {}
            // After a blank line only an item that names its area goes on with
            // the summary; a plain list there is the detail's.
            Part::Gap => match item.filter(|item| area_item(item).is_some()) {
                Some(item) => {
                    self.part = Part::Summary;
                    self.item(number, item)?;
                }
                None => self.detail_line(line),
            },
            Part::Detail => self.detail.push(line.to_owned()),
        }
        Ok(())
    }

    fn detail_line(&mut self, line: &str) {
        self.part = Part::Detail;
        self.detail.push(line.to_owned());
    }

    /// A wrapped item: the line goes on the last item's text.
    fn wrap(&mut self, line: &str) {
        if let Some((area, item)) = self.last {
            let text = &mut self.summary[area].items[item];
            text.push(' ');
            text.push_str(line.trim());
        }
    }

    /// `**Area:** text` → the item, under its area.
    fn item(&mut self, number: usize, item: &str) -> Result<()> {
        let Some((area, text)) = area_item(item) else {
            bail!("line {number}: a summary item is `- **Area:** text`, not `- {item}`");
        };
        let index = match self.summary.iter().position(|a| a.name == area) {
            Some(index) => index,
            None => {
                self.summary.push(Area {
                    name: area.to_owned(),
                    items: Vec::new(),
                });
                self.summary.len() - 1
            }
        };
        self.summary[index].items.push(text.to_owned());
        self.last = Some((index, self.summary[index].items.len() - 1));
        Ok(())
    }

    fn finish(self) -> Result<VersionNotes> {
        if self.summary.is_empty() {
            bail!(
                "line {}: {} has no summary: a list of `- **Area:** text` right under its heading",
                self.line,
                self.version
            );
        }
        Ok(VersionNotes {
            version: self.version,
            date: self.date,
            summary: self.summary,
            detail: self.detail.join("\n").trim().to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Release notes

Some words before the first version are not part of any version.

## 0.3.0 — 2026-11-25

- **Language servers:** Problems, completion and hover.
- **Snippets:** VS Code snippets with `Tab` stops.
- **Language servers:** Rename across files,
  wrapped onto a second line.

### Language servers

Glint now talks to the server.

```text
## not a heading inside a fence
```

## 0.2.0 — 2026-11-24

- **Windows and Linux:** Glint runs there too.

## 0.1.0 — 2026-11-20

- **First release:** Islands, the editor and the terminal.
";

    fn area(name: &str, items: &[&str]) -> Area {
        Area {
            name: name.into(),
            items: items.iter().map(|item| (*item).to_owned()).collect(),
        }
    }

    #[test]
    fn a_changelog_is_read_and_cut_to_a_version() {
        let notes = parse(SAMPLE).expect("parses");
        let [latest, second, first] = &notes.versions[..] else {
            panic!("{notes:?}");
        };
        let servers = [
            "Problems, completion and hover.",
            "Rename across files, wrapped onto a second line.",
        ];
        let read = VersionNotes {
            version: Version::new(0, 3, 0),
            date: "2026-11-25".into(),
            summary: vec![
                area("Language servers", &servers),
                area("Snippets", &["VS Code snippets with `Tab` stops."]),
            ],
            detail: "### Language servers\n\nGlint now talks to the server.\n\n```text\n## not a heading inside a fence\n```".into(),
        };
        assert_eq!(*latest, read);
        assert_eq!(latest.long_date(), "November 25, 2026");
        assert_eq!(latest.short_date(), "Nov 25");
        let everywhere = area("Windows and Linux", &["Glint runs there too."]);
        assert_eq!(second.summary, [everywhere]);
        assert_eq!(second.detail, "");

        // A build shows the notes of its own version and of those before.
        assert_eq!(notes.get(&Version::new(0, 1, 0)), Some(first));
        for (build, shown) in [
            ((0, 3, 0), 3),
            ((0, 2, 5), 2),
            ((0, 2, 0), 2),
            ((0, 0, 9), 0),
        ] {
            let cut = notes.up_to(&Version::new(build.0, build.1, build.2));
            assert_eq!(cut.versions, notes.versions[3 - shown..], "{build:?}");
        }
    }

    /// Markdown's own rules of a list: a blank line between two items keeps it one list, and a
    /// line that goes on with an item need not be indented.
    #[test]
    fn a_loosely_written_list_is_read_whole() {
        let list = "## 0.4.0 — 2026-12-01\n\n- **A:** one\nand the rest.\n\n- **B:** two.\n";
        for detail in [
            "",
            "\nWords.\n\n- **C:** later",
            "\n- no area",
            "### More\n\nWords.",
        ] {
            let notes = parse(&format!("{list}{detail}")).expect(detail);
            let [version] = &notes.versions[..] else {
                panic!("{notes:?}");
            };
            let summary = [area("A", &["one and the rest."]), area("B", &["two."])];
            assert_eq!(version.summary, summary, "{detail}");
            assert_eq!(version.detail, detail.trim());
        }
    }

    #[test]
    fn a_broken_changelog_names_its_line() {
        const DAY: &str = "2026-11-25";
        const ITEM: &str = "- **Area:** text";
        const NEW: &str = "## 0.3.0 — 2026-11-25";
        let refused = |lines: &[&str], why: &str| {
            let error = parse(&lines.join("\n")).expect_err(why).to_string();
            assert_eq!(error, why);
        };
        for heading in [
            "0.3.0",
            &format!("0.3.0 - {DAY}"),
            &format!("v0.3.0 — {DAY}"),
            "0.3.0 — 25.11.2026",
            "0.3.0 — 2026-13-01",
            "0.3.0 — 2026-11-32",
        ] {
            let line = format!("## {heading}");
            let wanted = "a version heading is `## <version> — <YYYY-MM-DD>`";
            refused(
                &["# Notes", "", &line, ITEM],
                &format!("line 3: {wanted}, not `{line}`"),
            );
        }
        #[rustfmt::skip]
        let broken: [(&[&str], &str); 5] = [
            (&[NEW, ITEM, "- no area"], "line 3: a summary item is `- **Area:** text`, not `- no area`"),
            (&[NEW, "- **Area:**"], "line 2: a summary item is `- **Area:** text`, not `- **Area:**`"),
            (&[NEW, "", "Prose."], "line 1: 0.3.0 has no summary: a list of `- **Area:** text` right under its heading"),
            (&["## 0.2.0 — 2026-11-24", ITEM, "", NEW, ITEM], "line 4: 0.3.0 comes after 0.2.0; versions go newest first, each once"),
            (&[NEW, ITEM, "", NEW, ITEM], "line 4: 0.3.0 comes after 0.3.0; versions go newest first, each once"),
        ];
        for (lines, why) in broken {
            refused(lines, why);
        }
    }
}
