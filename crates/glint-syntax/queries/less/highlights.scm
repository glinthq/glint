; Glint supplements for tree-sitter-less, after the CSS and Less bundled queries
; (last-match precedence).

(color_value "#" @string.special)
((property_name) @variable
 (#match? @variable "^@"))
