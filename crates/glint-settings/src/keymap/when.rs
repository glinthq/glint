//! `when` clauses: VS Code's context-key expression language.
//!
//! Grammar (lowest to highest precedence):
//!
//! ```text
//! expr    := and ( "||" and )*
//! and     := unary ( "&&" unary )*
//! unary   := "!" unary | primary
//! primary := "(" expr ")" | "true" | "false"
//!          | key [ ("==" | "!=") value | "=~" /regex/flags | ("<" | "<=" | ">" | ">=") number
//!                | "in" key | "not in" key ]
//! value   := word | 'single quoted'
//! ```
//!
//! `===`/`!==` are accepted as aliases. As in VS Code, `!` applies to a whole comparison:
//! `!a == b` means `!(a == b)`.

use std::fmt;

use glint_platform::num::saturate;

/// Numeric comparison operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompareOp {
    /// `<`
    Less,
    /// `<=`
    LessEq,
    /// `>`
    Greater,
    /// `>=`
    GreaterEq,
}

impl CompareOp {
    fn as_str(self) -> &'static str {
        match self {
            CompareOp::Less => "<",
            CompareOp::LessEq => "<=",
            CompareOp::Greater => ">",
            CompareOp::GreaterEq => ">=",
        }
    }
}

/// A regular expression of an `=~` clause, as it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexLiteral {
    /// What stands between the slashes, escapes included.
    pub source: String,
    /// The flags after the closing slash.
    pub flags: String,
}

/// A parsed `when` clause.
#[derive(Clone, Debug, PartialEq)]
pub enum WhenExpr {
    /// `true`
    True,
    /// `false`
    False,
    /// `key` — the key is truthy.
    Key(String),
    /// `!expr`
    Not(Box<WhenExpr>),
    /// `a && b && ...` (at least two operands, never directly nested).
    And(Vec<WhenExpr>),
    /// `a || b || ...` (at least two operands, never directly nested).
    Or(Vec<WhenExpr>),
    /// `key == value`
    Equals(String, String),
    /// `key != value`
    NotEquals(String, String),
    /// `key =~ /regex/flags`
    Matches(String, RegexLiteral),
    /// `key < 3`, `key >= 2`, ...
    Compare(String, CompareOp, f64),
    /// `key in listKey`
    In(String, String),
    /// `key not in listKey`
    NotIn(String, String),
}

/// A `when` clause syntax error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhenParseError {
    /// Message (English).
    pub message: String,
    /// Byte offset in the clause.
    pub offset: usize,
}

impl fmt::Display for WhenParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at offset {})", self.message, self.offset)
    }
}

impl std::error::Error for WhenParseError {}

impl WhenExpr {
    /// Parses a clause. An empty clause is [`WhenExpr::True`].
    pub fn parse(input: &str) -> Result<Self, WhenParseError> {
        let tokens = lex(input)?;
        if tokens.is_empty() {
            return Ok(WhenExpr::True);
        }
        let mut parser = Parser {
            tokens: &tokens,
            pos: 0,
            input_len: input.len(),
            depth: 0,
        };
        let expr = parser.parse_or()?;
        if let Some(t) = parser.tokens.get(parser.pos) {
            return Err(WhenParseError {
                message: format!("unexpected {}", t.kind.describe()),
                offset: t.offset,
            });
        }
        Ok(expr)
    }

    /// Builds `a && b`, flattening nested conjunctions.
    pub fn and(operands: Vec<WhenExpr>) -> WhenExpr {
        let mut flat = Vec::with_capacity(operands.len());
        for op in operands {
            match op {
                WhenExpr::And(inner) => flat.extend(inner),
                other => flat.push(other),
            }
        }
        match flat.len() {
            0 => WhenExpr::True,
            1 => flat.pop().unwrap_or(WhenExpr::True),
            _ => WhenExpr::And(flat),
        }
    }

    /// Builds `a || b`, flattening nested disjunctions.
    pub fn or(operands: Vec<WhenExpr>) -> WhenExpr {
        let mut flat = Vec::with_capacity(operands.len());
        for op in operands {
            match op {
                WhenExpr::Or(inner) => flat.extend(inner),
                other => flat.push(other),
            }
        }
        match flat.len() {
            0 => WhenExpr::False,
            1 => flat.pop().unwrap_or(WhenExpr::False),
            _ => WhenExpr::Or(flat),
        }
    }

    fn fmt_operand(&self, f: &mut fmt::Formatter<'_>, parent_is_and: bool) -> fmt::Result {
        let needs_parens = match self {
            WhenExpr::Or(_) => parent_is_and,
            _ => false,
        };
        if needs_parens {
            write!(f, "({self})")
        } else {
            write!(f, "{self}")
        }
    }
}

impl fmt::Display for WhenExpr {
    /// Canonical spelling that [`WhenExpr::parse`] reads back to the same tree.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WhenExpr::True => f.write_str("true"),
            WhenExpr::False => f.write_str("false"),
            WhenExpr::Key(k) => f.write_str(k),
            WhenExpr::Not(e) => match e.as_ref() {
                WhenExpr::And(_) | WhenExpr::Or(_) => write!(f, "!({e})"),
                _ => write!(f, "!{e}"),
            },
            WhenExpr::And(es) => {
                for (i, e) in es.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" && ")?;
                    }
                    e.fmt_operand(f, true)?;
                }
                Ok(())
            }
            WhenExpr::Or(es) => {
                for (i, e) in es.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" || ")?;
                    }
                    e.fmt_operand(f, false)?;
                }
                Ok(())
            }
            WhenExpr::Equals(k, v) => write!(f, "{k} == {}", quote_value(v)),
            WhenExpr::NotEquals(k, v) => write!(f, "{k} != {}", quote_value(v)),
            WhenExpr::Matches(k, re) => write!(f, "{k} =~ /{}/{}", re.source, re.flags),
            WhenExpr::Compare(k, op, n) => write!(f, "{k} {} {}", op.as_str(), format_number(*n)),
            WhenExpr::In(k, l) => write!(f, "{k} in {l}"),
            WhenExpr::NotIn(k, l) => write!(f, "{k} not in {l}"),
        }
    }
}

fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", saturate::<i64>(n))
    } else {
        format!("{n}")
    }
}

/// Characters that end a bare word.
fn is_word_char(c: char) -> bool {
    !(c.is_whitespace() || matches!(c, '(' | ')' | '!' | '&' | '|' | '=' | '<' | '>' | '\''))
}

fn quote_value(v: &str) -> String {
    let bare = !v.is_empty()
        && v.chars().all(is_word_char)
        && v != "in"
        && v != "not"
        && !v.starts_with('/');
    if bare || v.contains('\'') {
        v.to_string()
    } else {
        format!("'{v}'")
    }
}

// ----------------------------------------------------------------------------------------
// Lexer
// ----------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum TokenKind {
    LParen,
    RParen,
    Not,
    And,
    Or,
    Eq,
    NotEq,
    Match,
    Cmp(CompareOp),
    Word(String),
    Quoted(String),
    Regex(String, String),
}

impl TokenKind {
    fn describe(&self) -> String {
        match self {
            TokenKind::LParen => "`(`".into(),
            TokenKind::RParen => "`)`".into(),
            TokenKind::Not => "`!`".into(),
            TokenKind::And => "`&&`".into(),
            TokenKind::Or => "`||`".into(),
            TokenKind::Eq => "`==`".into(),
            TokenKind::NotEq => "`!=`".into(),
            TokenKind::Match => "`=~`".into(),
            TokenKind::Cmp(op) => format!("`{}`", op.as_str()),
            TokenKind::Word(w) => format!("`{w}`"),
            TokenKind::Quoted(q) => format!("'{q}'"),
            TokenKind::Regex(s, fl) => format!("/{s}/{fl}"),
        }
    }
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    offset: usize,
}

fn lex(input: &str) -> Result<Vec<Token>, WhenParseError> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    let err = |message: &str, offset: usize| WhenParseError {
        message: message.to_string(),
        offset,
    };
    while i < input.len() {
        let rest = &input[i..];
        let Some(c) = rest.chars().next() else { break };
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let start = i;
        let (kind, len) = match c {
            '(' => (TokenKind::LParen, 1),
            ')' => (TokenKind::RParen, 1),
            '&' if rest.starts_with("&&") => (TokenKind::And, 2),
            '|' if rest.starts_with("||") => (TokenKind::Or, 2),
            '=' if rest.starts_with("===") => (TokenKind::Eq, 3),
            '=' if rest.starts_with("==") => (TokenKind::Eq, 2),
            '=' if rest.starts_with("=~") => (TokenKind::Match, 2),
            '!' if rest.starts_with("!==") => (TokenKind::NotEq, 3),
            '!' if rest.starts_with("!=") => (TokenKind::NotEq, 2),
            '!' => (TokenKind::Not, 1),
            '<' if rest.starts_with("<=") => (TokenKind::Cmp(CompareOp::LessEq), 2),
            '<' => (TokenKind::Cmp(CompareOp::Less), 1),
            '>' if rest.starts_with(">=") => (TokenKind::Cmp(CompareOp::GreaterEq), 2),
            '>' => (TokenKind::Cmp(CompareOp::Greater), 1),
            '\'' => {
                let Some(end) = rest[1..].find('\'') else {
                    return Err(err("unterminated string", start));
                };
                (TokenKind::Quoted(rest[1..1 + end].to_string()), end + 2)
            }
            '/' if matches!(
                tokens.last(),
                Some(Token {
                    kind: TokenKind::Match,
                    ..
                })
            ) =>
            {
                let mut j = 1;
                let mut closed = None;
                while j < rest.len() {
                    match bytes[start + j] {
                        b'\\' => j += 2,
                        b'/' => {
                            closed = Some(j);
                            break;
                        }
                        _ => j += 1,
                    }
                }
                let Some(close) = closed else {
                    return Err(err("unterminated regular expression", start));
                };
                let flags: String = rest[close + 1..]
                    .chars()
                    .take_while(char::is_ascii_alphabetic)
                    .collect();
                let len = close + 1 + flags.len();
                (TokenKind::Regex(rest[1..close].to_string(), flags), len)
            }
            c if is_word_char(c) => {
                let len = rest
                    .char_indices()
                    .find(|&(_, ch)| !is_word_char(ch))
                    .map_or(rest.len(), |(idx, _)| idx);
                (TokenKind::Word(rest[..len].to_string()), len)
            }
            _ => return Err(err(&format!("unexpected character `{c}`"), start)),
        };
        tokens.push(Token {
            kind,
            offset: start,
        });
        i += len;
    }
    Ok(tokens)
}

// ----------------------------------------------------------------------------------------
// Parser
// ----------------------------------------------------------------------------------------

/// Maximum nesting of parentheses and `!` in a clause. Real clauses nest a few levels;
/// the limit keeps a hostile `keymap.json` from overflowing the stack.
const MAX_WHEN_DEPTH: usize = 64;

struct Parser<'t> {
    tokens: &'t [Token],
    pos: usize,
    input_len: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&TokenKind> {
        self.tokens.get(self.pos).map(|t| &t.kind)
    }

    fn offset(&self) -> usize {
        self.tokens
            .get(self.pos)
            .map_or(self.input_len, |t| t.offset)
    }

    fn error<T>(&self, message: impl Into<String>) -> Result<T, WhenParseError> {
        Err(WhenParseError {
            message: message.into(),
            offset: self.offset(),
        })
    }

    fn parse_or(&mut self) -> Result<WhenExpr, WhenParseError> {
        let mut operands = vec![self.parse_and()?];
        while self.peek() == Some(&TokenKind::Or) {
            self.pos += 1;
            operands.push(self.parse_and()?);
        }
        Ok(WhenExpr::or(operands))
    }

    fn parse_and(&mut self) -> Result<WhenExpr, WhenParseError> {
        let mut operands = vec![self.parse_unary()?];
        while self.peek() == Some(&TokenKind::And) {
            self.pos += 1;
            operands.push(self.parse_unary()?);
        }
        Ok(WhenExpr::and(operands))
    }

    /// Runs `f` one nesting level deeper, failing past [`MAX_WHEN_DEPTH`].
    fn nested<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, WhenParseError>,
    ) -> Result<T, WhenParseError> {
        if self.depth >= MAX_WHEN_DEPTH {
            return self.error(format!(
                "clause is nested too deeply (more than {MAX_WHEN_DEPTH} levels)"
            ));
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    fn parse_unary(&mut self) -> Result<WhenExpr, WhenParseError> {
        if self.peek() == Some(&TokenKind::Not) {
            self.pos += 1;
            let inner = self.nested(Self::parse_unary)?;
            return Ok(WhenExpr::Not(Box::new(inner)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<WhenExpr, WhenParseError> {
        match self.peek().cloned() {
            Some(TokenKind::LParen) => {
                self.pos += 1;
                let inner = self.nested(Self::parse_or)?;
                if self.peek() != Some(&TokenKind::RParen) {
                    return self.error("expected `)`");
                }
                self.pos += 1;
                Ok(inner)
            }
            Some(TokenKind::Word(w)) => {
                self.pos += 1;
                match w.as_str() {
                    "true" => return Ok(WhenExpr::True),
                    "false" => return Ok(WhenExpr::False),
                    _ => {}
                }
                self.parse_comparison(w)
            }
            Some(other) => self.error(format!(
                "expected a context key, found {}",
                other.describe()
            )),
            None => self.error("unexpected end of clause"),
        }
    }

    fn parse_comparison(&mut self, key: String) -> Result<WhenExpr, WhenParseError> {
        match self.peek().cloned() {
            Some(TokenKind::Eq) => {
                self.pos += 1;
                Ok(WhenExpr::Equals(key, self.parse_value()?))
            }
            Some(TokenKind::NotEq) => {
                self.pos += 1;
                Ok(WhenExpr::NotEquals(key, self.parse_value()?))
            }
            Some(TokenKind::Match) => {
                self.pos += 1;
                match self.peek().cloned() {
                    Some(TokenKind::Regex(source, flags)) => {
                        self.pos += 1;
                        Ok(WhenExpr::Matches(key, RegexLiteral { source, flags }))
                    }
                    _ => self.error("expected a /regex/ after `=~`"),
                }
            }
            Some(TokenKind::Cmp(op)) => {
                self.pos += 1;
                let value = self.parse_value()?;
                match value.trim().parse::<f64>() {
                    Ok(n) if n.is_finite() => Ok(WhenExpr::Compare(key, op, n)),
                    _ => self.error(format!("expected a number after `{}`", op.as_str())),
                }
            }
            Some(TokenKind::Word(w)) if w == "in" => {
                self.pos += 1;
                Ok(WhenExpr::In(key, self.parse_key()?))
            }
            Some(TokenKind::Word(w)) if w == "not" => {
                match self.tokens.get(self.pos + 1).map(|t| &t.kind) {
                    Some(TokenKind::Word(next)) if next == "in" => {
                        self.pos += 2;
                        Ok(WhenExpr::NotIn(key, self.parse_key()?))
                    }
                    _ => self.error("expected `in` after `not`"),
                }
            }
            _ => Ok(WhenExpr::Key(key)),
        }
    }

    fn parse_value(&mut self) -> Result<String, WhenParseError> {
        match self.peek().cloned() {
            Some(TokenKind::Word(w)) => {
                self.pos += 1;
                Ok(w)
            }
            Some(TokenKind::Quoted(q)) => {
                self.pos += 1;
                Ok(q)
            }
            _ => self.error("expected a value"),
        }
    }

    fn parse_key(&mut self) -> Result<String, WhenParseError> {
        match self.peek().cloned() {
            Some(TokenKind::Word(w)) => {
                self.pos += 1;
                Ok(w)
            }
            _ => self.error("expected a context key"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The clause as Glint writes it back, or what is wrong with it and where.
    fn read(clause: &str) -> String {
        match WhenExpr::parse(clause) {
            Ok(expr) => expr.to_string(),
            Err(error) => error.to_string(),
        }
    }

    /// What is written back shows how the clause was understood: brackets stay only where
    /// they mean something, and `!` before a comparison takes all of it.
    #[test]
    fn clauses_are_read_as_in_vscode() {
        for [clause, expected] in [
            ["", "true"],
            ["  true ", "true"],
            ["a || b && !c", "a || b && !c"],
            ["(a || b) && c", "(a || b) && c"],
            ["a && (b && c)", "a && b && c"],
            ["!(a || (b))", "!(a || b)"],
            ["!a == b", "!a == b"],
            ["lang == 'typescript'", "lang == typescript"],
            ["lang === .ts", "lang == .ts"],
            ["view !== workbench.view.scm", "view != workbench.view.scm"],
            ["name == 'two words'", "name == 'two words'"],
            ["name == ''", "name == ''"],
            ["язык == '日本語' && ключ", "язык == 日本語 && ключ"],
            ["count >= 2.0", "count >= 2"],
            ["count<1.5", "count < 1.5"],
            ["name in supportedFiles", "name in supportedFiles"],
            ["name not in supportedFiles", "name not in supportedFiles"],
            [
                r"name =~ /^\.env(\/.*)?$/i && a",
                r"name =~ /^\.env(\/.*)?$/i && a",
            ],
            // Refused, and the place is where the reading stopped.
            ["a && ", "unexpected end of clause (at offset 5)"],
            ["a && )", "expected a context key, found `)` (at offset 5)"],
            ["(a", "expected `)` (at offset 2)"],
            ["a == ", "expected a value (at offset 5)"],
            ["a =~ b", "expected a /regex/ after `=~` (at offset 5)"],
            ["a =~ /b", "unterminated regular expression (at offset 5)"],
            ["a < x", "expected a number after `<` (at offset 5)"],
            ["a & b", "unexpected character `&` (at offset 2)"],
            ["a == 'b", "unterminated string (at offset 5)"],
            ["a b", "unexpected `b` (at offset 2)"],
            ["a not b", "expected `in` after `not` (at offset 2)"],
            ["a in 'b'", "expected a context key (at offset 5)"],
        ] {
            assert_eq!(read(clause), expected, "{clause}");
        }
    }

    /// 100,000 brackets in `keymap.json` must not crash Glint. On a small stack: without
    /// the limit this overflows it. A long clause that is not deep is fine.
    #[test]
    fn deep_nesting_is_an_error_not_a_crash() {
        let worker = std::thread::Builder::new().stack_size(256 * 1024);
        let worker = worker.spawn(|| {
            let brackets = |depth: usize| format!("{}a{}", "(".repeat(depth), ")".repeat(depth));
            let nots = |depth: usize| format!("{}a", "!".repeat(depth));
            let too_deep = |at: usize| {
                format!("clause is nested too deeply (more than 64 levels) (at offset {at})")
            };
            assert_eq!(read(&brackets(100_000)), too_deep(65));
            assert_eq!(read(&nots(100_000)), too_deep(65));
            assert_eq!(read(&brackets(64)), "a");
            assert_eq!(read(&nots(64)), nots(64));
            let long = vec!["key"; 5_000].join(" && ");
            assert_eq!(read(&long), long);
        });
        worker.expect("a thread").join().expect("no stack overflow");
    }

    fn key_strategy() -> impl Strategy<Value = String> {
        "[a-zA-Z][a-zA-Z0-9_.:-]{0,12}".prop_filter("reserved words", |k| {
            !matches!(k.as_str(), "true" | "false" | "in" | "not")
        })
    }

    fn value_strategy() -> impl Strategy<Value = String> {
        prop_oneof!["[a-zA-Z0-9_.:-]{1,10}", "[a-zA-Z0-9 _.-]{0,10}",]
    }

    fn leaf() -> impl Strategy<Value = WhenExpr> {
        prop_oneof![
            Just(WhenExpr::True),
            Just(WhenExpr::False),
            key_strategy().prop_map(WhenExpr::Key),
            (key_strategy(), value_strategy()).prop_map(|(k, v)| WhenExpr::Equals(k, v)),
            (key_strategy(), value_strategy()).prop_map(|(k, v)| WhenExpr::NotEquals(k, v)),
            (key_strategy(), key_strategy()).prop_map(|(k, l)| WhenExpr::In(k, l)),
            (key_strategy(), key_strategy()).prop_map(|(k, l)| WhenExpr::NotIn(k, l)),
            (
                key_strategy(),
                prop_oneof![
                    Just(CompareOp::Less),
                    Just(CompareOp::LessEq),
                    Just(CompareOp::Greater),
                    Just(CompareOp::GreaterEq)
                ],
                -1000i32..1000
            )
                .prop_map(|(k, op, n)| WhenExpr::Compare(k, op, f64::from(n))),
            (key_strategy(), "[a-z.^$]{1,6}", "[ims]{0,2}").prop_map(|(k, source, flags)| {
                WhenExpr::Matches(k, RegexLiteral { source, flags })
            }),
        ]
    }

    fn expr_strategy() -> impl Strategy<Value = WhenExpr> {
        leaf().prop_recursive(5, 48, 4, |inner| {
            prop_oneof![
                inner.clone().prop_map(|e| WhenExpr::Not(Box::new(e))),
                prop::collection::vec(inner.clone(), 2..4).prop_map(WhenExpr::and),
                prop::collection::vec(inner, 2..4).prop_map(WhenExpr::or),
            ]
        })
    }

    proptest! {
        /// An import writes clauses back: Glint must read the same in them.
        #[test]
        fn display_parse_round_trip(expr in expr_strategy()) {
            let printed = expr.to_string();
            let reparsed = WhenExpr::parse(&printed);
            prop_assert!(reparsed.is_ok(), "{printed}: {:?}", reparsed);
            prop_assert_eq!(reparsed.ok(), Some(expr));
        }
    }
}
