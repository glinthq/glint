; Glint supplements for tree-sitter-c (also used for C++). Last-match precedence: placed
; after the bundled queries.

[(true) (false)] @boolean
(null) @constant.builtin
(char_literal) @character
(escape_sequence) @string.escape
(number_literal) @number

[
  "if" "else" "switch" "case" "for" "while" "do" "break" "continue" "return" "goto"
] @keyword.control
; Only the `default` of a switch is control flow (not C++'s `= default`).
(case_statement "default" @keyword.control)

(primitive_type) @type.builtin
(sized_type_specifier) @type.builtin
(storage_class_specifier) @keyword
(type_qualifier) @keyword
(type_definition declarator: (type_identifier) @type)
(enumerator name: (identifier) @constant)

(parameter_declaration declarator: (identifier) @variable.parameter)
(parameter_declaration declarator: (pointer_declarator declarator: (identifier) @variable.parameter))
(parameter_declaration
  declarator: (pointer_declarator
    declarator: (pointer_declarator declarator: (identifier) @variable.parameter)))

(preproc_def name: (identifier) @constant.macro)
(preproc_function_def name: (identifier) @function.macro)
(preproc_directive) @keyword
(preproc_include path: (_) @string)

((comment) @comment.documentation
 (#match? @comment.documentation "^(///|/\\*\\*)"))

["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," ":" ";" "."] @punctuation.delimiter
[
  "%" "/" "<<" ">>" "<=" ">=" "^" "|" "~" "!" "?" "*=" "/=" "%=" "<<=" ">>=" "&=" "^=" "|="
] @operator
