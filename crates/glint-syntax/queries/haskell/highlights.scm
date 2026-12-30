; Glint supplements for tree-sitter-haskell (last-match precedence: placed after the bundled
; query). The bundled query ends with `(variable) @type`, which turns every variable into a
; type under last-match precedence; variables are re-colored here, type variables stay
; types.

(variable) @variable
(type/variable) @type
(decl/function name: (variable) @function)
(decl/signature name: (variable) @function)
(decl/signature names: (binding_list (variable) @function))
(decl/bind name: (variable) @variable)
(decl/bind name: (variable) @function (match expression: (expression/lambda)))
(decl/function patterns: (patterns (pattern/variable) @variable.parameter))
(decl/function patterns: (patterns (_ (pattern/variable) @variable.parameter)))
(expression/lambda patterns: (patterns (pattern/variable) @variable.parameter))
(expression/apply function: (expression/variable) @function.call)
(expression/apply function: (expression/qualified (variable) @function.call))
(field_name (variable) @variable.member)
((variable) @boolean
 (#eq? @boolean "otherwise"))
