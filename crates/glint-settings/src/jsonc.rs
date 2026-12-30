//! JSON with comments and trailing commas (the VS Code "JSONC" dialect).
//!
//! Parsing goes through the `jsonc-parser` AST so every property keeps its byte range:
//! semantic errors found later (a string where a number is expected, an unknown
//! command) can still point at the exact line and column.

use std::collections::HashMap;
use std::ops::Range;

use jsonc_parser::ast;
use jsonc_parser::common::Ranged;
use jsonc_parser::{CollectOptions, ParseOptions};
use serde_json::{Map, Number, Value};

use crate::diagnostic::Diagnostic;

/// The dialect accepted for every Glint configuration file: standard JSON plus
/// `//` and `/* */` comments and trailing commas. Everything else (single quotes,
/// unquoted keys, missing commas, hex numbers) is reported as an error, like VS Code.
pub fn parse_options() -> ParseOptions {
    ParseOptions {
        allow_comments: true,
        allow_loose_object_property_names: false,
        allow_trailing_commas: true,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    }
}

/// Source ranges of one JSON value inside a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// Range of the property name (with quotes) when the value is an object member.
    pub key: Option<Range<usize>>,
    /// Range of the value itself.
    pub value: Range<usize>,
}

/// A parsed JSONC document: the value plus the source span of every nested value,
/// addressed by JSON pointer (`""` is the root, `"/editor.fontSize"`, `"/3/key"`).
#[derive(Clone, Debug)]
pub struct JsoncDocument {
    value: Value,
    spans: HashMap<String, Span>,
}

impl JsoncDocument {
    /// Parses `text`. Empty or whitespace/comment-only input yields `null`. A leading
    /// UTF-8 byte order mark (written by some Windows editors) is ignored.
    pub fn parse(text: &str) -> Result<Self, Diagnostic> {
        let collect = CollectOptions::default();
        let without_bom = mask_bom(text);
        let source = without_bom.as_deref().unwrap_or(text);
        let parsed =
            jsonc_parser::parse_to_ast(source, &collect, &parse_options()).map_err(|e| {
                let range = e.range();
                Diagnostic::error(e.kind().to_string(), text, range.start..range.end)
            })?;
        let mut spans = HashMap::new();
        let value = match parsed.value {
            Some(v) => {
                let mut path = String::new();
                convert(&v, None, &mut path, &mut spans)
            }
            None => Value::Null,
        };
        Ok(JsoncDocument { value, spans })
    }

    /// The parsed value.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Consumes the document, returning the value.
    pub fn into_value(self) -> Value {
        self.value
    }

    /// Span of the value at JSON `pointer` (see [`pointer_push`] for building one).
    pub fn span(&self, pointer: &str) -> Option<&Span> {
        self.spans.get(pointer)
    }

    /// The best range to report a problem with the value at `pointer`: the value's
    /// range when known, else an empty range at the start of the file.
    pub fn value_range(&self, pointer: &str) -> Range<usize> {
        self.span(pointer).map_or(0..0, |s| s.value.clone())
    }

    /// The range of the property name at `pointer` (falls back to the value range).
    pub fn key_range(&self, pointer: &str) -> Range<usize> {
        self.span(pointer)
            .map(|s| s.key.clone().unwrap_or_else(|| s.value.clone()))
            .unwrap_or(0..0)
    }
}

/// Parses JSONC text into a `serde_json::Value`, reporting the first syntax error with
/// its position.
pub fn parse_jsonc(text: &str) -> Result<Value, Diagnostic> {
    JsoncDocument::parse(text).map(JsoncDocument::into_value)
}

/// The UTF-8 byte order mark.
pub(crate) const BOM: &str = "\u{feff}";

/// `text` with a leading byte order mark replaced by three spaces (same byte length, so
/// every offset into the result is valid in `text`); `None` when there is no BOM.
fn mask_bom(text: &str) -> Option<String> {
    text.strip_prefix(BOM).map(|rest| format!("   {rest}"))
}

/// Appends one escaped segment (`~` → `~0`, `/` → `~1`) to a JSON pointer.
pub fn pointer_push(pointer: &mut String, segment: &str) {
    pointer.push('/');
    for c in segment.chars() {
        match c {
            '~' => pointer.push_str("~0"),
            '/' => pointer.push_str("~1"),
            c => pointer.push(c),
        }
    }
}

/// Builds the pointer of a direct child of `parent`.
pub fn child_pointer(parent: &str, segment: &str) -> String {
    let mut p = String::with_capacity(parent.len() + segment.len() + 1);
    p.push_str(parent);
    pointer_push(&mut p, segment);
    p
}

fn to_range(r: jsonc_parser::common::Range) -> Range<usize> {
    r.start..r.end
}

fn convert(
    value: &ast::Value<'_>,
    key: Option<Range<usize>>,
    path: &mut String,
    spans: &mut HashMap<String, Span>,
) -> Value {
    spans.insert(
        path.clone(),
        Span {
            key,
            value: to_range(value.range()),
        },
    );
    match value {
        ast::Value::StringLit(s) => Value::String(s.value.to_string()),
        ast::Value::NumberLit(n) => number(n.value),
        ast::Value::BooleanLit(b) => Value::Bool(b.value),
        ast::Value::NullKeyword(_) => Value::Null,
        ast::Value::Array(a) => {
            let mut out = Vec::with_capacity(a.elements.len());
            for (i, element) in a.elements.iter().enumerate() {
                let len = path.len();
                pointer_push(path, &i.to_string());
                out.push(convert(element, None, path, spans));
                path.truncate(len);
            }
            Value::Array(out)
        }
        ast::Value::Object(o) => {
            let mut out = Map::new();
            for prop in &o.properties {
                let name = prop.name.as_str();
                let len = path.len();
                pointer_push(path, name);
                let v = convert(&prop.value, Some(to_range(prop.name.range())), path, spans);
                path.truncate(len);
                // Duplicate keys: the last one wins, as in VS Code.
                out.insert(name.to_string(), v);
            }
            Value::Object(out)
        }
    }
}

fn number(text: &str) -> Value {
    if let Ok(n) = text.parse::<Number>() {
        return Value::Number(n);
    }
    text.parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .map_or(Value::Null, Value::Number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Comments and a comma after the last value are read. Whatever else is no JSON is refused, at
    /// the place where it stands.
    #[test]
    fn reads_vs_codes_dialect() {
        for (text, value) in [
            (
                "// first\n{ /* here */ \"a\": [1, 2.5, -3e2,], // after\n}",
                json!({ "a": [1, 2.5, -300.0] }),
            ),
            ("", Value::Null),
            ("  // only a comment\n", Value::Null),
            ("\u{feff}{ \"a\": 1 }", json!({ "a": 1 })),
            ("{ \"a\": 1, \"a\": 2 }", json!({ "a": 2 })),
        ] {
            assert_eq!(parse_jsonc(text), Ok(value), "{text:?}");
        }
        for [text, place] in [
            ["{\n  \"a\": 1,\n  \"b\": tru\n}", "3:8"],
            ["{\r\n  \"a\": 1,\r\n  \"b\": tru\r\n}", "3:8"],
            ["{ \"ключ\": tru }", "1:11"],
            ["\u{feff}{\n  x\n}", "2:3"],
            ["{ a: 1 }", "1:3"],
            ["{ 'a': 1 }", "1:3"],
            ["[0x1F]", "1:2"],
            ["[+1]", "1:2"],
            ["[.5]", "1:2"],
            ["[NaN]", "1:2"],
            [r#"["\x41"]"#, "1:3"],
        ] {
            let error = parse_jsonc(text).expect_err(text);
            assert_eq!(error.position.to_string(), place, "{text:?}");
        }
        // Said where the comma is missing, not at the next key.
        let error = parse_jsonc("{\n  \"a\": 1\n  \"b\": 2\n}").expect_err("no comma");
        assert_eq!(error.to_string(), "2:9: error: Expected comma");
    }

    #[test]
    fn spans_address_nested_values() {
        let text = "{\n  \"[rust]\": { \"editor.tabSize\": 2 },\n  \"a/b\": [true]\n}";
        let doc = JsoncDocument::parse(text).expect("valid");
        let tab = doc.span("/[rust]/editor.tabSize").expect("span");
        assert_eq!(&text[tab.value.clone()], "2");
        assert_eq!(
            &text[tab.key.clone().expect("key range")],
            "\"editor.tabSize\""
        );
        let elem = doc.span("/a~1b/0").expect("escaped pointer");
        assert_eq!(&text[elem.value.clone()], "true");
        assert_eq!(doc.value_range("/missing"), 0..0);
        assert_eq!(child_pointer("/x", "~y"), "/x/~0y");
    }
}
