; Highlight queries for Lift (tree-sitter).
; Used by Neovim, Helix, Zed, and other tree-sitter-based editors.

; Comments
(line_comment) @comment
(block_comment) @comment

; Literals
(integer) @number
(float) @number
(string) @string
(boolean) @constant.builtin

; Types
(primitive_type) @type.builtin
(type_reference) @type

; Type-system keywords
[
  "type"
  "struct"
  "List"
  "Map"
  "Set"
  "Fn"
  "of"
  "to"
] @keyword

; Declaration / control keywords
[
  "let"
  "var"
  "function"
  "Lambda"
  "cpy"
] @keyword

[
  "if"
  "else"
  "while"
] @keyword.control

; Built-in functions
[
  "output"
  "len"
] @function.builtin

; Definitions and calls
(function_definition name: (identifier) @function)
(call_expression function: (identifier) @function.call)
(method_call method: (identifier) @function.method)
(parameter name: (identifier) @variable.parameter)
(keyword_argument name: (identifier) @variable.parameter)
(let_expression name: (identifier) @variable)
(field_access field: (identifier) @property)
(map_entry key: (_) @property)

; Operators
[
  "+" "-" "*" "/"
  "=" "<>" "<" ">" "<=" ">="
  ":=" ".." "."
  "and" "or" "not"
] @operator

; Punctuation
[ "(" ")" "[" "]" "{" "}" "#{" ] @punctuation.bracket
[ "," ";" ":" ] @punctuation.delimiter

; Variables (fallback — keep last so more specific rules win)
(identifier) @variable
