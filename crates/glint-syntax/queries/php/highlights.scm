; Glint supplements for tree-sitter-php (last-match precedence: placed after the bundled
; query, which colors all keywords alike and the `$` of variables as an operator).

; `$name` is one token visually: the `$` takes the color of the name.
(variable_name "$" @variable)
(property_element (variable_name "$" @property (name) @property))
((variable_name "$" @variable.builtin (name) @_name)
 (#eq? @_name "this"))
(simple_parameter (variable_name "$" @variable.parameter (name) @variable.parameter))
(property_promotion_parameter
  (variable_name "$" @variable.parameter (name) @variable.parameter))

(class_declaration name: (name) @type)
(interface_declaration name: (name) @type)
(trait_declaration name: (name) @type)
(enum_declaration name: (name) @type)
(base_clause (name) @type)
(class_interface_clause (name) @type)
(enum_case name: (name) @constant)
(member_call_expression name: (name) @function.method.call)
(scoped_call_expression name: (name) @function.method.call)

(boolean) @boolean

[
  "if" "else" "elseif" "endif" "foreach" "endforeach" "for" "endfor" "while" "endwhile"
  "do" "switch" "endswitch" "case" "default" "break" "continue" "return" "throw" "try"
  "catch" "finally" "match" "yield" "goto"
] @keyword.control

[
  "=" "+=" "-=" "*=" "/=" ".=" "%=" "**=" "??=" "==" "===" "!=" "!==" "<>" "<" ">" "<="
  ">=" "<=>" "&&" "||" "!" "+" "-" "*" "/" "%" "**" "." "??" "?" ":" "=>" "->" "?->"
  "::" "++" "--" "&" "|" "^" "~" "<<" ">>"
] @operator
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," ";"] @punctuation.delimiter
(php_tag) @tag

((comment) @comment.documentation
 (#match? @comment.documentation "^/\\*\\*[^/]"))
(escape_sequence) @string.escape
