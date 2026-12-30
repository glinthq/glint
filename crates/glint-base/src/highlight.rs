//! The popup's preview of a file, with tree-sitter highlighting (glint-syntax), and what the
//! theme gives each kind of highlight and symbol.

use std::ops::Range;
use std::path::Path;

use glint_syntax::{HighlightKind, LanguageId, Rope, SymbolKind, SyntaxTree};
use glint_theme::Theme;
use gpui_kit::{FontStyle, FontWeight, HighlightStyle, Hsla};

/// Theme color of a highlight kind.
pub fn color(kind: HighlightKind, t: &Theme) -> Hsla {
    let s = &t.syntax;
    match kind {
        HighlightKind::Text => s.text,
        HighlightKind::Comment => s.comment,
        HighlightKind::DocComment => s.doc_comment,
        HighlightKind::Keyword => s.keyword,
        HighlightKind::Control => s.control,
        HighlightKind::Function => s.function,
        HighlightKind::Method => s.method,
        HighlightKind::Macro => s.macro_,
        HighlightKind::Type => s.r#type,
        HighlightKind::BuiltinType => s.builtin_type,
        HighlightKind::Constructor => s.constructor,
        HighlightKind::Variable => s.variable,
        HighlightKind::VariableBuiltin => s.variable_builtin,
        HighlightKind::Parameter => s.parameter,
        HighlightKind::Property => s.property,
        HighlightKind::Constant => s.constant,
        HighlightKind::Number => s.number,
        HighlightKind::Boolean => s.boolean,
        HighlightKind::String => s.string,
        HighlightKind::StringEscape => s.string_escape,
        HighlightKind::StringSpecial => s.string_special,
        HighlightKind::Character => s.character,
        HighlightKind::Operator => s.operator,
        HighlightKind::Punctuation => s.punctuation,
        HighlightKind::PunctuationBracket => s.punctuation_bracket,
        HighlightKind::Attribute => s.attribute,
        HighlightKind::Namespace => s.namespace,
        HighlightKind::Label => s.label,
        HighlightKind::Tag => s.tag,
        HighlightKind::Link => s.link,
        HighlightKind::Emphasis => s.emphasis,
        HighlightKind::Title => s.title,
    }
}

/// Text style of a highlight kind (comments italic, titles bold).
pub fn style(kind: HighlightKind, t: &Theme) -> HighlightStyle {
    HighlightStyle {
        color: Some(color(kind, t)),
        font_style: matches!(kind, HighlightKind::Comment | HighlightKind::DocComment)
            .then_some(FontStyle::Italic),
        font_weight: matches!(kind, HighlightKind::Title).then_some(FontWeight::SEMIBOLD),
        ..Default::default()
    }
}

/// glint-syntax symbol kind → glint-ui badge kind.
pub fn ui_symbol_kind(kind: SymbolKind) -> glint_ui::SymbolKind {
    use glint_ui::SymbolKind as U;
    match kind {
        SymbolKind::Module => U::Module,
        SymbolKind::Class => U::Class,
        SymbolKind::Struct => U::Struct,
        SymbolKind::Enum => U::Enum,
        SymbolKind::EnumMember => U::EnumMember,
        SymbolKind::Interface => U::Interface,
        SymbolKind::Trait => U::Trait,
        SymbolKind::Impl => U::Impl,
        SymbolKind::Function => U::Function,
        SymbolKind::Method => U::Method,
        SymbolKind::Field => U::Field,
        SymbolKind::Constant => U::Constant,
        SymbolKind::Variable => U::Variable,
        SymbolKind::TypeAlias => U::TypeAlias,
        SymbolKind::Macro => U::Macro,
        SymbolKind::Heading => U::Text,
    }
}

/// Longest prefix of a line that [`TextDoc::display_line`] returns.
const MAX_DISPLAY_LINE_BYTES: usize = 4096;

/// Largest file with a preview.
const MAX_FILE_SIZE: u64 = 4 * 1024 * 1024;

/// The text of a file in the preview.
pub struct TextDoc {
    text: String,
    line_starts: Vec<usize>,
    rope: Rope,
    syntax: Option<SyntaxTree>,
}

impl TextDoc {
    /// Reads and parses a file (call off the main thread). `None` for a file with no preview: it
    /// cannot be read, is over [`MAX_FILE_SIZE`], or has NUL bytes in its first 8 KiB.
    pub fn load(path: &Path) -> Option<Self> {
        if std::fs::metadata(path).ok()?.len() > MAX_FILE_SIZE {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        if bytes.iter().take(8192).any(|b| *b == 0) {
            return None;
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let first_line = text.lines().next().unwrap_or("");
        let language = glint_syntax::detect_with_content(path, first_line);
        Some(Self::new(text, language))
    }

    fn new(text: String, language: Option<LanguageId>) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        let rope = Rope::from_str(&text);
        let syntax = language.and_then(|lang| SyntaxTree::parse(lang, &rope).ok());
        Self {
            text,
            line_starts,
            rope,
            syntax,
        }
    }

    /// Number of lines (a trailing newline starts an empty last line).
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Byte range of line `ix` without its line ending.
    fn line_range(&self, ix: usize) -> Range<usize> {
        let Some(&start) = self.line_starts.get(ix) else {
            return self.text.len()..self.text.len();
        };
        let mut end = self
            .line_starts
            .get(ix + 1)
            .map(|next| next - 1)
            .unwrap_or(self.text.len());
        if end > start && self.text.as_bytes().get(end - 1) == Some(&b'\r') {
            end -= 1;
        }
        start..end
    }

    /// Line `ix` without its line ending.
    pub fn line(&self, ix: usize) -> &str {
        let range = self.line_range(ix);
        self.text.get(range).unwrap_or("")
    }

    /// Line `ix` with tabs expanded to `tab_size` spaces, and its highlight runs
    /// (byte ranges into the expanded text, sorted, non-overlapping).
    pub fn display_line(
        &self,
        ix: usize,
        tab_size: usize,
        t: &Theme,
    ) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
        let mut range = self.line_range(ix);
        // Very long lines (minified files) are cut for display: shaping and
        // highlighting megabytes per frame would freeze the UI, and the view clips
        // far earlier anyway.
        if range.len() > MAX_DISPLAY_LINE_BYTES {
            let mut end = range.start + MAX_DISPLAY_LINE_BYTES;
            while !self.text.is_char_boundary(end) {
                end -= 1;
            }
            range.end = end;
        }
        let raw = self.text.get(range.clone()).unwrap_or("");
        let spans = match &self.syntax {
            Some(syntax) if !raw.is_empty() => syntax.highlights(&self.rope, range.clone()),
            _ => Vec::new(),
        };
        let (expanded, map) = expand_tabs(raw, tab_size);
        let runs = spans
            .into_iter()
            .filter(|s| s.kind != HighlightKind::Text)
            .filter_map(|s| {
                let start = s.range.start.checked_sub(range.start)?;
                let end = s.range.end.min(range.end).checked_sub(range.start)?;
                if start >= end || !raw.is_char_boundary(start) || !raw.is_char_boundary(end) {
                    return None;
                }
                Some((map(start)..map(end), style(s.kind, t)))
            })
            .collect();
        (expanded, runs)
    }

    /// Byte offset in [`TextDoc::display_line`]'s text (tabs expanded) of char
    /// column `chars` in line `ix`.
    pub fn expanded_byte_of_char(&self, ix: usize, chars: usize, tab_size: usize) -> usize {
        let tab_size = tab_size.max(1);
        let (mut col, mut bytes) = (0, 0);
        for ch in self.line(ix).chars().take(chars) {
            if ch == '\t' {
                let n = tab_size - col % tab_size;
                col += n;
                bytes += n;
            } else {
                col += 1;
                bytes += ch.len_utf8();
            }
        }
        bytes
    }
}

/// Expands tabs; returns the new text and a byte-offset mapping.
fn expand_tabs(line: &str, tab_size: usize) -> (String, impl Fn(usize) -> usize) {
    let tab_size = tab_size.max(1);
    let mut out = String::with_capacity(line.len());
    let mut offsets = Vec::with_capacity(line.len() + 1);
    let mut col = 0;
    for ch in line.chars() {
        let len = ch.len_utf8();
        for _ in 0..len {
            offsets.push(out.len());
        }
        if ch == '\t' {
            let n = tab_size - col % tab_size;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push(ch);
            col += 1;
        }
    }
    offsets.push(out.len());
    (out, move |byte: usize| {
        offsets.get(byte).copied().unwrap_or(usize::MAX)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_line_is_expanded_cut_and_coloured() {
        let t = Theme::dark();
        // One line ends with CRLF, the next one with LF.
        let source = "fn main() {\r\n\tlet x = \"你好\"; // c\n}\r\n";
        let doc = TextDoc::new(source.into(), Some(LanguageId::Rust));
        assert_eq!(doc.line_count(), 4);
        assert_eq!(doc.line(0), "fn main() {");
        let (text, runs) = doc.display_line(1, 4, &t);
        assert_eq!(text, "    let x = \"你好\"; // c");
        let coloured = |color| -> Vec<&str> {
            runs.iter()
                .filter(|(_, style)| style.color == Some(color))
                .map(|(range, _)| &text[range.clone()])
                .collect()
        };
        assert_eq!(coloured(t.syntax.keyword), ["let"]);
        assert_eq!(coloured(t.syntax.string), ["\"你好\""]);
        // A color that goes on to the line's end.
        assert_eq!(coloured(t.syntax.comment), ["// c"]);
        // Where the mark on a hit goes: after the tab, and after the two wide letters.
        let expanded = [0, 1, 10, 12].map(|chars| doc.expanded_byte_of_char(1, chars, 4));
        assert_eq!(expanded, [0, 4, 13, 19]);
        assert_eq!(doc.display_line(99, 4, &t).0, "");
        // The last line of a file that ends without a newline.
        assert_eq!(TextDoc::new("a\nb".into(), None).line(1), "b");
        // A minified file: one line of megabytes, cut between two letters.
        let long = format!("a{}", "é".repeat(MAX_DISPLAY_LINE_BYTES));
        let (text, _) = TextDoc::new(long, None).display_line(0, 4, &t);
        assert_eq!(text.len(), MAX_DISPLAY_LINE_BYTES - 1);
    }

    #[test]
    fn what_has_no_preview() {
        let dir = glint_platform::temp::run_dir("glint-app-preview");
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let script = file("run", b"#!/usr/bin/env python3\nprint(1)\n");
        let script = TextDoc::load(&script).expect("text");
        assert!(
            script.syntax.is_some(),
            "its language is known by its first line"
        );
        let large = file("large.txt", b"");
        std::fs::File::options()
            .write(true)
            .open(&large)
            .and_then(|file| file.set_len(MAX_FILE_SIZE + 1))
            .unwrap();
        for path in [file("a.bin", b"\x7fELF\0"), large, dir.join("missing")] {
            assert!(TextDoc::load(&path).is_none(), "{path:?}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
