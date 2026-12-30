; Glint supplements for tree-sitter-scss, after the CSS and SCSS bundled queries
; (last-match precedence).

(color_value "#" @string.special)
((property_name) @variable
 (#match? @variable "^\\$"))
