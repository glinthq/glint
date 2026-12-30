; Glint outline for Julia.

(module_definition name: (identifier) @name) @item.module
(function_definition (signature (call_expression . (identifier) @name))) @item.function
(function_definition (signature (typed_expression (call_expression . (identifier) @name)))) @item.function
(macro_definition (signature (call_expression . (identifier) @name))) @item.macro
(struct_definition (type_head (identifier) @name)) @item.struct
(struct_definition (type_head (_ . (identifier) @name))) @item.struct
(abstract_definition (type_head (identifier) @name)) @item.type_alias
(abstract_definition (type_head (_ . (identifier) @name))) @item.type_alias
(source_file
  (assignment . (call_expression . (identifier) @name)) @item.function)
(const_statement (assignment . (identifier) @name)) @item.constant
