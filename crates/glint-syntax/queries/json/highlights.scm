; Glint supplements for tree-sitter-json. First-match precedence: placed before the bundled
; query.

(pair key: (string) @property)
[(true) (false)] @boolean
(null) @constant.builtin
(number) @number
(escape_sequence) @string.escape
["{" "}" "[" "]"] @punctuation.bracket
["," ":"] @punctuation.delimiter
