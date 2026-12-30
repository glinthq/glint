; Glint supplements for tree-sitter-dart (last-match precedence: placed after the bundled
; query, which colors all keywords alike).

[
  "if" "else" "for" "while" "do" "switch" "case" "default" "break" "continue" "return"
  "throw" "rethrow" "try" "catch" "finally" "await" "yield" "when"
] @keyword.control
"this" @variable.builtin
"super" @variable.builtin
