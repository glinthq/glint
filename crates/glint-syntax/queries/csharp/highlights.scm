; Glint supplements for tree-sitter-c-sharp (last-match precedence: placed after the bundled
; query, which colors all keywords alike).

(using_directive (identifier) @module)
(using_directive (qualified_name (identifier) @module))
(namespace_declaration name: (identifier) @module)
(namespace_declaration name: (qualified_name (identifier) @module))
(file_scoped_namespace_declaration name: (identifier) @module)
(file_scoped_namespace_declaration name: (qualified_name (identifier) @module))

(method_declaration name: (identifier) @function.method)
(local_function_statement name: (identifier) @function)
(invocation_expression function: (identifier) @function.call)
(invocation_expression
  function: (member_access_expression name: (identifier) @function.method.call))
(invocation_expression
  function: (generic_name (identifier) @function.call))
(property_declaration name: (identifier) @property)
(field_declaration (variable_declaration (variable_declarator name: (identifier) @property)))
(member_access_expression name: (identifier) @property)
(invocation_expression
  function: (member_access_expression name: (identifier) @function.method.call))
(enum_member_declaration name: (identifier) @constant)

(boolean_literal) @boolean
(character_literal) @character
(interpolation_brace) @punctuation.special
(type_argument_list ["<" ">"] @punctuation.bracket)
(type_parameter_list ["<" ">"] @punctuation.bracket)

[
  "if" "else" "switch" "case" "for" "foreach" "while" "do" "break" "continue" "return"
  "throw" "try" "catch" "finally" "goto" "yield" "await" "when"
] @keyword.control

((comment) @comment.documentation
 (#match? @comment.documentation "^///"))
