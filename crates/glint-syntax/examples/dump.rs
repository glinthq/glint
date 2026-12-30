//! Prints what Glint makes of a file, for whoever writes a language's queries: its layers and
//! the highlight spans.
//!
//! ```text
//! cargo run -p glint-syntax --example dump -- <file> [language-id] [--tree] [--outline]
//! ```
//!
//! Without a language id the file's name says the language, as in the editor. `--tree` also
//! prints the document's syntax tree, `--outline` its outline.

use std::path::PathBuf;

use glint_syntax::{LanguageId, Rope, SyntaxTree, detect};

fn main() {
    let (flags, args): (Vec<_>, Vec<_>) = std::env::args()
        .skip(1)
        .partition(|arg| arg.starts_with("--"));
    let mut args = args.into_iter();
    let Some(file) = args.next().map(PathBuf::from) else {
        eprintln!("usage: dump <file> [language-id] [--tree] [--outline]");
        std::process::exit(2);
    };
    let language = match args.next() {
        Some(id) => LanguageId::from_id(&id).expect("a language id"),
        None => detect(&file).expect("a file name that says the language, or a language id"),
    };
    let source = std::fs::read_to_string(&file).expect("the file's text");
    let rope = Rope::from_str(&source);
    let tree = SyntaxTree::parse(language, &rope).expect("a language with a grammar");

    if flags.iter().any(|flag| flag == "--tree") {
        println!("{}", tree.to_sexp());
    }
    println!("layers: {}", tree.layer_count());
    for (depth, name, ranges) in tree.injections() {
        let texts: Vec<_> = ranges.iter().map(|range| &source[range.clone()]).collect();
        println!("  depth {depth}, {name}: {ranges:?} {texts:?}");
    }
    for span in tree.highlights(&rope, 0..source.len()) {
        println!("{:?} {:?}", &source[span.range.clone()], span.kind);
    }
    if flags.iter().any(|flag| flag == "--outline") {
        for symbol in tree.outline(&rope) {
            let indent = "  ".repeat(symbol.depth);
            println!("{indent}{} {:?}", symbol.name, symbol.kind);
        }
    }
}
