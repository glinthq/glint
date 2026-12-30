//! A tiny Rust-ish tokenizer for placeholder code in the gallery scenes.
//! (The real editor highlights with tree-sitter through `glint-syntax`.)

use std::ops::Range;

use glint_theme::Theme;
use gpui_kit::{FontStyle, HighlightStyle, Hsla};

const KEYWORDS: &[&str] = &[
    "fn", "pub", "let", "impl", "for", "in", "if", "else", "return", "mut", "struct", "use", "as",
    "match", "mod", "const", "self", "while", "loop", "enum", "trait", "where", "crate",
];

fn style(color: Hsla) -> HighlightStyle {
    HighlightStyle {
        color: Some(color),
        ..Default::default()
    }
}

/// Byte-range styles for one line of Rust-like code.
pub fn highlight(line: &str, t: &Theme) -> Vec<(Range<usize>, HighlightStyle)> {
    let s = &t.syntax;
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
            out.push((
                i..line.len(),
                HighlightStyle {
                    color: Some(s.comment),
                    font_style: Some(FontStyle::Italic),
                    ..Default::default()
                },
            ));
            break;
        }
        if c == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            out.push((start..i, style(s.string)));
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            out.push((start..i, style(s.number)));
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            let next = bytes.get(i).copied();
            let after_dot = start > 0 && bytes[start - 1] == b'.';
            let color = if KEYWORDS.contains(&word) {
                Some(s.keyword)
            } else if word == "true" || word == "false" {
                Some(s.boolean)
            } else if word.starts_with(|ch: char| ch.is_ascii_uppercase()) {
                Some(s.r#type)
            } else if next == Some(b'(') {
                Some(s.function)
            } else if next == Some(b'!') {
                Some(s.macro_)
            } else if next == Some(b':') && bytes.get(i + 1) != Some(&b':') {
                Some(s.parameter)
            } else if after_dot {
                Some(s.property)
            } else {
                None
            };
            if let Some(color) = color {
                out.push((start..i, style(color)));
            }
            continue;
        }
        if b"{}()[];,:.".contains(&c) {
            out.push((i..i + 1, style(s.punctuation)));
        } else if b"&=+-*/<>!|".contains(&c) {
            out.push((i..i + 1, style(s.operator)));
        }
        i += 1;
    }
    out
}
