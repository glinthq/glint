; Glint outline for TOML: tables and arrays of tables, and their keys. Keys holding inline
; tables are modules, the others fields.

(table [(bare_key) (dotted_key) (quoted_key)] @name) @item.module
(table_array_element [(bare_key) (dotted_key) (quoted_key)] @name) @item.module
(pair [(bare_key) (dotted_key) (quoted_key)] @name (inline_table)) @item.module
(pair [(bare_key) (dotted_key) (quoted_key)] @name) @item.field
