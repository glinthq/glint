//! [`HighlightKind`]: the closed set of token classes the theme knows how to color, and the
//! mapping from tree-sitter capture names onto it.

/// A token class. The variants mirror the fields of `glint_theme::SyntaxColors` one to one.
///
/// Bytes that no [`HighlightSpan`](crate::HighlightSpan) covers are [`HighlightKind::Text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HighlightKind {
    /// Plain text (the default foreground).
    Text,
    /// Ordinary comments.
    Comment,
    /// Documentation comments (`///`, `/** */`, ...).
    DocComment,
    /// Declaration and other non-control keywords (`fn`, `let`, `class`, ...).
    Keyword,
    /// Control-flow keywords (`if`, `return`, `match`, `while`, ...).
    Control,
    /// Function names (definitions and calls).
    Function,
    /// Method names (definitions and calls).
    Method,
    /// Macros (`println!`, C preprocessor function macros).
    Macro,
    /// Type names.
    Type,
    /// Built-in / primitive types (`u32`, `string`, `int`).
    BuiltinType,
    /// Constructors and enum variants (`Some`, `new Foo`).
    Constructor,
    /// Variables.
    Variable,
    /// Built-in variables (`self`, `this`, `super`).
    VariableBuiltin,
    /// Function parameters.
    Parameter,
    /// Fields and properties.
    Property,
    /// Constants (`MAX_LEN`, `null`).
    Constant,
    /// Numeric literals.
    Number,
    /// Boolean literals.
    Boolean,
    /// String literals.
    String,
    /// Escape sequences inside strings.
    StringEscape,
    /// Special strings: regexes, dates, colors, interpolation markers.
    StringSpecial,
    /// Character literals.
    Character,
    /// Operators.
    Operator,
    /// Delimiters (`,`, `;`, `.`, `::`).
    Punctuation,
    /// Brackets (`(`, `]`, `{`, `<` in generics).
    PunctuationBracket,
    /// Attributes, annotations, decorators.
    Attribute,
    /// Modules and namespaces.
    Namespace,
    /// Labels and lifetimes.
    Label,
    /// Markup tags (HTML, JSX).
    Tag,
    /// Links and URLs in markup.
    Link,
    /// Emphasis and strong text in markup.
    Emphasis,
    /// Headings in markup.
    Title,
}

impl HighlightKind {
    /// Every variant, in declaration order.
    pub const ALL: [HighlightKind; 32] = [
        Self::Text,
        Self::Comment,
        Self::DocComment,
        Self::Keyword,
        Self::Control,
        Self::Function,
        Self::Method,
        Self::Macro,
        Self::Type,
        Self::BuiltinType,
        Self::Constructor,
        Self::Variable,
        Self::VariableBuiltin,
        Self::Parameter,
        Self::Property,
        Self::Constant,
        Self::Number,
        Self::Boolean,
        Self::String,
        Self::StringEscape,
        Self::StringSpecial,
        Self::Character,
        Self::Operator,
        Self::Punctuation,
        Self::PunctuationBracket,
        Self::Attribute,
        Self::Namespace,
        Self::Label,
        Self::Tag,
        Self::Link,
        Self::Emphasis,
        Self::Title,
    ];

    /// Maps a tree-sitter capture name (`"function.method.call"`, `"keyword.control"`,
    /// `"punctuation.bracket"`, ...) onto a kind by longest dotted prefix: the full name is
    /// looked up first, then the name with its last segment removed, and so on.
    ///
    /// Returns `None` for names that carry no color (`"spell"`, `"conceal"`, names starting
    /// with `_`, `injection.*`, `local.*`, unknown names). Names that explicitly reset the
    /// color (`"none"`, `"embedded"`) map to [`HighlightKind::Text`].
    pub fn from_capture_name(name: &str) -> Option<Self> {
        if name.starts_with('_') {
            return None;
        }
        let mut candidate = name;
        loop {
            if let Some(kind) = exact_capture(candidate) {
                return kind;
            }
            candidate = &candidate[..candidate.rfind('.')?];
        }
    }
}

/// Exact-name table. `Some(None)` means "known, deliberately uncolored" and stops the prefix
/// walk; `None` means "unknown, try a shorter prefix".
fn exact_capture(name: &str) -> Option<Option<HighlightKind>> {
    use HighlightKind as K;
    let kind = match name {
        // Explicit resets and non-color captures.
        "none" | "embedded" | "text" | "markup" | "variable.other" => K::Text,
        "spell" | "nospell" | "conceal" | "error" | "injection" | "local" | "fold" | "indent"
        | "diff" | "glimmer" | "comment.note" | "comment.todo" | "comment.warning"
        | "comment.error" => return Some(None),

        // Comments.
        "comment" | "markup.quote" => K::Comment,
        "comment.documentation"
        | "comment.doc"
        | "comment.block.documentation"
        | "comment.line.documentation" => K::DocComment,

        // Keywords.
        "keyword" | "include" | "storageclass" | "preproc" | "define" | "type.qualifier"
        | "keyword.function" | "keyword.operator" | "keyword.storage" | "keyword.modifier"
        | "keyword.type" | "keyword.import" | "keyword.directive" => K::Keyword,
        "keyword.control"
        | "keyword.conditional"
        | "keyword.repeat"
        | "keyword.return"
        | "keyword.exception"
        | "keyword.coroutine"
        | "conditional"
        | "repeat"
        | "exception" => K::Control,

        // Functions.
        "function" | "function.builtin" | "function.call" => K::Function,
        "function.method" | "method" => K::Method,
        "function.macro" | "macro" | "function.special" | "constant.macro" => K::Macro,
        "constructor" => K::Constructor,

        // Types.
        "type" | "type.definition" => K::Type,
        "type.builtin" => K::BuiltinType,

        // Variables.
        "variable" => K::Variable,
        "variable.builtin" => K::VariableBuiltin,
        "variable.parameter" | "parameter" => K::Parameter,
        "variable.member" | "variable.other.member" | "field" | "property" => K::Property,

        // Constants and literals.
        "constant" | "constant.builtin" => K::Constant,
        "constant.builtin.boolean" | "boolean" => K::Boolean,
        "constant.numeric" | "number" | "float" | "number.float" => K::Number,
        "constant.character" | "character" | "char" => K::Character,
        "constant.character.escape" | "string.escape" | "escape" => K::StringEscape,
        "string" | "text.literal" | "markup.raw" => K::String,
        "string.special"
        | "string.regex"
        | "string.regexp"
        | "regex"
        | "character.special"
        | "string.special.symbol"
        | "string.special.path" => K::StringSpecial,
        "string.special.key" => K::Property,
        "string.special.url" | "string.special.uri" => K::Link,

        // Operators and punctuation.
        "operator" => K::Operator,
        "punctuation" | "delimiter" => K::Punctuation,
        "punctuation.bracket" | "tag.delimiter" => K::PunctuationBracket,

        // Attributes, namespaces, labels.
        "attribute" | "tag.attribute" | "annotation" | "decorator" => K::Attribute,
        "namespace" | "module" => K::Namespace,
        "label" => K::Label,

        // Markup.
        "tag" => K::Tag,
        "text.title" | "title" | "markup.heading" => K::Title,
        "text.uri" | "text.reference" | "markup.link" | "link" => K::Link,
        "text.emphasis"
        | "text.strong"
        | "text.strike"
        | "markup.italic"
        | "markup.bold"
        | "markup.strikethrough"
        | "emphasis"
        | "strong" => K::Emphasis,
        "markup.list" => K::Punctuation,

        _ => return None,
    };
    Some(Some(kind))
}

#[cfg(test)]
mod tests {
    use super::HighlightKind as K;

    #[test]
    fn capture_names_map_to_kinds() {
        for (name, kind) in [
            // The whole name comes first.
            ("keyword", Some(K::Keyword)),
            ("keyword.control", Some(K::Control)),
            ("string.special.key", Some(K::Property)),
            ("string.special.url", Some(K::Link)),
            ("constant.builtin.boolean", Some(K::Boolean)),
            // Else its longest part that is known.
            ("keyword.control.flow", Some(K::Control)),
            ("keyword.something", Some(K::Keyword)),
            ("punctuation.delimiter", Some(K::Punctuation)),
            ("variable.builtin.self", Some(K::VariableBuiltin)),
            // These color nothing.
            ("_name", None),
            ("spell", None),
            ("injection.content", None),
            ("unknown", None),
            // These take a color away.
            ("none", Some(K::Text)),
            ("embedded", Some(K::Text)),
        ] {
            assert_eq!(K::from_capture_name(name), kind, "{name}");
        }
    }
}
