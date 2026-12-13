; Zed resolves overlapping captures in favour of the later pattern, so the
; general rules come first and the specific ones after them.

; --- names ---------------------------------------------------------------

(identifier) @variable

(type_identifier) @type

((type_identifier) @type.builtin
  (#any-of? @type.builtin "Int" "String" "Bool" "Unit" "Option" "Effect" "Result" "Never"))

; --- declarations -------------------------------------------------------

; effect Counter =
;     | Next -> Int
(effect_declaration
  name: (type_identifier) @type.definition)

(operation_declaration
  name: (type_identifier) @function.definition)

; impl counting_from(start: Int) for Counter { ... }
(impl_declaration
  name: (identifier) @function.definition)

(impl_declaration
  effect: (type_identifier) @type)

; Next with resume => ...
(operation_clause
  operation: (type_identifier) @function.definition)

(operation_clause
  continuation: (identifier) @variable.special)

; fn main() -> Int { ... }
(function_declaration
  name: (identifier) @function.definition)

(parameter
  name: (identifier) @variable.parameter)

(closure_parameters
  (parameter) @variable.parameter)

(let_declaration
  name: (identifier) @variable.definition)

; --- expressions --------------------------------------------------------

(member_expression
  member: (identifier) @property)

(call_expression
  function: (identifier) @function)

(call_expression
  function: (member_expression
    member: (identifier) @function.method))

; Counter.Next, Approval.Wait(text): an effect and one of its operations.
(member_expression
  object: (type_identifier) @type
  member: (type_identifier) @function)

; The conventional continuation name, also where it is called.
((identifier) @variable.special
  (#eq? @variable.special "resume"))

(call_expression
  function: (identifier) @function.special
  (#eq? @function.special "resume"))

; --- literals -----------------------------------------------------------

(integer) @number

(negative_integer) @number

(string) @string

(escape_sequence) @string.escape

(boolean) @boolean

(wildcard_pattern) @variable.special

(type_hole) @type.builtin

(comment) @comment

; --- keywords -----------------------------------------------------------

[
  "effect"
  "impl"
  "fn"
  "let"
  (mutable_specifier)
  "with"
] @keyword

"for" @keyword

[
  "if"
  "else"
] @keyword.control

; `run` executes an effect value or installs an implementation.
"run" @keyword.control

; --- operators and punctuation -------------------------------------------

[
  "="
  "->"
  "=>"
  "+"
  "-"
  "*"
  "/"
  "%"
  "=="
  "!="
  "<="
  ">="
  "&&"
  "||"
  "?"
] @operator

(binary_expression
  operator: [
    "<"
    ">"
  ] @operator)

(operation_declaration
  "|" @punctuation.special)

(union_type
  "|" @operator)

[
  "("
  ")"
  "{"
  "}"
] @punctuation.bracket

(type_arguments
  [
    "<"
    ">"
  ] @punctuation.bracket)

[
  ","
  "."
  ":"
] @punctuation.delimiter

; `()` is the unit value, not a pair of brackets.
(unit
  "(" @constant.builtin
  ")" @constant.builtin)
