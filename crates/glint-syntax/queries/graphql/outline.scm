; Glint outline for GraphQL: type system definitions and executable definitions.

(object_type_definition (name) @name) @item.class
(object_type_extension (name) @name) @item.class
(interface_type_definition (name) @name) @item.interface
(input_object_type_definition (name) @name) @item.struct
(enum_type_definition (name) @name) @item.enum
(enum_value_definition (enum_value (name) @name)) @item.enum_member
(union_type_definition (name) @name) @item.type_alias
(scalar_type_definition (name) @name) @item.type_alias
(directive_definition (name) @name) @item.macro
(field_definition (name) @name) @item.field
(input_fields_definition (input_value_definition (name) @name) @item.field)
(operation_definition (operation_type) @context (name) @name) @item.function
(fragment_definition "fragment" @context (fragment_name (name) @name)) @item.function
