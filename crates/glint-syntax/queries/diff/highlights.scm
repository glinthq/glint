; Glint supplements for tree-sitter-diff (last-match precedence: placed after the bundled
; query). Glint has no inserted/deleted token classes; added lines use the keyword color
; and removed lines the constant color, which are green and red in Glint's themes.

[(addition) (new_file)] @keyword
[(deletion) (old_file)] @constant
(command) @keyword
(location) @attribute
