; Glint highlights for tree-sitter-kotlin-ng, which ships no queries. Last-match precedence:
; general patterns first, more specific ones later.

(identifier) @variable

; Literals spelled as identifiers by the grammar.
((identifier) @boolean
 (#any-of? @boolean "true" "false"))
((identifier) @constant.builtin
 (#eq? @constant.builtin "null"))

; Types
(user_type (identifier) @type)
((user_type (identifier) @type.builtin)
 (#any-of? @type.builtin
   "Any" "Nothing" "Unit" "Boolean" "Byte" "Short" "Int" "Long" "Float" "Double" "Char"
   "String" "UByte" "UShort" "UInt" "ULong" "Number"))
(class_declaration name: (identifier) @type)
(object_declaration name: (identifier) @type)
(companion_object name: (identifier) @type)
(type_alias type: (identifier) @type)
(type_parameter (identifier) @type)
(enum_entry (identifier) @constant)
(package_header (qualified_identifier (identifier) @module))
(import (qualified_identifier (identifier) @module))

; Declarations
(function_declaration name: (identifier) @function)
(class_body (function_declaration name: (identifier) @function.method))
(parameter (identifier) @variable.parameter)
(class_parameter (identifier) @variable.parameter)
(lambda_parameters (variable_declaration (identifier) @variable.parameter))
(class_body (property_declaration (variable_declaration (identifier) @property)))
(navigation_expression (_) (identifier) @property)
(value_argument (identifier) @variable.parameter "=")

; Calls
(call_expression (identifier) @function.call)
(call_expression (navigation_expression (_) (identifier) @function.method.call))
((call_expression (identifier) @constructor)
 (#match? @constructor "^[A-Z]"))
(constructor_invocation (user_type (identifier) @constructor))

(this_expression) @variable.builtin
(super_expression) @variable.builtin
((identifier) @variable.builtin
 (#eq? @variable.builtin "it"))

; Strings and numbers
[(string_literal) (multiline_string_literal)] @string
(character_literal) @character
(escape_sequence) @string.escape
[(number_literal) (float_literal)] @number
(interpolation (identifier) @variable)
(label) @label

; Annotations
(annotation "@" @attribute)
(annotation (user_type (identifier) @attribute))
(annotation (constructor_invocation (user_type (identifier) @attribute)))
(file_annotation) @attribute

; Keywords
["package" "import"] @keyword.import
[
  "class" "interface" "object" "fun" "val" "var" "typealias" "constructor" "init"
  "companion" "by" "where" "get" "set" "field" "file" "property" "receiver" "param"
  "setparam" "delegate" "dynamic" "enum"
] @keyword
[
  (visibility_modifier) (class_modifier) (member_modifier) (function_modifier)
  (property_modifier) (inheritance_modifier) (parameter_modifier) (platform_modifier)
  (variance_modifier) (reification_modifier)
] @keyword.modifier
["as" "as?" "is" "!is" "in" "!in"] @keyword.operator
[
  "if" "else" "when" "for" "while" "do" "try" "catch" "finally" "throw" "return" "return@"
] @keyword.control
((identifier) @keyword.control
 (#any-of? @keyword.control "break" "continue"))

; Operators and punctuation
[
  "=" "+=" "-=" "*=" "/=" "%=" "==" "!=" "===" "!==" "<" ">" "<=" ">=" "&&" "||" "!"
  "!!" "+" "-" "*" "/" "%" "++" "--" ".." "..<" "?:" "->" "?." "::"
] @operator
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
(type_arguments ["<" ">"] @punctuation.bracket)
(type_parameters ["<" ">"] @punctuation.bracket)
["," ";" "." ":"] @punctuation.delimiter
(interpolation ["$" "${" "}"] @punctuation.special)

; SCREAMING_CASE names are constants, wherever they are declared.
((identifier) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))

; Comments
[(line_comment) (block_comment)] @comment
((block_comment) @comment.documentation
 (#match? @comment.documentation "^/\\*\\*"))
(shebang) @keyword.directive
