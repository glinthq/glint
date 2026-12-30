; Glint supplements for tree-sitter-python (last-match precedence: placed after the
; bundled query).

[(true) (false)] @boolean
(none) @constant.builtin
(escape_sequence) @string.escape
(escape_interpolation) @string.escape

((identifier) @variable.builtin
 (#any-of? @variable.builtin "self" "cls"))

; Docstrings.
(module . (expression_statement (string) @comment.documentation))
(class_definition
  body: (block . (expression_statement (string) @comment.documentation)))
(function_definition
  body: (block . (expression_statement (string) @comment.documentation)))

; Definitions.
(class_definition name: (identifier) @type)
(class_definition
  superclasses: (argument_list (identifier) @type))
(class_definition
  body: (block (function_definition name: (identifier) @function.method)))
(class_definition
  body: (block
    (decorated_definition
      definition: (function_definition name: (identifier) @function.method))))

; Parameters.
(parameters (identifier) @variable.parameter)
(lambda_parameters (identifier) @variable.parameter)
(default_parameter name: (identifier) @variable.parameter)
(typed_parameter (identifier) @variable.parameter)
(typed_default_parameter name: (identifier) @variable.parameter)
(list_splat_pattern (identifier) @variable.parameter)
(dictionary_splat_pattern (identifier) @variable.parameter)
(keyword_argument name: (identifier) @variable.parameter)
((parameters (identifier) @variable.builtin)
 (#any-of? @variable.builtin "self" "cls"))

; Types in annotations.
((type (identifier) @type.builtin)
 (#any-of? @type.builtin
   "int" "float" "complex" "str" "bytes" "bytearray" "bool" "list" "tuple" "dict" "set"
   "frozenset" "object" "type" "memoryview" "range" "slice"))
(type (none) @type.builtin)

; Decorators.
(decorator "@" @attribute)
(decorator (identifier) @attribute)
(decorator (attribute attribute: (identifier) @attribute))
(decorator (call function: (identifier) @attribute))
(decorator (call function: (attribute attribute: (identifier) @attribute)))

; Imports.
(import_statement name: (dotted_name (identifier) @namespace))
(import_from_statement module_name: (dotted_name (identifier) @namespace))
(aliased_import alias: (identifier) @namespace)

; Calls of capitalized names construct classes / raise exceptions.
((call function: (identifier) @constructor)
 (#match? @constructor "^[A-Z]"))

; ALL_CAPS constants (after the constructor rule).
((identifier) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))

; Control flow.
[
  "if" "elif" "else" "for" "while" "break" "continue" "return" "try" "except" "finally"
  "raise" "yield" "await" "match" "case"
] @keyword.control
(for_in_clause "for" @keyword.control)

["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," "." ":" ";"] @punctuation.delimiter
(interpolation
  "{" @punctuation.special
  "}" @punctuation.special)
