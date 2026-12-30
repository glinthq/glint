; Glint outline for Kotlin.

(class_declaration "interface" name: (identifier) @name) @item.interface
(class_declaration name: (identifier) @name) @item.class
(object_declaration name: (identifier) @name) @item.class
(companion_object name: (identifier) @name) @item.class
(enum_entry (identifier) @name) @item.enum_member
(class_body (function_declaration name: (identifier) @name) @item.method)
(function_declaration name: (identifier) @name) @item.function
(class_body
  (property_declaration (variable_declaration (identifier) @name)) @item.field)
(source_file
  (property_declaration (variable_declaration (identifier) @name)) @item.variable)
(type_alias type: (identifier) @name) @item.type_alias
