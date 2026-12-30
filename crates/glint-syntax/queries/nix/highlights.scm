; Glint supplements for tree-sitter-nix. The bundled query follows the first-match
; convention (its generic `(identifier) @variable` comes last), so this file is placed
; BEFORE it.

((identifier) @boolean
 (#any-of? @boolean "true" "false"))
((identifier) @constant.builtin
 (#eq? @constant.builtin "null"))
["if" "then" "else" "assert"] @keyword.control
