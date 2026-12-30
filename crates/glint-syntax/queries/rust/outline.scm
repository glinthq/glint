; Glint outline for Rust.
; Captures: @item.<kind> = the symbol node, @name = its name, @context = extra words that
; are part of the displayed name (e.g. `impl Display for Point`). When one node is matched
; by several patterns, the first pattern wins.

(mod_item name: (identifier) @name) @item.module

(struct_item name: (type_identifier) @name) @item.struct
(union_item name: (type_identifier) @name) @item.struct
(enum_item name: (type_identifier) @name) @item.enum
(enum_variant name: (identifier) @name) @item.enum_member
(field_declaration name: (field_identifier) @name) @item.field

(trait_item name: (type_identifier) @name) @item.trait

(impl_item
  "impl" @context
  trait: (_) @name
  "for" @context
  type: (_) @name) @item.impl
(impl_item
  "impl" @context
  type: (_) @name) @item.impl

; Methods live in impl and trait bodies (a `mod { .. }` body is a declaration_list too).
(impl_item body: (declaration_list (function_item name: (identifier) @name) @item.method))
(trait_item body: (declaration_list (function_item name: (identifier) @name) @item.method))
(trait_item
  body: (declaration_list (function_signature_item name: (identifier) @name) @item.method))
(function_item name: (identifier) @name) @item.function
(function_signature_item name: (identifier) @name) @item.function

(const_item name: (identifier) @name) @item.constant
(static_item name: (identifier) @name) @item.constant
(type_item name: (type_identifier) @name) @item.type_alias
(associated_type name: (type_identifier) @name) @item.type_alias
(macro_definition name: (identifier) @name) @item.macro
