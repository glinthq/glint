//! The language registry: VS Code language ids, display names, file associations, comment
//! tokens, bracket and auto-pair sets.

use std::path::Path;

/// A language Glint knows. The string form ([`LanguageId::as_str`]) is the VS Code language
/// id, so `"[rust]": {…}` settings blocks and `editorLangId` keymap contexts use the same
/// names as in VS Code.
///
/// Most languages have a tree-sitter grammar (parsing, highlighting, outline, folding,
/// structural selection); the others ([`LanguageId::has_grammar`] is `false`) still get
/// their name, file associations, comment tokens, brackets and auto-closing pairs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LanguageId {
    /// `rust`
    Rust,
    /// `typescript`
    TypeScript,
    /// `typescriptreact` (`.tsx`)
    TypeScriptReact,
    /// `javascript`
    JavaScript,
    /// `javascriptreact` (`.jsx`)
    JavaScriptReact,
    /// `python`
    Python,
    /// `go`
    Go,
    /// `c`
    C,
    /// `cpp`
    Cpp,
    /// `json`
    Json,
    /// `jsonc` (JSON with comments: `tsconfig.json`, `.vscode/*.json`, Glint settings)
    Jsonc,
    /// `toml`
    Toml,
    /// `yaml`
    Yaml,
    /// `markdown`
    Markdown,
    /// `html`
    Html,
    /// `css`
    Css,
    /// `shellscript`
    ShellScript,
    /// `lua`
    Lua,
    /// `java`
    Java,
    /// `csharp`
    CSharp,
    /// `kotlin`
    Kotlin,
    /// `swift`
    Swift,
    /// `ruby`
    Ruby,
    /// `php`
    Php,
    /// `scala`
    Scala,
    /// `dart`
    Dart,
    /// `elixir`
    Elixir,
    /// `erlang`
    Erlang,
    /// `haskell`
    Haskell,
    /// `ocaml`
    OCaml,
    /// `zig`
    Zig,
    /// `sql`
    Sql,
    /// `dockerfile` (`Dockerfile`, `Containerfile`)
    Dockerfile,
    /// `makefile`
    Makefile,
    /// `xml` (also `.svg`, `.plist`, `.xaml`, `.csproj`, ...)
    Xml,
    /// `xsl`
    Xsl,
    /// `scss`
    Scss,
    /// `less`
    Less,
    /// `graphql`
    GraphQL,
    /// `proto3` (Protocol Buffers, as in the vscode-proto3 extension)
    Proto,
    /// `terraform` (`.tf`)
    Terraform,
    /// `terraform-vars` (`.tfvars`)
    TerraformVars,
    /// `hcl`
    Hcl,
    /// `nix`
    Nix,
    /// `r`
    R,
    /// `julia`
    Julia,
    /// `powershell`
    PowerShell,
    /// `vue`
    Vue,
    /// `svelte`
    Svelte,
    /// `diff` (`.diff`, `.patch`)
    Diff,
    /// `git-commit` (`COMMIT_EDITMSG`)
    GitCommit,
    /// `git-rebase` (`git-rebase-todo`); no grammar.
    GitRebase,
    /// `perl`
    Perl,
    /// `raku`; no grammar.
    Raku,
    /// `groovy` (also `build.gradle`, `Jenkinsfile`)
    Groovy,
    /// `objective-c`
    ObjectiveC,
    /// `objective-cpp`
    ObjectiveCpp,
    /// `cmake` (`CMakeLists.txt`, `.cmake`)
    CMake,
    /// `ini`
    Ini,
    /// `properties` (Java properties, `.cfg`, `.conf`, `.editorconfig`, `.gitconfig`)
    Properties,
    /// `dotenv` (`.env`, `.env.*`, `*.env`)
    Dotenv,
    /// `ignore` (`.gitignore`, `.dockerignore`, ...); no grammar.
    Ignore,
    /// `bat` (Windows batch files); no grammar.
    Bat,
    /// `log`; no grammar.
    Log,
    /// `csv`; no grammar.
    Csv,
    /// `tsv`; no grammar.
    Tsv,
    /// `clojure`; no grammar.
    Clojure,
    /// `coffeescript`; no grammar.
    CoffeeScript,
    /// `fsharp`; no grammar.
    FSharp,
    /// `latex`; no grammar.
    Latex,
    /// `tex`; no grammar.
    Tex,
    /// `bibtex`; no grammar.
    BibTeX,
    /// `restructuredtext`; no grammar.
    RestructuredText,
    /// `jade` (Pug); no grammar.
    Pug,
    /// `handlebars`; no grammar.
    Handlebars,
    /// `razor`; no grammar.
    Razor,
    /// `jinja`; no grammar.
    Jinja,
    /// `vb` (Visual Basic); no grammar.
    VisualBasic,
    /// `hlsl` (parsed with the C++ grammar)
    Hlsl,
    /// `cuda-cpp` (parsed with the C++ grammar)
    CudaCpp,
    /// `shaderlab`; no grammar.
    ShaderLab,
}

/// Number of [`LanguageId`] variants.
const LANGUAGE_COUNT: usize = 81;

/// A bracket pair (`open` / `close`), used for structural matching and selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BracketPair {
    /// Opening token, e.g. `"("`.
    pub open: &'static str,
    /// Closing token, e.g. `")"`.
    pub close: &'static str,
}

/// Where an auto-closing pair must not be inserted (VS Code's `notIn`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PairScope {
    /// Inside a string literal.
    String,
    /// Inside a comment.
    Comment,
}

/// An auto-closing pair (VS Code's `autoClosingPairs` entry).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AutoPair {
    /// Typed text that triggers the pair, e.g. `"{"`.
    pub open: &'static str,
    /// Text inserted after the cursor, e.g. `"}"`.
    pub close: &'static str,
    /// Scopes in which the pair is not auto-closed.
    pub not_in: &'static [PairScope],
}

/// Static metadata of a language.
#[derive(Debug)]
pub struct LanguageInfo {
    /// The language.
    pub id: LanguageId,
    /// Human readable name for the info bar and pickers (`"TypeScript JSX"`).
    pub name: &'static str,
    /// File extensions without the dot, lowercase.
    pub extensions: &'static [&'static str],
    /// Exact file names, e.g. `Cargo.lock`, `.bashrc` (matched case-sensitively first,
    /// then ignoring ASCII case, as VS Code does).
    pub filenames: &'static [&'static str],
    /// File name globs (`*` = any run of characters, `?` = one character), e.g.
    /// `Dockerfile.*`, `.env.*`. They win over extensions, as VS Code's
    /// `filenamePatterns` do.
    pub filename_patterns: &'static [&'static str],
    /// Line comment tokens; the first one is used when commenting out.
    pub line_comments: &'static [&'static str],
    /// Block comment delimiters.
    pub block_comment: Option<(&'static str, &'static str)>,
    /// Bracket pairs for matching, colorization and structural selection.
    pub brackets: &'static [BracketPair],
    /// Auto-closing pairs.
    pub auto_pairs: &'static [AutoPair],
}

const fn bp(open: &'static str, close: &'static str) -> BracketPair {
    BracketPair { open, close }
}

const NOT_IN_STRING_COMMENT: &[PairScope] = &[PairScope::String, PairScope::Comment];
const NOT_IN_STRING: &[PairScope] = &[PairScope::String];

const fn ap(open: &'static str, close: &'static str, not_in: &'static [PairScope]) -> AutoPair {
    AutoPair {
        open,
        close,
        not_in,
    }
}

const BRACKETS_STD: &[BracketPair] = &[bp("(", ")"), bp("[", "]"), bp("{", "}")];
const BRACKETS_ANGLE: &[BracketPair] = &[bp("(", ")"), bp("[", "]"), bp("{", "}"), bp("<", ">")];
const BRACKETS_DATA: &[BracketPair] = &[bp("[", "]"), bp("{", "}")];

const PAIRS_C_LIKE: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("'", "'", NOT_IN_STRING_COMMENT),
    ap("\"", "\"", NOT_IN_STRING),
];
/// C-like with `/** */` doc comments (Java, C#, Kotlin, PHP, ...).
const PAIRS_C_DOC: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("'", "'", NOT_IN_STRING_COMMENT),
    ap("\"", "\"", NOT_IN_STRING),
    ap("/**", " */", NOT_IN_STRING),
];
const PAIRS_JS: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("'", "'", NOT_IN_STRING_COMMENT),
    ap("\"", "\"", NOT_IN_STRING),
    ap("`", "`", NOT_IN_STRING_COMMENT),
    ap("/**", " */", NOT_IN_STRING),
];
const PAIRS_RUST: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("\"", "\"", NOT_IN_STRING),
    ap("/*", " */", NOT_IN_STRING_COMMENT),
];
const PAIRS_PYTHON: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("'", "'", NOT_IN_STRING_COMMENT),
    ap("\"", "\"", NOT_IN_STRING),
];
const PAIRS_GO: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("'", "'", NOT_IN_STRING_COMMENT),
    ap("\"", "\"", NOT_IN_STRING),
    ap("`", "`", NOT_IN_STRING),
];
const PAIRS_JSON: &[AutoPair] = &[
    ap("{", "}", NOT_IN_STRING),
    ap("[", "]", NOT_IN_STRING),
    ap("\"", "\"", NOT_IN_STRING),
];
const PAIRS_TOML: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("'", "'", NOT_IN_STRING_COMMENT),
    ap("\"", "\"", NOT_IN_STRING),
];
const PAIRS_YAML: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("'", "'", NOT_IN_STRING),
    ap("\"", "\"", NOT_IN_STRING),
];
const PAIRS_MARKDOWN: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("<", ">", NOT_IN_STRING),
    ap("`", "`", &[]),
];
const PAIRS_HTML: &[AutoPair] = &[
    ap("<!--", "-->", NOT_IN_STRING_COMMENT),
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("'", "'", &[]),
    ap("\"", "\"", &[]),
];
const PAIRS_CSS: &[AutoPair] = &[
    ap("{", "}", NOT_IN_STRING),
    ap("[", "]", NOT_IN_STRING),
    ap("(", ")", NOT_IN_STRING),
    ap("\"", "\"", NOT_IN_STRING),
    ap("'", "'", NOT_IN_STRING),
];
const PAIRS_SHELL: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("\"", "\"", NOT_IN_STRING),
    ap("'", "'", NOT_IN_STRING),
    ap("`", "`", NOT_IN_STRING),
];
const PAIRS_LUA: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("\"", "\"", NOT_IN_STRING),
    ap("'", "'", NOT_IN_STRING_COMMENT),
];
/// Brackets and double quotes only: `'` is an identifier character, a type variable, an
/// adjoint operator or a Lisp quote in these languages (Haskell, OCaml, Julia, Clojure).
const PAIRS_DQ: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("\"", "\"", NOT_IN_STRING),
];
/// Swift: no character literals, backticks quote identifiers.
const PAIRS_SWIFT: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("\"", "\"", NOT_IN_STRING),
    ap("`", "`", NOT_IN_STRING_COMMENT),
];
const PAIRS_SQL: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("'", "'", NOT_IN_STRING_COMMENT),
    ap("\"", "\"", NOT_IN_STRING),
    ap("`", "`", NOT_IN_STRING_COMMENT),
];
/// Prose-like text (commit messages, logs, CSV): brackets and double quotes; apostrophes
/// are not auto-closed.
const PAIRS_TEXT: &[AutoPair] = &[
    ap("{", "}", &[]),
    ap("[", "]", &[]),
    ap("(", ")", &[]),
    ap("\"", "\"", NOT_IN_STRING),
];

const C_COMMENTS: &[&str] = &["//"];
const C_BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));
const HASH_COMMENTS: &[&str] = &["#"];
const HTML_BLOCK: Option<(&str, &str)> = Some(("<!--", "-->"));
const ML_BLOCK: Option<(&str, &str)> = Some(("(*", "*)"));

/// Defaults for the table below: no file names or patterns, no comment syntax.
const BASE: LanguageInfo = LanguageInfo {
    id: LanguageId::Rust,
    name: "",
    extensions: &[],
    filenames: &[],
    filename_patterns: &[],
    line_comments: &[],
    block_comment: None,
    brackets: BRACKETS_STD,
    auto_pairs: PAIRS_TEXT,
};

use LanguageId as L;

static LANGUAGES: [LanguageInfo; LANGUAGE_COUNT] = [
    LanguageInfo {
        id: L::Rust,
        name: "Rust",
        extensions: &["rs"],
        line_comments: &["//", "///", "//!"],
        block_comment: C_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_RUST,
        ..BASE
    },
    LanguageInfo {
        id: L::TypeScript,
        name: "TypeScript",
        extensions: &["ts", "mts", "cts"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_JS,
        ..BASE
    },
    LanguageInfo {
        id: L::TypeScriptReact,
        name: "TypeScript JSX",
        extensions: &["tsx"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_JS,
        ..BASE
    },
    LanguageInfo {
        id: L::JavaScript,
        name: "JavaScript",
        extensions: &["js", "mjs", "cjs"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_JS,
        ..BASE
    },
    LanguageInfo {
        id: L::JavaScriptReact,
        name: "JavaScript JSX",
        extensions: &["jsx"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_JS,
        ..BASE
    },
    LanguageInfo {
        id: L::Python,
        name: "Python",
        extensions: &["py", "pyi", "pyw"],
        filenames: &["SConstruct", "SConscript"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_PYTHON,
        ..BASE
    },
    LanguageInfo {
        id: L::Go,
        name: "Go",
        extensions: &["go"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_GO,
        ..BASE
    },
    LanguageInfo {
        id: L::C,
        name: "C",
        extensions: &["c", "i"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_LIKE,
        ..BASE
    },
    LanguageInfo {
        id: L::Cpp,
        name: "C++",
        extensions: &[
            "cpp", "cc", "cxx", "c++", "hpp", "hh", "hxx", "h++", "h", "ii", "ino", "inl", "ipp",
            "ixx", "tpp", "txx", "cppm",
        ],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_C_LIKE,
        ..BASE
    },
    LanguageInfo {
        id: L::Json,
        name: "JSON",
        extensions: &[
            "json",
            "webmanifest",
            "geojson",
            "har",
            "jsonl",
            "babelrc",
            "jscsrc",
        ],
        filenames: &[".watchmanconfig", "composer.lock", "flake.lock"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_DATA,
        auto_pairs: PAIRS_JSON,
        ..BASE
    },
    LanguageInfo {
        id: L::Jsonc,
        name: "JSON with Comments",
        extensions: &["jsonc", "code-workspace", "code-snippets"],
        filenames: &[
            "tsconfig.json",
            "jsconfig.json",
            ".eslintrc",
            ".eslintrc.json",
            ".jshintrc",
            ".swcrc",
            "devcontainer.json",
            ".devcontainer.json",
            "babel.config.json",
            ".babelrc.json",
            "api-extractor.json",
            "typedoc.json",
            "language-configuration.json",
        ],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_DATA,
        auto_pairs: PAIRS_JSON,
        ..BASE
    },
    LanguageInfo {
        id: L::Toml,
        name: "TOML",
        extensions: &["toml"],
        filenames: &[
            "Cargo.lock",
            "Pipfile",
            "poetry.lock",
            "uv.lock",
            "pdm.lock",
        ],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_DATA,
        auto_pairs: PAIRS_TOML,
        ..BASE
    },
    LanguageInfo {
        id: L::Yaml,
        name: "YAML",
        extensions: &["yaml", "yml"],
        filenames: &[".clang-format", ".clang-tidy", ".clangd"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_YAML,
        ..BASE
    },
    LanguageInfo {
        id: L::Markdown,
        name: "Markdown",
        extensions: &["md", "markdown", "mdown", "mkd", "mkdn", "mdwn", "mdx"],
        block_comment: HTML_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_MARKDOWN,
        ..BASE
    },
    LanguageInfo {
        id: L::Html,
        name: "HTML",
        extensions: &["html", "htm", "xhtml", "shtml"],
        block_comment: HTML_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_HTML,
        ..BASE
    },
    LanguageInfo {
        id: L::Css,
        name: "CSS",
        extensions: &["css"],
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_CSS,
        ..BASE
    },
    LanguageInfo {
        id: L::ShellScript,
        name: "Shell Script",
        extensions: &["sh", "bash", "zsh", "ksh", "bats", "command"],
        filenames: &[
            ".bashrc",
            ".bash_profile",
            ".bash_login",
            ".bash_logout",
            ".bash_aliases",
            ".zshrc",
            ".zshenv",
            ".zprofile",
            ".zlogin",
            ".zlogout",
            ".profile",
            "PKGBUILD",
            "APKBUILD",
        ],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SHELL,
        ..BASE
    },
    LanguageInfo {
        id: L::Lua,
        name: "Lua",
        extensions: &["lua", "luau", "rockspec"],
        filenames: &[".luacheckrc"],
        line_comments: &["--"],
        block_comment: Some(("--[[", "]]")),
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_LUA,
        ..BASE
    },
    LanguageInfo {
        id: L::Java,
        name: "Java",
        extensions: &["java", "jav"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_DOC,
        ..BASE
    },
    LanguageInfo {
        id: L::CSharp,
        name: "C#",
        extensions: &["cs", "csx", "cake"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_DOC,
        ..BASE
    },
    LanguageInfo {
        id: L::Kotlin,
        name: "Kotlin",
        extensions: &["kt", "kts"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_DOC,
        ..BASE
    },
    LanguageInfo {
        id: L::Swift,
        name: "Swift",
        extensions: &["swift"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SWIFT,
        ..BASE
    },
    LanguageInfo {
        id: L::Ruby,
        name: "Ruby",
        extensions: &[
            "rb", "rbx", "rjs", "gemspec", "rake", "ru", "podspec", "rbi",
        ],
        filenames: &[
            "Gemfile",
            "Rakefile",
            "Guardfile",
            "Podfile",
            "Capfile",
            "Cheffile",
            "Hobofile",
            "Vagrantfile",
            "Appraisals",
            "Rantfile",
            "Berksfile",
            "Berksfile.lock",
            "Thorfile",
            "Puppetfile",
            "Dangerfile",
            "Brewfile",
            "Fastfile",
            "Appfile",
            "Deliverfile",
            "Matchfile",
            "Scanfile",
            "Snapfile",
            "Gymfile",
        ],
        line_comments: HASH_COMMENTS,
        block_comment: Some(("=begin", "=end")),
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SHELL,
        ..BASE
    },
    LanguageInfo {
        id: L::Php,
        name: "PHP",
        extensions: &["php", "php4", "php5", "phtml", "ctp"],
        line_comments: &["//", "#"],
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_DOC,
        ..BASE
    },
    LanguageInfo {
        id: L::Scala,
        name: "Scala",
        extensions: &["scala", "sc", "sbt"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_DOC,
        ..BASE
    },
    LanguageInfo {
        id: L::Dart,
        name: "Dart",
        extensions: &["dart"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_DOC,
        ..BASE
    },
    LanguageInfo {
        id: L::Elixir,
        name: "Elixir",
        extensions: &["ex", "exs"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_PYTHON,
        ..BASE
    },
    LanguageInfo {
        id: L::Erlang,
        name: "Erlang",
        extensions: &["erl", "hrl", "escript", "xrl", "yrl"],
        filenames: &["rebar.config"],
        line_comments: &["%"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_PYTHON,
        ..BASE
    },
    LanguageInfo {
        id: L::Haskell,
        name: "Haskell",
        extensions: &["hs", "hs-boot", "hsig"],
        line_comments: &["--"],
        block_comment: Some(("{-", "-}")),
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::OCaml,
        name: "OCaml",
        extensions: &["ml", "mli"],
        block_comment: ML_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::Zig,
        name: "Zig",
        extensions: &["zig", "zon"],
        line_comments: C_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_LIKE,
        ..BASE
    },
    LanguageInfo {
        id: L::Sql,
        name: "SQL",
        extensions: &["sql", "dsql"],
        line_comments: &["--"],
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SQL,
        ..BASE
    },
    LanguageInfo {
        id: L::Dockerfile,
        name: "Docker",
        extensions: &["dockerfile", "containerfile"],
        filenames: &["Dockerfile", "Containerfile"],
        filename_patterns: &["Dockerfile.*", "Containerfile.*"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_YAML,
        ..BASE
    },
    LanguageInfo {
        id: L::Makefile,
        name: "Makefile",
        extensions: &["mk", "mak"],
        filenames: &[
            "Makefile",
            "makefile",
            "GNUmakefile",
            "OCamlMakefile",
            "BSDmakefile",
        ],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SHELL,
        ..BASE
    },
    LanguageInfo {
        id: L::Xml,
        name: "XML",
        extensions: &[
            "xml",
            "xsd",
            "svg",
            "plist",
            "xaml",
            "axaml",
            "csproj",
            "fsproj",
            "vbproj",
            "vcxproj",
            "shproj",
            "proj",
            "props",
            "targets",
            "nuspec",
            "resx",
            "rss",
            "atom",
            "xlf",
            "xliff",
            "storyboard",
            "xib",
            "wsdl",
            "rdf",
            "iml",
            "xul",
            "pubxml",
        ],
        block_comment: HTML_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_HTML,
        ..BASE
    },
    LanguageInfo {
        id: L::Xsl,
        name: "XSL",
        extensions: &["xsl", "xslt"],
        block_comment: HTML_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_HTML,
        ..BASE
    },
    LanguageInfo {
        id: L::Scss,
        name: "SCSS",
        extensions: &["scss"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_CSS,
        ..BASE
    },
    LanguageInfo {
        id: L::Less,
        name: "Less",
        extensions: &["less"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_CSS,
        ..BASE
    },
    LanguageInfo {
        id: L::GraphQL,
        name: "GraphQL",
        extensions: &["graphql", "graphqls", "gql"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::Proto,
        name: "Protocol Buffers",
        extensions: &["proto"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_C_LIKE,
        ..BASE
    },
    LanguageInfo {
        id: L::Terraform,
        name: "Terraform",
        extensions: &["tf", "tofu"],
        line_comments: &["#", "//"],
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::TerraformVars,
        name: "Terraform Variables",
        extensions: &["tfvars"],
        line_comments: &["#", "//"],
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::Hcl,
        name: "HCL",
        extensions: &["hcl", "nomad"],
        filenames: &[".terraformrc", "terraform.rc"],
        line_comments: &["#", "//"],
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::Nix,
        name: "Nix",
        extensions: &["nix"],
        line_comments: HASH_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::R,
        name: "R",
        extensions: &["r", "rhistory", "rprofile", "rt"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SHELL,
        ..BASE
    },
    LanguageInfo {
        id: L::Julia,
        name: "Julia",
        extensions: &["jl"],
        line_comments: HASH_COMMENTS,
        block_comment: Some(("#=", "=#")),
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::PowerShell,
        name: "PowerShell",
        extensions: &["ps1", "psm1", "psd1", "pssc", "psrc"],
        line_comments: HASH_COMMENTS,
        block_comment: Some(("<#", "#>")),
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_YAML,
        ..BASE
    },
    LanguageInfo {
        id: L::Vue,
        name: "Vue",
        extensions: &["vue"],
        block_comment: HTML_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_HTML,
        ..BASE
    },
    LanguageInfo {
        id: L::Svelte,
        name: "Svelte",
        extensions: &["svelte"],
        block_comment: HTML_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_HTML,
        ..BASE
    },
    LanguageInfo {
        id: L::Diff,
        name: "Diff",
        extensions: &["diff", "patch", "rej"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::GitCommit,
        name: "Git Commit Message",
        extensions: &[],
        filenames: &["COMMIT_EDITMSG", "MERGE_MSG"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::GitRebase,
        name: "Git Rebase Message",
        extensions: &[],
        filenames: &["git-rebase-todo"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Perl,
        name: "Perl",
        extensions: &["pl", "pm", "pod", "t", "psgi"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SHELL,
        ..BASE
    },
    LanguageInfo {
        id: L::Raku,
        name: "Raku",
        extensions: &[
            "raku", "rakumod", "rakutest", "rakudoc", "nqp", "p6", "pl6", "pm6",
        ],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SHELL,
        ..BASE
    },
    LanguageInfo {
        id: L::Groovy,
        name: "Groovy",
        extensions: &["groovy", "gvy", "gradle", "jenkinsfile", "nf"],
        filenames: &["Jenkinsfile"],
        filename_patterns: &["Jenkinsfile*"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_DOC,
    },
    LanguageInfo {
        id: L::ObjectiveC,
        name: "Objective-C",
        extensions: &["m"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_DOC,
        ..BASE
    },
    LanguageInfo {
        id: L::ObjectiveCpp,
        name: "Objective-C++",
        extensions: &["mm"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_C_DOC,
        ..BASE
    },
    LanguageInfo {
        id: L::CMake,
        name: "CMake",
        extensions: &["cmake"],
        filenames: &["CMakeLists.txt"],
        line_comments: HASH_COMMENTS,
        block_comment: Some(("#[[", "]]")),
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::Ini,
        name: "Ini",
        extensions: &["ini"],
        line_comments: &[";", "#"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_YAML,
        ..BASE
    },
    LanguageInfo {
        id: L::Properties,
        name: "Properties",
        extensions: &[
            "properties",
            "conf",
            "cfg",
            "directory",
            "gitattributes",
            "gitconfig",
            "gitmodules",
            "editorconfig",
            "repo",
        ],
        filenames: &["gitconfig"],
        line_comments: &["#", "!"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_YAML,
        ..BASE
    },
    LanguageInfo {
        id: L::Dotenv,
        name: "Dotenv",
        extensions: &["env"],
        filenames: &[".env"],
        filename_patterns: &[".env.*"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_YAML,
        ..BASE
    },
    LanguageInfo {
        id: L::Ignore,
        name: "Ignore",
        extensions: &["gitignore", "gitignore_global", "git-blame-ignore-revs"],
        filename_patterns: &[".*ignore"],
        line_comments: HASH_COMMENTS,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Bat,
        name: "Batch",
        extensions: &["bat", "cmd"],
        line_comments: &["@REM", "REM", "::"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Log,
        name: "Log",
        extensions: &["log"],
        filename_patterns: &["*.log.?"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Csv,
        name: "CSV",
        extensions: &["csv"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Tsv,
        name: "TSV",
        extensions: &["tsv", "tab"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Clojure,
        name: "Clojure",
        extensions: &["clj", "cljs", "cljc", "cljx", "clojure", "edn"],
        line_comments: &[";"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::CoffeeScript,
        name: "CoffeeScript",
        extensions: &["coffee", "cson", "iced"],
        filenames: &["Cakefile"],
        line_comments: HASH_COMMENTS,
        block_comment: Some(("###", "###")),
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_SHELL,
        ..BASE
    },
    LanguageInfo {
        id: L::FSharp,
        name: "F#",
        extensions: &["fs", "fsi", "fsx", "fsscript"],
        line_comments: C_COMMENTS,
        block_comment: ML_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_DQ,
        ..BASE
    },
    LanguageInfo {
        id: L::Latex,
        name: "LaTeX",
        extensions: &["tex", "ltx", "ctx"],
        line_comments: &["%"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Tex,
        name: "TeX",
        extensions: &["sty", "cls", "bbx", "cbx"],
        line_comments: &["%"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::BibTeX,
        name: "BibTeX",
        extensions: &["bib"],
        line_comments: &["%"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::RestructuredText,
        name: "reStructuredText",
        extensions: &["rst"],
        line_comments: &[".."],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Pug,
        name: "Pug",
        extensions: &["pug", "jade"],
        line_comments: &["//-", "//"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_YAML,
        ..BASE
    },
    LanguageInfo {
        id: L::Handlebars,
        name: "Handlebars",
        extensions: &["handlebars", "hbs", "hjs"],
        block_comment: Some(("{{!--", "--}}")),
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_HTML,
        ..BASE
    },
    LanguageInfo {
        id: L::Razor,
        name: "Razor",
        extensions: &["cshtml", "razor"],
        block_comment: Some(("@*", "*@")),
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_HTML,
        ..BASE
    },
    LanguageInfo {
        id: L::Jinja,
        name: "Jinja",
        extensions: &["jinja", "jinja2", "j2"],
        block_comment: Some(("{#", "#}")),
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_YAML,
        ..BASE
    },
    LanguageInfo {
        id: L::VisualBasic,
        name: "Visual Basic",
        extensions: &["vb", "brs", "vbs", "bas", "vba"],
        line_comments: &["'"],
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_TEXT,
        ..BASE
    },
    LanguageInfo {
        id: L::Hlsl,
        name: "HLSL",
        extensions: &[
            "hlsl", "hlsli", "fx", "fxh", "vsh", "psh", "cginc", "compute",
        ],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_LIKE,
        ..BASE
    },
    LanguageInfo {
        id: L::CudaCpp,
        name: "CUDA C++",
        extensions: &["cu", "cuh"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_ANGLE,
        auto_pairs: PAIRS_C_LIKE,
        ..BASE
    },
    LanguageInfo {
        id: L::ShaderLab,
        name: "ShaderLab",
        extensions: &["shader"],
        line_comments: C_COMMENTS,
        block_comment: C_BLOCK,
        brackets: BRACKETS_STD,
        auto_pairs: PAIRS_C_LIKE,
        ..BASE
    },
];

impl LanguageId {
    /// Every language, in declaration order.
    pub const ALL: [LanguageId; LANGUAGE_COUNT] = [
        Self::Rust,
        Self::TypeScript,
        Self::TypeScriptReact,
        Self::JavaScript,
        Self::JavaScriptReact,
        Self::Python,
        Self::Go,
        Self::C,
        Self::Cpp,
        Self::Json,
        Self::Jsonc,
        Self::Toml,
        Self::Yaml,
        Self::Markdown,
        Self::Html,
        Self::Css,
        Self::ShellScript,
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
        Self::Makefile,
        Self::Xml,
        Self::Xsl,
        Self::Scss,
        Self::Less,
        Self::GraphQL,
        Self::Proto,
        Self::Terraform,
        Self::TerraformVars,
        Self::Hcl,
        Self::Nix,
        Self::R,
        Self::Julia,
        Self::PowerShell,
        Self::Vue,
        Self::Svelte,
        Self::Diff,
        Self::GitCommit,
        Self::GitRebase,
        Self::Perl,
        Self::Raku,
        Self::Groovy,
        Self::ObjectiveC,
        Self::ObjectiveCpp,
        Self::CMake,
        Self::Ini,
        Self::Properties,
        Self::Dotenv,
        Self::Ignore,
        Self::Bat,
        Self::Log,
        Self::Csv,
        Self::Tsv,
        Self::Clojure,
        Self::CoffeeScript,
        Self::FSharp,
        Self::Latex,
        Self::Tex,
        Self::BibTeX,
        Self::RestructuredText,
        Self::Pug,
        Self::Handlebars,
        Self::Razor,
        Self::Jinja,
        Self::VisualBasic,
        Self::Hlsl,
        Self::CudaCpp,
        Self::ShaderLab,
    ];

    /// The VS Code language id (`"rust"`, `"typescriptreact"`, `"shellscript"`, ...).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::TypeScriptReact => "typescriptreact",
            Self::JavaScript => "javascript",
            Self::JavaScriptReact => "javascriptreact",
            Self::Python => "python",
            Self::Go => "go",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Json => "json",
            Self::Jsonc => "jsonc",
            Self::Toml => "toml",
            Self::Yaml => "yaml",
            Self::Markdown => "markdown",
            Self::Html => "html",
            Self::Css => "css",
            Self::ShellScript => "shellscript",
            Self::Lua => "lua",
            Self::Java => "java",
            Self::CSharp => "csharp",
            Self::Kotlin => "kotlin",
            Self::Swift => "swift",
            Self::Ruby => "ruby",
            Self::Php => "php",
            Self::Scala => "scala",
            Self::Dart => "dart",
            Self::Elixir => "elixir",
            Self::Erlang => "erlang",
            Self::Haskell => "haskell",
            Self::OCaml => "ocaml",
            Self::Zig => "zig",
            Self::Sql => "sql",
            Self::Dockerfile => "dockerfile",
            Self::Makefile => "makefile",
            Self::Xml => "xml",
            Self::Xsl => "xsl",
            Self::Scss => "scss",
            Self::Less => "less",
            Self::GraphQL => "graphql",
            Self::Proto => "proto3",
            Self::Terraform => "terraform",
            Self::TerraformVars => "terraform-vars",
            Self::Hcl => "hcl",
            Self::Nix => "nix",
            Self::R => "r",
            Self::Julia => "julia",
            Self::PowerShell => "powershell",
            Self::Vue => "vue",
            Self::Svelte => "svelte",
            Self::Diff => "diff",
            Self::GitCommit => "git-commit",
            Self::GitRebase => "git-rebase",
            Self::Perl => "perl",
            Self::Raku => "raku",
            Self::Groovy => "groovy",
            Self::ObjectiveC => "objective-c",
            Self::ObjectiveCpp => "objective-cpp",
            Self::CMake => "cmake",
            Self::Ini => "ini",
            Self::Properties => "properties",
            Self::Dotenv => "dotenv",
            Self::Ignore => "ignore",
            Self::Bat => "bat",
            Self::Log => "log",
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Clojure => "clojure",
            Self::CoffeeScript => "coffeescript",
            Self::FSharp => "fsharp",
            Self::Latex => "latex",
            Self::Tex => "tex",
            Self::BibTeX => "bibtex",
            Self::RestructuredText => "restructuredtext",
            Self::Pug => "jade",
            Self::Handlebars => "handlebars",
            Self::Razor => "razor",
            Self::Jinja => "jinja",
            Self::VisualBasic => "vb",
            Self::Hlsl => "hlsl",
            Self::CudaCpp => "cuda-cpp",
            Self::ShaderLab => "shaderlab",
        }
    }

    /// Parses a VS Code language id (exact, as produced by [`LanguageId::as_str`]).
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|lang| lang.as_str() == id)
    }

    /// Resolves a loose language name, as found in Markdown fence info strings and
    /// injection queries (`"rs"`, `"ts"`, `"sh"`, `"c++"`, `"yml"`, `"JavaScript"`, ...).
    /// Case-insensitive; anything after the first `,`, space, `{` or `}` is ignored.
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name
            .trim()
            .split([',', ' ', '{', '}', '\t'])
            .next()
            .unwrap_or_default()
            .trim_start_matches('.');
        if name.is_empty() || name.len() > 32 {
            return None;
        }
        let lower = name.to_ascii_lowercase();
        let id = match lower.as_str() {
            "rust" | "rs" => Self::Rust,
            "typescript" | "ts" | "mts" | "cts" => Self::TypeScript,
            "typescriptreact" | "tsx" => Self::TypeScriptReact,
            "javascript" | "js" | "mjs" | "cjs" | "node" | "ecmascript" => Self::JavaScript,
            "javascriptreact" | "jsx" => Self::JavaScriptReact,
            "python" | "py" | "python3" | "py3" | "pyi" => Self::Python,
            "go" | "golang" => Self::Go,
            "c" | "h" => Self::C,
            "cpp" | "c++" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => Self::Cpp,
            "json" => Self::Json,
            "jsonc" | "json5" => Self::Jsonc,
            "toml" => Self::Toml,
            "yaml" | "yml" => Self::Yaml,
            "markdown" | "md" => Self::Markdown,
            "html" | "htm" | "xhtml" => Self::Html,
            "css" | "postcss" => Self::Css,
            "shellscript" | "shell" | "sh" | "bash" | "zsh" | "ksh" | "console"
            | "shell-script" => Self::ShellScript,
            "lua" | "luau" => Self::Lua,
            "java" => Self::Java,
            "csharp" | "c#" | "cs" | "c-sharp" => Self::CSharp,
            "kotlin" | "kt" | "kts" => Self::Kotlin,
            "swift" => Self::Swift,
            "ruby" | "rb" | "jruby" => Self::Ruby,
            "php" => Self::Php,
            "scala" | "sbt" => Self::Scala,
            "dart" => Self::Dart,
            "elixir" | "ex" | "exs" => Self::Elixir,
            "erlang" | "erl" => Self::Erlang,
            "haskell" | "hs" => Self::Haskell,
            "ocaml" | "ml" | "mli" => Self::OCaml,
            "zig" => Self::Zig,
            "sql" | "mysql" | "postgresql" | "postgres" | "psql" | "pgsql" | "sqlite" | "plsql"
            | "tsql" | "mssql" => Self::Sql,
            "dockerfile" | "docker" | "containerfile" => Self::Dockerfile,
            "makefile" | "make" | "mk" | "mak" => Self::Makefile,
            "xml" | "svg" | "plist" | "xaml" | "xsd" | "rss" | "atom" | "csproj" => Self::Xml,
            "xsl" | "xslt" => Self::Xsl,
            "scss" => Self::Scss,
            "less" => Self::Less,
            "graphql" | "gql" => Self::GraphQL,
            "proto3" | "proto" | "protobuf" => Self::Proto,
            "terraform" | "tf" | "tofu" => Self::Terraform,
            "terraform-vars" | "tfvars" => Self::TerraformVars,
            "hcl" => Self::Hcl,
            "nix" => Self::Nix,
            "r" | "rscript" => Self::R,
            "julia" | "jl" => Self::Julia,
            "powershell" | "ps1" | "pwsh" | "posh" | "psm1" => Self::PowerShell,
            "vue" => Self::Vue,
            "svelte" => Self::Svelte,
            "diff" | "patch" | "udiff" => Self::Diff,
            "git-commit" | "gitcommit" => Self::GitCommit,
            "git-rebase" | "git_rebase" | "gitrebase" => Self::GitRebase,
            "perl" | "pl" | "pm" | "perl5" => Self::Perl,
            "raku" | "perl6" => Self::Raku,
            "groovy" | "gradle" | "jenkinsfile" => Self::Groovy,
            "objective-c" | "objc" | "objectivec" | "obj-c" => Self::ObjectiveC,
            "objective-cpp" | "objcpp" | "objc++" | "objectivecpp" | "obj-c++" => {
                Self::ObjectiveCpp
            }
            "cmake" => Self::CMake,
            "ini" | "dosini" => Self::Ini,
            "properties" | "java-properties" | "jproperties" | "conf" | "cfg" | "editorconfig"
            | "gitconfig" => Self::Properties,
            "dotenv" | "env" => Self::Dotenv,
            "ignore" | "gitignore" | "dockerignore" => Self::Ignore,
            "bat" | "batch" | "cmd" | "dosbatch" => Self::Bat,
            "log" => Self::Log,
            "csv" => Self::Csv,
            "tsv" => Self::Tsv,
            "clojure" | "clj" | "cljs" | "edn" => Self::Clojure,
            "coffeescript" | "coffee" => Self::CoffeeScript,
            "fsharp" | "f#" | "fs" => Self::FSharp,
            "latex" => Self::Latex,
            "tex" => Self::Tex,
            "bibtex" | "bib" => Self::BibTeX,
            "restructuredtext" | "rst" | "rest" => Self::RestructuredText,
            "jade" | "pug" => Self::Pug,
            "handlebars" | "hbs" => Self::Handlebars,
            "razor" | "cshtml" => Self::Razor,
            "jinja" | "jinja2" | "j2" => Self::Jinja,
            "vb" | "vbnet" | "vbscript" | "vbs" | "vba" => Self::VisualBasic,
            "hlsl" => Self::Hlsl,
            "cuda-cpp" | "cuda" | "cu" => Self::CudaCpp,
            "shaderlab" => Self::ShaderLab,
            _ => return None,
        };
        Some(id)
    }

    /// Static metadata (name, file associations, comments, brackets, auto-pairs).
    pub fn info(self) -> &'static LanguageInfo {
        // `LANGUAGES` is declared in the same order as the enum.
        &LANGUAGES[self as usize]
    }

    /// Display name (`"TypeScript JSX"`).
    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// Whether Glint has a tree-sitter grammar for the language. Without one,
    /// [`SyntaxTree::parse`](crate::SyntaxTree::parse) fails with
    /// [`ParseError::NoGrammar`](crate::ParseError::NoGrammar): no highlighting, outline or
    /// folding, but detection, comment toggling, brackets and auto-pairs work.
    pub fn has_grammar(self) -> bool {
        crate::grammar::GrammarId::of(self).is_some()
    }

    /// Whether this language's queries are compiled already, so a parse costs only the
    /// parse. The first use of a grammar compiles them (up to ~250 ms for Swift): callers
    /// on a UI thread parse in the background until then.
    pub fn is_ready(self) -> bool {
        crate::grammar::GrammarId::of(self).is_some_and(crate::grammar::is_loaded)
    }

    /// The token used to comment out a line, if the language has line comments.
    pub fn line_comment(self) -> Option<&'static str> {
        self.info().line_comments.first().copied()
    }

    /// Block comment delimiters, if any.
    pub fn block_comment(self) -> Option<(&'static str, &'static str)> {
        self.info().block_comment
    }

    /// Bracket pairs.
    pub fn brackets(self) -> &'static [BracketPair] {
        self.info().brackets
    }

    /// Auto-closing pairs.
    pub fn auto_pairs(self) -> &'static [AutoPair] {
        self.info().auto_pairs
    }

    /// What Enter does in this language besides keeping the indentation and the
    /// bracket rules (VS Code's `indentationRules` / `onEnterRules`, simplified).
    pub fn enter_rules(self) -> EnterRuleSet {
        use LanguageId as L;
        const PY_OUTDENT: &[&str] = &["return", "pass", "break", "continue", "raise"];
        const DOC_SLASHES: &[&str] = &["///"];
        match self {
            L::Python => EnterRuleSet {
                indent_after_colon: true,
                outdent_after: PY_OUTDENT,
                ..EnterRuleSet::NONE
            },
            L::Yaml => EnterRuleSet {
                indent_after_colon: true,
                ..EnterRuleSet::NONE
            },
            L::Lua => EnterRuleSet {
                block_openers: &["then", "do", "function", "else", "repeat"],
                block_closers: &["end", "until"],
                ..EnterRuleSet::NONE
            },
            // Statement modifiers (`return x if y`) make `if`/`unless`/`while` unreliable
            // openers without a line-start anchor, so only unambiguous words open a block.
            L::Ruby => EnterRuleSet {
                block_openers: &[
                    "do", "def", "class", "module", "begin", "case", "else", "elsif", "when",
                    "rescue", "ensure", "then",
                ],
                block_closers: &["end"],
                ..EnterRuleSet::NONE
            },
            L::Julia => EnterRuleSet {
                block_openers: &[
                    "function", "if", "elseif", "else", "for", "while", "begin", "let", "struct",
                    "module", "macro", "do", "try", "catch", "finally", "quote",
                ],
                block_closers: &["end"],
                ..EnterRuleSet::NONE
            },
            L::Rust | L::Zig => EnterRuleSet {
                doc_block_comments: self == L::Rust,
                continued_line_comments: &["///", "//!"],
                ..EnterRuleSet::NONE
            },
            L::CSharp | L::Dart | L::Swift => EnterRuleSet {
                doc_block_comments: true,
                continued_line_comments: DOC_SLASHES,
                ..EnterRuleSet::NONE
            },
            L::FSharp => EnterRuleSet {
                continued_line_comments: DOC_SLASHES,
                ..EnterRuleSet::NONE
            },
            L::TypeScript
            | L::TypeScriptReact
            | L::JavaScript
            | L::JavaScriptReact
            | L::Go
            | L::C
            | L::Cpp
            | L::Css
            | L::Java
            | L::Kotlin
            | L::Php
            | L::Scala
            | L::Groovy
            | L::ObjectiveC
            | L::ObjectiveCpp
            | L::Scss
            | L::Less
            | L::Proto
            | L::Hlsl
            | L::CudaCpp
            | L::ShaderLab => EnterRuleSet {
                doc_block_comments: true,
                ..EnterRuleSet::NONE
            },
            _ => EnterRuleSet::NONE,
        }
    }
}

/// Enter behavior of a language (see [`LanguageId::enter_rules`]); the editor maps it
/// onto `glint_text::EnterRules`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnterRuleSet {
    /// Indent after a line whose code ends with `:`.
    pub indent_after_colon: bool,
    /// Words that open a block when not closed on the same line.
    pub block_openers: &'static [&'static str],
    /// Words that close such a block.
    pub block_closers: &'static [&'static str],
    /// Statements after which the next line is outdented.
    pub outdent_after: &'static [&'static str],
    /// Line comment prefixes continued on Enter.
    pub continued_line_comments: &'static [&'static str],
    /// `/** … */` doc comments continue with ` * `.
    pub doc_block_comments: bool,
}

impl EnterRuleSet {
    /// No rules (plain indentation).
    pub const NONE: EnterRuleSet = EnterRuleSet {
        indent_after_colon: false,
        block_openers: &[],
        block_closers: &[],
        outdent_after: &[],
        continued_line_comments: &[],
        doc_block_comments: false,
    };
}

impl std::fmt::Display for LanguageId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for LanguageId {
    type Err = UnknownLanguage;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_id(s).ok_or(UnknownLanguage)
    }
}

/// Error returned when a string is not a known VS Code language id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownLanguage;

impl std::fmt::Display for UnknownLanguage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("unknown language id")
    }
}

impl std::error::Error for UnknownLanguage {}

/// Detects the language of a file from its path, in VS Code's order: exact file name
/// (case-sensitive, then ignoring case), a few directory conventions (`.vscode/*.json` and
/// Glint's own settings are JSON with comments, `.git/config` is a properties file), file
/// name patterns (`Dockerfile.*`, `.env.*`), then the extension (case-insensitive).
pub fn detect(path: &Path) -> Option<LanguageId> {
    let file_name = path.file_name()?.to_str()?;

    let by_name = LANGUAGES
        .iter()
        .find(|info| info.filenames.contains(&file_name))
        .or_else(|| {
            LANGUAGES.iter().find(|info| {
                info.filenames
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(file_name))
            })
        });
    if let Some(info) = by_name {
        return Some(info.id);
    }

    let parent = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    if file_name == "config" && parent == Some(".git") {
        return Some(LanguageId::Properties);
    }

    let extension = file_name
        .rfind('.')
        .filter(|&dot| dot + 1 < file_name.len())
        .map(|dot| file_name[dot + 1..].to_ascii_lowercase());

    if extension.as_deref() == Some("json") {
        let in_settings_dir = matches!(
            parent,
            Some(".vscode" | ".glint" | ".devcontainer" | "glint")
        );
        if in_settings_dir {
            return Some(LanguageId::Jsonc);
        }
    }

    if let Some(info) = LANGUAGES.iter().find(|info| {
        info.filename_patterns
            .iter()
            .any(|pattern| glob_matches(pattern, file_name))
    }) {
        return Some(info.id);
    }

    let extension = extension?;
    LANGUAGES
        .iter()
        .find(|info| info.extensions.contains(&extension.as_str()))
        .map(|info| info.id)
}

/// Matches a file name against a glob with `*` (any run of characters) and `?` (one
/// character). Patterns are tiny, so plain backtracking is fine.
fn glob_matches(pattern: &str, name: &str) -> bool {
    let (pattern, name) = (pattern.as_bytes(), name.as_bytes());
    let (mut p, mut n) = (0, 0);
    // Position of the last `*` and the name position it was tried at.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&c) if c == b'?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((star_p, star_n)) => {
                    p = star_p + 1;
                    n = star_n + 1;
                    star = Some((star_p, star_n + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

/// Detects the language from a `#!` line (`#!/usr/bin/env python3`, `#!/bin/bash`).
pub fn detect_shebang(first_line: &str) -> Option<LanguageId> {
    let rest = first_line.strip_prefix("#!")?.trim();
    let mut words = rest.split_whitespace();
    let program = words.next()?;
    let mut interpreter = program.rsplit('/').next()?;
    if interpreter == "env" {
        interpreter = words.find(|word| !word.starts_with('-'))?;
    }
    // `perl6` is Raku: decide before version digits are stripped.
    if interpreter == "perl6" || interpreter == "raku" || interpreter == "rakudo" {
        return Some(LanguageId::Raku);
    }
    let interpreter = interpreter.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let language = match interpreter {
        "sh" | "bash" | "zsh" | "ksh" | "dash" | "ash" => LanguageId::ShellScript,
        "python" | "pypy" => LanguageId::Python,
        "node" | "nodejs" | "deno" | "bun" => LanguageId::JavaScript,
        "ts-node" | "tsx" => LanguageId::TypeScript,
        "lua" | "luajit" => LanguageId::Lua,
        "ruby" | "jruby" | "macruby" | "rake" | "rbx" => LanguageId::Ruby,
        "php" => LanguageId::Php,
        "perl" => LanguageId::Perl,
        "pwsh" | "powershell" => LanguageId::PowerShell,
        "elixir" => LanguageId::Elixir,
        "escript" => LanguageId::Erlang,
        "Rscript" => LanguageId::R,
        "julia" => LanguageId::Julia,
        "groovy" => LanguageId::Groovy,
        "runhaskell" | "runghc" => LanguageId::Haskell,
        "ocaml" => LanguageId::OCaml,
        "scala" => LanguageId::Scala,
        "swift" => LanguageId::Swift,
        "make" => LanguageId::Makefile,
        "coffee" => LanguageId::CoffeeScript,
        _ => return None,
    };
    Some(language)
}

/// [`detect`] by path, falling back to the `#!` line of the content.
pub fn detect_with_content(path: &Path, first_line: &str) -> Option<LanguageId> {
    detect(path).or_else(|| detect_shebang(first_line))
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::LanguageId as L;
    use super::*;

    #[test]
    fn the_language_table_is_sound() {
        // Data and log files have no comments.
        const NO_COMMENTS: [L; 3] = [L::Log, L::Csv, L::Tsv];
        let (mut names, mut files) = (HashSet::new(), HashMap::new());
        for (index, language) in L::ALL.into_iter().enumerate() {
            let info = language.info();
            assert_eq!(
                language as usize, index,
                "{language} is out of order in ALL"
            );
            assert_eq!(info.id, language, "out of order in LANGUAGES");
            // Settings and code fences name a language by its id, people by its name.
            assert_eq!(language.as_str().parse(), Ok(language));
            assert_eq!(L::from_name(language.as_str()), Some(language));
            assert!(
                names.insert(info.name.to_lowercase()),
                "a second {language}"
            );
            // A file belongs to one language.
            let ways = [info.extensions, info.filenames, info.filename_patterns];
            for (way, keys) in ways.into_iter().enumerate() {
                for key in keys {
                    let other = files.insert((way, key), language);
                    assert_eq!(other, None, "{key} is {language}");
                }
            }
            for extension in info.extensions {
                assert_eq!(*extension, extension.to_lowercase(), "{language}");
            }
            assert_eq!(
                info.line_comments.is_empty() && info.block_comment.is_none(),
                NO_COMMENTS.contains(&language),
                "the comments of {language}"
            );
            assert!(!info.brackets.is_empty(), "{language}");
            assert!(!info.auto_pairs.is_empty(), "{language}");
        }
    }

    #[test]
    fn a_path_or_first_line_names_its_language() {
        for (path, language) in [
            // The last extension, in any case.
            ("src/main.rs", Some(L::Rust)),
            ("a/b.TS", Some(L::TypeScript)),
            ("build.gradle.kts", Some(L::Kotlin)),
            ("package.json", Some(L::Json)),
            ("x.h", Some(L::Cpp)),
            // The tags of these pair.
            ("icon.svg", Some(L::Xml)),
            ("Info.plist", Some(L::Xml)),
            ("App.xaml", Some(L::Xml)),
            ("app.csproj", Some(L::Xml)),
            // The whole name, before the extension, in any case.
            ("Cargo.lock", Some(L::Toml)),
            ("tsconfig.json", Some(L::Jsonc)),
            ("src/CMakeLists.txt", Some(L::CMake)),
            ("/home/u/.zshrc", Some(L::ShellScript)),
            ("gemfile", Some(L::Ruby)),
            // The name in this folder.
            (".vscode/tasks.json", Some(L::Jsonc)),
            (".glint/settings.json", Some(L::Jsonc)),
            ("/u/.config/glint/keymap.json", Some(L::Jsonc)),
            (".devcontainer/a.json", Some(L::Jsonc)),
            ("/repo/.git/config", Some(L::Properties)),
            ("repo/config", None),
            // A pattern.
            ("docker/Dockerfile.dev", Some(L::Dockerfile)),
            ("Jenkinsfile", Some(L::Groovy)),
            ("Jenkinsfile.release", Some(L::Groovy)),
            (".npmignore", Some(L::Ignore)),
            ("app.log.1", Some(L::Log)),
            ("app.log.12", None),
            (".env", Some(L::Dotenv)),
            (".env.development.local", Some(L::Dotenv)),
            ("config/staging.env", Some(L::Dotenv)),
            (".envrc", None),
            // None.
            ("noext", None),
            ("notes.txt", None),
            ("trailing.", None),
            ("", None),
        ] {
            assert_eq!(detect(Path::new(path)), language, "{path}");
        }
        for (line, language) in [
            ("#!/bin/sh", Some(L::ShellScript)),
            ("#!/bin/bash", Some(L::ShellScript)),
            ("#!/usr/bin/env python3", Some(L::Python)),
            ("#!/usr/bin/env -S node --harmony", Some(L::JavaScript)),
            ("#!/usr/bin/lua5.4", Some(L::Lua)),
            ("#!/usr/bin/perl -w", Some(L::Perl)),
            // Not Perl 6 but Raku.
            ("#!/usr/bin/env perl6", Some(L::Raku)),
            ("print('hi')", None),
            ("#!", None),
        ] {
            assert_eq!(detect_with_content(Path::new("script"), line), language);
        }
        let script = detect_with_content(Path::new("a.py"), "#!/bin/sh");
        assert_eq!(script, Some(L::Python), "the path comes first");
    }

    /// The names people write after a code fence.
    #[test]
    fn loose_names() {
        for (name, language) in [
            ("rs", Some(L::Rust)),
            ("Rust,ignore", Some(L::Rust)),
            ("js {.line-numbers}", Some(L::JavaScript)),
            ("c++", Some(L::Cpp)),
            ("C#", Some(L::CSharp)),
            ("sh", Some(L::ShellScript)),
            ("rb", Some(L::Ruby)),
            ("objc", Some(L::ObjectiveC)),
            ("tf", Some(L::Terraform)),
            ("protobuf", Some(L::Proto)),
            ("pug", Some(L::Pug)),
            ("", None),
            ("brainfuck", None),
        ] {
            assert_eq!(L::from_name(name), language, "{name}");
        }
    }

    /// The first parse of a language compiles its queries, too long for the UI thread.
    #[test]
    fn grammars_are_ready_after_their_first_parse() {
        assert!(!L::Zig.is_ready());
        let text = ropey::Rope::from_str("const x = 1;\n");
        crate::SyntaxTree::parse(L::Zig, &text).expect("parse");
        assert!(L::Zig.is_ready());
        assert!(!L::Log.is_ready(), "it has no grammar");
    }

    /// A parse for the thread that draws compiles nothing, also not for a language inside the
    /// text. After a parse in the background all it needs is there.
    #[test]
    fn a_parse_can_stop_at_a_language_that_is_not_ready() {
        use crate::{ParseControl, ParseError, SyntaxTree};
        let page = ropey::Rope::from_str("# Title\n\n```nix\n{ a = 1; }\n```\n");
        let parse = |control| SyntaxTree::parse_with(L::Markdown, &page, &control);
        let ready_only = || ParseControl::new().ready_only();
        let stopped = |grammar| Some(ParseError::NotReady(grammar));
        assert_eq!(parse(ready_only()).err(), stopped("markdown"));
        let title = ropey::Rope::from_str("# Title\n");
        SyntaxTree::parse(L::Markdown, &title).expect("parse");
        assert_eq!(parse(ready_only()).err(), stopped("nix"));
        assert!(!L::Nix.is_ready(), "the parse compiled it");
        parse(ParseControl::new()).expect("parse");
        assert_eq!(parse(ready_only()).expect("parse").layer_count(), 3);
    }
}
