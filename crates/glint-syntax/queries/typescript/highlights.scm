; Glint supplements for tree-sitter-typescript (TypeScript and TSX), placed after the
; JavaScript, TypeScript and Glint JavaScript queries (last-match precedence).

(type_parameter name: (type_identifier) @type)
(interface_declaration name: (type_identifier) @type)
(type_alias_declaration name: (type_identifier) @type)
(enum_declaration name: (identifier) @type)
(enum_body (property_identifier) @constant)
(enum_assignment name: (property_identifier) @constant)
(property_signature name: (property_identifier) @property)
(public_field_definition name: (property_identifier) @property)
(method_signature name: (property_identifier) @function.method)
(abstract_method_signature name: (property_identifier) @function.method)
(internal_module name: (identifier) @namespace)
(module name: (identifier) @namespace)
(required_parameter pattern: (identifier) @variable.parameter)
(optional_parameter pattern: (identifier) @variable.parameter)
(required_parameter pattern: (rest_pattern (identifier) @variable.parameter))
(accessibility_modifier) @keyword
(override_modifier) @keyword
["is" "asserts" "infer" "unique symbol" "global" "accessor"] @keyword
(type_predicate "is" @keyword)
(new_expression constructor: (identifier) @constructor)
(extends_clause value: (identifier) @type)
(implements_clause (type_identifier) @type)
"?." @operator
(type_parameters ["<" ">"] @punctuation.bracket)
(type_arguments ["<" ">"] @punctuation.bracket)
["?:" "-?:" "+?:"] @punctuation.delimiter
(non_null_expression "!" @operator)

; Bindings of functions stay functions even when capitalized (React components); the
; TypeScript query colors every capitalized identifier as a type.
(variable_declarator
  name: (identifier) @function
  value: [(function_expression) (arrow_function)])
(function_declaration name: (identifier) @function)
