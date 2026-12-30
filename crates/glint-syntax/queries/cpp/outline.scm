; Glint outline for C++ (the C patterns plus namespaces, classes and members).

(namespace_definition name: (_) @name) @item.module
(class_specifier name: (type_identifier) @name body: (field_declaration_list)) @item.class
(struct_specifier name: (type_identifier) @name body: (field_declaration_list)) @item.struct
(union_specifier name: (type_identifier) @name body: (field_declaration_list)) @item.struct
(enum_specifier name: (type_identifier) @name body: (enumerator_list)) @item.enum
(enumerator name: (identifier) @name) @item.enum_member

(function_definition
  declarator: (function_declarator declarator: (field_identifier) @name)) @item.method
(function_definition
  declarator: (function_declarator declarator: (qualified_identifier) @name)) @item.method
(function_definition
  declarator: (function_declarator declarator: (destructor_name) @name)) @item.method
(function_definition
  declarator: (function_declarator declarator: (operator_name) @name)) @item.method
(function_definition
  declarator: (function_declarator declarator: (identifier) @name)) @item.function
(function_definition
  declarator: (pointer_declarator
    declarator: (function_declarator declarator: (identifier) @name))) @item.function
(function_definition
  declarator: (reference_declarator
    (function_declarator declarator: (identifier) @name))) @item.function
(field_declaration
  declarator: (function_declarator declarator: (field_identifier) @name)) @item.method
(declaration
  declarator: (function_declarator declarator: (identifier) @name)) @item.function
(field_declaration declarator: (field_identifier) @name) @item.field
(type_definition declarator: (type_identifier) @name) @item.type_alias
(alias_declaration name: (type_identifier) @name) @item.type_alias
(preproc_def name: (identifier) @name) @item.constant
(preproc_function_def name: (identifier) @name) @item.macro
