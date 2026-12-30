; Glint highlights for tree-sitter-groovy (a Java-derived grammar), which ships no queries.
; Last-match precedence.

(identifier) @variable

; Types
(type_identifier) @type
[(integral_type) (floating_point_type) (boolean_type) (void_type)] @type.builtin
((type_identifier) @type.builtin
 (#any-of? @type.builtin "String" "Object" "Integer" "Long" "Double" "Boolean"))
((type_identifier) @keyword
 (#eq? @keyword "def"))
(class_declaration name: (identifier) @type)
(interface_declaration name: (identifier) @type)
(enum_declaration name: (identifier) @type)
(record_declaration name: (identifier) @type)
(enum_constant name: (identifier) @constant)
(scoped_identifier) @module
(package_declaration (identifier) @module)
(import_declaration (identifier) @module)

; Functions
(method_declaration name: (identifier) @function.method)
(constructor_declaration name: (identifier) @constructor)
(function_definition name: (identifier) @function)
(method_invocation name: (identifier) @function.method.call)
(juxt_function_call name: (identifier) @function.call)
(object_creation_expression type: (type_identifier) @constructor)
(formal_parameter name: (identifier) @variable.parameter)
(lambda_expression parameters: (identifier) @variable.parameter)
(field_declaration declarator: (variable_declarator name: (identifier) @property))
(field_access field: (identifier) @property)
(map_item key: (_) @property)
((identifier) @variable.builtin
 (#eq? @variable.builtin "it"))
[(this) (super)] @variable.builtin

; Annotations
(annotation name: (identifier) @attribute)
(marker_annotation name: (identifier) @attribute)
(annotation "@" @attribute)
(marker_annotation "@" @attribute)

; Literals
(string_literal) @string
(string_interpolation) @none
(string_interpolation (identifier) @variable)
(escape_sequence) @string.escape
(character_literal) @string
[
  (decimal_integer_literal) (hex_integer_literal) (octal_integer_literal)
  (binary_integer_literal) (decimal_floating_point_literal) (hex_floating_point_literal)
] @number
[(true) (false)] @boolean
(null_literal) @constant.builtin

; Keywords
[
  "class" "interface" "enum" "record" "extends" "implements" "def" "import" "package"
  "new" "throws" "static" "final" "abstract" "public" "private" "protected" "native"
  "synchronized" "transient" "volatile" "strictfp" "default" "sealed" "non-sealed"
  "permits" "as" "in" "instanceof" "assert" "@interface"
] @keyword
[
  "if" "else" "switch" "case" "for" "while" "do" "break" "continue" "return" "yield"
  "throw" "try" "catch" "finally" "when"
] @keyword.control

; Operators and punctuation
[
  "=" "==" "!=" "<" ">" "<=" ">=" "&&" "||" "!" "+" "-" "*" "/" "%" "**" "++" "--" "+="
  "-=" "*=" "/=" "%=" "&" "|" "^" "~" "<<" ">>" ">>>" "?" ":" "->" ".." "..." "::"
] @operator
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
(type_arguments ["<" ">"] @punctuation.bracket)
["," ";" "."] @punctuation.delimiter

((identifier) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))

[(line_comment) (block_comment)] @comment
((block_comment) @comment.documentation
 (#match? @comment.documentation "^/\\*\\*"))
(shebang) @keyword.directive
