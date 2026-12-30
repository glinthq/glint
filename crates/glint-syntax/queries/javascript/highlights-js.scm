; Glint supplements that only apply to the JavaScript grammar (TypeScript parameters are
; `required_parameter` / `optional_parameter` nodes, see typescript/highlights.scm).

(formal_parameters (identifier) @variable.parameter)
(formal_parameters (assignment_pattern left: (identifier) @variable.parameter))
(formal_parameters (rest_pattern (identifier) @variable.parameter))
(class_heritage (identifier) @type)
