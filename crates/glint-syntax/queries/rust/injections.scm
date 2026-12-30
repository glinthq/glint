; Glint injections for Rust. Macro invocation arguments are re-parsed as Rust so calls,
; paths and literals inside `vec![..]`, `assert_eq!(..)`, `format!(..)` are highlighted.
; (`macro_rules!` bodies are not valid Rust and are not injected.)
((macro_invocation
  (token_tree) @injection.content)
 (#set! injection.language "rust")
 (#set! injection.include-children))
