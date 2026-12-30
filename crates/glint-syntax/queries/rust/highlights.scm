; Glint supplements for tree-sitter-rust.
; The bundled query follows the last-match convention (later patterns win), so this file
; is placed AFTER it, and within this file later patterns win over earlier ones.

; Operators. (`<`/`>` of generics and the `!` of macros are re-captured below.)
[
  "=" "==" "!=" "<" "<=" ">" ">=" "+" "-" "/" "%" "^" "|" "!" "<<" ">>"
  "+=" "-=" "*=" "/=" "%=" "^=" "|=" "&=" "<<=" ">>=" "&&" "||" ".." "..=" "..."
  "=>" "->"
] @operator
(type_arguments ["<" ">"] @punctuation.bracket)
(type_parameters ["<" ">"] @punctuation.bracket)
(for_lifetimes ["<" ">"] @punctuation.bracket)
(closure_parameters "|" @punctuation.bracket)

; Literals with dedicated theme colors (bundled: all @constant.builtin).
(integer_literal) @number
(float_literal) @number
(boolean_literal) @boolean
(char_literal) @character

; Paths: lowercase segments are modules, uppercase segments are types.
(scoped_identifier path: (identifier) @namespace)
(scoped_type_identifier path: (identifier) @namespace)
(scoped_use_list path: (identifier) @namespace)
(use_declaration argument: (identifier) @namespace)
(mod_item name: (identifier) @namespace)
(extern_crate_declaration name: (identifier) @namespace)
((scoped_identifier path: (identifier) @type)
 (#match? @type "^[A-Z]"))
((scoped_type_identifier path: (identifier) @type)
 (#match? @type "^[A-Z]"))
((use_declaration argument: (scoped_identifier name: (identifier) @type))
 (#match? @type "^[A-Z]"))
((use_list (identifier) @type)
 (#match? @type "^[A-Z]"))
((use_as_clause path: (scoped_identifier name: (identifier) @type))
 (#match? @type "^[A-Z]"))

; Calls of uppercase names are tuple structs / enum variants (`Some(x)`, `Point(1, 2)`).
((call_expression function: (identifier) @constructor)
 (#match? @constructor "^[A-Z]"))
((call_expression function: (scoped_identifier name: (identifier) @constructor))
 (#match? @constructor "^[A-Z]"))
(enum_variant name: (identifier) @constructor)

; ALL_CAPS constants (the bundled regex has a stray quote and never matches).
((identifier) @constant
 (#match? @constant "^[A-Z][A-Z0-9_]+$"))
(const_item name: (identifier) @constant)
(static_item name: (identifier) @constant)

; Attributes: `#[...]` in attribute color, derive-style trait arguments as types.
(attribute_item ["#" "[" "]"] @attribute)
(inner_attribute_item ["#" "!" "[" "]"] @attribute)
(attribute (identifier) @attribute)
(attribute (scoped_identifier name: (identifier) @attribute))
((attribute arguments: (token_tree (identifier) @type))
 (#match? @type "^[A-Z]"))

; Lifetimes and labels.
(lifetime "'" @label)
(lifetime (identifier) @label)
(label "'" @label)
(label (identifier) @label)

; Macros.
(macro_invocation macro: (identifier) @function.macro "!" @function.macro)
(macro_invocation
  macro: (scoped_identifier name: (identifier) @function.macro)
  "!" @function.macro)
(macro_definition name: (identifier) @function.macro)
(macro_definition "macro_rules!" @keyword)
(metavariable) @variable.parameter
(fragment_specifier) @type.builtin

; self / Self.
(self) @variable.builtin
((type_identifier) @type.builtin
 (#eq? @type.builtin "Self"))

; Methods: functions declared inside impl and trait blocks.
(impl_item body: (declaration_list (function_item name: (identifier) @function.method)))
(trait_item body: (declaration_list (function_item name: (identifier) @function.method)))
(trait_item body: (declaration_list (function_signature_item name: (identifier) @function.method)))

; Parameters and fields.
(parameter pattern: (identifier) @variable.parameter)
(parameter pattern: (mut_pattern (identifier) @variable.parameter))
(closure_parameters (identifier) @variable.parameter)
(closure_parameters (parameter pattern: (identifier) @variable.parameter))
(shorthand_field_initializer (identifier) @property)

; Control flow.
(if_expression "if" @keyword.control)
(else_clause "else" @keyword.control)
(match_expression "match" @keyword.control)
(loop_expression "loop" @keyword.control)
(while_expression "while" @keyword.control)
(for_expression "for" @keyword.control)
(for_expression "in" @keyword.control)
(break_expression "break" @keyword.control)
(continue_expression "continue" @keyword.control)
(return_expression "return" @keyword.control)
(yield_expression "yield" @keyword.control)
(await_expression "await" @keyword.control)
(try_expression "?" @keyword.control)

; Doc comments (repeated so they win over the plain comment pattern).
(line_comment (doc_comment)) @comment.documentation
(block_comment (doc_comment)) @comment.documentation
