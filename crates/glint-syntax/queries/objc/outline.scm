; Glint outline for Objective-C: interfaces, implementations, protocols, methods and C
; functions.

(class_interface "@interface" . (identifier) @name) @item.class
(class_implementation "@implementation" . (identifier) @name) @item.impl
(protocol_declaration "@protocol" . (identifier) @name) @item.interface
(method_declaration (identifier) @name) @item.method
(method_definition (identifier) @name) @item.method
(function_definition
  declarator: (function_declarator declarator: (identifier) @name)) @item.function
(struct_specifier name: (type_identifier) @name body: (field_declaration_list)) @item.struct
(enum_specifier name: (type_identifier) @name body: (enumerator_list)) @item.enum
