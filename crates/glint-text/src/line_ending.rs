//! Line-ending detection, normalization and restoration.
//!
//! Buffers always hold `\n` internally. The document's original style is
//! detected on load and re-applied when the text is written back.

use std::borrow::Cow;
use std::fmt;

/// A line-ending style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineEnding {
    /// `\n` (Unix, macOS).
    #[default]
    Lf,
    /// `\r\n` (Windows).
    CrLf,
    /// `\r` (classic Mac OS).
    Cr,
}

impl LineEnding {
    /// The line break as a string.
    pub const fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }

    /// Short label for a status bar (`LF`, `CRLF`, `CR`).
    pub const fn label(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::CrLf => "CRLF",
            LineEnding::Cr => "CR",
        }
    }
}

impl fmt::Display for LineEnding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Counts of each line-ending kind found in a text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineEndingStats {
    /// Lone `\n`.
    pub lf: usize,
    /// `\r\n` pairs.
    pub crlf: usize,
    /// Lone `\r`.
    pub cr: usize,
}

impl LineEndingStats {
    /// Counts line endings in `text`.
    pub fn of(text: &str) -> Self {
        let mut stats = Self::default();
        stats.add(text.as_bytes(), false);
        stats
    }

    /// Adds the counts of `bytes`. `prev_was_cr` tells whether the byte before
    /// `bytes` was a `\r` (streaming); returns whether the last byte is `\r`.
    /// A trailing `\r` is counted as a lone CR; when the next chunk starts with
    /// `\n` call this with `prev_was_cr = true` and it is reclassified.
    pub fn add(&mut self, bytes: &[u8], prev_was_cr: bool) -> bool {
        let total_lf = bytes.iter().filter(|&&b| b == b'\n').count();
        let total_cr = bytes.iter().filter(|&&b| b == b'\r').count();
        let mut crlf = 0;
        if total_cr > 0 && total_lf > 0 {
            crlf = bytes.windows(2).filter(|w| w == b"\r\n").count();
        }
        let mut lf = total_lf - crlf;
        let cr = total_cr - crlf;
        if prev_was_cr && bytes.first() == Some(&b'\n') {
            // The previous chunk's trailing CR was counted as lone.
            self.cr = self.cr.saturating_sub(1);
            lf -= 1;
            crlf += 1;
        }
        self.lf += lf;
        self.crlf += crlf;
        self.cr += cr;
        bytes.last() == Some(&b'\r')
    }

    /// Total number of line breaks.
    pub fn total(&self) -> usize {
        self.lf + self.crlf + self.cr
    }

    /// The majority kind (ties prefer LF, then CRLF); `None` without breaks.
    pub fn majority(&self) -> Option<LineEnding> {
        if self.total() == 0 {
            return None;
        }
        let mut best = (LineEnding::Lf, self.lf);
        if self.crlf > best.1 {
            best = (LineEnding::CrLf, self.crlf);
        }
        if self.cr > best.1 {
            best = (LineEnding::Cr, self.cr);
        }
        Some(best.0)
    }
}

/// Converts `\r\n` and lone `\r` to `\n`. Borrows when nothing changes.
pub fn normalize(text: &str) -> Cow<'_, str> {
    if !text.contains('\r') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('\r') {
        out.push_str(&rest[..i]);
        out.push('\n');
        rest = &rest[i + 1..];
        if rest.starts_with('\n') {
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Converts `\n` in normalized text to `ending`.
pub fn denormalize(text: &str, ending: LineEnding) -> Cow<'_, str> {
    if ending == LineEnding::Lf || !text.contains('\n') {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace('\n', ending.as_str()))
}

/// Streaming normalizer: feed chunks, get LF-only text; handles a `\r\n` pair
/// split across chunks.
#[derive(Debug, Default)]
pub struct Normalizer {
    pending_cr: bool,
    stats: LineEndingStats,
    prev_was_cr: bool,
}

impl Normalizer {
    /// Creates a normalizer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Normalizes `chunk`, appending to `out`.
    pub fn push(&mut self, chunk: &str, out: &mut String) {
        if chunk.is_empty() {
            return;
        }
        self.prev_was_cr = self.stats.add(chunk.as_bytes(), self.prev_was_cr);
        let mut rest = chunk;
        if self.pending_cr {
            // The CR was already emitted as '\n'; swallow a following LF.
            if rest.starts_with('\n') {
                rest = &rest[1..];
            }
            self.pending_cr = false;
        }
        while let Some(i) = rest.find('\r') {
            out.push_str(&rest[..i]);
            out.push('\n');
            rest = &rest[i + 1..];
            if rest.is_empty() {
                self.pending_cr = true;
            } else if rest.starts_with('\n') {
                rest = &rest[1..];
            }
        }
        out.push_str(rest);
    }

    /// Line-ending counts seen so far.
    pub fn stats(&self) -> LineEndingStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization() {
        assert!(matches!(normalize("a\nb"), Cow::Borrowed(_)));
        assert_eq!(normalize("a\r\nb\rc\n\r\n"), "a\nb\nc\n\n");
        assert_eq!(normalize("\r"), "\n");
        assert_eq!(normalize("\r\r\n"), "\n\n");
        assert_eq!(denormalize("a\nb\n", LineEnding::CrLf), "a\r\nb\r\n");
        assert_eq!(denormalize("a\nb", LineEnding::Cr), "a\rb");
    }
}
