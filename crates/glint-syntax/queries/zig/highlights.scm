; Glint supplements for tree-sitter-zig (last-match precedence: placed after the bundled
; query, whose `#lua-match?` predicates Glint translates).

((comment) @comment.documentation
 (#match? @comment.documentation "^//[/!]"))
(builtin_identifier) @function.builtin
