; Glint supplements for tree-sitter-r (last-match precedence: placed after the bundled
; query). `return` is an ordinary call in R; it is control flow to the reader.

((call function: (identifier) @keyword.control)
 (#eq? @keyword.control "return"))
[(break) (next)] @keyword.control
