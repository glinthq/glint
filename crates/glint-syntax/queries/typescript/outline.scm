; Glint outline for TypeScript and TSX.

(function_declaration name: (identifier) @name) @item.function
(generator_function_declaration name: (identifier) @name) @item.function
(function_signature name: (identifier) @name) @item.function
(class_declaration name: (_) @name) @item.class
(abstract_class_declaration name: (_) @name) @item.class
(interface_declaration name: (_) @name) @item.interface
(type_alias_declaration name: (_) @name) @item.type_alias
(enum_declaration name: (_) @name) @item.enum
(internal_module name: (_) @name) @item.module
(module name: (_) @name) @item.module

(method_definition name: (_) @name) @item.method
(method_signature name: (_) @name) @item.method
(abstract_method_signature name: (_) @name) @item.method
(public_field_definition name: (_) @name) @item.field
(property_signature name: (_) @name) @item.field

(program
  (lexical_declaration
    (variable_declarator
      name: (identifier) @name
      value: [(arrow_function) (function_expression)]) @item.function))
(program
  (export_statement
    declaration: (lexical_declaration
      (variable_declarator
        name: (identifier) @name
        value: [(arrow_function) (function_expression)]) @item.function)))
(program
  (lexical_declaration
    (variable_declarator name: (identifier) @name) @item.variable))
(program
  (export_statement
    declaration: (lexical_declaration
      (variable_declarator name: (identifier) @name) @item.variable)))
(program
  (variable_declaration
    (variable_declarator name: (identifier) @name) @item.variable))
