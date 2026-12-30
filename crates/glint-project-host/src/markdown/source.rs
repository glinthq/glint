//! The text a Markdown preview hands to `TextView`, and where its blocks come from.
//!
//! `TextView` draws one row of its list per top-level block of the document, in the
//! order `markdown-rs` (the `markdown` crate, the version gpui-kit uses) parses them.
//! The preview parses the same text with the same options to learn the source lines
//! of each row: that is what scrolls the preview with its editor, marks the caret's
//! block and finds a heading for an `#anchor`.
//!
//! Three changes are made to the file's text first, all keeping every line where it
//! is, so a line of the prepared text is the same line of the file:
//! - a YAML front matter block is blanked (the preview does not show it);
//! - a `<picture>` takes the `<source>` that matches the theme, as a browser does;
//! - a link by name (`[text][name]`) gets its address, which `TextView` forgets.

use std::ops::Range;

use glint_platform::crash;
use glint_platform::num::saturate;
use glint_ui::markdown::links_by_name;

/// The file's text prepared for `TextView`, with the source lines of its blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prepared {
    /// What `TextView` renders.
    pub text: String,
    /// The top-level blocks, in order: block `i` is row `i` of the view's list.
    pub blocks: Vec<Block>,
}

/// One top-level block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// 0-based lines of the file the block spans, end exclusive.
    pub lines: Range<u32>,
    /// The block is a heading.
    pub heading: Option<Heading>,
}

/// A heading, with the anchor GitHub gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// 1 to 6.
    pub level: u8,
    /// Its text.
    pub text: String,
    /// GitHub's anchor (`#install`, `#before-a-release-1`).
    pub slug: String,
}

impl Prepared {
    /// The block that holds 0-based `line`, or the last one that starts before it
    /// (a blank line between blocks belongs to the block above).
    pub fn block_at_line(&self, line: u32) -> Option<usize> {
        let after = self.blocks.partition_point(|b| b.lines.start <= line);
        after.checked_sub(1)
    }

    /// The block whose heading has the anchor `slug` (compared as GitHub does:
    /// without case).
    pub fn block_of_slug(&self, slug: &str) -> Option<usize> {
        let slug = slug.to_lowercase();
        self.blocks
            .iter()
            .position(|b| b.heading.as_ref().is_some_and(|h| h.slug == slug))
    }

    /// The heading at or above block `ix`: the info bar's breadcrumb.
    pub fn heading_above(&self, ix: usize) -> Option<&Heading> {
        self.blocks
            .get(..=ix.min(self.blocks.len().saturating_sub(1)))?
            .iter()
            .rev()
            .find_map(|b| b.heading.as_ref())
    }
}

/// Prepares `source` for the preview: front matter blanked, `<picture>` resolved
/// for a dark or a light theme, and the blocks found.
pub fn prepare(source: &str, dark: bool) -> Prepared {
    let text = resolve_pictures(&blank_front_matter(source), dark);
    let text = links_by_name(&text).into_owned();
    let blocks = blocks(&text);
    Prepared { text, blocks }
}

/// The options `TextView` parses with (gpui-base's `MarkdownExtensions` without
/// front matter, MDX or a switch-off of raw HTML): GitHub-flavored Markdown with math.
fn parse_options() -> markdown::ParseOptions {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    options
}

/// The top-level blocks of `text`, with their lines and headings.
fn blocks(text: &str) -> Vec<Block> {
    // The parser panics on some texts (wooorm/markdown-rs#275); the kit shows such a text as it is.
    let parsed = crash::catching(|| markdown::to_mdast(text, &parse_options()));
    let Some(Ok(markdown::mdast::Node::Root(root))) = parsed else {
        return Vec::new();
    };
    let mut slugs = Slugs::default();
    root.children
        .iter()
        .map(|node| {
            let lines = node.position().map_or(0..0, |p| {
                // Positions are 1-based; the end line is the block's last line.
                saturate::<u32>(p.start.line.saturating_sub(1))..saturate::<u32>(p.end.line)
            });
            let heading = match node {
                markdown::mdast::Node::Heading(h) => {
                    let text = node.to_string();
                    Some(Heading {
                        level: h.depth,
                        slug: slugs.next(&text),
                        text,
                    })
                }
                _ => None,
            };
            Block { lines, heading }
        })
        .collect()
}

/// GitHub's heading anchors: lower case, letters, digits, `-` and `_` kept, spaces
/// as `-`, everything else dropped; a repeated anchor gets `-1`, `-2`, ….
#[derive(Default)]
struct Slugs {
    seen: std::collections::HashMap<String, usize>,
}

impl Slugs {
    fn next(&mut self, text: &str) -> String {
        let base = slug(text);
        let count = self.seen.entry(base.clone()).or_insert(0);
        let slug = if *count == 0 {
            base
        } else {
            format!("{base}-{count}")
        };
        *count += 1;
        slug
    }
}

/// GitHub's anchor of a heading's text, before repeats are numbered.
pub fn slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .collect()
}

/// `source` with a YAML front matter block (`---` on the first line, up to a line
/// of `---` or `...`) turned into empty lines. Anything else is returned as is.
pub fn blank_front_matter(source: &str) -> String {
    let mut lines = source.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return String::new();
    };
    if first.trim_end() != "---" {
        return source.to_string();
    }
    let mut end = None;
    let mut offset = first.len();
    for line in lines {
        offset += line.len();
        let bare = line.trim_end();
        if bare == "---" || bare == "..." {
            end = Some(offset);
            break;
        }
    }
    let Some(end) = end else {
        return source.to_string();
    };
    let mut text = String::with_capacity(source.len());
    for line in source[..end].split_inclusive('\n') {
        if line.ends_with("\r\n") {
            text.push_str("\r\n");
        } else if line.ends_with('\n') {
            text.push('\n');
        }
    }
    text.push_str(&source[end..]);
    text
}

/// `source` with the `<img>` of each `<picture>` pointing at the `<source>` whose
/// `media` is `(prefers-color-scheme: dark)` (or `light`) when the theme is that,
/// as a browser picks. Lines stay where they are.
pub fn resolve_pictures(source: &str, dark: bool) -> String {
    let lower = source.to_ascii_lowercase();
    let mut text = String::with_capacity(source.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(start) = lower[from..].find("<picture").map(|i| from + i) {
        let Some(end) = lower[start..].find("</picture").map(|i| start + i) else {
            break;
        };
        from = end;
        let inner = start..end;
        let Some(chosen) = chosen_source(&source[inner.clone()], &lower[inner.clone()], dark)
        else {
            continue;
        };
        let Some(src) = img_src(&lower[inner]).map(|r| (r.start + start)..(r.end + start)) else {
            continue;
        };
        text.push_str(&source[copied..src.start]);
        text.push_str(&chosen);
        copied = src.end;
    }
    text.push_str(&source[copied..]);
    text
}

/// The `srcset` of the first `<source>` in `inner` whose media matches the theme.
fn chosen_source(inner: &str, lower: &str, dark: bool) -> Option<String> {
    let wanted = if dark { "dark" } else { "light" };
    let mut from = 0;
    while let Some(start) = lower[from..].find("<source").map(|i| from + i) {
        let end = lower[start..].find('>').map_or(lower.len(), |i| start + i);
        from = end;
        let tag = start..end;
        let (Some(media), Some(srcset)) = (
            attribute(&lower[tag.clone()], "media"),
            attribute(&lower[tag.clone()], "srcset"),
        ) else {
            continue;
        };
        let media = &lower[tag.start + media.start..tag.start + media.end];
        if !media.contains("prefers-color-scheme") || !media.contains(wanted) {
            continue;
        }
        let value = &inner[tag.start + srcset.start..tag.start + srcset.end];
        // The first candidate of a set (`a.png 1x, b.png 2x`).
        let first = value.split(',').next()?.split_whitespace().next()?;
        return Some(first.to_string());
    }
    None
}

/// Where the value of the `src` attribute of the first `<img>` in `lower` is.
fn img_src(lower: &str) -> Option<Range<usize>> {
    let start = lower.find("<img")?;
    let end = lower[start..].find('>').map_or(lower.len(), |i| start + i);
    let value = attribute(&lower[start..end], "src")?;
    Some((start + value.start)..(start + value.end))
}

/// The value of attribute `name` in the HTML tag text `tag` (`src`, `alt`),
/// matched without case.
pub fn attribute_value(tag: &str, name: &str) -> Option<String> {
    let range = attribute(&tag.to_ascii_lowercase(), name)?;
    Some(tag[range].to_string())
}

/// Where the value of attribute `name` is in the tag text `tag` (quoted with `"` or
/// `'`, or bare).
fn attribute(tag: &str, name: &str) -> Option<Range<usize>> {
    let bytes = tag.as_bytes();
    let mut from = 0;
    while let Some(at) = tag[from..].find(name).map(|i| from + i) {
        from = at + name.len();
        let before = at.checked_sub(1).map(|i| bytes[i]);
        if !before.is_some_and(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let mut i = at + name.len();
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        return match bytes.get(i) {
            Some(&quote @ (b'"' | b'\'')) => {
                let start = i + 1;
                let end = tag[start..].find(quote as char).map(|j| start + j)?;
                Some(start..end)
            }
            Some(_) => {
                let start = i;
                let end = tag[start..]
                    .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                    .map_or(tag.len(), |j| start + j);
                Some(start..end)
            }
            None => None,
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const README: &str = "# Glint\n\nA fast editor.\nWritten in Rust.\n\n## Install\n\n| System | How |\n| --- | --- |\n| macOS | the disk image |\n\n> [!NOTE]\n> Rust 1.100.0.\n\n```bash\ncargo run\n```\n\n## Install\n";

    #[test]
    fn blocks_have_their_lines() {
        let prepared = prepare(README, true);
        let lines: Vec<_> = prepared.blocks.iter().map(|b| b.lines.clone()).collect();
        assert_eq!(
            lines,
            vec![0..1, 2..4, 5..6, 7..10, 11..13, 14..17, 18..19],
            "heading, paragraph, heading, table, alert, code, heading"
        );
        assert_eq!(prepared.block_at_line(3), Some(1));
        assert_eq!(
            prepared.block_at_line(4),
            Some(1),
            "a blank line belongs above"
        );
        assert_eq!(prepared.block_at_line(15), Some(5));
        assert_eq!(prepared.block_at_line(100), Some(6));
        assert_eq!(prepare("", true).block_at_line(0), None);
        assert_eq!(
            prepared.heading_above(4).map(|h| h.text.as_str()),
            Some("Install")
        );
        assert_eq!(
            prepared.heading_above(1).map(|h| h.text.as_str()),
            Some("Glint")
        );
    }

    #[test]
    fn slugs_like_github() {
        let prepared = prepare(README, true);
        let slugs: Vec<_> = prepared
            .blocks
            .iter()
            .filter_map(|b| b.heading.as_ref().map(|h| h.slug.as_str()))
            .collect();
        assert_eq!(slugs, ["glint", "install", "install-1"]);
        assert_eq!(slug("What's new in 0.3.0?"), "whats-new-in-030");
        assert_eq!(slug("  `Cargo.toml` & co  "), "cargotoml--co");
        assert_eq!(slug("Über_uns"), "über_uns");
        assert_eq!(prepared.block_of_slug("Install-1"), Some(6));
        assert_eq!(prepared.block_of_slug("missing"), None);
    }

    /// The parser panics on this text. `TextView` shows it as it is, with no blocks to scroll by.
    #[test]
    fn a_text_the_parser_cannot_read() {
        let text = "Title\n===\n---\nMore\n===\n\n[words][w]\n\n[w]: https://words.example\n";
        let prepared = prepare(text, true);
        assert_eq!(prepared.text, text);
        assert_eq!(prepared.blocks, []);
    }

    #[test]
    fn hides_front_matter() {
        let text = "---\ntitle: Notes\ntags: [a]\n---\n# Notes\n";
        let blanked = blank_front_matter(text);
        assert_eq!(blanked, "\n\n\n\n# Notes\n");
        let prepared = prepare(text, true);
        assert_eq!(prepared.blocks.len(), 1);
        assert_eq!(prepared.blocks[0].lines, 4..5, "lines stay where they were");
        // `...` closes it too, CRLF is kept, and a lone `---` is a rule, not front matter.
        assert_eq!(
            blank_front_matter("---\r\na: 1\r\n...\r\nx"),
            "\r\n\r\n\r\nx"
        );
        assert_eq!(blank_front_matter("---\nno end\n"), "---\nno end\n");
        assert_eq!(blank_front_matter("text\n---\n"), "text\n---\n");
    }

    #[test]
    fn picture_follows_the_theme() {
        let text = "<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"logo-dark.svg\">\n  <img src=\"logo-light.svg\" alt=\"Glint\" height=\"56\">\n</picture>\n\nText.\n";
        let dark = resolve_pictures(text, true);
        assert!(
            dark.contains("<img src=\"logo-dark.svg\" alt=\"Glint\""),
            "{dark}"
        );
        assert_eq!(dark.lines().count(), text.lines().count());
        // No source for light: the img stays as written.
        assert_eq!(resolve_pictures(text, false), text);
        let both = "<PICTURE><source srcset='l.png 1x, l2.png 2x' media='(prefers-color-scheme: light)'><source media=\"(prefers-color-scheme: dark)\" srcset=\"d.png\"><img alt=x src=f.png></picture>";
        assert!(resolve_pictures(both, false).contains("src=l.png>"));
        assert!(resolve_pictures(both, true).contains("src=d.png>"));
        // Text without pictures is untouched, and an unclosed one is left alone.
        assert_eq!(resolve_pictures("<img src=a.png>", true), "<img src=a.png>");
        assert_eq!(
            resolve_pictures("<picture><img src=a>", true),
            "<picture><img src=a>"
        );
    }
}
