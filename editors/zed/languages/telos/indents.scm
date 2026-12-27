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

; Continuation lines of a pipeline or a chain of `given`.
(pipe_expression) @indent

(given_expression) @indent
