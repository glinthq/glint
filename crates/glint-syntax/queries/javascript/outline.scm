; Glint outline for JavaScript (also the base of the TypeScript outline).

(function_declaration name: (identifier) @name) @item.function
(generator_function_declaration name: (identifier) @name) @item.function
(class_declaration name: (_) @name) @item.class
(method_definition name: (_) @name) @item.method
(field_definition property: (_) @name) @item.field

; Top-level and exported bindings: functions when bound to a function, else variables.
(program
  (lexical_declaration
    (variable_declarator
      name: (identifier) @name
      value: [(arrow_function) (function_expression)]) @item.function))
(program
  (export_statement
    (lexical_declaration
      (variable_declarator
        name: (identifier) @name
        value: [(arrow_function) (function_expression)]) @item.function)))
(program
  (lexical_declaration
    (variable_declarator name: (identifier) @name) @item.variable))
(program
  (export_statement
    (lexical_declaration
      (variable_declarator name: (identifier) @name) @item.variable)))
(program
  (variable_declaration
    (variable_declarator name: (identifier) @name) @item.variable))
