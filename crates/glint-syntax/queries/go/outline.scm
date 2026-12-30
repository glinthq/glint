; Glint outline for Go.

(function_declaration name: (identifier) @name) @item.function
(method_declaration name: (field_identifier) @name) @item.method

(type_spec name: (type_identifier) @name type: (struct_type)) @item.struct
(type_spec name: (type_identifier) @name type: (interface_type)) @item.interface
(type_spec name: (type_identifier) @name) @item.type_alias
(type_alias name: (type_identifier) @name) @item.type_alias

; One symbol per name (`X, Y int` declares two fields).
(field_declaration name: (field_identifier) @name @item.field)
(method_elem name: (field_identifier) @name) @item.method

(source_file (const_declaration (const_spec name: (identifier) @name @item.constant)))
(source_file (var_declaration (var_spec name: (identifier) @name @item.variable)))
