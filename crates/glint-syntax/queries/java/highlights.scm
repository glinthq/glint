; Glint supplements for tree-sitter-java (last-match precedence: placed after the bundled
; query, which colors all keywords alike and leaves operators and punctuation plain).

; Packages and imports: qualifiers are namespaces, an imported name is a type.
(package_declaration (identifier) @module)
(scoped_identifier scope: (identifier) @module)
(scoped_identifier scope: (scoped_identifier name: (identifier) @module))
(package_declaration (scoped_identifier name: (identifier) @module))
(import_declaration (scoped_identifier name: (identifier) @type))

(formal_parameter name: (identifier) @variable.parameter)
(spread_parameter (variable_declarator name: (identifier) @variable.parameter))
(catch_formal_parameter name: (identifier) @variable.parameter)
(lambda_expression parameters: (identifier) @variable.parameter)
(inferred_parameters (identifier) @variable.parameter)
(field_declaration declarator: (variable_declarator name: (identifier) @property))
(field_access field: (identifier) @property)
(constructor_declaration name: (identifier) @constructor)
(object_creation_expression type: (type_identifier) @constructor)
(object_creation_expression type: (generic_type (type_identifier) @constructor))
(enum_constant name: (identifier) @constant)
((identifier) @constant
 (#match? @constant "^_*[A-Z][A-Z0-9_]+$"))

(character_literal) @character
[(true) (false)] @boolean
(annotation "@" @attribute)
(marker_annotation "@" @attribute)

[
  "if" "else" "switch" "case" "for" "while" "do" "break" "continue" "return" "throw"
  "try" "catch" "finally" "yield" "when"
] @keyword.control
(switch_label "default" @keyword.control)

[
  "=" "+=" "-=" "*=" "/=" "%=" "&=" "|=" "^=" "<<=" ">>=" ">>>=" "==" "!=" "<" ">" "<="
  ">=" "&&" "||" "!" "+" "-" "*" "/" "%" "++" "--" "&" "|" "^" "~" "<<" ">>" ">>>" "?"
  ":" "->" "::"
] @operator
(type_arguments ["<" ">"] @punctuation.bracket)
(type_parameters ["<" ">"] @punctuation.bracket)
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," ";" "." "..."] @punctuation.delimiter

((block_comment) @comment.documentation
 (#match? @comment.documentation "^/\\*\\*[^/]"))
