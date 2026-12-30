; Glint highlights for tree-sitter-toml-ng (replaces the bundled query, which captures whole
; pairs as properties). Last-match precedence.

(comment) @comment
(string) @string
(escape_sequence) @string.escape
[(integer) (float)] @number
(boolean) @boolean
[(offset_date_time) (local_date_time) (local_date) (local_time)] @string.special

(bare_key) @property
(quoted_key) @property

; Table headers.
(table (bare_key) @type)
(table (quoted_key) @type)
(table (dotted_key (bare_key) @type))
(table (dotted_key (quoted_key) @type))
(table_array_element (bare_key) @type)
(table_array_element (quoted_key) @type)
(table_array_element (dotted_key (bare_key) @type))
(table_array_element (dotted_key (quoted_key) @type))

"=" @operator
["." ","] @punctuation.delimiter
["[" "]" "[[" "]]" "{" "}"] @punctuation.bracket
