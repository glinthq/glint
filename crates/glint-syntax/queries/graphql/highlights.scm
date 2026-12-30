; Glint highlights for tree-sitter-graphql (joowani), which ships no queries. Last-match
; precedence.

(name) @variable

; Definitions
(object_type_definition (name) @type)
(interface_type_definition (name) @type)
(input_object_type_definition (name) @type)
(enum_type_definition (name) @type)
(union_type_definition (name) @type)
(scalar_type_definition (name) @type)
(object_type_extension (name) @type)
(interface_type_extension (name) @type)
(input_object_type_extension (name) @type)
(enum_type_extension (name) @type)
(union_type_extension (name) @type)
(scalar_type_extension (name) @type)
(named_type (name) @type)
((named_type (name) @type.builtin)
 (#any-of? @type.builtin "Int" "Float" "String" "Boolean" "ID"))
(enum_value (name) @constant)
(field_definition (name) @property)
(input_value_definition (name) @variable.parameter)
(operation_definition (name) @function)
(fragment_definition (fragment_name (name) @function))
(fragment_spread (fragment_name (name) @function.call))
(field (name) @property)
(alias (name) @variable)
(argument (name) @variable.parameter)
(object_field (name) @property)
(variable) @variable.parameter
(variable (name) @variable.parameter)
(directive "@" @attribute)
(directive (name) @attribute)
(directive_definition "@" @attribute)
(directive_definition (name) @attribute)
(directive_location) @constant

; Literals
(string_value) @string
(description) @comment.documentation
[(int_value) (float_value)] @number
(boolean_value) @boolean
(null_value) @constant.builtin

; Keywords
[
  "query" "mutation" "subscription" "fragment" "on" "type" "interface" "union" "enum"
  "input" "scalar" "schema" "extend" "directive" "implements" "repeatable"
] @keyword
(operation_type) @keyword

; Punctuation
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
[":" "=" "|" "&" "!" "..."] @operator
"$" @variable.parameter
(comma) @punctuation.delimiter

(comment) @comment
