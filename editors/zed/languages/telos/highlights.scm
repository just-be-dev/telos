; Zed resolves overlapping captures in favour of the later pattern, so the
; general rules come first and the specific ones after them.

; --- names ---------------------------------------------------------------

(identifier) @variable

(type_identifier) @type

((type_identifier) @type.builtin
  (#any-of? @type.builtin "Int" "String" "Bool" "Unit" "Option" "Result" "Never" "List"))

; import https://example.com/geo.telos {area}
(module_path) @namespace

; --- declarations -------------------------------------------------------

; effect Counter =
;     | Next -> Int
(effect_declaration
  name: (type_identifier) @type.definition)

(operation_declaration
  name: [(type_identifier) (identifier)] @function.definition)

; impl CountingFrom(start: Int) for Counter { ... }
(impl_declaration
  name: [(type_identifier) (identifier)] @function.definition)

(impl_declaration
  effect: (type_identifier) @type)

; let counter = impl(start: Int) for Counter { ... }    body() given impl Assert { ... }
(impl_expression
  effect: (type_identifier) @type)

; ..base forwards to a parameter, ..Kv to the outer implementation.
(impl_spread
  name: (identifier) @variable.parameter)

; Next, resume => ...
(operation_clause
  operation: [(type_identifier) (identifier)] @function.definition)

(operation_clause
  continuation: (identifier) @variable.special)

; error IllegalMove(reason: String)
(error_declaration
  name: (type_identifier) @type.definition)

; error Io { Denied  Missing(path: String) }
(error_variant
  name: (type_identifier) @type.definition)

; error RequestError = ..LookupError | Timeout
(error_set_member
  name: (type_identifier) @type)

; machine Atm for ATM { state = ... initial ... Locked, Op(x) => ... }
(machine_declaration
  name: [(type_identifier) (identifier)] @function.definition)

(machine_declaration
  effect: (_) @type)

; state = Locked | Authenticated(account: Account)
(state_case
  name: (type_identifier) @constructor)

; Locked | Over(_), Resign => ...
(machine_clause
  operation: [(type_identifier) (identifier)] @function.definition)

(group_clause
  operation: [(type_identifier) (identifier)] @function.definition)

(constructor_pattern
  name: (type_identifier) @constructor)

; type UserId = UserId(String)     type Plugin = { name: String }
(type_declaration
  name: (type_identifier) @type.definition)

(type_alternative
  name: (type_identifier) @constructor)

(record_type_field
  name: (identifier) @property)

(type_parameters
  [(type_identifier) (identifier)] @type.parameter)

(field_label
  [(type_identifier) (identifier)] @type.parameter)

; effect Iterate<Source -> Item, State>
(effect_type_parameters
  (type_identifier) @type.parameter)

; fn main() -> Int { ... }
(function_declaration
  name: (identifier) @function.definition)

(parameter
  name: (identifier) @variable.parameter)

; Fields of an error or a state constructor are not parameters.
(fields
  (parameter
    name: (identifier) @property))

(let_declaration
  name: (identifier) @variable.definition)

(for_expression
  binder: (identifier) @variable.definition)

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

; `_` in an argument slot leaves a parameter open: add(1, _).
(hole) @variable.special

; .Red   .Some(x): a constructor of the expected type.
(contextual_constructor
  name: (type_identifier) @constructor)

; two_pairs() given CountingFrom(10) as counter    session() given Atm    f() given counters.Fixed
(given_expression
  alias: (identifier) @variable.definition)

(given_expression
  implementation: [(type_identifier) (identifier)] @function)

(given_expression
  implementation: (member_expression
    object: (identifier)
    member: (type_identifier) @function))

(given_expression
  implementation: (call_expression
    function: [(type_identifier) (identifier)] @function))

(given_expression
  implementation: (call_expression
    function: (member_expression
      object: (identifier)
      member: (type_identifier) @function)))

; given { Atm, TestBank("1234") }
(provision_list
  (type_identifier) @function)

(provision_list
  (call_expression
    function: (type_identifier) @function))

; Logged<Visits>   counters.Logged<Visits>(1): the effect an implementation answers
(effect_choice
  implementation: [(type_identifier) (identifier)] @function)

(effect_choice
  implementation: (member_expression
    member: [(type_identifier) (identifier)] @function))

(effect_choice
  effect: (type_identifier) @type)

; --- literals -----------------------------------------------------------

(integer) @number

(float) @number

(negative_integer) @number

(string) @string

(escape_sequence) @string.escape

; "Hello, {user.name}": the path is code inside the string.
(interpolation
  variable: (identifier) @variable)

(interpolation
  field: (identifier) @property)

(boolean) @boolean

(wildcard_pattern) @variable.special

(type_hole) @type.builtin

(comment) @comment

; --- keywords -----------------------------------------------------------

[
  "effect"
  "impl"
  "machine"
  "error"
  "state"
  "initial"
  "fn"
  "let"
  (mutable_specifier)
  "given"
  "as"
  "requires"
  "type"
  "import"
  "pub"
  "opaque"
  "caused_by"
] @keyword

"for" @keyword

[
  "match"
  "in"
  "while"
  "loop"
  "return"
  "break"
  (continue_expression)
] @keyword.control

; for n in 1..3 { ... }: the loop's `for` (an impl's `for` stays @keyword).
(for_expression
  "for" @keyword.control)

; --- operators and punctuation -------------------------------------------

[
  (compound_assignment_operator)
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
  "??"
  "?>"
  ".."
  "?"
] @operator

; Postfix propagation: x!  x?  x!?
(postfix_expression
  operator: _ @operator)

; The four pipes: |> <| -> <-
(pipe_expression
  operator: _ @operator)

(binary_expression
  operator: [
    "<"
    ">"
  ] @operator)

(operation_declaration
  "|" @punctuation.special)

(union_type
  "|" @operator)

(state_case
  "|" @punctuation.special)

(or_pattern
  "|" @operator)

(alias_pattern
  alias: (identifier) @variable.definition)

(operation_inclusion
  "|" @punctuation.special)

[
  "("
  ")"
  "{"
  "}"
  "["
  "]"
] @punctuation.bracket

(type_arguments
  [
    "<"
    ">"
  ] @punctuation.bracket)

(effect_choice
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

; The braces of an interpolation, after the general bracket rule.
(interpolation
  [
    "{"
    "}"
  ] @punctuation.special)
