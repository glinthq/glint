; Glint supplements for tree-sitter-bash (last-match precedence: placed after the bundled
; query, which is very small).

(variable_name) @variable
(special_variable_name) @variable.builtin
(number) @number
[(raw_string) (ansi_c_string) (translated_string)] @string
(heredoc_end) @string
(regex) @string.regex

((command_name (word) @function.builtin)
 (#any-of? @function.builtin
   "alias" "bg" "bind" "builtin" "caller" "cd" "command" "compgen" "complete" "declare" "dirs"
   "disown" "echo" "enable" "eval" "exec" "exit" "export" "fc" "fg" "getopts" "hash" "help"
   "history" "jobs" "kill" "let" "local" "logout" "popd" "printf" "pushd" "pwd" "read"
   "readonly" "return" "set" "shift" "shopt" "source" "suspend" "test" "times" "trap" "type"
   "typeset" "ulimit" "umask" "unalias" "unset" "wait"))
((command_name (word) @boolean)
 (#any-of? @boolean "true" "false"))

[
  "if" "then" "elif" "else" "fi" "case" "esac" "for" "while" "until" "do" "done" "select"
] @keyword.control
(for_statement "in" @keyword.control)
(case_statement "in" @keyword.control)
["local" "declare" "export" "readonly" "typeset" "unset" "unsetenv" "function"] @keyword

(test_operator) @operator
["=" "==" "!=" "=~" "&&" "||" "|" ">" ">>" "<" "&>" "&>>" "<<" "<<<" "<&" ">&" "!"] @operator
[";" ";;" ";&" ";;&"] @punctuation.delimiter
["(" ")" "((" "))" "[" "]" "[[" "]]" "{" "}"] @punctuation.bracket
; Expansion delimiters (after the brackets so `}` and `)` match their opening half).
(simple_expansion "$" @punctuation.special)
(expansion ["${" "}"] @punctuation.special)
(command_substitution ["$(" ")"] @punctuation.special)
(arithmetic_expansion ["$((" "))"] @punctuation.special)

(comment) @comment
