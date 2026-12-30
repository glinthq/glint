; Glint outline for Lua: functions (global, local, fields and methods).

(function_declaration name: (_) @name) @item.function
(assignment_statement
  (variable_list name: (_) @name)
  (expression_list value: (function_definition))) @item.function
