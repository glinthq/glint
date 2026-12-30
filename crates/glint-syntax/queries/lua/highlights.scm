; Glint supplements for tree-sitter-lua (last-match precedence: placed after the bundled
; query).

((comment) @comment.documentation
 (#match? @comment.documentation "^---"))
(break_statement) @keyword.control
(goto_statement "goto" @keyword.control)
(table_constructor ["{" "}"] @punctuation.bracket)
(escape_sequence) @string.escape
(hash_bang_line) @comment
(dot_index_expression field: (identifier) @property)
(function_call name: (dot_index_expression field: (identifier) @function))
(function_call name: (method_index_expression method: (identifier) @function.method))
