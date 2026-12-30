; Glint outline for SQL: created tables, views, types and functions with their columns.

(create_table (object_reference name: (identifier) @name)) @item.struct
(create_view (object_reference name: (identifier) @name)) @item.struct
(create_type (object_reference name: (identifier) @name)) @item.type_alias
(create_function (object_reference name: (identifier) @name)) @item.function
(column_definition name: (_) @name) @item.field
