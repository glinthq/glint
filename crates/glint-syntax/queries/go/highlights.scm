; Glint supplements for tree-sitter-go.
; Go uses first-match precedence: this file is placed BEFORE the bundled query.

[(true) (false)] @boolean
[(nil) (iota)] @constant.builtin
(escape_sequence) @string.escape
(rune_literal) @character

[
  "if" "else" "for" "range" "switch" "case" "default" "select" "break" "continue" "return"
  "goto" "fallthrough" "defer" "go"
] @keyword.control

(parameter_declaration name: (identifier) @variable.parameter)
(variadic_parameter_declaration name: (identifier) @variable.parameter)

(package_identifier) @namespace

((type_identifier) @type.builtin
 (#any-of? @type.builtin
   "bool" "byte" "complex64" "complex128" "error" "float32" "float64" "int" "int8" "int16"
   "int32" "int64" "rune" "string" "uint" "uint8" "uint16" "uint32" "uint64" "uintptr" "any"
   "comparable"))

(const_spec name: (identifier) @constant)
((identifier) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))
(label_name) @label
(field_declaration name: (field_identifier) @property)
(keyed_element . (literal_element (identifier) @property))
(method_elem name: (field_identifier) @function.method)

["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," "." ":" ";"] @punctuation.delimiter
