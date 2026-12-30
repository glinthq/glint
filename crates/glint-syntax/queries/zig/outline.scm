; Glint outline for Zig: containers, functions, fields, tests and top-level constants.

(variable_declaration (identifier) @name (struct_declaration)) @item.struct
(variable_declaration (identifier) @name (union_declaration)) @item.struct
(variable_declaration (identifier) @name (enum_declaration)) @item.enum
(variable_declaration (identifier) @name (opaque_declaration)) @item.struct
(struct_declaration (function_declaration name: (identifier) @name) @item.method)
(function_declaration name: (identifier) @name) @item.function
(container_field name: (_) @name) @item.field
(test_declaration [(string) (identifier)] @name) @item.function
(source_file (variable_declaration (identifier) @name) @item.variable)
