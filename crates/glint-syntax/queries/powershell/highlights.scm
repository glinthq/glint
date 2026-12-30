; Glint supplements for tree-sitter-powershell (last-match precedence: placed after the
; bundled query, which colors all keywords alike and leaves brackets plain).

[
  "if" "elseif" "else" "switch" "for" "foreach" "while" "do" "until" "break" "continue"
  "return" "throw" "try" "catch" "finally" "trap" "exit"
] @keyword.control

((variable) @boolean
 (#match? @boolean "^(?i)\\$(true|false)$"))
((variable) @constant.builtin
 (#match? @constant.builtin "^(?i)\\$null$"))
((variable) @variable.builtin
 (#match? @variable.builtin "^(?i)\\$(_|this|psitem|args|input|env:.*)$"))

["(" ")" "{" "}" "[" "]" "@(" "@{" "$("] @punctuation.bracket
["," ";" "::"] @punctuation.delimiter
