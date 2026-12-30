//! Internal grammar table: tree-sitter languages and their compiled queries.
//!
//! Queries are compiled lazily, once per process, on first use of a grammar (compiling the
//! TypeScript highlight query takes a few milliseconds, so nothing is compiled up front).
//! Bundled queries come from the grammar crates (MIT / Apache-2.0); Glint's supplements live
//! in `queries/<grammar>/*.scm` and are concatenated before or after the bundled query
//! depending on the precedence convention that query was written for.
//!
//! Bundled queries written for Neovim may use predicates tree-sitter's Rust binding does not
//! evaluate: `#lua-match?` is rewritten to `#match?` (Lua patterns translated to regexes),
//! patterns with any other unknown predicate (`#has-ancestor?`, ...) are disabled instead of
//! matching unconditionally.

use std::borrow::Cow;
use std::sync::OnceLock;

use tree_sitter::{Language, Query};

use crate::kind::HighlightKind;
use crate::language::LanguageId;
use crate::outline::SymbolKind;

/// A parser grammar. Several [`LanguageId`]s can share one grammar (`jsonc` and `json`,
/// `javascriptreact` and `javascript`, `terraform` and `hcl`), some grammars only exist as
/// injection targets (Markdown inline), and one tree-sitter language can back several
/// grammars with different queries (HTML and Vue).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum GrammarId {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Go,
    C,
    Cpp,
    Json,
    Toml,
    Yaml,
    Markdown,
    MarkdownInline,
    Html,
    Css,
    Bash,
    Lua,
    Java,
    CSharp,
    Kotlin,
    Swift,
    Ruby,
    Php,
    Scala,
    Dart,
    Elixir,
    Erlang,
    Haskell,
    OCaml,
    Zig,
    Sql,
    Dockerfile,
    Make,
    Xml,
    Scss,
    Less,
    GraphQL,
    Proto,
    Hcl,
    Nix,
    R,
    Julia,
    PowerShell,
    Vue,
    Svelte,
    Diff,
    GitCommit,
    Perl,
    Groovy,
    ObjC,
    CMake,
    Ini,
    Properties,
}

const GRAMMAR_COUNT: usize = 53;

impl GrammarId {
    pub(crate) const ALL: [GrammarId; GRAMMAR_COUNT] = [
        Self::Rust,
        Self::TypeScript,
        Self::Tsx,
        Self::JavaScript,
        Self::Python,
        Self::Go,
        Self::C,
        Self::Cpp,
        Self::Json,
        Self::Toml,
        Self::Yaml,
        Self::Markdown,
        Self::MarkdownInline,
        Self::Html,
        Self::Css,
        Self::Bash,
        Self::Lua,
        Self::Java,
        Self::CSharp,
        Self::Kotlin,
        Self::Swift,
        Self::Ruby,
        Self::Php,
        Self::Scala,
        Self::Dart,
        Self::Elixir,
        Self::Erlang,
        Self::Haskell,
        Self::OCaml,
        Self::Zig,
        Self::Sql,
        Self::Dockerfile,
        Self::Make,
        Self::Xml,
        Self::Scss,
        Self::Less,
        Self::GraphQL,
        Self::Proto,
        Self::Hcl,
        Self::Nix,
        Self::R,
        Self::Julia,
        Self::PowerShell,
        Self::Vue,
        Self::Svelte,
        Self::Diff,
        Self::GitCommit,
        Self::Perl,
        Self::Groovy,
        Self::ObjC,
        Self::CMake,
        Self::Ini,
        Self::Properties,
    ];

    /// The grammar that parses `language`, if Glint has one.
    pub(crate) fn of(language: LanguageId) -> Option<Self> {
        use LanguageId as L;
        let id = match language {
            L::Rust => Self::Rust,
            L::TypeScript => Self::TypeScript,
            L::TypeScriptReact => Self::Tsx,
            L::JavaScript | L::JavaScriptReact => Self::JavaScript,
            L::Python => Self::Python,
            L::Go => Self::Go,
            L::C => Self::C,
            L::Cpp | L::CudaCpp | L::Hlsl => Self::Cpp,
            L::Json | L::Jsonc => Self::Json,
            L::Toml => Self::Toml,
            L::Yaml => Self::Yaml,
            L::Markdown => Self::Markdown,
            L::Html => Self::Html,
            L::Css => Self::Css,
            L::ShellScript => Self::Bash,
            L::Lua => Self::Lua,
            L::Java => Self::Java,
            L::CSharp => Self::CSharp,
            L::Kotlin => Self::Kotlin,
            L::Swift => Self::Swift,
            L::Ruby => Self::Ruby,
            L::Php => Self::Php,
            L::Scala => Self::Scala,
            L::Dart => Self::Dart,
            L::Elixir => Self::Elixir,
            L::Erlang => Self::Erlang,
            L::Haskell => Self::Haskell,
            L::OCaml => Self::OCaml,
            L::Zig => Self::Zig,
            L::Sql => Self::Sql,
            L::Dockerfile => Self::Dockerfile,
            L::Makefile => Self::Make,
            L::Xml | L::Xsl => Self::Xml,
            L::Scss => Self::Scss,
            L::Less => Self::Less,
            L::GraphQL => Self::GraphQL,
            L::Proto => Self::Proto,
            L::Terraform | L::TerraformVars | L::Hcl => Self::Hcl,
            L::Nix => Self::Nix,
            L::R => Self::R,
            L::Julia => Self::Julia,
            L::PowerShell => Self::PowerShell,
            L::Vue => Self::Vue,
            L::Svelte => Self::Svelte,
            L::Diff => Self::Diff,
            L::GitCommit => Self::GitCommit,
            L::Perl => Self::Perl,
            L::Groovy => Self::Groovy,
            L::ObjectiveC | L::ObjectiveCpp => Self::ObjC,
            L::CMake => Self::CMake,
            L::Ini => Self::Ini,
            L::Properties | L::Dotenv => Self::Properties,
            L::Bat
            | L::GitRebase
            | L::Raku
            | L::Ignore
            | L::Log
            | L::Csv
            | L::Tsv
            | L::Clojure
            | L::CoffeeScript
            | L::FSharp
            | L::Latex
            | L::Tex
            | L::BibTeX
            | L::RestructuredText
            | L::Pug
            | L::Handlebars
            | L::Razor
            | L::Jinja
            | L::VisualBasic
            | L::ShaderLab => return None,
        };
        Some(id)
    }

    /// The user-facing language of text parsed by this grammar (comment tokens and brackets
    /// inside injected layers).
    pub(crate) fn language_id(self) -> LanguageId {
        use LanguageId as L;
        match self {
            Self::Rust => L::Rust,
            Self::TypeScript => L::TypeScript,
            Self::Tsx => L::TypeScriptReact,
            Self::JavaScript => L::JavaScript,
            Self::Python => L::Python,
            Self::Go => L::Go,
            Self::C => L::C,
            Self::Cpp => L::Cpp,
            Self::Json => L::Json,
            Self::Toml => L::Toml,
            Self::Yaml => L::Yaml,
            Self::Markdown | Self::MarkdownInline => L::Markdown,
            Self::Html => L::Html,
            Self::Css => L::Css,
            Self::Bash => L::ShellScript,
            Self::Lua => L::Lua,
            Self::Java => L::Java,
            Self::CSharp => L::CSharp,
            Self::Kotlin => L::Kotlin,
            Self::Swift => L::Swift,
            Self::Ruby => L::Ruby,
            Self::Php => L::Php,
            Self::Scala => L::Scala,
            Self::Dart => L::Dart,
            Self::Elixir => L::Elixir,
            Self::Erlang => L::Erlang,
            Self::Haskell => L::Haskell,
            Self::OCaml => L::OCaml,
            Self::Zig => L::Zig,
            Self::Sql => L::Sql,
            Self::Dockerfile => L::Dockerfile,
            Self::Make => L::Makefile,
            Self::Xml => L::Xml,
            Self::Scss => L::Scss,
            Self::Less => L::Less,
            Self::GraphQL => L::GraphQL,
            Self::Proto => L::Proto,
            Self::Hcl => L::Hcl,
            Self::Nix => L::Nix,
            Self::R => L::R,
            Self::Julia => L::Julia,
            Self::PowerShell => L::PowerShell,
            Self::Vue => L::Vue,
            Self::Svelte => L::Svelte,
            Self::Diff => L::Diff,
            Self::GitCommit => L::GitCommit,
            Self::Perl => L::Perl,
            Self::Groovy => L::Groovy,
            Self::ObjC => L::ObjectiveC,
            Self::CMake => L::CMake,
            Self::Ini => L::Ini,
            Self::Properties => L::Properties,
        }
    }

    /// Resolves an injection language name (`"markdown_inline"`, a fence info string, a
    /// template tag).
    pub(crate) fn from_injection_name(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        if trimmed.eq_ignore_ascii_case("markdown_inline")
            || trimmed.eq_ignore_ascii_case("markdown-inline")
        {
            return Some(Self::MarkdownInline);
        }
        LanguageId::from_name(trimmed).and_then(Self::of)
    }

    /// Whether an edited old tree may be passed to the parser. tree-sitter-md's inline
    /// scanner produces different trees when an unchanged paragraph is re-parsed from a
    /// shifted old tree (e.g. `**{x**` becomes emphasis instead of strong emphasis), so
    /// inline Markdown is always parsed fresh; paragraphs are small.
    pub(crate) fn reuses_old_trees(self) -> bool {
        self != Self::MarkdownInline
    }

    /// Whether the grammar's external scanner keeps its state in a variable of the whole
    /// process instead of the parse's own scanner. tree-sitter-properties 0.3 does
    /// (`reached_eof`), so two of its parses must not run at once (`parse_text`). Every
    /// other bundled scanner allocates its state per parse.
    pub(crate) fn has_process_wide_scanner(self) -> bool {
        self == Self::Properties
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::MarkdownInline => "markdown_inline",
            Self::Tsx => "tsx",
            other => other.language_id().as_str(),
        }
    }

    /// A grammar added here runs on many threads at once. Read its scanner (`scanner.c`)
    /// first: state kept in a `static` instead of the payload `create` returns is shared by
    /// every parse in the process and needs [`GrammarId::has_process_wide_scanner`].
    fn ts_language(self) -> Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::C => tree_sitter_c::LANGUAGE.into(),
            Self::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Self::Json => tree_sitter_json::LANGUAGE.into(),
            Self::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Self::Yaml => tree_sitter_yaml::LANGUAGE.into(),
            Self::Markdown => tree_sitter_md::LANGUAGE.into(),
            Self::MarkdownInline => tree_sitter_md::INLINE_LANGUAGE.into(),
            Self::Html | Self::Vue => tree_sitter_html::LANGUAGE.into(),
            Self::Css => tree_sitter_css::LANGUAGE.into(),
            Self::Bash => tree_sitter_bash::LANGUAGE.into(),
            Self::Lua => tree_sitter_lua::LANGUAGE.into(),
            Self::Java => tree_sitter_java::LANGUAGE.into(),
            Self::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            Self::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
            Self::Swift => tree_sitter_swift::LANGUAGE.into(),
            Self::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            Self::Php => tree_sitter_php::LANGUAGE_PHP.into(),
            Self::Scala => tree_sitter_scala::LANGUAGE.into(),
            Self::Dart => tree_sitter_dart::LANGUAGE.into(),
            Self::Elixir => tree_sitter_elixir::LANGUAGE.into(),
            Self::Erlang => tree_sitter_erlang::LANGUAGE.into(),
            Self::Haskell => tree_sitter_haskell::LANGUAGE.into(),
            Self::OCaml => tree_sitter_ocaml::LANGUAGE_OCAML.into(),
            Self::Zig => tree_sitter_zig::LANGUAGE.into(),
            Self::Sql => tree_sitter_sequel::LANGUAGE.into(),
            Self::Dockerfile => tree_sitter_containerfile::LANGUAGE.into(),
            Self::Make => tree_sitter_make::LANGUAGE.into(),
            Self::Xml => tree_sitter_xml::LANGUAGE_XML.into(),
            Self::Scss => tree_sitter_scss::language(),
            Self::Less => tree_sitter_less::language(),
            Self::GraphQL => tree_sitter_graphql::LANGUAGE.into(),
            Self::Proto => tree_sitter_proto::LANGUAGE.into(),
            Self::Hcl => tree_sitter_hcl::LANGUAGE.into(),
            Self::Nix => tree_sitter_nix::LANGUAGE.into(),
            Self::R => tree_sitter_r::LANGUAGE.into(),
            Self::Julia => tree_sitter_julia::LANGUAGE.into(),
            Self::PowerShell => tree_sitter_powershell::LANGUAGE.into(),
            Self::Svelte => tree_sitter_svelte_ng::LANGUAGE.into(),
            Self::Diff => tree_sitter_diff::LANGUAGE.into(),
            Self::GitCommit => tree_sitter_gitcommit::LANGUAGE.into(),
            Self::Perl => tree_sitter_perl::LANGUAGE.into(),
            Self::Groovy => tree_sitter_groovy::LANGUAGE.into(),
            Self::ObjC => tree_sitter_objc::LANGUAGE.into(),
            Self::CMake => tree_sitter_cmake::LANGUAGE.into(),
            Self::Ini => tree_sitter_ini::LANGUAGE.into(),
            Self::Properties => tree_sitter_properties::LANGUAGE.into(),
        }
    }
}

/// Which of several patterns capturing the same node wins. Grammar repositories disagree:
/// some queries are written for "first pattern wins" (tree-sitter-highlight), others for
/// "last pattern wins" (Neovim), so this is recorded per grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Precedence {
    First,
    Last,
}

pub(crate) struct HighlightConfig {
    pub(crate) query: Query,
    /// Theme kind per capture index (`None` = uncolored capture).
    pub(crate) kinds: Vec<Option<HighlightKind>>,
    /// Per capture index: comments are opaque, captures nested inside them (`!` of a `//!`
    /// marker, words matched by generic patterns) do not show through.
    pub(crate) opaque: Vec<bool>,
    pub(crate) precedence: Precedence,
}

impl HighlightConfig {
    /// Rank of a pattern among patterns capturing the same node: higher wins.
    pub(crate) fn pattern_rank(&self, pattern_index: usize) -> u32 {
        let index = u32::try_from(pattern_index).unwrap_or(u32::MAX);
        match self.precedence {
            Precedence::Last => index,
            Precedence::First => u32::MAX - index,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InjectionLanguage {
    /// `#set! injection.language "x"` naming a grammar we have.
    Fixed(GrammarId),
    /// `#set! injection.language "x"` naming a grammar we do not have: pattern is inert.
    Unavailable,
    /// The language is the text of the `@injection.language` capture.
    FromCapture,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct InjectionPattern {
    pub(crate) language: InjectionLanguage,
    pub(crate) combined: bool,
    /// `(#set! injection.combined "document")`, Glint's own value: every match of the
    /// pattern in the host layer is one injected document (the HTML around PHP code),
    /// not one per parent node (the string pieces of one template literal).
    pub(crate) combined_document: bool,
    pub(crate) include_children: bool,
}

pub(crate) struct InjectionConfig {
    pub(crate) query: Query,
    pub(crate) content_capture: u32,
    pub(crate) language_capture: Option<u32>,
    pub(crate) patterns: Vec<InjectionPattern>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutlineRole {
    Item(SymbolKind),
    Name,
    Context,
    Ignore,
}

pub(crate) struct OutlineConfig {
    pub(crate) query: Query,
    pub(crate) roles: Vec<OutlineRole>,
}

pub(crate) struct Grammar {
    pub(crate) language: Language,
    pub(crate) highlights: Option<HighlightConfig>,
    pub(crate) injections: Option<InjectionConfig>,
    pub(crate) outline: Option<OutlineConfig>,
    /// Query compilation errors (empty in a correct build; checked by tests).
    pub(crate) errors: Vec<String>,
}

static GRAMMARS: [OnceLock<Grammar>; GRAMMAR_COUNT] = [const { OnceLock::new() }; GRAMMAR_COUNT];

/// The grammar `id`, compiling its queries on first use.
pub(crate) fn grammar(id: GrammarId) -> &'static Grammar {
    GRAMMARS[id as usize].get_or_init(|| Grammar::load(id))
}

/// Whether grammar `id`'s queries are compiled already (a first use pays that, up to a
/// few hundred milliseconds for the largest grammars).
pub(crate) fn is_loaded(id: GrammarId) -> bool {
    GRAMMARS[id as usize].get().is_some()
}

/// Query compilation errors of every grammar (forces compilation of all queries).
pub fn query_errors() -> Vec<String> {
    GrammarId::ALL
        .iter()
        .flat_map(|&id| grammar(id).errors.iter().cloned())
        .collect()
}

struct Sources {
    /// Highlight query pieces, concatenated in this order.
    highlights: &'static [&'static str],
    precedence: Precedence,
    /// Injection query pieces, concatenated in this order.
    injections: &'static [&'static str],
    outline: Option<&'static str>,
}

mod q {
    //! Glint's own query files.
    macro_rules! queries {
        ($($name:ident = $path:literal;)*) => {
            $(pub(super) const $name: &str = include_str!(concat!("../queries/", $path));)*
            /// Every Glint query file (tests check them for unsupported predicates).
            #[cfg(test)]
            pub(super) const ALL: &[(&str, &str)] = &[$(($path, $name)),*];
        };
    }

    queries! {
        RUST_HIGHLIGHTS = "rust/highlights.scm";
        RUST_INJECTIONS = "rust/injections.scm";
        RUST_OUTLINE = "rust/outline.scm";
        JS_HIGHLIGHTS = "javascript/highlights.scm";
        JS_ONLY_HIGHLIGHTS = "javascript/highlights-js.scm";
        JS_INJECTIONS = "javascript/injections.scm";
        JS_OUTLINE = "javascript/outline.scm";
        TS_HIGHLIGHTS = "typescript/highlights.scm";
        TS_OUTLINE = "typescript/outline.scm";
        PY_HIGHLIGHTS = "python/highlights.scm";
        PY_OUTLINE = "python/outline.scm";
        GO_HIGHLIGHTS = "go/highlights.scm";
        GO_OUTLINE = "go/outline.scm";
        C_HIGHLIGHTS = "c/highlights.scm";
        C_OUTLINE = "c/outline.scm";
        CPP_HIGHLIGHTS = "cpp/highlights.scm";
        CPP_OUTLINE = "cpp/outline.scm";
        JSON_HIGHLIGHTS = "json/highlights.scm";
        JSON_OUTLINE = "json/outline.scm";
        TOML_HIGHLIGHTS = "toml/highlights.scm";
        TOML_OUTLINE = "toml/outline.scm";
        YAML_HIGHLIGHTS = "yaml/highlights.scm";
        YAML_OUTLINE = "yaml/outline.scm";
        MD_HIGHLIGHTS = "markdown/highlights.scm";
        MD_INJECTIONS = "markdown/injections.scm";
        MD_OUTLINE = "markdown/outline.scm";
        MD_INLINE_HIGHLIGHTS = "markdown_inline/highlights.scm";
        HTML_HIGHLIGHTS = "html/highlights.scm";
        CSS_HIGHLIGHTS = "css/highlights.scm";
        CSS_OUTLINE = "css/outline.scm";
        BASH_HIGHLIGHTS = "bash/highlights.scm";
        BASH_OUTLINE = "bash/outline.scm";
        LUA_HIGHLIGHTS = "lua/highlights.scm";
        LUA_OUTLINE = "lua/outline.scm";
        JAVA_HIGHLIGHTS = "java/highlights.scm";
        JAVA_OUTLINE = "java/outline.scm";
        CSHARP_HIGHLIGHTS = "csharp/highlights.scm";
        CSHARP_OUTLINE = "csharp/outline.scm";
        KOTLIN_HIGHLIGHTS = "kotlin/highlights.scm";
        KOTLIN_OUTLINE = "kotlin/outline.scm";
        SWIFT_OUTLINE = "swift/outline.scm";
        RUBY_HIGHLIGHTS = "ruby/highlights.scm";
        RUBY_OUTLINE = "ruby/outline.scm";
        PHP_HIGHLIGHTS = "php/highlights.scm";
        PHP_INJECTIONS = "php/injections.scm";
        PHP_OUTLINE = "php/outline.scm";
        SCALA_HIGHLIGHTS = "scala/highlights.scm";
        SCALA_OUTLINE = "scala/outline.scm";
        DART_HIGHLIGHTS = "dart/highlights.scm";
        DART_OUTLINE = "dart/outline.scm";
        ELIXIR_HIGHLIGHTS = "elixir/highlights.scm";
        ELIXIR_OUTLINE = "elixir/outline.scm";
        ERLANG_HIGHLIGHTS = "erlang/highlights.scm";
        ERLANG_OUTLINE = "erlang/outline.scm";
        HASKELL_HIGHLIGHTS = "haskell/highlights.scm";
        HASKELL_OUTLINE = "haskell/outline.scm";
        OCAML_HIGHLIGHTS = "ocaml/highlights.scm";
        OCAML_OUTLINE = "ocaml/outline.scm";
        ZIG_HIGHLIGHTS = "zig/highlights.scm";
        ZIG_OUTLINE = "zig/outline.scm";
        SQL_HIGHLIGHTS = "sql/highlights.scm";
        SQL_OUTLINE = "sql/outline.scm";
        DOCKERFILE_OUTLINE = "dockerfile/outline.scm";
        MAKE_HIGHLIGHTS = "make/highlights.scm";
        MAKE_OUTLINE = "make/outline.scm";
        XML_HIGHLIGHTS = "xml/highlights.scm";
        SCSS_HIGHLIGHTS = "scss/highlights.scm";
        LESS_HIGHLIGHTS = "less/highlights.scm";
        GRAPHQL_HIGHLIGHTS = "graphql/highlights.scm";
        GRAPHQL_OUTLINE = "graphql/outline.scm";
        PROTO_OUTLINE = "proto/outline.scm";
        HCL_HIGHLIGHTS = "hcl/highlights.scm";
        HCL_OUTLINE = "hcl/outline.scm";
        NIX_HIGHLIGHTS = "nix/highlights.scm";
        NIX_OUTLINE = "nix/outline.scm";
        R_HIGHLIGHTS = "r/highlights.scm";
        R_OUTLINE = "r/outline.scm";
        JULIA_HIGHLIGHTS = "julia/highlights.scm";
        JULIA_OUTLINE = "julia/outline.scm";
        POWERSHELL_HIGHLIGHTS = "powershell/highlights.scm";
        POWERSHELL_OUTLINE = "powershell/outline.scm";
        VUE_INJECTIONS = "vue/injections.scm";
        SVELTE_HIGHLIGHTS = "svelte/highlights.scm";
        SVELTE_INJECTIONS = "svelte/injections.scm";
        DIFF_HIGHLIGHTS = "diff/highlights.scm";
        DIFF_OUTLINE = "diff/outline.scm";
        PERL_HIGHLIGHTS = "perl/highlights.scm";
        PERL_OUTLINE = "perl/outline.scm";
        GROOVY_HIGHLIGHTS = "groovy/highlights.scm";
        GROOVY_OUTLINE = "groovy/outline.scm";
        OBJC_HIGHLIGHTS = "objc/highlights.scm";
        OBJC_OUTLINE = "objc/outline.scm";
        CMAKE_OUTLINE = "cmake/outline.scm";
        INI_HIGHLIGHTS = "ini/highlights.scm";
        INI_OUTLINE = "ini/outline.scm";
        PROPERTIES_OUTLINE = "properties/outline.scm";
    }
}

fn sources(id: GrammarId) -> Sources {
    use Precedence::{First, Last};
    let (highlights, precedence, injections, outline): (
        &'static [&'static str],
        Precedence,
        &'static [&'static str],
        Option<&'static str>,
    ) = match id {
        GrammarId::Rust => (
            &[tree_sitter_rust::HIGHLIGHTS_QUERY, q::RUST_HIGHLIGHTS],
            Last,
            &[q::RUST_INJECTIONS],
            Some(q::RUST_OUTLINE),
        ),
        GrammarId::TypeScript => (
            &[
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
                q::JS_HIGHLIGHTS,
                q::TS_HIGHLIGHTS,
            ],
            Last,
            &[q::JS_INJECTIONS],
            Some(q::TS_OUTLINE),
        ),
        GrammarId::Tsx => (
            &[
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
                q::JS_HIGHLIGHTS,
                q::TS_HIGHLIGHTS,
            ],
            Last,
            &[q::JS_INJECTIONS],
            Some(q::TS_OUTLINE),
        ),
        GrammarId::JavaScript => (
            &[
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                q::JS_HIGHLIGHTS,
                q::JS_ONLY_HIGHLIGHTS,
            ],
            Last,
            &[q::JS_INJECTIONS],
            Some(q::JS_OUTLINE),
        ),
        GrammarId::Python => (
            &[tree_sitter_python::HIGHLIGHTS_QUERY, q::PY_HIGHLIGHTS],
            Last,
            &[],
            Some(q::PY_OUTLINE),
        ),
        GrammarId::Go => (
            &[q::GO_HIGHLIGHTS, tree_sitter_go::HIGHLIGHTS_QUERY],
            First,
            &[],
            Some(q::GO_OUTLINE),
        ),
        GrammarId::C => (
            &[tree_sitter_c::HIGHLIGHT_QUERY, q::C_HIGHLIGHTS],
            Last,
            &[],
            Some(q::C_OUTLINE),
        ),
        GrammarId::Cpp => (
            &[
                tree_sitter_c::HIGHLIGHT_QUERY,
                tree_sitter_cpp::HIGHLIGHT_QUERY,
                q::C_HIGHLIGHTS,
                q::CPP_HIGHLIGHTS,
            ],
            Last,
            &[],
            Some(q::CPP_OUTLINE),
        ),
        GrammarId::Json => (
            &[q::JSON_HIGHLIGHTS, tree_sitter_json::HIGHLIGHTS_QUERY],
            First,
            &[],
            Some(q::JSON_OUTLINE),
        ),
        GrammarId::Toml => (&[q::TOML_HIGHLIGHTS], Last, &[], Some(q::TOML_OUTLINE)),
        GrammarId::Yaml => (
            &[tree_sitter_yaml::HIGHLIGHTS_QUERY, q::YAML_HIGHLIGHTS],
            Last,
            &[],
            Some(q::YAML_OUTLINE),
        ),
        GrammarId::Markdown => (
            &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK, q::MD_HIGHLIGHTS],
            Last,
            &[tree_sitter_md::INJECTION_QUERY_BLOCK, q::MD_INJECTIONS],
            Some(q::MD_OUTLINE),
        ),
        GrammarId::MarkdownInline => (
            &[
                tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
                q::MD_INLINE_HIGHLIGHTS,
            ],
            Last,
            &[tree_sitter_md::INJECTION_QUERY_INLINE],
            None,
        ),
        GrammarId::Html => (
            &[tree_sitter_html::HIGHLIGHTS_QUERY, q::HTML_HIGHLIGHTS],
            Last,
            &[tree_sitter_html::INJECTIONS_QUERY],
            None,
        ),
        GrammarId::Css => (
            &[q::CSS_HIGHLIGHTS, tree_sitter_css::HIGHLIGHTS_QUERY],
            First,
            &[],
            Some(q::CSS_OUTLINE),
        ),
        GrammarId::Bash => (
            &[tree_sitter_bash::HIGHLIGHT_QUERY, q::BASH_HIGHLIGHTS],
            Last,
            &[],
            Some(q::BASH_OUTLINE),
        ),
        GrammarId::Lua => (
            &[tree_sitter_lua::HIGHLIGHTS_QUERY, q::LUA_HIGHLIGHTS],
            Last,
            &[tree_sitter_lua::INJECTIONS_QUERY],
            Some(q::LUA_OUTLINE),
        ),
        GrammarId::Java => (
            &[tree_sitter_java::HIGHLIGHTS_QUERY, q::JAVA_HIGHLIGHTS],
            Last,
            &[],
            Some(q::JAVA_OUTLINE),
        ),
        GrammarId::CSharp => (
            &[tree_sitter_c_sharp::HIGHLIGHTS_QUERY, q::CSHARP_HIGHLIGHTS],
            Last,
            &[],
            Some(q::CSHARP_OUTLINE),
        ),
        GrammarId::Kotlin => (&[q::KOTLIN_HIGHLIGHTS], Last, &[], Some(q::KOTLIN_OUTLINE)),
        GrammarId::Swift => (
            &[tree_sitter_swift::HIGHLIGHTS_QUERY],
            Last,
            &[],
            Some(q::SWIFT_OUTLINE),
        ),
        GrammarId::Ruby => (
            &[tree_sitter_ruby::HIGHLIGHTS_QUERY, q::RUBY_HIGHLIGHTS],
            Last,
            &[],
            Some(q::RUBY_OUTLINE),
        ),
        GrammarId::Php => (
            &[tree_sitter_php::HIGHLIGHTS_QUERY, q::PHP_HIGHLIGHTS],
            Last,
            &[q::PHP_INJECTIONS, tree_sitter_php::INJECTIONS_QUERY],
            Some(q::PHP_OUTLINE),
        ),
        GrammarId::Scala => (
            &[tree_sitter_scala::HIGHLIGHTS_QUERY, q::SCALA_HIGHLIGHTS],
            Last,
            &[],
            Some(q::SCALA_OUTLINE),
        ),
        GrammarId::Dart => (
            &[tree_sitter_dart::HIGHLIGHTS_QUERY, q::DART_HIGHLIGHTS],
            Last,
            &[],
            Some(q::DART_OUTLINE),
        ),
        GrammarId::Elixir => (
            &[tree_sitter_elixir::HIGHLIGHTS_QUERY, q::ELIXIR_HIGHLIGHTS],
            Last,
            &[],
            Some(q::ELIXIR_OUTLINE),
        ),
        GrammarId::Erlang => (
            &[tree_sitter_erlang::HIGHLIGHTS_QUERY, q::ERLANG_HIGHLIGHTS],
            Last,
            &[],
            Some(q::ERLANG_OUTLINE),
        ),
        GrammarId::Haskell => (
            &[tree_sitter_haskell::HIGHLIGHTS_QUERY, q::HASKELL_HIGHLIGHTS],
            Last,
            &[],
            Some(q::HASKELL_OUTLINE),
        ),
        GrammarId::OCaml => (
            &[tree_sitter_ocaml::HIGHLIGHTS_QUERY, q::OCAML_HIGHLIGHTS],
            Last,
            &[],
            Some(q::OCAML_OUTLINE),
        ),
        GrammarId::Zig => (
            &[tree_sitter_zig::HIGHLIGHTS_QUERY, q::ZIG_HIGHLIGHTS],
            Last,
            &[],
            Some(q::ZIG_OUTLINE),
        ),
        GrammarId::Sql => (
            &[tree_sitter_sequel::HIGHLIGHTS_QUERY, q::SQL_HIGHLIGHTS],
            Last,
            &[],
            Some(q::SQL_OUTLINE),
        ),
        GrammarId::Dockerfile => (
            &[tree_sitter_containerfile::HIGHLIGHTS_QUERY],
            Last,
            &[tree_sitter_containerfile::INJECTIONS_QUERY],
            Some(q::DOCKERFILE_OUTLINE),
        ),
        GrammarId::Make => (
            &[tree_sitter_make::HIGHLIGHTS_QUERY, q::MAKE_HIGHLIGHTS],
            Last,
            &[],
            Some(q::MAKE_OUTLINE),
        ),
        GrammarId::Xml => (
            &[tree_sitter_xml::XML_HIGHLIGHT_QUERY, q::XML_HIGHLIGHTS],
            Last,
            &[],
            None,
        ),
        // SCSS and Less extend the CSS grammar (same node names): CSS's queries first, then
        // the dialect's. Everything is last-match here, unlike plain CSS.
        GrammarId::Scss => (
            &[
                tree_sitter_css::HIGHLIGHTS_QUERY,
                tree_sitter_scss::HIGHLIGHTS_QUERY,
                q::SCSS_HIGHLIGHTS,
            ],
            Last,
            &[],
            Some(q::CSS_OUTLINE),
        ),
        GrammarId::Less => (
            &[
                tree_sitter_css::HIGHLIGHTS_QUERY,
                tree_sitter_less::HIGHLIGHTS_QUERY,
                q::LESS_HIGHLIGHTS,
            ],
            Last,
            &[],
            Some(q::CSS_OUTLINE),
        ),
        GrammarId::GraphQL => (
            &[q::GRAPHQL_HIGHLIGHTS],
            Last,
            &[],
            Some(q::GRAPHQL_OUTLINE),
        ),
        GrammarId::Proto => (
            &[tree_sitter_proto::HIGHLIGHTS_QUERY],
            Last,
            &[],
            Some(q::PROTO_OUTLINE),
        ),
        GrammarId::Hcl => (&[q::HCL_HIGHLIGHTS], Last, &[], Some(q::HCL_OUTLINE)),
        GrammarId::Nix => (
            &[q::NIX_HIGHLIGHTS, tree_sitter_nix::HIGHLIGHTS_QUERY],
            First,
            &[tree_sitter_nix::INJECTIONS_QUERY],
            Some(q::NIX_OUTLINE),
        ),
        GrammarId::R => (
            &[tree_sitter_r::HIGHLIGHTS_QUERY, q::R_HIGHLIGHTS],
            Last,
            &[],
            Some(q::R_OUTLINE),
        ),
        GrammarId::Julia => (&[q::JULIA_HIGHLIGHTS], Last, &[], Some(q::JULIA_OUTLINE)),
        GrammarId::PowerShell => (
            &[
                tree_sitter_powershell::HIGHLIGHTS_QUERY,
                q::POWERSHELL_HIGHLIGHTS,
            ],
            Last,
            &[],
            Some(q::POWERSHELL_OUTLINE),
        ),
        GrammarId::Vue => (
            &[tree_sitter_html::HIGHLIGHTS_QUERY, q::HTML_HIGHLIGHTS],
            Last,
            &[q::VUE_INJECTIONS],
            None,
        ),
        GrammarId::Svelte => (
            &[
                tree_sitter_html::HIGHLIGHTS_QUERY,
                q::HTML_HIGHLIGHTS,
                tree_sitter_svelte_ng::HIGHLIGHTS_QUERY,
                q::SVELTE_HIGHLIGHTS,
            ],
            Last,
            &[q::SVELTE_INJECTIONS],
            None,
        ),
        GrammarId::Diff => (
            &[tree_sitter_diff::HIGHLIGHTS_QUERY, q::DIFF_HIGHLIGHTS],
            Last,
            &[],
            Some(q::DIFF_OUTLINE),
        ),
        GrammarId::GitCommit => (
            &[tree_sitter_gitcommit::HIGHLIGHTS_QUERY],
            Last,
            &[tree_sitter_gitcommit::INJECTIONS_QUERY],
            None,
        ),
        GrammarId::Perl => (&[q::PERL_HIGHLIGHTS], Last, &[], Some(q::PERL_OUTLINE)),
        GrammarId::Groovy => (&[q::GROOVY_HIGHLIGHTS], Last, &[], Some(q::GROOVY_OUTLINE)),
        // tree-sitter-objc extends tree-sitter-c; its query inherits C's.
        GrammarId::ObjC => (
            &[
                tree_sitter_c::HIGHLIGHT_QUERY,
                q::C_HIGHLIGHTS,
                tree_sitter_objc::HIGHLIGHTS_QUERY,
                q::OBJC_HIGHLIGHTS,
            ],
            Last,
            &[],
            Some(q::OBJC_OUTLINE),
        ),
        GrammarId::CMake => (
            &[tree_sitter_cmake::HIGHLIGHTS_QUERY],
            Last,
            &[],
            Some(q::CMAKE_OUTLINE),
        ),
        GrammarId::Ini => (
            &[tree_sitter_ini::HIGHLIGHTS_QUERY, q::INI_HIGHLIGHTS],
            Last,
            &[],
            Some(q::INI_OUTLINE),
        ),
        GrammarId::Properties => (
            &[tree_sitter_properties::HIGHLIGHTS_QUERY],
            Last,
            &[],
            Some(q::PROPERTIES_OUTLINE),
        ),
    };
    Sources {
        highlights,
        precedence,
        injections,
        outline,
    }
}

impl Grammar {
    fn load(id: GrammarId) -> Self {
        let language = id.ts_language();
        let sources = sources(id);
        let mut errors = Vec::new();

        let mut compile = |what: &str, source: &str| {
            let source = rewrite_lua_match(source);
            match Query::new(&language, &source) {
                Ok(mut query) => {
                    disable_unsupported_patterns(&mut query);
                    Some(query)
                }
                Err(error) => {
                    errors.push(format!("{} {what} query: {error}", id.name()));
                    None
                }
            }
        };

        let highlight_source = sources.highlights.join("\n");
        let highlights = compile("highlights", &highlight_source).map(|mut query| {
            if id == GrammarId::Ruby {
                // tree-sitter-ruby colors every identifier that is not a known local as a
                // method call (`#is-not? local`); without locals tracking that would be
                // every variable, so those patterns are dropped.
                disable_local_patterns(&mut query);
            }
            let kinds = query
                .capture_names()
                .iter()
                .map(|name| HighlightKind::from_capture_name(name))
                .collect();
            let opaque = query
                .capture_names()
                .iter()
                .map(|name| *name == "comment" || name.starts_with("comment."))
                .collect();
            HighlightConfig {
                query,
                kinds,
                opaque,
                precedence: sources.precedence,
            }
        });

        let injections = if sources.injections.is_empty() {
            None
        } else {
            compile("injections", &sources.injections.join("\n")).and_then(InjectionConfig::new)
        };

        let outline = sources
            .outline
            .and_then(|source| compile("outline", source))
            .map(OutlineConfig::new);

        Grammar {
            language,
            highlights,
            injections,
            outline,
            errors,
        }
    }
}

/// Disables patterns using predicates tree-sitter's Rust binding does not evaluate
/// (`#has-ancestor?`, `#lua-match?` with an untranslatable pattern, ...): they would
/// otherwise match unconditionally. `#set!` directives are fine (they are properties).
fn disable_unsupported_patterns(query: &mut Query) {
    let unsupported: Vec<usize> = (0..query.pattern_count())
        .filter(|&pattern| !query.general_predicates(pattern).is_empty())
        .collect();
    for pattern in unsupported {
        query.disable_pattern(pattern);
    }
}

/// Disables patterns with `#is? local` / `#is-not? local` predicates (locals tracking,
/// which Glint does not do).
fn disable_local_patterns(query: &mut Query) {
    let local: Vec<usize> = (0..query.pattern_count())
        .filter(|&pattern| !query.property_predicates(pattern).is_empty())
        .collect();
    for pattern in local {
        query.disable_pattern(pattern);
    }
}

/// Rewrites Neovim's `#lua-match?` / `#not-lua-match?` predicates into `#match?` /
/// `#not-match?` with the Lua pattern translated to a regex. Predicates whose pattern cannot
/// be translated are left alone (and their patterns disabled after compilation).
fn rewrite_lua_match(source: &str) -> Cow<'_, str> {
    const NEEDLE: &str = "lua-match?";
    if !source.contains(NEEDLE) {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find(NEEDLE) {
        out.push_str(&rest[..at]);
        let after = &rest[at + NEEDLE.len()..];
        // `@capture "pattern"`: the capture is copied, the string translated.
        let translated = after.find('"').and_then(|open| {
            let (lua, len) = parse_query_string(&after[open + 1..])?;
            let regex = lua_pattern_to_regex(&lua)?;
            Some((open, len, regex))
        });
        match translated {
            Some((open, len, regex)) => {
                out.push_str("match?");
                out.push_str(&after[..open]);
                out.push('"');
                for c in regex.chars() {
                    if matches!(c, '"' | '\\') {
                        out.push('\\');
                    }
                    out.push(c);
                }
                out.push('"');
                rest = &after[open + 1 + len..];
            }
            None => {
                out.push_str(NEEDLE);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Parses the body of a query string literal (after its opening quote). Returns the
/// unescaped text and the length consumed including the closing quote.
fn parse_query_string(body: &str) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut chars = body.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some((text, at + 1)),
            '\\' => match chars.next()?.1 {
                'n' => text.push('\n'),
                't' => text.push('\t'),
                'r' => text.push('\r'),
                '0' => text.push('\0'),
                other => text.push(other),
            },
            '\n' => return None,
            other => text.push(other),
        }
    }
    None
}

/// Translates a Lua pattern into an equivalent regex, or `None` for constructs without one
/// (`%b`, `%f`, back-references).
fn lua_pattern_to_regex(lua: &str) -> Option<String> {
    fn class(c: char, in_set: bool) -> Option<&'static str> {
        Some(match (c, in_set) {
            ('a', false) => "[A-Za-z]",
            ('a', true) => "A-Za-z",
            ('d', false) => "[0-9]",
            ('d', true) => "0-9",
            ('l', false) => "[a-z]",
            ('l', true) => "a-z",
            ('u', false) => "[A-Z]",
            ('u', true) => "A-Z",
            ('w', false) => "[A-Za-z0-9]",
            ('w', true) => "A-Za-z0-9",
            ('x', false) => "[0-9A-Fa-f]",
            ('x', true) => "0-9A-Fa-f",
            ('s', _) => r"\s",
            ('p', false) => r"[[:punct:]]",
            ('p', true) => r"[:punct:]",
            ('c', false) => r"[[:cntrl:]]",
            ('c', true) => r"[:cntrl:]",
            _ => return None,
        })
    }
    let mut out = String::with_capacity(lua.len() + 8);
    let mut chars = lua.chars().peekable();
    let mut in_set = false;
    while let Some(c) = chars.next() {
        match c {
            '%' => {
                let next = chars.next()?;
                if next.is_ascii_alphanumeric() {
                    if next.is_ascii_uppercase()
                        || matches!(next, 'b' | 'f')
                        || next.is_ascii_digit()
                    {
                        return None;
                    }
                    out.push_str(class(next, in_set)?);
                } else {
                    out.push('\\');
                    out.push(next);
                }
            }
            '[' if !in_set => {
                in_set = true;
                out.push('[');
                if chars.peek() == Some(&'^') {
                    out.push(chars.next()?);
                }
                // A `]` right after `[` or `[^` is a literal.
                if chars.peek() == Some(&']') {
                    chars.next();
                    out.push_str(r"\]");
                }
            }
            ']' if in_set => {
                in_set = false;
                out.push(']');
            }
            '[' | '\\' if in_set => {
                out.push('\\');
                out.push(c);
            }
            // Lua's lazy `-` quantifier.
            '-' if !in_set => out.push_str("*?"),
            '{' | '}' | '|' | '\\' if !in_set => {
                out.push('\\');
                out.push(c);
            }
            other => out.push(other),
        }
    }
    (!in_set).then_some(out)
}

impl InjectionConfig {
    fn new(query: Query) -> Option<Self> {
        let content_capture = query.capture_index_for_name("injection.content")?;
        let language_capture = query.capture_index_for_name("injection.language");
        let patterns = (0..query.pattern_count())
            .map(|pattern| {
                let mut info = InjectionPattern {
                    language: InjectionLanguage::FromCapture,
                    combined: false,
                    combined_document: false,
                    include_children: false,
                };
                for property in query.property_settings(pattern) {
                    match &*property.key {
                        "injection.language" => {
                            info.language = property
                                .value
                                .as_deref()
                                .and_then(GrammarId::from_injection_name)
                                .map_or(InjectionLanguage::Unavailable, InjectionLanguage::Fixed);
                        }
                        "injection.combined" => {
                            info.combined = true;
                            info.combined_document = property.value.as_deref() == Some("document");
                        }
                        "injection.include-children" => info.include_children = true,
                        _ => {}
                    }
                }
                info
            })
            .collect();
        Some(Self {
            query,
            content_capture,
            language_capture,
            patterns,
        })
    }
}

impl OutlineConfig {
    fn new(query: Query) -> Self {
        let roles = query
            .capture_names()
            .iter()
            .map(|name| match *name {
                "name" => OutlineRole::Name,
                "context" => OutlineRole::Context,
                other => other
                    .strip_prefix("item.")
                    .and_then(SymbolKind::from_capture_suffix)
                    .map_or(OutlineRole::Ignore, OutlineRole::Item),
            })
            .collect();
        Self { query, roles }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_compiles() {
        let errors = query_errors();
        assert!(errors.is_empty(), "query errors:\n{}", errors.join("\n"));
    }

    /// tree-sitter's Rust binding evaluates `#eq?`, `#match?`, `#any-of?` (and their `not-`
    /// forms) itself; any other predicate (`#lua-match?`, `#has-ancestor?`, ...) would be
    /// silently ignored, making its pattern match unconditionally. Glint's own queries must
    /// not use them; in bundled queries `#lua-match?` is translated and other patterns are
    /// disabled at load time.
    #[test]
    fn no_query_uses_unsupported_predicates() {
        let mut unsupported = Vec::new();
        for id in GrammarId::ALL {
            let language = id.ts_language();
            let sources = sources(id);
            let pieces = sources
                .highlights
                .iter()
                .chain(sources.injections)
                .chain(sources.outline.as_ref());
            for piece in pieces {
                let Some((path, _)) = q::ALL.iter().find(|(_, text)| text == piece) else {
                    continue;
                };
                let query =
                    Query::new(&language, piece).unwrap_or_else(|error| panic!("{path}: {error}"));
                for pattern in 0..query.pattern_count() {
                    for predicate in query.general_predicates(pattern) {
                        unsupported
                            .push(format!("{path} pattern {pattern}: #{}", predicate.operator));
                    }
                }
            }
        }
        assert!(unsupported.is_empty(), "{}", unsupported.join("\n"));
    }

    #[test]
    fn lua_patterns_translate() {
        assert_eq!(
            lua_pattern_to_regex("^[A-Z_][a-zA-Z0-9_]*").as_deref(),
            Some("^[A-Z_][a-zA-Z0-9_]*")
        );
        assert_eq!(
            lua_pattern_to_regex("^[%u@][%u%d_]+$").as_deref(),
            Some("^[A-Z@][A-Z0-9_]+$")
        );
        assert_eq!(
            lua_pattern_to_regex("^%d+%.%d").as_deref(),
            Some(r"^[0-9]+\.[0-9]")
        );
        assert_eq!(lua_pattern_to_regex("^#!/").as_deref(), Some("^#!/"));
        assert_eq!(lua_pattern_to_regex("a.-b").as_deref(), Some("a.*?b"));
        assert_eq!(lua_pattern_to_regex("%b()"), None);
        assert_eq!(lua_pattern_to_regex("[%a"), None);

        let rewritten = rewrite_lua_match(r#"((x) @c (#lua-match? @c "^%u%w*$"))"#);
        assert_eq!(rewritten, r#"((x) @c (#match? @c "^[A-Z][A-Za-z0-9]*$"))"#);
        let rewritten = rewrite_lua_match(r#"((x) @c (#not-lua-match? @c "^%.%."))"#);
        assert_eq!(rewritten, r#"((x) @c (#not-match? @c "^\\.\\."))"#);
        let kept = rewrite_lua_match(r#"((x) @c (#lua-match? @c "%b()"))"#);
        assert_eq!(kept, r#"((x) @c (#lua-match? @c "%b()"))"#);
    }

    #[test]
    fn unsupported_predicates_disable_their_pattern() {
        let language: Language = tree_sitter_json::LANGUAGE.into();
        let source = r#"((string) @a (#has-ancestor? @a object)) (number) @b"#;
        let mut query = Query::new(&language, source).expect("query");
        disable_unsupported_patterns(&mut query);
        let rope = ropey::Rope::from_str(r#"{"k": 1}"#);
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&language).expect("language");
        let tree = parser.parse(rope.to_string(), None).expect("tree");
        let mut cursor = tree_sitter::QueryCursor::new();
        let mut names = Vec::new();
        let mut captures =
            cursor.captures(&query, tree.root_node(), crate::text::RopeProvider(&rope));
        while let Some((m, index)) = tree_sitter::StreamingIterator::next(&mut captures) {
            names.push(query.capture_names()[m.captures[*index].index as usize]);
        }
        assert_eq!(names, ["b"]);
    }

    /// A grammar out of order in `ALL` would have the queries of another one.
    #[test]
    fn the_grammar_tables_agree() {
        for (index, id) in GrammarId::ALL.into_iter().enumerate() {
            assert_eq!(id as usize, index, "{id:?} is out of order in ALL");
            assert_eq!(GrammarId::from_injection_name(id.name()), Some(id));
            if id != GrammarId::MarkdownInline {
                assert_eq!(GrammarId::of(id.language_id()), Some(id));
            }
        }
        for language in LanguageId::ALL {
            let injected = GrammarId::from_injection_name(language.as_str());
            assert_eq!(injected, GrammarId::of(language), "{language}");
        }
    }
}
