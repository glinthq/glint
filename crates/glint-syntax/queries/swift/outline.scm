; Glint outline for Swift. Functions inside types become methods (see outline.rs): every
; pattern on `function_declaration` costs ~100 ms of query compilation in this grammar.

(class_declaration declaration_kind: "struct" name: (_) @name) @item.struct
(class_declaration declaration_kind: "enum" name: (_) @name) @item.enum
(class_declaration declaration_kind: "extension" name: (_) @name) @item.impl
(class_declaration name: (_) @name) @item.class
(protocol_declaration name: (_) @name) @item.interface
; `case a, b` declares two members.
(enum_entry name: (simple_identifier) @name @item.enum_member)
(protocol_function_declaration name: (simple_identifier) @name) @item.method
(function_declaration name: (simple_identifier) @name) @item.function
(class_body
  (property_declaration name: (pattern (simple_identifier) @name)) @item.field)
(typealias_declaration name: (_) @name) @item.type_alias
