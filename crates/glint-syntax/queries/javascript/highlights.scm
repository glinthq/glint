; Glint supplements for tree-sitter-javascript (also used for TypeScript and TSX).
; JavaScript uses last-match precedence: this file is placed AFTER the bundled queries.

[(true) (false)] @boolean
[(null) (undefined)] @constant.builtin
(escape_sequence) @string.escape
(regex) @string.regex
(hash_bang_line) @comment
((comment) @comment.documentation
 (#match? @comment.documentation "^/\\*\\*"))

; ALL_CAPS constants (TypeScript's uppercase => type rule would otherwise win).
([
    (identifier)
    (shorthand_property_identifier)
    (shorthand_property_identifier_pattern)
 ] @constant
 (#match? @constant "^[A-Z_][A-Z0-9_]+$"))

; Classes and constructors.
(class_declaration name: (_) @type)
(class name: (_) @type)
(new_expression constructor: (identifier) @constructor)
(new_expression constructor: (member_expression property: (property_identifier) @constructor))

; Parameters.
(arrow_function parameter: (identifier) @variable.parameter)

; Properties and labels.
(private_property_identifier) @property
(shorthand_property_identifier) @property
(statement_identifier) @label

; Calls on members are methods.
(call_expression
  function: (member_expression property: (private_property_identifier) @function.method))
(method_definition name: (private_property_identifier) @function.method)

; Imports.
(namespace_import (identifier) @namespace)

; Decorators.
(decorator "@" @attribute)
(decorator (identifier) @attribute)
(decorator (call_expression function: (identifier) @attribute))
(decorator (member_expression property: (property_identifier) @attribute))

; Control flow.
[
  "if" "else" "switch" "case" "for" "while" "do" "break" "continue" "return" "throw" "try"
  "catch" "finally" "await" "yield"
] @keyword.control
(switch_default "default" @keyword.control)
(for_in_statement ["in" "of"] @keyword.control)

(ternary_expression ["?" ":"] @operator)
"..." @operator
(optional_chain) @operator

(template_substitution
  "${" @punctuation.special
  "}" @punctuation.special) @embedded

[":"] @punctuation.delimiter
