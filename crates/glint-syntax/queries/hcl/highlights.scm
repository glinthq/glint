; Glint highlights for tree-sitter-hcl (HCL and Terraform), which ships no queries.
; Last-match precedence.

(identifier) @variable

; Blocks: `resource "aws_s3_bucket" "logs" {` — the block type is a keyword, its labels
; are type-like names.
(block (identifier) @keyword)
(attribute (identifier) @property)
(object_elem key: (expression (variable_expr (identifier) @property)))
(get_attr (identifier) @property)

; Terraform's built-in namespaces.
((variable_expr (identifier) @variable.builtin)
 (#any-of? @variable.builtin "var" "local" "module" "data" "path" "terraform" "each" "count" "self"))

(function_call (identifier) @function.call)
(for_intro (identifier) @variable.parameter)

; Literals
(string_lit) @string
(quoted_template) @string
(heredoc_template) @string
[(heredoc_start) (heredoc_identifier)] @string.special
(numeric_lit) @number
(bool_lit) @boolean
(null_lit) @constant.builtin
(template_interpolation) @none
(template_directive) @none
[
  (template_interpolation_start) (template_interpolation_end)
  (template_directive_start) (template_directive_end) (strip_marker)
] @punctuation.special
(template_literal) @string
(block (string_lit) @type)
(block (string_lit (template_literal) @type))

; Keywords
["for" "in" "if" "else" "endif" "endfor"] @keyword.control

; Operators and punctuation
[
  "!" "!=" "%" "&&" "*" "+" "-" "/" "<" "<=" "==" ">" ">=" "?" "||" "=" "=>" ":"
] @operator
[(ellipsis) ".*" "[*]"] @operator
[(block_start) (block_end) (object_start) (object_end) (tuple_start) (tuple_end)] @punctuation.bracket
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," "."] @punctuation.delimiter

(comment) @comment
