; Glint outline for Scala.

(object_definition name: (identifier) @name) @item.module
(class_definition name: (identifier) @name) @item.class
(trait_definition name: (identifier) @name) @item.trait
(enum_definition name: (identifier) @name) @item.enum
(template_body (function_definition name: (identifier) @name) @item.method)
(template_body (function_declaration name: (identifier) @name) @item.method)
(function_definition name: (identifier) @name) @item.function
(template_body (val_definition pattern: (identifier) @name) @item.field)
(template_body (var_definition pattern: (identifier) @name) @item.field)
(type_definition name: (type_identifier) @name) @item.type_alias
