; Glint outline for Haskell: module, data types, classes, instances and top-level
; signatures (functions are listed once, by their signature).

(header module: (_) @name) @item.module
(data_type name: (_) @name) @item.enum
(newtype name: (_) @name) @item.struct
(type_synonym name: (_) @name) @item.type_alias
(class name: (_) @name) @item.interface
(instance "instance" @context name: (_) @name) @item.impl
(declarations (decl/signature name: (variable) @name) @item.function)
(class_declarations (decl/signature name: (variable) @name) @item.method)
