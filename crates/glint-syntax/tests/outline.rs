//! The limit of an outline. What each language has in its outline: `samples.rs`.

use glint_syntax::{LanguageId as L, MAX_OUTLINE_SYMBOLS};

use crate::common::parse;

/// A huge data file lists its first keys; the breadcrumbs work past them.
#[test]
fn outline_is_capped() {
    let key = |i: usize| format!("  \"k{i}\": {i},\n");
    let keys: String = (0..MAX_OUTLINE_SYMBOLS + 100).map(key).collect();
    let source = format!("{{\n{keys}  \"last\": 0\n}}\n");
    let (rope, tree) = parse(L::Json, &source);
    let symbols = tree.outline(&rope);
    let names = symbols.iter().map(|symbol| symbol.name.clone());
    assert!(names.eq((0..MAX_OUTLINE_SYMBOLS).map(|i| format!("k{i}"))));
    let at = source.find("last").expect("the last key");
    let chain = tree.symbols_at(&rope, at);
    let chain: Vec<&str> = chain.iter().map(|symbol| symbol.name.as_str()).collect();
    assert_eq!(chain, ["last"]);
}
