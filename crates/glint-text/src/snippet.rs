//! VS Code snippets: a snippet body expanded into text and tabstops.
//!
//! The body syntax is VS Code's (and TextMate's, and LSP's):
//!
//! - `$1`, `${1}`: tabstops, visited with Tab in order, `$0` last (the end of
//!   the snippet when it has none);
//! - `${1:default}`: a placeholder, its text selected when visited; it may
//!   hold other tabstops (`${1:foo ${2:bar}}`);
//! - the same number again (`$1` after `${1:name}`) is a mirror: the same
//!   text, edited together;
//! - `${1|one,two,three|}`: a choice (the first is inserted);
//! - `$NAME`, `${NAME}`, `${NAME:default}`: variables (`TM_FILENAME`,
//!   `CURRENT_YEAR`, `CLIPBOARD` …) the caller resolves; an unknown one becomes
//!   a placeholder showing its name, as in VS Code;
//! - `\$`, `\}`, `\\`: the character itself.
//!
//! Transforms (`${1/regex/format/flags}`) are read and left out: the tabstop
//! or variable is inserted as is.
//!
//! Inserted text follows the line it lands on: every new line starts with that
//! line's indentation, and a tab in the body becomes the editor's indent unit.

use std::ops::Range;

/// What a snippet needs from where it is inserted.
pub struct SnippetContext<'a> {
    /// The leading whitespace of the line the snippet is inserted on.
    pub indent: &'a str,
    /// One level of indentation (`"    "`, `"\t"`).
    pub indent_unit: &'a str,
    /// The value of a variable (`TM_FILENAME` …); `None` for one it does not
    /// know.
    pub variable: &'a dyn Fn(&str) -> Option<String>,
}

/// A tabstop of an expanded snippet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tabstop {
    /// Its number (`0` is the final one).
    pub index: u32,
    /// Where it is in the expanded text (byte ranges; mirrors give several).
    pub ranges: Vec<Range<usize>>,
    /// The options of a choice (`${1|a,b|}`).
    pub choices: Vec<String>,
}

/// A snippet body expanded: its text and its tabstops in the order Tab visits
/// them (`$1`, `$2` …, then `$0`, which is always there).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expanded {
    /// The text to insert.
    pub text: String,
    /// The tabstops, the final one last.
    pub tabstops: Vec<Tabstop>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Text(String),
    Tabstop {
        index: u32,
        /// A placeholder's content (`None`: a bare `$1`).
        content: Option<Vec<Node>>,
        choices: Vec<String>,
    },
    Variable {
        name: String,
        default: Option<Vec<Node>>,
    },
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(body: &str) -> Self {
        Self {
            chars: body.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.pos + ahead).copied()
    }

    /// Nodes up to the end, or up to an unescaped `}` when `nested`
    /// (consumed).
    fn nodes(&mut self, nested: bool) -> Option<Vec<Node>> {
        let mut nodes = Vec::new();
        let mut text = String::new();
        while let Some(c) = self.peek() {
            match c {
                '\\' => {
                    let next = self.peek_at(1);
                    if matches!(next, Some('$' | '}' | '\\')) {
                        text.push(next.unwrap_or('\\'));
                        self.pos += 2;
                    } else {
                        text.push('\\');
                        self.pos += 1;
                    }
                }
                '}' if nested => {
                    self.pos += 1;
                    if !text.is_empty() {
                        nodes.push(Node::Text(text));
                    }
                    return Some(nodes);
                }
                '$' => {
                    let start = self.pos;
                    match self.dollar() {
                        Some(node) => {
                            if !text.is_empty() {
                                nodes.push(Node::Text(std::mem::take(&mut text)));
                            }
                            nodes.push(node);
                        }
                        None => {
                            // Not a construct: a literal `$`.
                            self.pos = start + 1;
                            text.push('$');
                        }
                    }
                }
                c => {
                    text.push(c);
                    self.pos += 1;
                }
            }
        }
        if nested {
            // No closing brace: not a placeholder after all.
            return None;
        }
        if !text.is_empty() {
            nodes.push(Node::Text(text));
        }
        Some(nodes)
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        self.chars[start..self.pos]
            .iter()
            .collect::<String>()
            .parse()
            .ok()
    }

    fn name(&mut self) -> Option<String> {
        let start = self.pos;
        if !self
            .peek()
            .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        {
            return None;
        }
        while self
            .peek()
            .is_some_and(|c| c == '_' || c.is_ascii_alphanumeric())
        {
            self.pos += 1;
        }
        Some(self.chars[start..self.pos].iter().collect())
    }

    /// A construct starting at `$`; `None` (position unspecified) when it is
    /// not one.
    fn dollar(&mut self) -> Option<Node> {
        self.pos += 1;
        if self.peek() != Some('{') {
            if let Some(index) = self.number() {
                return Some(Node::Tabstop {
                    index,
                    content: None,
                    choices: Vec::new(),
                });
            }
            let name = self.name()?;
            return Some(Node::Variable {
                name,
                default: None,
            });
        }
        self.pos += 1;
        if let Some(index) = self.number() {
            return match self.peek()? {
                '}' => {
                    self.pos += 1;
                    Some(Node::Tabstop {
                        index,
                        content: None,
                        choices: Vec::new(),
                    })
                }
                ':' => {
                    self.pos += 1;
                    let content = self.nodes(true)?;
                    Some(Node::Tabstop {
                        index,
                        content: Some(content),
                        choices: Vec::new(),
                    })
                }
                '|' => {
                    self.pos += 1;
                    let choices = self.choices()?;
                    Some(Node::Tabstop {
                        index,
                        content: None,
                        choices,
                    })
                }
                '/' => {
                    self.transform()?;
                    Some(Node::Tabstop {
                        index,
                        content: None,
                        choices: Vec::new(),
                    })
                }
                _ => None,
            };
        }
        let name = self.name()?;
        match self.peek()? {
            '}' => {
                self.pos += 1;
                Some(Node::Variable {
                    name,
                    default: None,
                })
            }
            ':' => {
                self.pos += 1;
                let default = self.nodes(true)?;
                Some(Node::Variable {
                    name,
                    default: Some(default),
                })
            }
            '/' => {
                self.transform()?;
                Some(Node::Variable {
                    name,
                    default: None,
                })
            }
            _ => None,
        }
    }

    /// `one,two|}` after `${1|`.
    fn choices(&mut self) -> Option<Vec<String>> {
        let mut choices = Vec::new();
        let mut current = String::new();
        loop {
            match self.peek()? {
                '\\' => {
                    let next = self.peek_at(1)?;
                    if matches!(next, ',' | '|' | '\\' | '$' | '}') {
                        current.push(next);
                        self.pos += 2;
                    } else {
                        current.push('\\');
                        self.pos += 1;
                    }
                }
                ',' => {
                    choices.push(std::mem::take(&mut current));
                    self.pos += 1;
                }
                '|' if self.peek_at(1) == Some('}') => {
                    choices.push(current);
                    self.pos += 2;
                    return Some(choices);
                }
                c => {
                    current.push(c);
                    self.pos += 1;
                }
            }
        }
    }

    /// `/regex/format/options}`: skipped. The format may hold `${1:/upcase}`
    /// and the like, whose `/` and `}` are its own.
    fn transform(&mut self) -> Option<()> {
        // The three `/`-separated parts, then `}`.
        let (mut slashes, mut depth) = (0, 0);
        loop {
            match self.peek()? {
                '\\' => self.pos += 2,
                '$' if self.peek_at(1) == Some('{') => {
                    depth += 1;
                    self.pos += 2;
                }
                '}' if depth > 0 => {
                    depth -= 1;
                    self.pos += 1;
                }
                '/' if depth == 0 && slashes < 3 => {
                    slashes += 1;
                    self.pos += 1;
                }
                '}' if slashes == 3 => {
                    self.pos += 1;
                    return Some(());
                }
                _ => self.pos += 1,
            }
        }
    }
}

fn parse(body: &str) -> Vec<Node> {
    Parser::new(body).nodes(false).unwrap_or_default()
}

/// The first content each tabstop number has (a placeholder's, or a choice's
/// first option), for its mirrors.
fn defaults(nodes: &[Node], into: &mut Vec<(u32, Vec<Node>)>) {
    for node in nodes {
        match node {
            Node::Tabstop {
                index,
                content,
                choices,
            } => {
                if !into.iter().any(|(i, _)| i == index) {
                    if let Some(content) = content {
                        into.push((*index, content.clone()));
                    } else if let Some(first) = choices.first() {
                        into.push((*index, vec![Node::Text(first.clone())]));
                    }
                }
                if let Some(content) = content {
                    defaults(content, into);
                }
            }
            Node::Variable {
                default: Some(default),
                ..
            } => defaults(default, into),
            _ => {}
        }
    }
}

fn max_index(nodes: &[Node]) -> u32 {
    nodes
        .iter()
        .map(|node| match node {
            Node::Tabstop { index, content, .. } => {
                (*index).max(content.as_deref().map_or(0, max_index))
            }
            Node::Variable {
                default: Some(default),
                ..
            } => max_index(default),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

struct Renderer<'a, 'b> {
    cx: &'a SnippetContext<'b>,
    defaults: Vec<(u32, Vec<Node>)>,
    text: String,
    stops: Vec<Tabstop>,
    next_unknown: u32,
}

impl Renderer<'_, '_> {
    /// Body text, following the line's indentation.
    fn literal(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => {
                    self.text.push('\n');
                    self.text.push_str(self.cx.indent);
                }
                '\t' => self.text.push_str(self.cx.indent_unit),
                c => self.text.push(c),
            }
        }
    }

    fn stop(&mut self, index: u32, range: Range<usize>, choices: &[String]) {
        match self.stops.iter_mut().find(|stop| stop.index == index) {
            Some(stop) => {
                stop.ranges.push(range);
                if stop.choices.is_empty() {
                    stop.choices = choices.to_vec();
                }
            }
            None => self.stops.push(Tabstop {
                index,
                ranges: vec![range],
                choices: choices.to_vec(),
            }),
        }
    }

    /// `nodes`, recording tabstops when `record` (a mirror's copy records
    /// none).
    fn render(&mut self, nodes: &[Node], record: bool) {
        for node in nodes {
            match node {
                Node::Text(text) => self.literal(text),
                Node::Tabstop {
                    index,
                    content,
                    choices,
                } => {
                    let start = self.text.len();
                    if let Some(first) = choices.first() {
                        self.literal(first);
                    } else if let Some(content) = content {
                        self.render(content, record);
                    } else if let Some((_, default)) =
                        self.defaults.iter().find(|(i, _)| i == index).cloned()
                    {
                        // A mirror: the placeholder's text, without its tabstops.
                        self.render(&default, false);
                    }
                    if record {
                        self.stop(*index, start..self.text.len(), choices);
                    }
                }
                Node::Variable { name, default } => match (self.cx.variable)(name) {
                    Some(value) => self.text.push_str(&value),
                    None => match default {
                        Some(default) => self.render(default, record),
                        None => {
                            // Unknown: a placeholder showing its name.
                            let start = self.text.len();
                            self.text.push_str(name);
                            if record {
                                let index = self.next_unknown;
                                self.next_unknown += 1;
                                self.stop(index, start..self.text.len(), &[]);
                            }
                        }
                    },
                },
            }
        }
    }
}

/// `body` expanded where `cx` says.
pub fn expand(body: &str, cx: &SnippetContext) -> Expanded {
    let nodes = parse(body);
    let mut defaults_found = Vec::new();
    defaults(&nodes, &mut defaults_found);
    let mut renderer = Renderer {
        cx,
        defaults: defaults_found,
        text: String::new(),
        stops: Vec::new(),
        next_unknown: max_index(&nodes) + 1,
    };
    renderer.render(&nodes, true);
    let Renderer {
        text, mut stops, ..
    } = renderer;
    if !stops.iter().any(|stop| stop.index == 0) {
        let end = text.len();
        stops.push(Tabstop {
            index: 0,
            ranges: std::iter::once(end..end).collect(),
            choices: Vec::new(),
        });
    }
    // Tab's order: 1, 2 … then 0.
    stops.sort_by_key(|stop| (stop.index == 0, stop.index));
    for stop in &mut stops {
        stop.ranges.sort_by_key(|range| (range.start, range.end));
    }
    Expanded {
        text,
        tabstops: stops,
    }
}

/// The text of `body` with nothing resolved and no indentation: what a list
/// of snippets shows as a preview.
pub fn preview(body: &str) -> String {
    expand(
        body,
        &SnippetContext {
            indent: "",
            indent_unit: "    ",
            variable: &|_| None,
        },
    )
    .text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippet_bodies_expand() {
        let variable = |name: &str| match name {
            "TM_FILENAME" => Some("main.rs".to_string()),
            "EMPTY" => Some(String::new()),
            _ => None,
        };
        // A body, its text, and each tabstop with the text of its places; the final one is 0.
        for (body, text, stops) in [
            (
                "fn ${1:name}(${2}) {\n\t$0\n}",
                "fn name() {\n    \n}",
                &[(1, &["name"][..]), (2, &[""]), (0, &[""])][..],
            ),
            // The same number again takes the text of the first one.
            (
                "for ${1:i} in 0..n { print($1); $1 }",
                "for i in 0..n { print(i); i }",
                &[(1, &["i", "i", "i"]), (0, &[""])],
            ),
            // One inside another, and visited in the order of the numbers.
            (
                "${2:outer ${3:inner}} ${1|a,b,c|}",
                "outer inner a",
                &[
                    (1, &["a"]),
                    (2, &["outer inner"]),
                    (3, &["inner"]),
                    (0, &[""]),
                ],
            ),
            // An unknown variable is a place to fill in, after the numbered ones.
            (
                "// $TM_FILENAME ${EMPTY} ${NOPE:fallback} $UNKNOWN $1",
                "// main.rs  fallback UNKNOWN ",
                &[(1, &[""]), (2, &["UNKNOWN"]), (0, &[""])],
            ),
            // What is escaped, no variable at all, or a transform.
            (
                r"cost: \$5 \} \\ $ ${ $x1y ${1/(.*)/${1:/upcase}/g} end",
                r"cost: $5 } \ $ ${ x1y  end",
                &[(1, &[""]), (2, &["x1y"]), (0, &[""])],
            ),
            ("${1:unclosed", "${1:unclosed", &[(0, &[""])]),
        ] {
            let context = SnippetContext {
                indent: "",
                indent_unit: "    ",
                variable: &variable,
            };
            let expanded = expand(body, &context);
            assert_eq!(expanded.text, text, "{body:?}");
            let found: Vec<(u32, Vec<&str>)> = expanded
                .tabstops
                .iter()
                .map(|stop| {
                    let places = stop.ranges.iter();
                    let texts = places.map(|range| &expanded.text[range.clone()]).collect();
                    (stop.index, texts)
                })
                .collect();
            let want: Vec<_> = stops
                .iter()
                .map(|(n, texts)| (*n, texts.to_vec()))
                .collect();
            assert_eq!(found, want, "{body:?}");
        }

        // The final tabstop where the body has it, or at the end. The lines after the first are
        // indented like the one the snippet goes into.
        let context = SnippetContext {
            indent: "  ",
            indent_unit: "\t",
            variable: &variable,
        };
        for (body, text, end) in [
            ("if ${1:cond} {\n\t$0\n}", "if cond {\n  \t\n  }", 13),
            ("let $1 = $2;", "let  = ;", 8),
        ] {
            let expanded = expand(body, &context);
            assert_eq!(expanded.text, text);
            let last = expanded.tabstops.last().unwrap();
            assert_eq!((last.index, &last.ranges[0]), (0, &(end..end)), "{body:?}");
        }
        let choices = expand(r"${1|a\,b,c|}", &context).tabstops[0]
            .choices
            .clone();
        assert_eq!(choices, ["a,b", "c"]);
        assert_eq!(preview("fn ${1:main}() {}"), "fn main() {}");
    }
}
