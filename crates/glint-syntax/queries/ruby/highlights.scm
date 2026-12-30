; Glint supplements for tree-sitter-ruby (last-match precedence: placed after the bundled
; query, whose `#is-not? local` method pattern is disabled — see grammar.rs).

; Constants name classes and modules; SCREAMING_CASE ones are constants.
(constant) @type
((constant) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))
(call method: (constant) @function.method)

[(true) (false)] @boolean
(nil) @constant.builtin

[
  "if" "elsif" "else" "unless" "while" "until" "for" "case" "when" "in" "break" "next"
  "redo" "retry" "return" "yield" "rescue" "ensure" "then"
] @keyword.control
(if_modifier "if" @keyword.control)
(unless_modifier "unless" @keyword.control)
(while_modifier "while" @keyword.control)
(until_modifier "until" @keyword.control)
(rescue_modifier "rescue" @keyword.control)

[
  "=" "+=" "-=" "*=" "/=" "%=" "**=" "||=" "&&=" "==" "!=" "===" "<=>" "=~" "!~" "<" ">"
  "<=" ">=" "&&" "||" "!" "+" "-" "*" "/" "%" "**" "&" "|" "^" "~" "<<" ">>" "?" ":"
  ".." "..." "=>" "->" "::" "&."
] @operator
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
(interpolation ["#{" "}"] @punctuation.special)
