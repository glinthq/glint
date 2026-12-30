; Glint outline for Erlang: module, records, types and functions (one symbol per function,
; named after its first clause).

(module_attribute name: (_) @name) @item.module
(record_decl name: (_) @name) @item.struct
(type_alias name: (_) @name) @item.type_alias
(fun_decl . clause: (function_clause name: (_) @name)) @item.function
