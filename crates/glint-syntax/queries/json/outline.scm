; Glint outline for JSON: object keys, nested. Keys holding objects are modules (as in
; VS Code), the others fields.

(pair key: (string (string_content) @name) value: (object)) @item.module
(pair key: (string (string_content) @name)) @item.field
