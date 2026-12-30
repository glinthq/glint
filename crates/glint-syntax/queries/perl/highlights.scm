; Glint highlights for tree-sitter-perl (ganezdragon), which ships no queries. Last-match
; precedence.

(identifier) @variable

; Variables
[(scalar_variable) (array_variable) (hash_variable) (package_variable)] @variable
(special_scalar_variable) @variable.builtin
(typeglob) @variable
(scope) @keyword

; Packages and functions
(package_name (identifier) @module)
(package_name) @module
(module_name) @module
(function_definition name: (identifier) @function)
(function_definition_without_sub name: (identifier) @function)
(call_expression_with_bareword function_name: (identifier) @function.call)
(method_invocation) @none
(method_invocation (identifier) @function.method.call)
(function_signature) @none
(function_prototype) @none
(label) @label

; Literals
[
  (string_single_quoted) (string_double_quoted) (string_q_quoted) (string_qq_quoted)
  (word_list_qw) (backtick_quoted) (command_qx_quoted) (heredoc_body_statement)
] @string
(interpolation) @none
(interpolation [(scalar_variable) (array_variable)] @variable)
(escape_sequence) @string.escape
[
  (pattern_matcher) (pattern_matcher_m) (regex_pattern_qr) (substitution_pattern_s)
  (transliteration_tr_or_y)
] @string.regex
[(heredoc_initializer) (heredoc_start_identifier) (heredoc_end_identifier)] @string.special
[(integer) (floating_point) (scientific_notation) (hexadecimal) (octal) (version)] @number
[(true) (false)] @boolean
(special_literal) @constant.builtin
(keywords_in_hash_key) @property
(hash_access_variable_simple (identifier) @property)
(file_handle) @constant.builtin
(pod_statement) @comment.documentation
(data_not_for_compiler) @comment

; Keywords
[
  "my" "our" "local" "state" "sub" "package" "use" "no" "require" "import" "constant"
  "parent" "feature" "subs" "bless" "method" "func" "prototype" "BEGIN" "END" "INIT"
  "CHECK" "UNITCHECK" "__DATA__" "__END__" "__FILE__" "__LINE__" "__PACKAGE__" "__SUB__"
] @keyword
[
  "if" "elsif" "else" "unless" "while" "until" "for" "foreach" "return" "last" "next"
  "redo" "goto" "continue" "when"
] @keyword.control
(loop_control_keyword) @keyword.control
["and" "or" "not" "xor" "eq" "ne" "lt" "gt" "le" "ge" "cmp" "isa"] @keyword.operator
["q" "qq" "qw" "qx" "m" "qr" "s" "tr" "y"] @keyword.operator

; Operators and punctuation
[
  "!" "!=" "!~" "%" "&&" "*" "**" "+" "++" "-" "--" "->" "." ".." "..." "/" "//" "<" "<<"
  "<=" "<=>" "=" "==" "=~" ">" ">=" ">>" "?" "^" "|" "||" "~" "~~" "+=" "-=" "*="
  "/=" ".=" "%=" "**=" "||=" "&&=" "//=" "|=" "&=" "^=" "<<=" ">>="
] @operator
(arrow_operator) @operator
(fat_comma) @operator
["(" ")" "[" "]" "{" "}" "->["] @punctuation.bracket
[(normal_comma) ";" "::"] @punctuation.delimiter
[(start_delimiter) (end_delimiter) (separator_delimiter)] @punctuation.special

(comments) @comment
