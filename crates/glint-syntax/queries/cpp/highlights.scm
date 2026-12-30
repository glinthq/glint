; Glint supplements for tree-sitter-cpp, placed after the C, C++ and Glint C queries.

(namespace_identifier) @namespace
(namespace_definition name: (namespace_identifier) @namespace)
(qualified_identifier scope: (namespace_identifier) @namespace)
(this) @variable.builtin
(auto) @type.builtin
(access_specifier) @keyword
(raw_string_literal) @string

["try" "catch" "throw" "co_return" "co_yield" "co_await"] @keyword.control

(template_argument_list ["<" ">"] @punctuation.bracket)
(template_parameter_list ["<" ">"] @punctuation.bracket)

(call_expression
  function: (field_expression field: (field_identifier) @function.method))
(function_declarator declarator: (field_identifier) @function.method)
(class_specifier name: (type_identifier) @type)
(struct_specifier name: (type_identifier) @type)
(optional_parameter_declaration declarator: (identifier) @variable.parameter)
(parameter_declaration declarator: (reference_declarator (identifier) @variable.parameter))
