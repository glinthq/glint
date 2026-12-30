; Glint supplements for the tree-sitter-md block grammar (placed after the bundled query).

(atx_heading
  [
    (atx_h1_marker) (atx_h2_marker) (atx_h3_marker)
    (atx_h4_marker) (atx_h5_marker) (atx_h6_marker)
  ] @text.title)
(block_quote) @markup.quote
(info_string) @label
[(task_list_marker_checked) (task_list_marker_unchecked)] @punctuation.special
(pipe_table_header (pipe_table_cell) @text.title)
(pipe_table_delimiter_row) @punctuation.special
(pipe_table_row "|" @punctuation.special)
(pipe_table_header "|" @punctuation.special)
[(entity_reference) (numeric_character_reference)] @string.escape
