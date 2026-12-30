; Glint supplements for tree-sitter-make (last-match precedence: placed after the bundled
; query).

; `$@`, `$<`, `$^`: one token visually.
(automatic_variable _ @variable.builtin)
(variable_assignment name: (word) @variable)
(rule (targets (word) @function))
