; Glint supplement to the tree-sitter-md block injections: table cells hold inline content
; too (tree-sitter-md's own MarkdownParser parses them with the inline grammar).
((pipe_table_cell) @injection.content
 (#set! injection.language "markdown_inline"))
