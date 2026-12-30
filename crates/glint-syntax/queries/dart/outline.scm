; Glint outline for Dart.

(class_declaration name: (identifier) @name) @item.class
(mixin_declaration name: (identifier) @name) @item.trait
(extension_declaration name: (identifier) @name) @item.impl
(enum_declaration name: (identifier) @name) @item.enum
(method_declaration
  (method_signature
    [
      (function_signature name: (identifier) @name)
      (getter_signature name: (identifier) @name)
      (setter_signature name: (identifier) @name)
      (constructor_signature name: (identifier) @name)
      (factory_constructor_signature (identifier) @name)
    ])) @item.method
; Abstract methods and constructors without a body.
(declaration
  [
    (function_signature name: (identifier) @name)
    (getter_signature name: (identifier) @name)
    (constructor_signature name: (identifier) @name)
  ]) @item.method
(function_declaration signature: (function_signature name: (identifier) @name)) @item.function
