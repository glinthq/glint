; Glint outline for C.

(function_definition
  declarator: (function_declarator declarator: (identifier) @name)) @item.function
(function_definition
  declarator: (pointer_declarator
    declarator: (function_declarator declarator: (identifier) @name))) @item.function
(declaration
  declarator: (function_declarator declarator: (identifier) @name)) @item.function
(struct_specifier name: (type_identifier) @name body: (field_declaration_list)) @item.struct
(union_specifier name: (type_identifier) @name body: (field_declaration_list)) @item.struct
(enum_specifier name: (type_identifier) @name body: (enumerator_list)) @item.enum
(enumerator name: (identifier) @name) @item.enum_member
(field_declaration declarator: (field_identifier) @name) @item.field
(type_definition declarator: (type_identifier) @name) @item.type_alias
(preproc_def name: (identifier) @name) @item.constant
(preproc_function_def name: (identifier) @name) @item.macro
