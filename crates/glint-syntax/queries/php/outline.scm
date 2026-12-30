; Glint outline for PHP.

(namespace_definition name: (namespace_name) @name) @item.module
(class_declaration name: (name) @name) @item.class
(interface_declaration name: (name) @name) @item.interface
(trait_declaration name: (name) @name) @item.trait
(enum_declaration name: (name) @name) @item.enum
(enum_case name: (name) @name) @item.enum_member
(method_declaration name: (name) @name) @item.method
(function_definition name: (name) @name) @item.function
(property_declaration (property_element name: (variable_name) @name)) @item.field
(const_declaration (const_element (name) @name)) @item.constant
