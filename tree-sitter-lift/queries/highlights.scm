; Highlight queries for Lift (tree-sitter).
; Used by Neovim, Helix, Zed, and other tree-sitter-based editors.
;
; Pattern order matters. When several patterns capture the same node, every
; engine this file targets keeps the LAST match: tree-sitter-highlight (the
; `tree-sitter highlight` CLI — "keep iterating over any later highlighting
; patterns that also match this node and set the match to it", verified with
; 0.22.6 and unchanged in 0.25), Helix ("the last matching pattern (and the
; innermost node) wins") and Neovim/nvim-treesitter ("matches in the bottom
; will override queries that are above of them"). So the generic identifier
; fallback comes FIRST and every more specific rule after it.
;
; A capture on a node also beats one on an ancestor, whatever the order. That
; is why type names are captured on the `identifier` inside `type_reference`
; rather than on `type_reference` itself: the fallback below would otherwise
; win from inside.

; Variables (fallback — keep first so the rules below override it)
(identifier) @variable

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
(type_reference (identifier) @type)

; Type-system keywords
[
  "type"
  "struct"
  "enum"
  "List"
  "Set"
  "Map"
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
  "for"
  "match"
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
(function_type_parameter name: (identifier) @variable.parameter)
(enum_variant name: (identifier) @constructor)
(match_arm variant: (identifier) @constructor)
(match_arm binding: (identifier) @variable.parameter)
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
  "in" "set" "union" "intersection" "difference" "subset"
] @operator

; Punctuation
[ "(" ")" "[" "]" "{" "}" "#{" ] @punctuation.bracket
[ "," ";" ":" "=>" ] @punctuation.delimiter
