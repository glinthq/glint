; Glint supplements for tree-sitter-css.
; CSS uses first-match precedence: this file is placed BEFORE the bundled query.

(js_comment) @comment
(escape_sequence) @string.escape

; Pseudo classes/elements (the bundled generic tag/class patterns come first and would win).
(pseudo_class_selector (class_name) @attribute)
(pseudo_element_selector (tag_name) @attribute)
(pseudo_class_selector ":" @attribute)
(pseudo_element_selector "::" @attribute)

; Custom properties are variables, other plain values are constants (`block`, `auto`).
((property_name) @variable
 (#match? @variable "^--"))
((plain_value) @variable
 (#match? @variable "^--"))
(attribute_selector (plain_value) @string)
(plain_value) @constant

(integer_value (unit) @number)
(float_value (unit) @number)
(keyframes_name) @label
