(_ "{" "}" @end) @indent
(_ "(" ")" @end) @indent
(_ "[" "]" @end) @indent

(type_arguments
  "<"
  ">" @end) @indent

; effect Name =
;     | Op -> T
(effect_declaration
  "=" @start) @indent

; effect Name =
;     | Op -> T
; Also the inline `effect =` of a machine and its `state =`.
(inline_effect
  "=" @start) @indent

(state_declaration
  "=" @start) @indent

; Continuation lines of a pipeline or a chain of `with` clauses.
(pipe_expression) @indent

(given_expression) @indent
