; Glint outline for Java.

(class_declaration name: (identifier) @name) @item.class
(interface_declaration name: (identifier) @name) @item.interface
(annotation_type_declaration name: (identifier) @name) @item.interface
(enum_declaration name: (identifier) @name) @item.enum
(record_declaration name: (identifier) @name) @item.struct
(enum_constant name: (identifier) @name) @item.enum_member
(method_declaration name: (identifier) @name) @item.method
(constructor_declaration name: (identifier) @name) @item.method
(field_declaration declarator: (variable_declarator name: (identifier) @name @item.field))
(constant_declaration declarator: (variable_declarator name: (identifier) @name @item.constant))
