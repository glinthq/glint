; Glint outline for OCaml (implementations and interfaces): top-level and module-level
; definitions only, not local `let … in` bindings.

(module_definition (module_binding (module_name) @name)) @item.module
(module_type_definition (module_type_name) @name) @item.interface
(type_definition (type_binding name: (_) @name)) @item.type_alias
(compilation_unit
  (value_definition
    (let_binding pattern: (value_name) @name (parameter))) @item.function)
(compilation_unit
  (value_definition
    (let_binding pattern: (value_name) @name body: (fun_expression))) @item.function)
(compilation_unit
  (value_definition
    (let_binding pattern: (value_name) @name body: (function_expression))) @item.function)
(compilation_unit
  (value_definition (let_binding pattern: (value_name) @name)) @item.variable)
(structure
  (value_definition
    (let_binding pattern: (value_name) @name (parameter))) @item.function)
(structure
  (value_definition
    (let_binding pattern: (value_name) @name body: (fun_expression))) @item.function)
(structure
  (value_definition
    (let_binding pattern: (value_name) @name body: (function_expression))) @item.function)
(structure
  (value_definition (let_binding pattern: (value_name) @name)) @item.variable)
(value_specification (value_name) @name) @item.function
(external (value_name) @name) @item.function
